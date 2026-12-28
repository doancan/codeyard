//! Restricted Mode for git: which folders are trusted, and what a git command may not do in the others. `exec` asks here for
//! every command, so no caller has to know. Until `status_for` said that a folder is trusted, it is not.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use host::Host;

struct Folder {
    trusted: bool,
    /// The top of the folder's repository, as opened and with links resolved: commands run there, above the folder too.
    tops: Vec<String>,
}

/// By host label and folder.
static FOLDERS: Mutex<BTreeMap<(String, String), Folder>> = Mutex::new(BTreeMap::new());

fn folders() -> MutexGuard<'static, BTreeMap<(String, String), Folder>> {
    FOLDERS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(host: &dyn Host, dir: &str) -> (String, String) {
    (host.label(), dir.trim_end_matches('/').to_string())
}

/// Whether `path` is `folder` or below it (`folder` without a slash at its end).
fn is_within(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

pub(super) fn set_trusted(host: &dyn Host, dir: &str, trusted: bool) {
    folders().entry(key(host, dir)).and_modify(|f| f.trusted = trusted).or_insert(Folder { trusted, tops: Vec::new() });
}

pub(super) fn set_tops(host: &dyn Host, dir: &str, tops: [&str; 2]) {
    if let Some(folder) = folders().get_mut(&key(host, dir)) {
        folder.tops = tops.iter().map(|top| top.trim_end_matches('/').to_string()).collect();
    }
}

/// The user trusted `dir` or stopped trusting it: that holds for the repositories found below it too, from now on.
pub fn trust_changed(host: &dyn Host, dir: &str, trusted: bool) {
    let (label, dir) = key(host, dir);
    let mut folders = folders();
    folders.retain(|(l, d), _| *l != label || *d == dir || !is_within(d, &dir));
    folders.entry((label, dir)).and_modify(|f| f.trusted = trusted).or_insert(Folder { trusted, tops: Vec::new() });
}

/// The answer of the closest known folder around `cwd`. Two folders of one repository can differ: the trusted one already
/// lets it run its programs.
pub(super) fn is_trusted(host: &dyn Host, cwd: &str) -> bool {
    let label = host.label();
    folders()
        .iter()
        .filter(|((l, _), _)| *l == label)
        .flat_map(|((_, dir), folder)| folder.tops.iter().chain([dir]).map(|around| (around, folder.trusted)))
        .filter(|(around, _)| is_within(cwd, around))
        .map(|(around, trusted)| (around.len(), trusted))
        .max()
        // As `Settings::workspace_trust`, tests that do not ask for the gate run without it.
        .map_or(cfg!(test), |(_, trusted)| trusted)
}

/// Settings of the repository that are overridden because they are common and git works without them: the file system
/// monitor (a program, or `true` for git's own), the hooks, remote addresses that are a command (`ext::…`) and going on into
/// submodules, which have settings of their own.
#[rustfmt::skip]
const OVERRIDES: [&str; 10] = [
    "-c", "core.fsmonitor=false",
    "-c", "core.hooksPath=/dev/null",
    "-c", "protocol.ext.allow=never",
    "-c", "submodule.recurse=false",
    "-c", "fetch.recurseSubmodules=false",
];

/// Commands that run none of the programs a repository can name.
const HARMLESS: [&str; 4] = ["config", "rev-parse", "show-ref", "init"];

/// Commands that look into submodules whatever the settings say. `dirty`: only their commit is compared.
const LOOK_INTO_SUBMODULES: [&str; 2] = ["status", "diff"];

/// `args` for a folder that is not trusted, or why git is not run there: its repository names a program in some other way
/// (`program_settings`), so it gets no git until it is trusted.
pub(super) fn restrict<'a>(host: &dyn Host, cwd: &str, args: &[&'a str]) -> Result<Vec<&'a str>, String> {
    let command = command_index(args);
    let is = |list: &[&str]| command.is_some_and(|i| list.contains(&args[i]));
    if !is(&HARMLESS) {
        let mut found = super::program_settings(host, cwd).unwrap_or_else(|e| vec![e]);
        if is(&["rebase"]) && !args.contains(&"--abort") && rebase_runs_commands(host, cwd) {
            found.push("git-rebase-todo: exec".to_string());
        }
        if !found.is_empty() {
            let shown: Vec<&str> = found.iter().map(String::as_str).take(3).collect();
            return Err(crate::i18n::tf(
                "Git is paused in this folder: its repository settings run programs ({}). Trust the folder to use Git here.",
                &[&shown.join(", ")],
            ));
        }
    }
    let mut restricted = [&OVERRIDES, args].concat();
    if let Some(i) = command.filter(|_| is(&LOOK_INTO_SUBMODULES)) {
        restricted.insert(OVERRIDES.len() + i + 1, "--ignore-submodules=dirty");
    }
    Ok(restricted)
}

/// Whether the rebase the repository is in the middle of has commands to run (`exec` lines in its list).
fn rebase_runs_commands(host: &dyn Host, cwd: &str) -> bool {
    let Ok(git_dir) = super::git_ok(host, cwd, &["rev-parse", "--absolute-git-dir"]) else { return false };
    let Ok((todo, _)) = host.read(&format!("{}/rebase-merge/git-rebase-todo", git_dir.trim())) else { return false };
    String::from_utf8_lossy(&todo).lines().any(|line| matches!(line.split_whitespace().next(), Some("exec" | "x")))
}

/// Where the command is in `args`, after git's own options.
fn command_index(args: &[&str]) -> Option<usize> {
    let mut i = 0;
    while args.get(i)?.starts_with('-') {
        i += if matches!(args[i], "-c" | "-C") { 2 } else { 1 };
    }
    Some(i)
}
