//! Git: the system `git` runs through the agent, with the same code path
//! locally and over SSH. Only commands and output parsing live here (independent of the UI): `status` is the
//! working tree and commits, `branch` branches/remotes/rebase/merge, `sync` pull/push/fetch/publish, `autopull` the fast-forward after a background fetch, `log` history and blame, `diff` the line
//! diff and block staging, `lines` staging and unstaging single lines, `stash` the stash. The runner below is shared; everything else is re-exported.

use host::Host;

mod autopull;
mod branch;
mod coauthor;
mod diff;
mod explain;
mod facts;
mod gate;
mod ignore;
mod layout;
mod lines;
mod log;
mod patch;
mod permalink;
mod programs;
mod pull;
mod refs;
mod rerere;
mod rewind;
mod rewrite;
mod stash;
mod status;
mod sync;
mod tag;
mod worktree;

pub use autopull::{AutoPull, AutoPullChoice, Skip, auto_pull};
pub use branch::*;
pub use coauthor::{CO_AUTHORED_BY, add_trailer, coauthors};
pub use diff::*;
pub use explain::{credentials_rejected, explain, is_checkout_blocked, needs_credentials};
pub(crate) use facts::{ask, blocking_operation, exists, locate, located};
pub use facts::{has_unmerged, has_upstream, head, merge_in_progress, rebase_in_progress};
#[cfg(test)]
pub(crate) use gate::AS_IN_THE_APP;
pub use gate::{set_workspace_trust, trust_withdrawn};
pub use ignore::*;
pub use lines::*;
pub use log::*;
pub use patch::{apply_patch, changes_patch};
pub use permalink::file_url as web_file_url;
pub use pull::{checkout_fetched, checkout_pull};
pub use refs::*;
pub use rerere::{Reused, reused_note, reused_resolutions};
pub use rewind::*;
pub use rewrite::{Rewrite, commit_fixup, commit_message, default_squash_message, rewrite};
pub use stash::*;
pub use status::*;
pub use sync::*;
pub use tag::*;
#[cfg(test)]
pub use worktree::parse_worktree_entries;
pub use worktree::{Worktree, worktree_entries};

/// Every git command of the app runs here: on `host` (this computer or an SSH host, through its agent) in `cwd`, with
/// `stdin` for the command to read. Each one is kept in the git command log (`git_log`) for the Output panel's Git
/// channel. In a folder that is not trusted no program of the repository runs (`gate`). Exit codes are the caller's to read;
/// `Err` is a command that could not be started, or is not run there.
pub(crate) fn exec(host: &dyn Host, cwd: &str, args: &[&str], stdin: Option<Vec<u8>>) -> Result<host::ExecOutput, String> {
    let restricted = if gate::is_trusted(host, cwd) { None } else { Some(gate::restrict(host, cwd, args)?) };
    let restricted: Option<Vec<&str>> = restricted.as_ref().map(|args| args.iter().map(String::as_str).collect());
    run_logged(host, cwd, restricted.as_deref().unwrap_or(args), stdin)
}

/// `exec` without the gate, for the gate's own question about a folder.
fn run_logged(host: &dyn Host, cwd: &str, args: &[&str], stdin: Option<Vec<u8>>) -> Result<host::ExecOutput, String> {
    let (started, clock) = (std::time::SystemTime::now(), std::time::Instant::now());
    let out = host.exec("git", args, Some(cwd), stdin).map_err(|e| e.to_string());
    let kept = out.as_ref().map(|o| (o.code, o.stderr.as_slice())).map_err(Clone::clone);
    crate::git_log::record(&host.label(), cwd, args, kept, started, clock.elapsed());
    out
}

fn git(host: &dyn Host, cwd: &str, args: &[&str]) -> Result<host::ExecOutput, String> {
    git_stdin(host, cwd, args, None)
}

/// `git` with `stdin` for the command to read.
fn git_stdin(host: &dyn Host, cwd: &str, args: &[&str], stdin: Option<Vec<u8>>) -> Result<host::ExecOutput, String> {
    let out = exec(host, cwd, args, stdin)?;
    if out.code == Some(NOT_INSTALLED) {
        return Err(not_installed());
    }
    Ok(out)
}

/// The exit code of a shell that does not find the program.
const NOT_INSTALLED: i32 = 127;

fn not_installed() -> String {
    crate::i18n::t("git is not installed on this host").into()
}

/// The sentence for an operation refused because `blocking_operation` found one.
pub(crate) fn finish_first(label: &str) -> String {
    crate::i18n::tf("{}: finish or abort it first, then try again.", &[&label])
}

pub(crate) fn git_ok(host: &dyn Host, cwd: &str, args: &[&str]) -> Result<String, String> {
    let out = git(host, cwd, args)?;
    if out.ok() {
        return Ok(out.stdout_str());
    }
    Err(failure_text(&out))
}

