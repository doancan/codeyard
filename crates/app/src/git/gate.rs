//! Restricted Mode for git: which folders are trusted, and what a git command may not do in the others. `exec` asks here for
//! every command, so no caller has to know. The window says what the user trusts (`set_workspace_trust`) and which folders it
//! has open; a folder nothing is known about is not trusted.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, PoisonError};

use host::{Host, HostError};

use super::{layout, programs};
use crate::i18n::tf;

/// A folder open in a window, or a repository found below one.
struct Folder {
    trusted: bool,
    /// The top of the folder's repository, as opened and with links resolved: commands run there, above the folder too.
    tops: Vec<String>,
    /// The git directory its linked worktrees share.
    shared: Option<String>,
}

/// What is known about one host.
#[derive(Default)]
struct Trust {
    /// `security.workspaceTrust.enabled` is off.
    off: bool,
    /// The folders the user trusts, open or not.
    records: Vec<String>,
    folders: BTreeMap<String, Folder>,
}

/// By host label.
type Hosts = Mutex<BTreeMap<String, Trust>>;

#[cfg(not(test))]
fn hosts() -> &'static Hosts {
    static HOSTS: Hosts = Mutex::new(BTreeMap::new());
    &HOSTS
}

/// Tests run at the same time and all call their host "local": each has its own.
#[cfg(test)]
fn hosts() -> &'static Hosts {
    thread_local! {
        static HOSTS: &'static Hosts = Box::leak(Box::default());
    }
    HOSTS.with(|hosts| *hosts)
}

fn trust() -> MutexGuard<'static, BTreeMap<String, Trust>> {
    hosts().lock().unwrap_or_else(PoisonError::into_inner)
}

/// A folder without the slash at its end.
fn folder(dir: &str) -> &str {
    dir.trim_end_matches('/')
}

/// Whether `path` is `folder` or below it.
fn is_within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub(super) fn set_trusted(host: &dyn Host, dir: &str, trusted: bool) {
    let mut all = trust();
    let folders = &mut all.entry(host.label()).or_default().folders;
    folders.entry(folder(dir).to_string()).and_modify(|f| f.trusted = trusted).or_insert(Folder { trusted, tops: Vec::new(), shared: None });
}

/// Where the repository of `dir` is: its tops and its git directory.
pub(super) fn set_repository(host: &dyn Host, dir: &str, tops: [&str; 2], git_dir: Option<&str>) {
    if let Some(known) = trust().entry(host.label()).or_default().folders.get_mut(folder(dir)) {
        known.tops = tops.iter().map(|top| folder(top).to_string()).collect();
        known.shared = git_dir.map(|dir| shared_git_dir(dir).to_string());
    }
}

/// What the user decided: whether folders are asked about at all, the folders with a record, and the open folders with the
/// answer for each.
pub fn set_workspace_trust(host: &dyn Host, off: bool, records: Vec<String>, open: &[(String, bool)]) {
    {
        let mut all = trust();
        let known = all.entry(host.label()).or_default();
        known.off = off;
        known.records = records.iter().map(|r| folder(r).to_string()).collect();
    }
    for (dir, trusted) in open {
        set_trusted(host, dir, *trusted);
    }
}

/// The record of `dir` is gone: what was trusted at or below it no longer is, until its window says so again.
pub fn trust_withdrawn(dir: &str) {
    for known in trust().values_mut() {
        for (at, open) in &mut known.folders {
            open.trusted &= !is_within(at, folder(dir));
        }
        known.records.retain(|r| r != folder(dir));
    }
}

/// The git directory a linked worktree's own one (`<shared>/worktrees/<name>`) belongs to; any other is its own.
fn shared_git_dir(git_dir: &str) -> &str {
    git_dir.rsplit_once('/').and_then(|(parent, _)| parent.strip_suffix("/worktrees")).unwrap_or(git_dir)
}

/// The answer of the closest folder around `cwd` that is open or has a record. Two open folders of one repository can differ:
/// the trusted one already lets it run its programs. `None`: there is none, and trust is asked for.
fn known_trust(host: &dyn Host, cwd: &str) -> Option<bool> {
    let all = trust();
    let known = all.get(&host.label())?;
    let open = known.folders.iter().flat_map(|(dir, f)| f.tops.iter().chain([dir]).map(|around| (around, true, f.trusted)));
    let recorded = known.records.iter().map(|around| (around, false, true));
    open.chain(recorded)
        .filter(|(around, ..)| is_within(cwd, around))
        // An open folder's answer goes before a record of the same folder.
        .map(|(around, open, trusted)| (around.len(), open, trusted))
        .max()
        .map(|(.., trusted)| trusted)
        .or(known.off.then_some(true))
}

