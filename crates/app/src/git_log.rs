//! The git command log: every git command the app runs (`git::exec`), for the Output panel's Git channel. Each command
//! is kept with its host, folder, command line, exit code, duration and the end of its error output. Credentials in
//! URLs, authorization headers and known tokens are taken out before anything is kept
//! (`diagnostics::redact::redact_credentials`; branch and file names stay as they are); what the command reads on its
//! input and its environment (the askpass helper) are never kept. The log is in memory only.
//!
//! A refresh reads the repository again and again (status, refs, config): those reads would soon push out what the user
//! ran. So a read-only query ([`reads_only`]) and every other command (an operation: commit, fetch, push, checkout, …)
//! each have a share of the log: the last [`KEEP`] operations and the last [`KEEP_READS`] reads of each host. Both are
//! shown, in the order they ran.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

/// Operations kept per host.
pub const KEEP: usize = 500;
/// Read-only queries kept per host: enough to see what the last refreshes read.
pub const KEEP_READS: usize = 100;
/// The end of a command's error output that is kept: at most this many lines and characters.
const STDERR_LINES: usize = 20;
const STDERR_CHARS: usize = 2000;
/// Characters of a command line that are kept (staging a large selection passes every path); a cut is marked with `…`.
const COMMAND_CHARS: usize = 2000;
/// Bytes of error output looked at (its end): a command that writes megabytes costs no more than one that writes a line.
const STDERR_SCAN_BYTES: usize = 64 * 1024;

/// One command that ran (or could not be started).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The host's label (this computer or an SSH host), as `Host::label` gives it.
    pub host: String,
    /// When it started, in seconds since 1970 (UTC).
    pub at: u64,
    pub cwd: String,
    /// `git` and its arguments, quoted where needed, secrets taken out.
    pub command: String,
    pub outcome: Outcome,
    pub duration: Duration,
    /// The last lines of its error output, secrets taken out; empty when it wrote none.
    pub stderr: String,
    /// A read-only query ([`reads_only`]) rather than an operation.
    pub read: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// It ran; its exit code (`None`: ended by a signal).
    Exited(Option<i32>),
    /// It could not be started (the host's agent is gone, git is missing): why.
    NotRun(String),
}

static LOG: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
/// Told of every change (a window showing the log redraws); a watcher that is gone is dropped at the next change.
static WATCHERS: Mutex<Vec<UnboundedSender<()>>> = Mutex::new(Vec::new());

fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    // A panic while the lock was held cannot leave an entry half written: the log stays usable.
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn log() -> std::sync::MutexGuard<'static, VecDeque<Entry>> {
    lock(&LOG)
}

/// A message for every change of the log from now on.
pub fn watch() -> UnboundedReceiver<()> {
    let (tx, rx) = unbounded();
    lock(&WATCHERS).push(tx);
    rx
}

fn changed() {
    lock(&WATCHERS).retain(|tx| tx.unbounded_send(()).is_ok());
}

/// Keeps a command that ran on `host` in `cwd`: `result` is its exit code and error output, or why it did not run.
pub fn record(host: &str, cwd: &str, args: &[&str], result: Result<(Option<i32>, &[u8]), String>, started: SystemTime, duration: Duration) {
    let (outcome, stderr) = match result {
        Ok((code, stderr)) => (Outcome::Exited(code), stderr_tail(stderr)),
        Err(why) => (Outcome::NotRun(redact(&why)), String::new()),
    };
    let at = started.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let read = reads_only(args);
    let entry = Entry { host: host.to_string(), at, cwd: cwd.to_string(), command: command_line(args), outcome, duration, stderr, read };
    push(entry);
}

/// Keeps `entry`; the oldest of its host and kind (read or operation) goes when that share is full.
fn push(entry: Entry) {
    let mut log = log();
    let same = |e: &Entry| e.host == entry.host && e.read == entry.read;
    let share = if entry.read { KEEP_READS } else { KEEP };
    if log.iter().filter(|e| same(e)).count() >= share
        && let Some(oldest) = log.iter().position(same)
    {
        log.remove(oldest);
    }
    log.push_back(entry);
    drop(log);
    changed();
}

/// The commands kept for `host`, oldest first.
#[cfg(test)]
pub fn entries(host: &str) -> Vec<Entry> {
    latest(host, usize::MAX)
}

/// The last `n` commands kept for `host`, oldest first: only those are copied.
pub fn latest(host: &str, n: usize) -> Vec<Entry> {
    let mut out: Vec<Entry> = log().iter().rev().filter(|e| e.host == host).take(n).cloned().collect();
    out.reverse();
    out
}

pub fn is_empty(host: &str) -> bool {
    !log().iter().any(|e| e.host == host)
}

/// Forgets the commands of `host`.
pub fn clear(host: &str) {
    log().retain(|e| e.host != host);
    changed();
}

/// Subcommands that only read the repository, whatever their arguments.
const READ_COMMANDS: [&str; 26] = [
    "blame",
    "cat-file",
    "check-attr",
    "check-ignore",
    "cherry",
    "count-objects",
    "describe",
    "diff",
    "diff-files",
    "diff-index",
    "diff-tree",
    "for-each-ref",
    "grep",
    "log",
    "ls-files",
    "ls-tree",
    "merge-base",
    "name-rev",
    "rev-list",
    "rev-parse",
    "shortlog",
    "show",
    "show-ref",
    "status",
    "var",
    "version",
];