/// What went wrong, never empty: stderr first (the real cause is there), otherwise stdout, where some commands explain a failure
/// (a stash that conflicts).
pub(crate) fn failure_text(out: &host::ExecOutput) -> String {
    let err = out.stderr_str();
    let Some(code) = out.code else {
        // A signal ended it; the message may show one line only, so this comes before what git had said until then.
        let stopped = crate::i18n::t("Git was stopped before it finished (the system or another program ended it).");
        return if err.is_empty() { stopped.into() } else { format!("{stopped}\n{err}") };
    };
    let text = if err.is_empty() { out.stdout_str().trim().to_string() } else { err };
    if text.is_empty() { crate::i18n::tf("Git failed without a message (exit code {}).", &[&code]) } else { text }
}

/// A fresh repository with one commit, and a runner for git commands in it; `None` without a git binary.
/// Shared by the tests of every submodule (and by the graph's).
#[cfg(test)]
pub(crate) fn repo_for_test(name: &str) -> Option<(std::path::PathBuf, impl Fn(&[&str]) -> Option<String>)> {
    repo(name)
}

#[cfg(test)]
fn repo(name: &str) -> Option<(std::path::PathBuf, impl Fn(&[&str]) -> Option<String>)> {
    let dir = crate::test_tmp::root().join(format!("git-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let d = dir.clone();
    let run = move |args: &[&str]| {
        crate::test_git::git().args(args).current_dir(&d).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    run(&["init", "-q"])?;
    std::fs::write(dir.join("f.txt"), "base\n").unwrap();
    run(&["add", "-A"])?;
    run(&["commit", "-q", "-m", "base"])?;
    Some((dir, run))
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod gate_tests;

#[cfg(test)]
#[path = "unknown_tests.rs"]
pub(crate) mod unknown_tests;

#[cfg(test)]
#[path = "same_name_tests.rs"]
mod same_name_tests;

#[cfg(test)]
#[path = "states_tests.rs"]
mod states_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Cherry-picking or reverting a *merge* commit needs `-m 1` (mainline = first parent); without it git refuses.
    #[test]
    fn cherry_pick_and_revert_of_a_merge_commit_use_the_first_parent() {
        use crate::graph::{CommitOp, run_op};
        let Some((dir, run)) = repo("mergepick") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        // main --- m (merge) ; side adds s.txt
        run(&["checkout", "-q", "-b", "side"]).unwrap();
        std::fs::write(dir.join("s.txt"), "s\n").unwrap();
        run(&["add", "-A"]).unwrap();
        run(&["commit", "-q", "-m", "s"]).unwrap();
        run(&["checkout", "-q", "main"]).unwrap();
        std::fs::write(dir.join("m.txt"), "m\n").unwrap();
        run(&["add", "-A"]).unwrap();
        run(&["commit", "-q", "-m", "m"]).unwrap();
        run(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]).unwrap();
        let merge = run(&["rev-parse", "HEAD"]).unwrap().trim().to_string();
        // Revert of the merge removes s.txt (the side's changes), keeps m.txt.
        let msg = run_op(&host, &root, &merge, &CommitOp::Revert).expect("revert of a merge commit");
        assert!(msg.starts_with("Reverted"), "{msg}");
        assert!(!dir.join("s.txt").exists() && dir.join("m.txt").exists());
        // Cherry-pick of the merge onto a branch from the base brings in the side's changes.
        let base = run(&["rev-list", "--max-parents=0", "HEAD"]).unwrap().trim().to_string();
        run(&["checkout", "-q", "-b", "target", &base]).unwrap();
        let msg = run_op(&host, &root, &merge, &CommitOp::CherryPick).expect("cherry-pick of a merge commit");
        assert!(msg.starts_with("Cherry-picked"), "{msg}");
        assert!(dir.join("s.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without `core.quotepath=off` git prints non-ASCII names as `"\303\247ay.txt"` (quoted, octal): every list of a
    /// commit's or a stash's files must show and open the real name.
    #[test]
    fn non_ascii_file_names_are_not_octal_escaped_in_commit_stash_and_history_lists() {
        use crate::graph::{changed_files, commit_detail};
        let Some((dir, run)) = repo("quotepath") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        let name = "\u{e7}ay \u{fc}/\u{f6}.txt";
        std::fs::create_dir_all(dir.join("\u{e7}ay \u{fc}")).unwrap();
        std::fs::write(dir.join(name), "one\n").unwrap();
        run(&["add", "-A"]).unwrap();
        run(&["commit", "-q", "-m", "unicode"]).unwrap();
        let head = run(&["rev-parse", "HEAD"]).unwrap().trim().to_string();
        assert_eq!(changed_files(&host, &root, &head).unwrap()[0].1, name);
        assert_eq!(commit_detail(&host, &root, &head).unwrap().files[0].path, name);
        assert_eq!(file_log(&host, &root, name, 5).unwrap()[0].path, name);
        std::fs::write(dir.join(name), "two\n").unwrap();
        stash(&host, &root, false).unwrap();
        assert_eq!(stash_files(&host, &root, "stash@{0}").unwrap().1[0].1, name);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
