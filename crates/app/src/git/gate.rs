//! Restricted Mode for git: which folders are trusted, and what a git command may not do in the others. `exec` asks here for
//! every command, so no caller has to know. The window says what the user trusts (`set_workspace_trust`) and which folders it
//! has open; a folder nothing is known about is not trusted.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use host::{HashEvent, Host, HostError};

use super::programs;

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
    let shared = shared_git_dir(git_dir.trim_end_matches(['\n', '\r']));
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

/// Settings of the repository that are overridden because they are common and git works without them: the file system
/// monitor (a program, or `true` for git's own), the hooks, and going on into submodules, which have settings of their own.
/// The transports are added to these (`programs::Settings::transports`).
#[rustfmt::skip]
const OVERRIDES: [&str; 14] = [
    "-c", "core.fsmonitor=false",
    "-c", "core.hooksPath=/dev/null",
    "-c", "submodule.recurse=false",
    "-c", "fetch.recurseSubmodules=false",
    "-c", "push.recurseSubmodules=no",
    "-c", "diff.submodule=short",
    "-c", "status.submoduleSummary=false",
];

/// Commands that run none of the programs a repository can name.
const HARMLESS: [&str; 4] = ["config", "rev-parse", "show-ref", "init"];

/// Commands that leave submodules alone, some with an option of their own for it. All others can look at the files of a
/// submodule, also one that only the branch they switch to has.
const LEAVE_SUBMODULES_ALONE: [(&str, Option<&str>); 21] = [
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

/// `args` for a folder that is not trusted, or why git is not run there: its repository, or one inside it, names a program in
/// some other way (`programs`), so it gets no git until it is trusted.
pub(super) fn restrict(host: &dyn Host, cwd: &str, args: &[&str]) -> Result<Vec<String>, String> {
    let at = command_index(args);
    let command = at.map_or("", |i| args[i]);
    let mut restricted: Vec<String> = OVERRIDES.map(String::from).to_vec();
    let mut option = None;
    if !HARMLESS.contains(&command) {
        let (mut found, transports) = programs_of(host, cwd);
        if GO_ON.contains(&command) && !args.contains(&"--abort") {
            found.extend(programs_of_operation(host, cwd));
        }
        let part = at.and_then(|i| args.get(i + 1)).copied().unwrap_or_default();
        match LEAVE_SUBMODULES_ALONE.iter().find(|(name, _)| *name == command) {
            Some((_, with)) => option = *with,
            None if PARTS_LEAVE_SUBMODULES_ALONE.contains(&(command, part)) => {}
            None => found.extend(programs_of_repositories_inside(host, cwd)),
        }
        if !found.is_empty() {
            let shown: Vec<&str> = found.iter().map(String::as_str).take(3).collect();
            return Err(crate::i18n::tf(
                "Git is paused in this folder: its repository settings run programs ({}). Trust the folder to use Git here.",
                &[&shown.join(", ")],
            ));
        }
        restricted.extend(transports.into_iter().flat_map(|value| ["-c".to_string(), value]));
    }
    let after = at.map_or(args.len(), |i| i + 1);
    restricted.extend(args[..after].iter().map(|a| a.to_string()));
    restricted.extend(option.map(String::from));
    restricted.extend(args[after..].iter().map(|a| a.to_string()));
    Ok(restricted)
}

/// The programs the settings of the repository at `dir` name, `.lfsconfig` included (Git LFS reads it), and the values that
/// restrict its transports. What cannot be read is in the list too.
fn programs_of(host: &dyn Host, dir: &str) -> (Vec<String>, Vec<String>) {
    const LFS: &str = ".lfsconfig";
    let programs::Settings { programs: mut found, transports } =
        programs::settings(host, dir).unwrap_or_else(|e| programs::Settings { programs: vec![e], transports: Vec::new() });
    match host.lstat(&format!("{}/{LFS}", folder(dir))) {
        Err(HostError::Op(proto::Error::NotFound(_))) => {}
        Err(e) => found.push(e.to_string()),
        Ok(_) => match programs::programs_in_file(host, dir, LFS) {
            Ok(names) => found.extend(names.iter().map(|name| format!("{LFS}: {name}"))),
            Err(e) => found.push(format!("{LFS}: {e}")),
        },
    }
    (found, transports)
}

/// The same for the repositories inside the one at `cwd`: its submodules and theirs. They are looked for on the disk, not in
/// the index: a branch, a stash or a commit that is applied can make any of them a submodule.
fn programs_of_repositories_inside(host: &dyn Host, cwd: &str) -> Vec<String> {
    /// Far above what a repository with its dependencies has; more is not waited for.
    const MAX_FILES: u32 = 300_000;
    const MAX_REPOSITORIES: usize = 64;
    let top = match super::git_ok(host, cwd, &["rev-parse", "--show-toplevel"]) {
        Ok(top) => folder(top.trim_end_matches(['\n', '\r'])).to_string(),
        Err(e) => return vec![e],
    };
    let too_many = || vec![crate::i18n::t("too many files to look for other repositories").to_string()];
    let inside = match repositories_inside(host, &top, MAX_FILES) {
        Ok(Some(inside)) if inside.len() <= MAX_REPOSITORIES => inside,
        Ok(_) => return too_many(),
        Err(e) => return vec![e],
    };
    let named = |dir: &String| programs_of(host, &format!("{top}/{dir}")).0.into_iter().map(|name| format!("{dir}: {name}")).collect::<Vec<_>>();
    inside.iter().flat_map(named).collect()
}

/// The folders below `top` that hold a `.git`, relative to it; `None` when there are more than `max` files to look through.
fn repositories_inside(host: &dyn Host, top: &str, max: u32) -> Result<Option<Vec<String>>, String> {
    let files = host.hash_tree(top, vec!["**/.git/**".into()], false, max, None).map_err(|e| e.to_string())?;
    let mut found = Vec::new();
    loop {
        match files.next() {
            Some(HashEvent::Records(records)) => {
                found.extend(records.iter().filter_map(|r| r.path.rsplit_once('/')).filter(|(_, name)| is_git_name(name)).map(|(dir, _)| dir.to_string()))
            }
            Some(HashEvent::Done { truncated: false, cancelled: false, .. }) => return Ok(Some(found)),
            Some(HashEvent::Done { .. }) => return Ok(None),
            Some(HashEvent::Failed(e)) => return Err(e.to_string()),
            None => return Err(crate::i18n::t("the connection to the host was lost").to_string()),
        }
    }
}

/// Whether some file system opens an entry of this name as `.git`: in any case, and HFS+ skips characters that show nothing.
fn is_git_name(name: &str) -> bool {
    name.chars().filter(char::is_ascii).collect::<String>().eq_ignore_ascii_case(".git")
}

/// Programs in the operation the repository is in the middle of: `exec` lines of a rebase, and a merge strategy, which is the
/// name of a program that can lead back into the repository. A file that cannot be read counts as one.
fn programs_of_operation(host: &dyn Host, cwd: &str) -> Vec<String> {
    let git_dir = match super::git_ok(host, cwd, &["rev-parse", "--absolute-git-dir"]) {
        Ok(dir) => dir.trim_end_matches(['\n', '\r']).to_string(),
        Err(e) => return vec![e],
    };
    let runs = |line: &str| matches!(line.split_whitespace().next(), Some("exec" | "x"));
    let other_strategy = |text: &str| !matches!(text.trim(), "" | "ort" | "recursive");
    let states: [(&str, &dyn Fn(&str) -> bool); 4] = [
        ("rebase-merge/git-rebase-todo", &|text| text.lines().any(runs)),
        ("rebase-merge/strategy", &other_strategy),
        ("rebase-apply/strategy", &other_strategy),
        // A settings file; git writes the strategy only when one was asked for.
        ("sequencer/opts", &|text| text.to_lowercase().contains("strategy")),
    ];
    let names_one = |(file, names): &(&str, &dyn Fn(&str) -> bool)| match host.read(&format!("{git_dir}/{file}")) {
        Ok((text, _)) => names(&String::from_utf8_lossy(&text)),
        Err(HostError::Op(proto::Error::NotFound(_))) => false,
        Err(_) => true,
    };
    states.iter().filter(|state| names_one(state)).map(|(file, _)| file.to_string()).collect()
}

/// Where the command is in `args`, after git's own options.
fn command_index(args: &[&str]) -> Option<usize> {
    let mut i = 0;
    while args.get(i)?.starts_with('-') {
        i += if matches!(args[i], "-c" | "-C") { 2 } else { 1 };
    }
    Some(i)
}