/// Whether `cwd` is a worktree of a repository that is trusted where it is open: both have the same settings and hooks.
fn is_worktree_of_a_trusted_one(host: &dyn Host, cwd: &str) -> bool {
    let Ok(out) = super::run_logged(host, cwd, &["rev-parse", "--absolute-git-dir"], None) else { return false };
    let git_dir = out.stdout_str();
    let shared = shared_git_dir(git_dir.strip_suffix('\n').unwrap_or(&git_dir));
    out.ok() && trust().get(&host.label()).is_some_and(|known| known.folders.values().any(|f| f.trusted && f.shared.as_deref() == Some(shared)))
}

pub(super) fn is_trusted(host: &dyn Host, cwd: &str) -> bool {
    known_trust(host, cwd).unwrap_or_else(|| is_worktree_of_a_trusted_one(host, cwd) || unknown_is_trusted())
}

#[cfg(not(test))]
fn unknown_is_trusted() -> bool {
    false
}

/// As `Settings::workspace_trust`, tests that do not ask for the gate run without it.
#[cfg(test)]
fn unknown_is_trusted() -> bool {
    !AS_IN_THE_APP.get()
}

#[cfg(test)]
thread_local! {
    /// Set by a test (for its thread) that wants an unknown folder to be untrusted.
    pub(crate) static AS_IN_THE_APP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Commands that run none of the programs a repository can name.
const HARMLESS: [&str; 2] = ["config", "init"];

/// What `rev-parse` says without reading an object. A partial clone fetches one that is missing, with the programs of its remote.
const LOCATIONS: [&str; 6] = ["--show-toplevel", "--show-prefix", "--absolute-git-dir", "--git-common-dir", "--git-path", "--is-shallow-repository"];

/// Commands that leave submodules alone, some with an option of their own for it. All others can look at the files of a
/// submodule, also one that only the branch they switch to has.
const LEAVE_SUBMODULES_ALONE: [(&str, Option<&str>); 23] = [
    // Only the submodule's commit is compared, not its files.
    ("status", Some("--ignore-submodules=dirty")),
    ("diff", Some("--ignore-submodules=dirty")),
    ("fetch", Some("--no-recurse-submodules")),
    ("push", Some("--no-recurse-submodules")),
    ("blame", None),
    ("branch", None),
    ("cat-file", None),
    ("for-each-ref", None),
    ("hash-object", None),
    ("log", None),
    ("ls-files", None),
    ("ls-remote", None),
    ("ls-tree", None),
    ("remote", None),
    ("rev-parse", None),
    ("show-ref", None),
    ("rev-list", None),
    ("show", None),
    ("symbolic-ref", None),
    ("tag", None),
    ("update-index", None),
    ("update-ref", None),
    ("clean", None),
];

/// The same for a part of a command.
const PARTS_LEAVE_SUBMODULES_ALONE: [(&str, &str); 4] = [("stash", "list"), ("stash", "drop"), ("worktree", "list"), ("worktree", "prune")];

/// Commands that go on with an operation the repository can bring half done.
const GO_ON: [&str; 3] = ["rebase", "cherry-pick", "revert"];

/// Whether the command changes the index but no file: it looks only into the submodules the index has. All others can bring in
/// a submodule while they run.
fn changes_no_file(command: &str, options: &[&str]) -> bool {
    match command {
        "add" | "commit" | "rm" => true,
        "reset" => options.iter().take_while(|o| **o != "--").all(|o| !o.starts_with('-') || matches!(*o, "-q" | "--soft" | "--mixed")),
        _ => false,
    }
}

/// Why a repository could not be judged harmless.
#[derive(Debug)]
pub(super) enum Doubt {
    /// Something about the repository itself, a file that cannot be read included: trusting the folder is the way on.
    Reason(String),
    /// The question about it got no answer (a lost connection, a git that did not run): nothing is known, and trust changes nothing.
    NoAnswer(String),
}

impl Doubt {
    /// `host` could not say something about `path`.
    pub(super) fn about(path: &str, error: HostError) -> Self {
        match error {
            HostError::Op(e) => Doubt::Reason(layout::unreadable(path, &e.to_string())),
            HostError::Disconnected(_) | HostError::Uncertain(_) => Doubt::NoAnswer(error.to_string()),
        }
    }
}

impl From<String> for Doubt {
    fn from(reason: String) -> Self {
        Doubt::Reason(reason)
    }
}

/// The value or the reason against the repository; `Err` when there was no answer.
pub(super) fn answered<T>(result: Result<T, Doubt>) -> Result<Result<T, String>, String> {
    match result {
        Ok(value) => Ok(Ok(value)),
        Err(Doubt::Reason(reason)) => Ok(Err(reason)),
        Err(Doubt::NoAnswer(why)) => Err(why),
    }
}

/// `args` for a folder that is not trusted, or why git is not run there: the settings of its repository, or of one inside it,
/// are not known to be harmless (`programs`), or its control files can change while git runs (`layout`).
pub(super) fn restrict(host: &dyn Host, cwd: &str, args: &[&str]) -> Result<Vec<String>, String> {
    let at = command_index(args);
    let command = at.map_or("", |i| args[i]);
    let after = at.map_or(args.len(), |i| i + 1);
    let (options, part) = (&args[after..], args.get(after).copied().unwrap_or_default());
    if HARMLESS.contains(&command) || command == "rev-parse" && LOCATIONS.contains(&part) {
        return Ok(with_overrides(args, &[]));
    }
    let going_on = GO_ON.contains(&command) && !args.contains(&"--abort");
    let judged = match known(host, cwd).filter(|_| !going_on) {
        Some(judged) => judged,
        None => Rc::new(judge(host, cwd, None, going_on)?),
    };
    let mut reasons = judged.reasons.clone();
    let mut option = None;
    let mut leaves_the_files = true;
    match LEAVE_SUBMODULES_ALONE.iter().find(|(name, _)| *name == command) {
        Some((_, with)) => option = *with,
        None if PARTS_LEAVE_SUBMODULES_ALONE.contains(&(command, part)) => {}
        None => {
            leaves_the_files = changes_no_file(command, options);
            // A repository that is refused already is not looked through.
            if let Some(top) = judged.top.as_ref().filter(|_| reasons.is_empty()) {
                let inside = if leaves_the_files { reasons_in_submodules(host, top, &judged.values) } else { reasons_inside(host, top) };
                reasons = answered(inside)?.unwrap_or_else(|e| vec![e]);
            }
        }
    }
    keep(host, cwd, leaves_the_files.then(|| judged.clone()));
    if !reasons.is_empty() {
        const SHOWN: usize = 3;
        reasons.truncate(SHOWN);
        return Err(tf(
            "Git is paused in this folder: {}. To use Git here, trust the folder: click Restricted Mode in the status bar or run “Workspace: Trust This Folder”.",
            &[&reasons.join("; ")],
        ));
    }
    let args: Vec<&str> = args[..after].iter().copied().chain(option).chain(options.iter().copied()).collect();
    Ok(with_overrides(&args, &judged.values))
}

/// `args` after the settings every command gets.
fn with_overrides(args: &[&str], more: &[String]) -> Vec<String> {
    let values = programs::OVERRIDES.iter().map(|value| value.to_string()).chain(more.iter().cloned());
    values.flat_map(|value| ["-c".to_string(), value]).chain(args.iter().map(|a| a.to_string())).collect()
}

/// A question git answers without running a program of the repository, asked to judge it. Whether the folder is trusted is not
/// looked up again: that led here.
pub(super) fn exec_to_judge(host: &dyn Host, dir: &str, args: &[&str]) -> Result<host::ExecOutput, Doubt> {
    exec_with(host, dir, args, &[])
}

/// `exec_to_judge` with the `values` of a repository that is judged already.
fn exec_with(host: &dyn Host, dir: &str, args: &[&str], values: &[String]) -> Result<host::ExecOutput, Doubt> {
    let args = with_overrides(args, values);
    let out = super::run_logged(host, dir, &args.iter().map(String::as_str).collect::<Vec<_>>(), None).map_err(Doubt::NoAnswer)?;
    match out.code {
        None => Err(Doubt::NoAnswer(super::failure_text(&out))),
        Some(super::NOT_INSTALLED) => Err(Doubt::NoAnswer(super::not_installed())),
        Some(_) => Ok(out),
    }
}

type Kept = Option<Vec<((String, String), Rc<Judged>)>>;

thread_local! {
    /// What `Action` keeps: by host and folder.
    static KEPT: RefCell<Kept> = const { RefCell::new(None) };
}

/// While this is held, a repository is judged once for all the git commands of this thread, up to one that can change its files:
/// one action of the user asks git several things in a row, and over a connection each look at the repository takes time. It is
/// for commands that follow each other at once, never for the time in which the user is asked something.
pub(super) struct Action {
    outermost: bool,
}

impl Action {
    pub(super) fn begin() -> Self {
        Action { outermost: KEPT.with_borrow_mut(|kept| kept.is_none() && kept.insert(Vec::new()).is_empty()) }
    }
}

impl Drop for Action {
    fn drop(&mut self) {
        if self.outermost {
            KEPT.set(None);
        }
    }
}

fn known(host: &dyn Host, cwd: &str) -> Option<Rc<Judged>> {
    let at = (host.label(), cwd.to_string());
    KEPT.with_borrow(|kept| kept.as_ref()?.iter().find(|(known, _)| *known == at).map(|(_, judged)| judged.clone()))
}

/// Keeps `judged` for the rest of the action; `None`: the command can change files, and nothing known before it counts after it.
fn keep(host: &dyn Host, cwd: &str, judged: Option<Rc<Judged>>) {
    KEPT.with_borrow_mut(|kept| {
        let Some(kept) = kept else { return };
        let at = (host.label(), cwd.to_string());
        match judged {
            Some(judged) if kept.iter().all(|(known, _)| *known != at) => kept.push((at, judged)),
            Some(_) => {}
            None => kept.clear(),
        }
    });
}

/// What is known about a repository without running anything it names.
struct Judged {
    /// Why git does not run there; empty when nothing speaks against it.
    reasons: Vec<String>,
    /// The settings every command gets there besides `OVERRIDES`.
    values: Vec<String>,
    /// The top of its work tree.
    top: Option<String>,
}

/// Judges the settings of the repository around `dir`, `.lfsconfig` included (Git LFS reads it), and where its control files
/// are. `outer` is the work tree it is inside of. What cannot be read is a reason too; `Err` when a question got no answer.
fn judge(host: &dyn Host, dir: &str, outer: Option<&str>, going_on: bool) -> Result<Judged, String> {
    const LFS: &str = ".lfsconfig";
    let mut judged = Judged { reasons: Vec::new(), values: Vec::new(), top: None };
    // Side by side: over a connection each question is a round trip.
    let (settings, place) = std::thread::scope(|s| {
        let place = s.spawn(|| layout::place(host, dir));
        (programs::settings(host, dir), place.join().unwrap_or_else(|_| Err(layout::lost())))
    });
    let mut worktree = None;
    match answered(settings)? {
        Ok(settings) => (judged.reasons, judged.values, worktree) = (settings.reasons, settings.of_the_user, settings.worktree),
        Err(e) => judged.reasons.push(e),
    }
    let place = match answered(place)? {
        Ok(place) => place,
        Err(e) => {
            judged.reasons.push(e);
            return Ok(judged);
        }
    };
    if going_on {
        judged.reasons.extend(reasons_in_operation(host, &place.git_dir)?);
    }
    // Without a work tree git writes no file.
    if let Some(top) = &place.top {
        let control = layout::control(host, dir, &place, outer.unwrap_or(top), worktree.as_deref(), going_on, format!("{top}/{LFS}"))?;
        judged.reasons.extend(control.reasons);
        if control.has_also {
            judged.reasons.extend(programs::reasons_in_lfs_file(host, top, LFS)?);
        }
    }
    judged.top = place.top;
    Ok(judged)
}

/// Far above what a repository has inside; more is not waited for.
const MAX_REPOSITORIES: usize = 64;

fn too_many_repositories() -> String {
    tf("it has more than {} other repositories inside", &[&MAX_REPOSITORIES])
}

/// The reasons of the repository in `dir` of the work tree `top`, and the values for its transports.
fn judge_inside(host: &dyn Host, top: &str, dir: &str) -> Result<Judged, Doubt> {
    let mut judged = judge(host, &format!("{top}/{dir}"), Some(top), false).map_err(Doubt::NoAnswer)?;
    judged.reasons = judged.reasons.iter().map(|reason| format!("{dir}: {reason}")).collect();
    Ok(judged)
}

/// The reasons of all repositories below `top`, submodules or not.
fn reasons_inside(host: &dyn Host, top: &str) -> Result<Vec<String>, Doubt> {
    let inside = layout::repositories_inside(host, top)?;
    if inside.len() > MAX_REPOSITORIES {
        return Err(too_many_repositories().into());
    }
    let mut reasons = Vec::new();
    for dir in &inside {
        reasons.extend(judge_inside(host, top, dir)?.reasons);
    }
    Ok(reasons)
}

/// The reasons of the submodules in the index of the repository at `top`, and of theirs.
fn reasons_in_submodules(host: &dyn Host, top: &str, values: &[String]) -> Result<Vec<String>, Doubt> {
    let submodules_of = |dir: &str, values: &[String]| -> Result<Vec<String>, Doubt> {
        let out = exec_with(host, dir, &["ls-files", "-s", "-z"], values)?;
        if out.ok() { Ok(layout::submodules(&out.stdout)?) } else { Err(super::failure_text(&out).into()) }
    };
    let (mut reasons, mut seen) = (Vec::new(), 0);
    let mut left = submodules_of(top, values)?;
    while let Some(dir) = left.pop() {
        let at = format!("{top}/{dir}");
        if !layout::is_checked_out(host, &at)? {
            continue;
        }
        seen += 1;
        if seen > MAX_REPOSITORIES {
            return Err(too_many_repositories().into());
        }
        let judged = judge_inside(host, top, &dir)?;
        if judged.reasons.is_empty() {
            left.extend(submodules_of(&at, &judged.values)?.iter().map(|inner| format!("{dir}/{inner}")));
        }
        reasons.extend(judged.reasons);
    }
    Ok(reasons)
}

/// Reasons in the operation the repository is in the middle of: a rebase can run commands, and a merge strategy is the name of
/// a program that can lead back into the repository. A file that cannot be read counts as one; `Err` when there was no answer.
fn reasons_in_operation(host: &dyn Host, git_dir: &str) -> Result<Vec<String>, String> {
    const STEPS: [&str; 24] = [
        "pick",
        "p",
        "reword",
        "r",
        "edit",
        "e",
        "squash",
        "s",
        "fixup",
        "f",
        "drop",
        "d",
        "break",
        "b",
        "label",
        "l",
        "reset",
        "t",
        "merge",
        "m",
        "update-ref",
        "u",
        "noop",
        "revert",
    ];
    // Other lines are comments, whatever character the user has for them.
    let unknown_step = |line: &str| line.split_whitespace().next().is_some_and(|step| step.starts_with(char::is_alphanumeric) && !STEPS.contains(&step));
    // Git takes one line end off the name, and nothing else.
    let other_strategy = |text: &str| {
        let line = text.strip_suffix('\n').unwrap_or(text);
        !matches!(line.strip_suffix('\r').unwrap_or(line), "" | "ort" | "recursive")
    };
    let states: [(&str, &dyn Fn(&str) -> bool); 5] = [
        ("rebase-merge/git-rebase-todo", &|text| text.split('\n').any(unknown_step)),
        ("rebase-merge/strategy", &other_strategy),
        ("rebase-apply/strategy", &other_strategy),
        ("sequencer/todo", &|text| text.split('\n').any(unknown_step)),
        // A settings file; git writes the strategy only when one was asked for.
        ("sequencer/opts", &|text| text.to_lowercase().contains("strategy")),
    ];
    let mut reasons = Vec::new();
    for (file, runs) in states {
        let runs_one = match host.read(&format!("{git_dir}/{file}")) {
            Ok((text, _)) => runs(&String::from_utf8_lossy(&text)),
            Err(HostError::Op(proto::Error::NotFound(_))) => false,
            Err(HostError::Op(_)) => true,
            Err(e) => return Err(e.to_string()),
        };
        if runs_one {
            reasons.push(tf("the operation in progress can run a command or a merge program of its own: {}", &[&file]));
        }
    }
    Ok(reasons)
}

/// Where the command is in `args`, after git's own options.
fn command_index(args: &[&str]) -> Option<usize> {
    let mut i = 0;
    while args.get(i)?.starts_with('-') {
        i += if matches!(args[i], "-c" | "-C") { 2 } else { 1 };
    }
    Some(i)
}
