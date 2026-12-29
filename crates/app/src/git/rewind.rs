//! What a reset or an undo takes off the current branch, counted before it runs: how many commits leave it, how many of
//! those are already on its upstream (the next Sync brings them back) and how many exist on no other branch, tag or
//! remote (afterwards only the reflog finds them). The `HEAD` they were counted at pins the operation the user agrees to.

use host::Host;

use super::facts::{ask, current_branch, parents, upstream};
use super::{git_ok, head};
use crate::i18n::t;

/// The commits a reset or an undo would take off the current branch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Leaving {
    /// `HEAD` when they were counted.
    pub head: String,
    pub count: usize,
    /// The branch's upstream (`origin/main`), when it has one.
    pub upstream: Option<String>,
    /// How many are on the upstream.
    pub pushed: usize,
    /// How many are on no other local branch, remote-tracking branch or tag.
    pub only_here: usize,
}

/// The commits a reset to `target` takes off the branch: those `HEAD` has and `target` has not.
pub fn leaving(host: &dyn Host, root: &str, target: &str) -> Result<Leaving, String> {
    count(host, root, &["HEAD", &format!("^{target}")])
}

/// The commits *Undo Last Commit* takes off the branch: `HEAD` alone, or with a merge the commits it brought in.
pub fn undoing(host: &dyn Host, root: &str) -> Result<Leaving, String> {
    let _action = super::gate::Action::begin();
    match commit_before(host, root, &last_commit(host, root)?)? {
        Some(before) => count(host, root, &["HEAD", &format!("^{before}")]),
        None => count(host, root, &["HEAD"]),
    }
}

fn last_commit(host: &dyn Host, root: &str) -> Result<String, String> {
    head(host, root)?.ok_or_else(|| t("There is no commit to undo").into())
}

/// The checked-out commit, and whether a remote branch has it: replacing it changes what others may have.
pub fn tip(host: &dyn Host, root: &str) -> Result<(String, bool), String> {
    let _action = super::gate::Action::begin();
    let head = head(host, root)?.ok_or_else(|| t("There is no commit to amend").to_string())?;
    let shared = git_ok(host, root, &["for-each-ref", "--count=1", "--format=%(refname)", "--contains", &head, "refs/remotes"])?;
    Ok((head, !shared.trim().is_empty()))
}

/// The first parent of `commit`. `None`: it is the first commit of the repository, and not only the end of a shallow clone.
fn commit_before(host: &dyn Host, root: &str, commit: &str) -> Result<Option<String>, String> {
    let Some(before) = parents(host, root, commit)?.into_iter().next() else { return Ok(None) };
    match ask(host, root, &["cat-file", "-e", &before], 1)? {
        Some(_) => Ok(Some(before)),
        None => Err(t("The commit before the last one is not in this shallow clone, so the last commit cannot be undone.").into()),
    }
}

/// Undo the last commit, `expected`: changes stay staged, and the message is returned (so it can be written back into the box).
/// The first commit has none before it: the branch ref is deleted (VS Code does the same).
pub fn undo_last_commit(host: &dyn Host, root: &str, expected: &str) -> Result<String, String> {
    let _action = super::gate::Action::begin();
    head_is(host, root, expected)?;
    let message = git_ok(host, root, &["log", "-1", "--format=%B", expected])?;
    match commit_before(host, root, expected)? {
        Some(before) => git_ok(host, root, &["reset", "-q", "--soft", &before])?,
        None => git_ok(host, root, &["update-ref", "-d", "HEAD", expected])?,
    };
    Ok(message.trim_end().to_string())
}

fn count(host: &dyn Host, root: &str, range: &[&str]) -> Result<Leaving, String> {
    let _action = super::gate::Action::begin();
    let head = last_commit(host, root)?;
    let n = |extra: &[&str]| -> Result<usize, String> {
        let mut args = vec!["rev-list", "--count"];
        args.extend_from_slice(range);
        args.extend_from_slice(extra);
        // A file can be called HEAD, and git then asks which is meant.
        args.push("--");
        git_ok(host, root, &args)?.trim().parse::<usize>().map_err(|e| e.to_string())
    };
    let count = n(&[])?;
    let upstream_ref = upstream(host, root)?;
    let pushed = match &upstream_ref {
        Some(r) => count - n(&[&format!("^{r}")])?,
        None => 0,
    };
    let branch = current_branch(host, root)?;
    let exclude = branch.as_ref().map(|b| format!("--exclude={b}"));
    let mut elsewhere = vec!["--not", "--remotes", "--tags"];
    elsewhere.extend(exclude.as_deref());
    elsewhere.push("--branches");
    let only_here = n(&elsewhere)?;
    let upstream = upstream_ref.map(|r| r.strip_prefix("refs/remotes/").map(str::to_string).unwrap_or(r));
    Ok(Leaving { head, count, upstream, pushed, only_here })
}

/// `HEAD` is still `expected` (the commit the question was about), or nothing may run.
pub fn head_is(host: &dyn Host, root: &str, expected: &str) -> Result<(), String> {
    if head(host, root)?.as_deref() == Some(expected) { Ok(()) } else { Err(moved_message()) }
}

pub fn moved_message() -> String {
    t("The branch moved while the question was open. Nothing was changed.").into()
}

/// The short hash of `HEAD`, for "the branch was at …".
pub fn short_head(host: &dyn Host, root: &str) -> Result<String, String> {
    Ok(git_ok(host, root, &["rev-parse", "--short", "HEAD"])?.trim().to_string())
}

#[cfg(test)]
#[path = "rewind_tests.rs"]
mod tests;
