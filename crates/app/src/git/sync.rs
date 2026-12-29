//! Network operations: pull, push, fetch, publish. Git never asks for a password here (the agent sets `GIT_TERMINAL_PROMPT=0`)
//! and gives up on a command after ten minutes, so a hung server ends in an error rather than a stuck button.

use host::Host;

use super::branch::branch_ref;
use super::facts::{current_branch, setting};
use super::{failure_text, git, git_ok, has_unmerged, has_upstream, merge_in_progress, plain_name, rebase_in_progress, remotes, split_remote_branch};

/// One step of a sync. `Pull` follows `git.rebaseWhenSync`; `PullRebase` always rebases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncOp {
    Pull,
    PullRebase,
    /// Pull a branch of a chosen remote (`git pull <remote> <branch>`).
    PullFrom {
        remote: String,
        branch: String,
    },
    /// On a branch that is not published yet, pushing publishes it.
    Push,
    PushTo {
        remote: String,
    },
    /// Overwrite the remote branch with this one, but only if it still is where the user saw it (`--force-with-lease`).
    ForcePush(ForceTarget),
    Fetch,
    FetchAll,
    Publish,
}

/// What a force push is pinned to: the remote, the branch there, the commit that branch was at when the user was asked, and the
/// commit that would be sent (`HEAD` then: the push goes ahead only while the checkout is still there).
/// The lease names that commit itself: a background fetch moves the remote-tracking ref, so the bare `--force-with-lease` would
/// accept whatever had been fetched meanwhile, seen or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForceTarget {
    pub remote: String,
    pub branch: String,
    pub seen: String,
    pub head: String,
}

/// The upstream of the current branch as a force push target, with the commit it is at now.
pub fn force_target(host: &dyn Host, root: &str) -> Result<ForceTarget, String> {
    let upstream = git_ok(host, root, &["rev-parse", "--symbolic-full-name", "@{upstream}"])?.trim().to_string();
    let list = remotes(host, root)?;
    let (remote, branch) = upstream
        .strip_prefix("refs/remotes/")
        .and_then(|name| split_remote_branch(&list, name))
        .ok_or_else(|| crate::i18n::tf("Cannot tell which remote {} belongs to", &[&super::short_ref(&upstream)]))?;
    let seen = git_ok(host, root, &["rev-parse", "--verify", &upstream])?.trim().to_string();
    let head = git_ok(host, root, &["rev-parse", "--verify", "HEAD"])?.trim().to_string();
    Ok(ForceTarget { remote: remote.to_string(), branch: branch.to_string(), seen, head })
}

/// How a plain pull joins diverged branches (`git.rebaseWhenSync`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullMode {
    /// What `git pull` does in a terminal: `branch.<name>.rebase`, `pull.rebase` and `pull.ff` decide. With none of them set
    /// git refuses to pull diverged branches at all, so the pull merges then, as it always did here.
    #[default]
    Git,
    Rebase,
    Merge,
}

impl PullMode {
    /// The setting's value: `"git"`, `"rebase"` or `"merge"`, and the older `true` (rebase) and `false` (merge).
    pub fn from_setting(value: &serde_json::Value) -> Option<PullMode> {
        match value {
            serde_json::Value::Bool(true) => Some(PullMode::Rebase),
            serde_json::Value::Bool(false) => Some(PullMode::Merge),
            serde_json::Value::String(s) => match s.as_str() {
                "git" => Some(PullMode::Git),
                "rebase" => Some(PullMode::Rebase),
                "merge" => Some(PullMode::Merge),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn setting_value(self) -> &'static str {
        match self {
            PullMode::Git => "git",
            PullMode::Rebase => "rebase",
            PullMode::Merge => "merge",
        }
    }
}

/// The settings that change what the commands do (`git.rebaseWhenSync`, `git.pruneOnFetch`, `git.pullTags`, `git.fetchOnPull`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncOptions {
    pub pull: PullMode,
    pub prune: bool,
    pub tags: bool,
    pub fetch_on_pull: bool,
}

impl Default for SyncOptions {
    fn default() -> Self {
        SyncOptions { pull: PullMode::Git, prune: true, tags: true, fetch_on_pull: false }
    }
}

/// What to run after a commit (`git.postCommitCommand`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostCommit {
    Push,
    Sync,
}

impl PostCommit {
    pub fn from_setting(value: &str) -> Option<PostCommit> {
        match value {
            "push" => Some(PostCommit::Push),
            "sync" => Some(PostCommit::Sync),
            _ => None,
        }
    }