/// Whether `args` is a read-only query: a subcommand of [`READ_COMMANDS`], or the listing form of one that can also
/// write (`config --get…`/`--list`, `stash list`/`show`, `worktree list`, `remote [-v]`/`get-url`, `branch
/// --show-current`/`--list`, `tag --list`, `symbolic-ref` with one name). Everything else, and whatever reaches a
/// server (`fetch`, `ls-remote`, `remote show`), counts as an operation. Options before the subcommand are skipped.
pub fn reads_only(args: &[&str]) -> bool {
    let mut rest = args.iter().copied();
    let command = loop {
        match rest.next() {
            Some("-c" | "-C" | "--git-dir" | "--work-tree" | "--namespace") => {
                rest.next();
            }
            Some("--version") => return true,
            Some(option) if option.starts_with('-') => {}
            Some(command) => break command,
            None => return false,
        }
    };
    // Options end at `--`; what follows is names and paths.
    let rest: Vec<&str> = rest.take_while(|a| *a != "--").collect();
    let has = |flags: &[&str]| rest.iter().any(|a| flags.contains(a));
    // A listing flag can also be the value of a message (`tag -a -m -l v1`): a command that writes is never a read.
    let writes = || has(&["-a", "-m", "-F", "-s", "-u", "-f", "-d", "-D", "-M", "-c", "-C", "--delete", "--move", "--copy"]);
    let positional: Vec<&str> = rest.iter().copied().filter(|a| !a.starts_with('-')).collect();
    match command {
        c if READ_COMMANDS.contains(&c) => true,
        "config" => has(&["--get", "--get-all", "--get-regexp", "--get-urlmatch", "--list", "-l"]),
        "stash" => matches!(positional.first(), Some(&"list" | &"show")),
        "worktree" => positional.first() == Some(&"list"),
        "remote" => matches!(positional.first(), None | Some(&"get-url")),
        "branch" => has(&["--show-current", "--list", "-l"]) && !writes(),
        "tag" => has(&["--list", "-l"]) && !writes(),
        "symbolic-ref" => positional.len() <= 1 && !has(&["-d", "--delete"]),
        _ => false,
    }
}

fn redact(text: &str) -> String {
    crate::diagnostics::redact::redact_credentials(text)
}

/// `git` and `args` as one line a shell would read back the same: an argument with spaces or quotes is quoted.
pub fn command_line(args: &[&str]) -> String {
    let quoted = args.iter().map(|arg| {
        let plain = !arg.is_empty() && arg.chars().all(|c| !c.is_whitespace() && !matches!(c, '\'' | '"' | '\\' | '$' | '`'));
        if plain { arg.to_string() } else { format!("'{}'", arg.replace('\'', r"'\''")) }
    });
    // Secrets are taken out before the cut, which could otherwise leave a credential too short to be recognised.
    let line = redact(&std::iter::once("git".to_string()).chain(quoted).collect::<Vec<_>>().join(" "));
    match line.char_indices().nth(COMMAND_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

/// The last lines of `stderr` (its end only is read), secrets taken out, cut to `STDERR_LINES` lines and
/// `STDERR_CHARS` characters; a cut is marked with `…`.
fn stderr_tail(stderr: &[u8]) -> String {
    let scanned = &stderr[stderr.len().saturating_sub(STDERR_SCAN_BYTES)..];
    let text = String::from_utf8_lossy(scanned);
    let mut lines: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    // A scan that began inside a line: that line is not whole.
    let mut cut = scanned.len() < stderr.len();
    if cut && !lines.is_empty() {
        lines.remove(0);
    }
    if lines.len() > STDERR_LINES {
        lines.drain(..lines.len() - STDERR_LINES);
        cut = true;
    }
    let mut out = redact(&lines.join("\n"));
    let chars = out.chars().count();
    if chars > STDERR_CHARS {
        out = out.chars().skip(chars - STDERR_CHARS).collect();
        cut = true;
    }
    if cut && !out.is_empty() { format!("…{out}") } else { out }
}

/// `14:03:22`: the time of day `at` in the user's time zone (`offset`, seconds east of UTC), as the rest of the app shows
/// times; `14:03:22 UTC` when the system cannot say what that zone is.
fn clock(at: u64, offset: Option<i64>) -> String {
    match offset {
        Some(offset) => crate::ext_inspector::clock((at as i64 + offset).rem_euclid(86_400) as u64),
        None => format!("{} UTC", crate::ext_inspector::clock(at)),
    }
}

/// The log as the Output panel shows it: a line per command (`14:03:22  git fetch origin  exit 0 · 1.2 s · ~/project`),
/// then its error output indented.
pub fn lines(entries: &[Entry]) -> Vec<String> {
    let mut out = Vec::new();
    for e in entries {
        let outcome = match &e.outcome {
            Outcome::Exited(Some(code)) => crate::i18n::tf("exit {}", &[code]),
            Outcome::Exited(None) => crate::i18n::t("ended by a signal").to_string(),
            Outcome::NotRun(why) => crate::i18n::tf("not run: {}", &[why]),
        };
        let took = crate::ext_inspector::duration(e.duration);
        let when = clock(e.at, crate::datalens_decode::local_offset(e.at as i64));
        out.push(format!("{when}  {}  {outcome} · {took} · {}", e.command, e.cwd));
        out.extend(e.stderr.lines().map(|l| format!("    {l}")));
    }
    out
}

#[cfg(test)]
#[path = "git_log_tests.rs"]
mod tests;
