//! What is true of a repository, for code that acts on it. Git answers "no" with one documented exit code. Every other failure
//! (git is paused here, it could not start, it took too long, the connection dropped, the repository is damaged) leaves the
//! answer unknown: that is an error, never a "no".

use host::Host;

use super::{failure_text, git, git_ok};
use crate::repos::OpState;

/// Asks git a question: its output, or `None` when it answers with the exit code `no`.
pub(crate) fn ask(host: &dyn Host, cwd: &str, args: &[&str], no: i32) -> Result<Option<String>, String> {
    let out = git(host, cwd, args)?;
    match out.code {
        Some(0) => Ok(Some(out.stdout_str())),
        Some(code) if code == no => Ok(None),
        _ => Err(failure_text(&out)),
    }
}

/// The object `rev` names. `None`: there is no such revision.
pub(super) fn revision(host: &dyn Host, root: &str, rev: &str) -> Result<Option<String>, String> {
    Ok(ask(host, root, &["rev-parse", "--verify", "-q", rev], 1)?.map(|oid| oid.trim().to_string()))
}

/// The checked-out commit. `None`: the branch has no commit yet.
pub fn head(host: &dyn Host, root: &str) -> Result<Option<String>, String> {
    let head = revision(host, root, "HEAD")?;
    if head.is_none() {
        // `rev-parse` says the same of a damaged branch; this one fails then.
        git_ok(host, root, &["symbolic-ref", "HEAD"])?;
    }
    Ok(head)
}

/// The checked-out branch, without `refs/heads/`. `None`: `HEAD` is detached.
pub(super) fn current_branch(host: &dyn Host, root: &str) -> Result<Option<String>, String> {
    // Not `--short`: with a tag of the same name that is `heads/x`.
    let full = ask(host, root, &["symbolic-ref", "-q", "HEAD"], 1)?;
    Ok(full.map(|name| name.trim().strip_prefix("refs/heads/").unwrap_or(name.trim()).to_string()))
}

/// The remote-tracking branch the checked-out branch follows, as a full ref name. `None`: it follows none, or one that is gone.
pub(super) fn upstream(host: &dyn Host, root: &str) -> Result<Option<String>, String> {
    let branches = git_ok(host, root, &["for-each-ref", "--format=%(HEAD)%(upstream)", "refs/heads"])?;
    let Some(upstream) = branches.lines().find_map(|line| line.strip_prefix('*')).filter(|name| !name.is_empty()) else { return Ok(None) };
    Ok(revision(host, root, upstream)?.map(|_| upstream.to_string()))
}

/// The parents of `commit` as it was made: a shallow clone hides those it does not have from every other command.
pub(super) fn parents(host: &dyn Host, root: &str, commit: &str) -> Result<Vec<String>, String> {
    let raw = git_ok(host, root, &["cat-file", "commit", commit])?;
    if !raw.starts_with("tree ") {
        // Every commit begins so. Without it the answer is not one, and "no parents" would be a guess.
        return Err(crate::i18n::tf("unexpected output: {}", &[&raw.lines().next().unwrap_or_default()]));
    }
    Ok(raw.lines().take_while(|line| !line.is_empty()).filter_map(|line| line.strip_prefix("parent ")).map(str::to_string).collect())
}

/// What the repository is in the middle of.
pub(super) fn operation(host: &dyn Host, root: &str) -> Result<OpState, String> {
    let dir = git_ok(host, root, &["rev-parse", "--absolute-git-dir"])?;
    OpState::read(host, dir.strip_suffix('\n').unwrap_or(&dir))
}

/// What the repository is in the middle of, when that blocks starting another operation: a merge, a rebase, a cherry-pick or a
/// revert waiting for the user ("Merge in progress"). A bisect does not block, and nothing else is read from here.
pub(crate) fn blocking_operation(host: &dyn Host, root: &str) -> Result<Option<&'static str>, String> {
    Ok(match operation(host, root)? {
        OpState::Bisecting | OpState::Idle => None,
        state => state.label(),
    })
}