    /// The steps for it. The status is stale right after a commit, so this does not look at ahead/behind: a sync
    /// pulls first (a no-op when nothing is new) and an unpublished branch is published.
    pub fn ops(self, has_upstream: bool) -> Vec<SyncOp> {
        match (self, has_upstream) {
            (PostCommit::Push, _) => vec![SyncOp::Push],
            (PostCommit::Sync, true) => vec![SyncOp::Pull, SyncOp::Push],
            (PostCommit::Sync, false) => vec![SyncOp::Publish],
        }
    }
}

/// How a step ended: `Conflicts` means a merge, `RebaseConflicts` a rebase, is in progress and the steps after it should not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncStep {
    Done,
    /// The files rerere resolved by itself on the way (`git::reused_note` says what to do with them).
    Conflicts(Vec<super::Reused>),
    /// The pull rebased (asked for, or by git's own `pull.rebase`) and stopped on conflicts.
    RebaseConflicts(Vec<super::Reused>),
    /// The branch went to this remote.
    Published(String),
}

/// What the Sync button and the status bar arrows do: publish a branch without an upstream, pull and push when both
/// sides moved, otherwise whichever side did, and only fetch when nothing is pending.
pub fn sync_plan(has_upstream: bool, ahead: u32, behind: u32) -> Vec<SyncOp> {
    match (has_upstream, behind > 0, ahead > 0) {
        (false, ..) => vec![SyncOp::Publish],
        (true, true, true) => vec![SyncOp::Pull, SyncOp::Push],
        (true, true, false) => vec![SyncOp::Pull],
        (true, false, true) => vec![SyncOp::Push],
        (true, false, false) => vec![SyncOp::Fetch],
    }
}

/// "↓2 ↑1": commits to pull, then commits to push; a side that is zero is left out.
pub fn counts_label(ahead: u32, behind: u32) -> String {
    match (behind, ahead) {
        (0, 0) => String::new(),
        (b, 0) => format!("↓{b}"),
        (0, a) => format!("↑{a}"),
        (b, a) => format!("↓{b} ↑{a}"),
    }
}

/// Publish the current branch to `origin` (or else the first remote; an error if there is none) and set up tracking.
pub fn publish_branch(host: &dyn Host, root: &str) -> Result<String, String> {
    let remotes = remotes(host, root)?;
    let remote = remotes
        .iter()
        .find(|(n, _)| n == "origin")
        .or(remotes.first())
        .map(|(n, _)| n.clone())
        .ok_or(crate::i18n::t("This repository has no remote. Add one with Git: Add Remote…"))?;
    plain_name(&remote)?;
    git_ok(host, root, &["push", "-u", "--", &remote, "HEAD"])?;
    Ok(remote)
}

fn fetch(host: &dyn Host, root: &str, all: bool, prune: bool) -> Result<(), String> {
    let mut args = vec!["fetch"];
    if all {
        args.push("--all");
    }
    if prune {
        args.push("--prune");
    }
    git_ok(host, root, &args).map(|_| ())
}

/// The options that say how `git pull` joins the branches. `--no-edit` always: nothing here can answer an editor.
fn pull_flags(host: &dyn Host, root: &str, mode: PullMode) -> Result<Vec<&'static str>, String> {
    Ok(match mode {
        PullMode::Rebase => vec!["--rebase", "--no-edit"],
        PullMode::Merge => vec!["--no-rebase", "--no-edit"],
        PullMode::Git => match configured_pull(host, root)? {
            // An interactive rebase would wait for its todo list in an editor: the same rebase, without the list.
            Configured::Interactive => vec!["--rebase", "--no-edit"],
            Configured::Yes => vec!["--no-edit"],
            Configured::No => vec!["--no-rebase", "--no-edit"],
        },
    })
}

enum Configured {
    /// `pull.rebase`, `branch.<name>.rebase` or `pull.ff` is set: git knows what to do.
    Yes,
    /// One of the rebase settings asks for `interactive`.
    Interactive,
    No,
}

/// What the repository's and the user's git configuration say about pulling the current branch; the branch's own setting
/// wins over `pull.rebase`, as it does for git.
fn configured_pull(host: &dyn Host, root: &str) -> Result<Configured, String> {
    let of_branch = match current_branch(host, root)? {
        Some(branch) => setting(host, root, &format!("branch.{branch}.rebase"))?,
        None => None,
    };
    let rebase = if of_branch.is_some() { of_branch } else { setting(host, root, "pull.rebase")? };
    Ok(match rebase.map(|value| value.to_lowercase()).as_deref() {
        Some("interactive" | "i") => Configured::Interactive,
        Some(_) => Configured::Yes,
        None if setting(host, root, "pull.ff")?.is_some() => Configured::Yes,
        None => Configured::No,
    })
}

/// `Ok(Some(_))`: the pull stopped on conflicts (a merge or a rebase is in progress; the caller says which to continue), with
/// the files rerere resolved by itself. `from`: a remote and the full name of its branch, to pull instead of the upstream.
fn pull(host: &dyn Host, root: &str, mode: PullMode, opts: SyncOptions, from: Option<(&str, &str)>) -> Result<Option<Vec<super::Reused>>, String> {
    if rebase_in_progress(host, root)? {
        return Err(crate::i18n::t("A rebase is already in progress: use Git: Continue Rebase or Git: Abort Rebase").into());
    }
    if opts.fetch_on_pull {
        fetch(host, root, true, opts.prune)?;
    }
    let mut args = vec!["pull"];
    args.extend(pull_flags(host, root, mode)?);
    if opts.tags {
        args.push("--tags");
    }
    if let Some((remote, branch)) = from {
        args.extend(["--", remote, branch]);
    }
    let out = git(host, root, &args)?;
    if out.ok() {
        return Ok(None);
    }
    // A tag that is on both sides as different objects (the remote's were recreated) fails the whole fetch, however many
    // commits came in. Local tags are left as they are and the pull goes on without `--tags`.
    if opts.tags && failure_text(&out).contains("would clobber existing tag") {
        return pull(host, root, mode, SyncOptions { tags: false, ..opts }, from);
    }
    // Every conflict staged by rerere (`rerere.autoUpdate`) leaves nothing unmerged, but the merge or rebase still waits.
    let reused = super::reused_resolutions(&format!("{}\n{}", out.stdout_str(), out.stderr_str()));
    if (merge_in_progress(host, root)? || rebase_in_progress(host, root)?) && (has_unmerged(host, root)? || !reused.is_empty()) {
        return Ok(Some(reused));
    }
    Err(explain_pull_error(&failure_text(&out)))
}

/// A dirty tree is the common reason a pull is refused; git words it three ways, depending on merge or rebase.
fn explain_pull_error(err: &str) -> String {
    let e = err.to_lowercase();
    if e.contains("would be overwritten") || e.contains("unstaged changes") || e.contains("uncommitted changes") || e.contains("commit your changes or stash") {
        return crate::i18n::t("Commit or stash your changes first").into();
    }
    err.to_string()
}

fn push(host: &dyn Host, root: &str, remote: Option<&str>) -> Result<(), String> {
    match remote {
        Some(remote) => {
            // Tracking is only set when there is none, so pushing to a second remote does not move an existing one.
            let mut args = vec!["push"];
            if !has_upstream(host, root)? {
                args.push("-u");
            }
            args.extend(["--", remote, "HEAD"]);
            git_ok(host, root, &args).map(|_| ())
        }
        None => match git_ok(host, root, &["push"]) {
            Ok(_) => Ok(()),
            // Not published yet: the same as "Publish Branch".
            Err(e) if e.contains("has no upstream branch") => publish_branch(host, root).map(|_| ()),
            Err(e) => Err(e),
        },
    }
}

/// Run one step.
pub fn sync(host: &dyn Host, root: &str, op: &SyncOp, opts: SyncOptions) -> Result<SyncStep, String> {
    // Which one stopped is read from the repository: with `PullMode::Git` only git knew whether it would rebase.
    let pulled = |stopped: Option<Vec<super::Reused>>| {
        Ok(match stopped {
            None => SyncStep::Done,
            Some(reused) if rebase_in_progress(host, root)? => SyncStep::RebaseConflicts(reused),
            Some(reused) => SyncStep::Conflicts(reused),
        })
    };
    match op {
        SyncOp::Pull => pull(host, root, opts.pull, opts, None).and_then(pulled),
        SyncOp::PullRebase => pull(host, root, PullMode::Rebase, opts, None).and_then(pulled),
        SyncOp::PullFrom { remote, branch } => {
            plain_name(remote)?;
            // The full name: a tag that is called the same there would be merged instead.
            pull(host, root, opts.pull, opts, Some((remote, &branch_ref(branch)?))).and_then(pulled)
        }
        SyncOp::Push => push(host, root, None).map(|_| SyncStep::Done),
        SyncOp::PushTo { remote } => {
            plain_name(remote)?;
            push(host, root, Some(remote)).map(|_| SyncStep::Done)
        }
        SyncOp::ForcePush(target) => {
            plain_name(&target.remote)?;
            plain_name(&target.branch)?;
            // The question was open for a while: another checkout (a terminal, another window) would send a different branch.
            if git_ok(host, root, &["rev-parse", "--verify", "HEAD"])?.trim() != target.head {
                return Err(crate::i18n::t("The checked-out commit changed while you were asked. Nothing was pushed: try again.").into());
            }
            let lease = format!("--force-with-lease=refs/heads/{}:{}", target.branch, target.seen);
            let refspec = format!("HEAD:refs/heads/{}", target.branch);
            git_ok(host, root, &["push", &lease, "--", &target.remote, &refspec]).map(|_| SyncStep::Done)
        }
        SyncOp::Fetch => fetch(host, root, false, opts.prune).map(|_| SyncStep::Done),
        SyncOp::FetchAll => fetch(host, root, true, opts.prune).map(|_| SyncStep::Done),
        SyncOp::Publish => publish_branch(host, root).map(SyncStep::Published),
    }
}