pub fn rebase_in_progress(host: &dyn Host, root: &str) -> Result<bool, String> {
    Ok(operation(host, root)? == OpState::Rebasing)
}

/// Whether a merge is half done.
pub fn merge_in_progress(host: &dyn Host, root: &str) -> Result<bool, String> {
    Ok(revision(host, root, "MERGE_HEAD")?.is_some())
}

/// Whether there is an unresolved (conflicted) file.
pub fn has_unmerged(host: &dyn Host, root: &str) -> Result<bool, String> {
    Ok(!git_ok(host, root, &["diff", "--name-only", "--diff-filter=U"])?.trim().is_empty())
}

pub fn has_upstream(host: &dyn Host, root: &str) -> Result<bool, String> {
    Ok(upstream(host, root)?.is_some())
}

/// Whether anything is staged.
pub(super) fn has_staged(host: &dyn Host, root: &str) -> Result<bool, String> {
    Ok(ask(host, root, &["diff", "--cached", "--quiet"], 1)?.is_none())
}

/// The value of a setting. `None`: it is not set.
pub(super) fn setting(host: &dyn Host, root: &str, key: &str) -> Result<Option<String>, String> {
    Ok(ask(host, root, &["config", "--get", key], 1)?.map(|value| value.trim().to_string()))
}

/// Whether no folder from `dir` up holds a `.git`: only then is git's "not a repository" the whole truth. It says the same of a
/// damaged repository, and refuses one that belongs to another user.
fn has_no_repository(host: &dyn Host, dir: &str) -> Result<bool, String> {
    let mut paths = Vec::new();
    let mut at = dir.trim_end_matches('/');
    loop {
        paths.push(format!("{at}/.git"));
        let Some((parent, _)) = at.rsplit_once('/') else { break };
        at = parent;
    }
    // Side by side: over a connection each question is a round trip.
    let answers: Vec<Result<bool, String>> = std::thread::scope(|s| {
        let asked: Vec<_> = paths.iter().map(|path| s.spawn(move || exists(host, path))).collect();
        asked.into_iter().map(|answer| answer.join().unwrap_or_else(|_| Err(crate::i18n::t("The file check failed").into()))).collect()
    });
    for answer in answers {
        if answer? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether something is at `path`, a link that leads nowhere included.
pub(crate) fn exists(host: &dyn Host, path: &str) -> Result<bool, String> {
    is_there(host, path).map_err(|e| e.to_string())
}

/// `exists`, for a caller that tells the host's refusal from a lost connection.
pub(super) fn is_there(host: &dyn Host, path: &str) -> host::Result<bool> {
    match host.lstat(path) {
        Ok(_) => Ok(true),
        Err(host::HostError::Op(proto::Error::NotFound(_))) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Asks git where the repository around `dir` is.
pub(crate) fn locate(host: &dyn Host, dir: &str) -> Result<host::ExecOutput, String> {
    git(host, dir, &["rev-parse", "--absolute-git-dir", "--show-toplevel", "--show-prefix"])
}

/// The answer of `locate`, when there is a work tree. `None`: there is no
/// repository, or a bare one.
pub(crate) fn located(host: &dyn Host, dir: &str) -> Result<Option<String>, String> {
    let out = match locate(host, dir) {
        Ok(out) => out,
        // Git did not run (it is not installed, say): a folder that has nothing for it is a folder like any other. One that is
        // gone keeps the error: that says nothing about the repository it had.
        Err(e) => return if exists(host, dir) == Ok(true) && has_no_repository(host, dir) == Ok(true) { Ok(None) } else { Err(e) },
    };
    if out.ok() {
        return Ok(Some(out.stdout_str()));
    }
    // It names the git directory first and then fails for want of a work tree.
    if out.code == Some(128) && (!out.stdout.is_empty() || has_no_repository(host, dir)?) {
        return Ok(None);
    }
    Err(failure_text(&out))
}