/// Fetch for `git.autofetch`: nothing to do (and no error) in a repository without a remote. `Ok(true)`: the fetch changed a
/// remote branch, so what the window shows (ahead, behind, the graph) is out of date; `Ok(false)`: nothing new came.
pub fn autofetch(host: &dyn Host, root: &str, opts: SyncOptions) -> Result<bool, String> {
    if remotes(host, root)?.is_empty() {
        return Ok(false);
    }
    let before = remote_branches(host, root)?;
    fetch(host, root, false, opts.prune)?;
    Ok(before != remote_branches(host, root)?)
}

/// Every remote branch with the commit it points at: what a fetch can change.
fn remote_branches(host: &dyn Host, root: &str) -> Result<String, String> {
    git_ok(host, root, &["for-each-ref", "--format=%(objectname) %(refname)", "refs/remotes"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{checkout_pull, repo};

    /// A repository with a bare `origin`, the branch pushed and tracking it, and a second clone for "someone else".
    struct Remote {
        dir: std::path::PathBuf,
        bare: std::path::PathBuf,
        other: std::path::PathBuf,
        run: Box<dyn Fn(&[&str]) -> Option<String>>,
    }

    impl Remote {
        fn new(name: &str) -> Option<Remote> {
            let (dir, _) = repo(name)?;
            let d = dir.clone();
            // Not `repo`'s runner: that one borrows `name`.
            let run = move |args: &[&str]| {
                crate::test_git::git()
                    .args(args)
                    .current_dir(&d)
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            };
            let bare = dir.with_extension("origin.git");
            let other = dir.with_extension("other");
            let _ = std::fs::remove_dir_all(&bare);
            let _ = std::fs::remove_dir_all(&other);
            crate::test_git::git().args(["init", "-q", "--bare"]).arg(&bare).output().ok()?;
            run(&["remote", "add", "origin", bare.to_str()?])?;
            run(&["push", "-q", "-u", "origin", "main"])?;
            Some(Remote { dir, bare, other, run: Box::new(run) })
        }

        fn root(&self) -> String {
            self.dir.to_string_lossy().into_owned()
        }

        /// Someone else pushes a commit that changes `file` to `text`.
        fn push_from_elsewhere(&self, file: &str, text: &str) {
            let git = |args: &[&str], dir: &std::path::Path| {
                let out = crate::test_git::git().args(args).current_dir(dir).output().unwrap();
                assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            };
            if !self.other.exists() {
                git(&["clone", "-q", self.bare.to_str().unwrap(), self.other.to_str().unwrap()], self.dir.parent().unwrap());
            }
            std::fs::write(self.other.join(file), text).unwrap();
            git(&["add", "-A"], &self.other);
            git(&["commit", "-q", "-m", "from elsewhere"], &self.other);
            git(&["push", "-q"], &self.other);
        }

        fn commit(&self, file: &str, text: &str) {
            std::fs::write(self.dir.join(file), text).unwrap();
            (self.run)(&["add", "-A"]).unwrap();
            (self.run)(&["commit", "-q", "-m", &format!("local {file}")]).unwrap();
        }
    }

    impl Drop for Remote {
        fn drop(&mut self) {
            for p in [&self.dir, &self.bare, &self.other] {
                let _ = std::fs::remove_dir_all(p);
            }
        }
    }

    #[test]
    fn the_sync_plan_follows_ahead_and_behind() {
        assert_eq!(sync_plan(true, 0, 0), [SyncOp::Fetch]);
        assert_eq!(sync_plan(true, 2, 0), [SyncOp::Push]);
        assert_eq!(sync_plan(true, 0, 3), [SyncOp::Pull]);
        assert_eq!(sync_plan(true, 1, 1), [SyncOp::Pull, SyncOp::Push]);
        assert_eq!(sync_plan(false, 0, 0), [SyncOp::Publish], "without an upstream, sync publishes");
        assert_eq!(sync_plan(false, 4, 0), [SyncOp::Publish]);
        assert_eq!(PostCommit::Sync.ops(true), [SyncOp::Pull, SyncOp::Push]);
        assert_eq!(PostCommit::Sync.ops(false), [SyncOp::Publish]);
        assert_eq!(PostCommit::Push.ops(false), [SyncOp::Push]);
        assert_eq!((PostCommit::from_setting("sync"), PostCommit::from_setting("none")), (Some(PostCommit::Sync), None));
    }

    #[test]
    fn a_force_push_is_pinned_to_the_commit_the_user_saw() {
        let Some(r) = Remote::new("sync-force-pin") else { return };
        let host = host::local();
        let root = r.root();
        r.commit("mine.txt", "m\n");
        let seen = force_target(&host, &root).unwrap();
        assert_eq!((seen.remote.as_str(), seen.branch.as_str()), ("origin", "main"));
        // Someone pushes after the question was asked, and a background fetch brings it into the tracking ref.
        r.push_from_elsewhere("theirs.txt", "t\n");
        (r.run)(&["fetch", "-q"]).unwrap();
        let err = sync(&host, &root, &SyncOp::ForcePush(seen), SyncOptions::default()).unwrap_err();
        assert!(err.contains("stale info") || err.contains("[rejected]"), "the lease refuses: {err}");
        assert!(
            crate::test_git::git()
                .args(["log", "--format=%s", "main"])
                .current_dir(&r.bare)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).contains("from elsewhere"))
                .unwrap_or(false)
        );
        // Another checkout between the question and the push: nothing is sent.
        let asked = force_target(&host, &root).unwrap();
        (r.run)(&["checkout", "-q", "-b", "elsewhere"]).unwrap();
        r.commit("other.txt", "o\n");
        let err = sync(&host, &root, &SyncOp::ForcePush(asked), SyncOptions::default()).unwrap_err();
        assert!(err.contains("checked-out commit changed"), "{err}");
        (r.run)(&["checkout", "-q", "main"]).unwrap();
        // Asked again, with that commit now in view, the push goes through.
        let fresh = force_target(&host, &root).unwrap();
        assert_eq!(sync(&host, &root, &SyncOp::ForcePush(fresh), SyncOptions::default()), Ok(SyncStep::Done));
        let head = |dir: &std::path::Path| {
            String::from_utf8_lossy(&crate::test_git::git().args(["rev-parse", "main"]).current_dir(dir).output().unwrap().stdout).trim().to_string()
        };
        assert_eq!(head(&r.bare), head(&r.dir));
    }

    #[test]
    fn counts_read_behind_first() {
        assert_eq!(counts_label(0, 0), "");
        assert_eq!(counts_label(2, 0), "↑2");
        assert_eq!(counts_label(0, 3), "↓3");
        assert_eq!(counts_label(2, 3), "↓3 ↑2");
    }

    #[test]
    fn publish_with_no_upstream_sets_tracking_and_sync_push_does_the_same() {
        let Some(r) = Remote::new("sync-publish") else { return };
        let host = host::local();
        let root = r.root();
        (r.run)(&["checkout", "-q", "-b", "feature"]).unwrap();
        assert!(!has_upstream(&host, &root).unwrap());
        assert_eq!(sync(&host, &root, &SyncOp::Publish, SyncOptions::default()), Ok(SyncStep::Published("origin".into())));
        assert!(has_upstream(&host, &root).unwrap());
        assert!((r.run)(&["--git-dir", r.bare.to_str().unwrap(), "rev-parse", "--verify", "-q", "feature"]).is_some(), "the branch is on the remote");
        // A plain push of an unpublished branch publishes it too.
        (r.run)(&["checkout", "-q", "-b", "second"]).unwrap();
        assert_eq!(sync(&host, &root, &SyncOp::Push, SyncOptions::default()), Ok(SyncStep::Done));
        assert!(has_upstream(&host, &root).unwrap());
    }

    #[test]
    fn pull_merges_or_rebases_depending_on_the_option() {
        let Some(r) = Remote::new("sync-pull") else { return };
        let host = host::local();
        let root = r.root();
        r.commit("local.txt", "local\n");
        r.push_from_elsewhere("remote.txt", "remote\n");
        // Merge: a merge commit with two parents.
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Done));
        assert!(r.dir.join("remote.txt").exists());
        assert_eq!((r.run)(&["rev-list", "--parents", "-1", "HEAD"]).unwrap().split_whitespace().count(), 3);
        // Rebase: history stays linear.
        r.commit("local2.txt", "local\n");
        r.push_from_elsewhere("remote2.txt", "remote\n");
        assert_eq!(sync(&host, &root, &SyncOp::PullRebase, SyncOptions::default()), Ok(SyncStep::Done));
        assert_eq!((r.run)(&["rev-list", "--parents", "-1", "HEAD"]).unwrap().split_whitespace().count(), 2, "rebased: one parent");
        // The option decides what plain Pull does.
        r.commit("local3.txt", "local\n");
        r.push_from_elsewhere("remote3.txt", "remote\n");
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions { pull: PullMode::Rebase, ..Default::default() }), Ok(SyncStep::Done));
        assert_eq!((r.run)(&["rev-list", "--parents", "-1", "HEAD"]).unwrap().split_whitespace().count(), 2);
    }

    /// The default leaves the choice to git: `pull.rebase` (or the branch's own `branch.<name>.rebase`) rebases as `git pull` does
    /// in a terminal, and with nothing configured the pull merges instead of failing on diverged branches.
    #[test]
    fn the_default_pull_follows_the_git_configuration() {
        let Some(r) = Remote::new("sync-pull-git") else { return };
        let host = host::local();
        let root = r.root();
        let parents = |r: &Remote| (r.run)(&["rev-list", "--parents", "-1", "HEAD"]).unwrap().split_whitespace().count();
        assert_eq!(SyncOptions::default().pull, PullMode::Git);
        // Nothing configured: a merge, as before.
        r.commit("a.txt", "a\n");
        r.push_from_elsewhere("b.txt", "b\n");
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Done));
        assert_eq!(parents(&r), 3, "merged");
        // `pull.rebase true`: rebased, no merge commit.
        (r.run)(&["config", "pull.rebase", "true"]).unwrap();
        r.commit("c.txt", "c\n");
        r.push_from_elsewhere("d.txt", "d\n");
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Done));
        assert_eq!(parents(&r), 2, "rebased");
        // The branch's own setting wins over `pull.rebase`.
        (r.run)(&["config", "branch.main.rebase", "false"]).unwrap();
        r.commit("e.txt", "e\n");
        r.push_from_elsewhere("f.txt", "f\n");
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Done));
        assert_eq!(parents(&r), 3, "merged by branch.main.rebase");
        // An interactive rebase would wait for an editor: it rebases without one.
        (r.run)(&["config", "branch.main.rebase", "interactive"]).unwrap();
        r.commit("g.txt", "g\n");
        r.push_from_elsewhere("h.txt", "h\n");
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Done));
        assert_eq!(parents(&r), 2, "rebased without a todo list");
        // The setting still overrides git when it names a mode.
        r.commit("i.txt", "i\n");
        r.push_from_elsewhere("j.txt", "j\n");
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions { pull: PullMode::Merge, ..Default::default() }), Ok(SyncStep::Done));
        assert_eq!(parents(&r), 3, "merge asked for");
    }

    #[test]
    fn the_pull_setting_reads_words_and_the_old_booleans() {
        use serde_json::json;
        assert_eq!(PullMode::from_setting(&json!("git")), Some(PullMode::Git));
        assert_eq!(PullMode::from_setting(&json!("rebase")), Some(PullMode::Rebase));
        assert_eq!(PullMode::from_setting(&json!("merge")), Some(PullMode::Merge));
        assert_eq!(PullMode::from_setting(&json!(true)), Some(PullMode::Rebase));
        assert_eq!(PullMode::from_setting(&json!(false)), Some(PullMode::Merge));
        assert_eq!(PullMode::from_setting(&json!("sometimes")), None);
        assert_eq!(PullMode::from_setting(&json!(1)), None);
    }

    /// A tag that exists locally and on the remote as different objects fails the whole `git pull --tags` with "would clobber
    /// existing tag" (the remote's tags were recreated): the pull still has to bring the commits, and local tags stay as they are.
    #[test]
    fn a_pull_goes_on_without_tags_when_a_retagged_tag_would_be_clobbered() {
        let Some(r) = Remote::new("sync-clobber") else { return };
        let host = host::local();
        let root = r.root();
        r.push_from_elsewhere("remote.txt", "remote\n");
        let git = |args: &[&str], dir: &std::path::Path| {
            let out = crate::test_git::git().args(args).current_dir(dir).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["tag", "-a", "v1", "-m", "theirs"], &r.other);
        git(&["push", "-q", "origin", "v1"], &r.other);
        (r.run)(&["tag", "-a", "v1", "-m", "mine"]).unwrap();
        let mine = (r.run)(&["rev-parse", "v1"]).unwrap();
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Done));
        assert!(r.dir.join("remote.txt").exists(), "the commits came in");
        assert_eq!((r.run)(&["rev-parse", "v1"]).unwrap(), mine, "the local tag is left alone");
    }

    #[test]
    fn a_pull_that_conflicts_reports_it_for_merge_and_for_rebase() {
        let Some(r) = Remote::new("sync-conflict") else { return };
        let host = host::local();
        let root = r.root();
        r.commit("f.txt", "mine\n");
        r.push_from_elsewhere("f.txt", "theirs\n");
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Conflicts(Vec::new())));
        assert!(merge_in_progress(&host, &root).unwrap());
        crate::git::merge_abort(&host, &root).unwrap();
        assert_eq!(sync(&host, &root, &SyncOp::PullRebase, SyncOptions::default()), Ok(SyncStep::RebaseConflicts(Vec::new())));
        assert!(rebase_in_progress(&host, &root).unwrap());
        // While it is stopped, another pull does not start a second rebase.
        assert!(sync(&host, &root, &SyncOp::PullRebase, SyncOptions::default()).unwrap_err().contains("already in progress"));
        crate::git::rebase_abort(&host, &root).unwrap();
    }

    /// A conflict met before, with `rerere.autoUpdate`: git resolves and stages it, nothing is left unmerged, and the merge
    /// still waits for its commit. The pull stops there and names the file (it used to end in an error).
    #[test]
    fn a_pull_whose_conflict_rerere_resolved_stops_and_names_the_file() {
        let Some(r) = Remote::new("sync-rerere") else { return };
        let host = host::local();
        let root = r.root();
        (r.run)(&["config", "rerere.enabled", "true"]).unwrap();
        (r.run)(&["config", "rerere.autoUpdate", "true"]).unwrap();
        r.commit("f.txt", "mine\n");
        r.push_from_elsewhere("f.txt", "theirs\n");
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Conflicts(Vec::new())), "the first time it is recorded");
        std::fs::write(r.dir.join("f.txt"), "both\n").unwrap();
        (r.run)(&["add", "f.txt"]).unwrap();
        (r.run)(&["commit", "-q", "--no-edit"]).unwrap();
        (r.run)(&["reset", "-q", "--hard", "HEAD~1"]).unwrap();
        let reused = vec![crate::git::Reused { path: "f.txt".into(), staged: true }];
        assert_eq!(sync(&host, &root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Conflicts(reused)));
        assert!(merge_in_progress(&host, &root).unwrap() && !has_unmerged(&host, &root).unwrap());
        assert_eq!(std::fs::read_to_string(r.dir.join("f.txt")).unwrap(), "both\n");
        crate::git::merge_abort(&host, &root).unwrap();
    }

    #[test]
    fn a_dirty_tree_that_blocks_the_pull_says_to_commit_or_stash() {
        let Some(r) = Remote::new("sync-dirty") else { return };
        let host = host::local();
        let root = r.root();
        r.push_from_elsewhere("f.txt", "theirs\n");
        std::fs::write(r.dir.join("f.txt"), "unsaved work\n").unwrap();
        for op in [SyncOp::Pull, SyncOp::PullRebase] {
            let err = sync(&host, &root, &op, SyncOptions::default()).unwrap_err();
            assert_eq!(err, "Commit or stash your changes first", "{op:?}");
        }
        assert_eq!(std::fs::read_to_string(r.dir.join("f.txt")).unwrap(), "unsaved work\n");
    }

    #[test]
    fn fetch_prunes_only_when_asked_and_pull_from_and_push_to_name_their_remote() {
        let Some(r) = Remote::new("sync-fetch") else { return };
        let host = host::local();
        let root = r.root();
        // A branch that exists on the remote, then is deleted there.
        (r.run)(&["push", "-q", "origin", "main:gone"]).unwrap();
        let listed = |r: &Remote| (r.run)(&["branch", "-r"]).unwrap().contains("origin/gone");
        assert!(listed(&r));
        crate::test_git::git().args(["--git-dir", r.bare.to_str().unwrap(), "branch", "-q", "-D", "gone"]).output().unwrap();
        assert_eq!(sync(&host, &root, &SyncOp::Fetch, SyncOptions { prune: false, ..Default::default() }), Ok(SyncStep::Done));
        assert!(listed(&r), "kept without pruning");
        assert_eq!(sync(&host, &root, &SyncOp::FetchAll, SyncOptions::default()), Ok(SyncStep::Done));
        assert!(!listed(&r), "pruned by default");
        // Pull from a named remote and branch, push to a named remote.
        r.push_from_elsewhere("remote.txt", "remote\n");
        let from = SyncOp::PullFrom { remote: "origin".into(), branch: "main".into() };
        assert_eq!(sync(&host, &root, &from, SyncOptions::default()), Ok(SyncStep::Done));
        assert!(r.dir.join("remote.txt").exists());
        r.commit("again.txt", "x\n");
        assert_eq!(sync(&host, &root, &SyncOp::PushTo { remote: "origin".into() }, SyncOptions::default()), Ok(SyncStep::Done));
        assert!((r.run)(&["rev-list", "--count", "origin/main..HEAD"]).unwrap().trim() == "0");
        // Names that look like options never get that far.
        assert!(sync(&host, &root, &SyncOp::PushTo { remote: "--mirror".into() }, SyncOptions::default()).is_err());
        assert!(sync(&host, &root, &SyncOp::PullFrom { remote: "origin".into(), branch: "--rebase".into() }, SyncOptions::default()).is_err());
    }

    #[test]
    fn autofetch_is_quiet_without_a_remote_and_fetches_with_one() {
        let Some((dir, _)) = repo("sync-autofetch-none") else { return };
        let host = host::local();
        assert_eq!(autofetch(&host, &dir.to_string_lossy(), SyncOptions::default()), Ok(false));
        let _ = std::fs::remove_dir_all(&dir);
        let Some(r) = Remote::new("sync-autofetch") else { return };
        r.push_from_elsewhere("remote.txt", "remote\n");
        assert_eq!(autofetch(&host, &r.root(), SyncOptions::default()), Ok(true), "a new commit on the remote is news");
        assert_eq!(autofetch(&host, &r.root(), SyncOptions::default()), Ok(false), "a second fetch finds nothing new");
        assert_eq!((r.run)(&["rev-list", "--count", "HEAD..origin/main"]).unwrap().trim(), "1", "fetched, not merged");
        assert!(!r.dir.join("remote.txt").exists());
    }

    /// A remote named like an option must not reach a command line: `git fetch --upload-pack=<cmd>` runs the command.
    #[cfg(unix)]
    #[test]
    fn a_remote_named_like_an_option_never_runs_as_one() {
        let Some(r) = Remote::new("sync-evil-remote") else { return };
        let host = host::local();
        let root = r.root();
        let marker = crate::test_tmp::root().join("evil-remote-marker");
        let _ = std::fs::remove_file(&marker);
        // Ref names cannot hold a space, so the shell gets `${IFS}`.
        let evil = format!("--upload-pack=touch${{IFS}}{}", marker.display());
        (r.run)(&["config", &format!("remote.{evil}.url"), "https://github.com/someone/repo.git"]).expect("git accepts the remote name");
        let listed = remotes(&host, &root).unwrap();
        assert!(listed.iter().all(|(n, _)| !n.starts_with('-')), "{listed:?}");
        assert!(listed.iter().any(|(n, _)| n == "origin"));
        assert!(checkout_pull(&host, &root, &evil, 1).is_err());
        assert!(sync(&host, &root, &SyncOp::PushTo { remote: evil.clone() }, SyncOptions::default()).is_err());
        assert!(!marker.exists(), "the command in the remote's name ran");
        // The control: the old command line, with the name passed on as it came, does run it (so the check above can fail).
        let _ = git(&host, &root, &["fetch", "--quiet", &evil, "pull/1/head"]);
        assert!(marker.exists(), "the control should have run the command");
        let _ = std::fs::remove_file(&marker);
    }

    #[test]
    fn a_pull_request_head_is_checked_out_from_the_named_remote() {
        let Some(r) = Remote::new("sync-pr-fetch") else { return };
        let host = host::local();
        let root = r.root();
        // The server keeps a pull request's head under refs/pull/N/head.
        (r.run)(&["push", "-q", "origin", "HEAD:refs/pull/7/head"]).unwrap();
        let expected = (r.run)(&["rev-parse", "HEAD"]).unwrap();
        assert_eq!(checkout_pull(&host, &root, "origin", 7), Ok(()));
        assert_eq!((r.run)(&["rev-parse", "HEAD"]).unwrap(), expected);
        assert_eq!((r.run)(&["branch", "--show-current"]).unwrap().trim(), "pr-7");
        assert!(checkout_pull(&host, &root, "origin", 8).is_err(), "a missing pull request is an error");
        assert!((r.run)(&["for-each-ref", "refs/codeyard/pull"]).unwrap().is_empty(), "private refs are cleaned after success and failure");
    }
}
