//! A branch, a tag and a remote branch can have one name, and git takes the tag for it. What the app does to one of them must
//! never read or change another.

use super::*;

/// A branch `dup` with a commit nothing else has, a remote branch `origin/dup` with one of its own, and tags `dup` and
/// `origin/dup` at the first commit. `main` is checked out and has the first commit alone.
struct SameName {
    dir: std::path::PathBuf,
    bare: std::path::PathBuf,
    host: host::RemoteHost,
    root: String,
    tag: String,
    local: String,
    remote: String,
}

impl SameName {
    fn new(name: &str) -> Option<Self> {
        let folder = format!("same-name-{name}");
        let (dir, run) = repo(&folder)?;
        let bare = dir.with_extension("git");
        let _ = std::fs::remove_dir_all(&bare);
        run(&["init", "-q", "--bare", &bare.to_string_lossy()])?;
        run(&["remote", "add", "origin", &bare.to_string_lossy()])?;
        let commit = |file: &str| {
            std::fs::write(dir.join(file), file).ok()?;
            run(&["add", "-A"])?;
            run(&["commit", "-q", "-m", file])
        };
        run(&["checkout", "-q", "-b", "dup"])?;
        commit("remote.txt")?;
        run(&["push", "-q", "origin", "HEAD:refs/heads/dup"])?;
        run(&["reset", "-q", "--hard", "main"])?;
        commit("local.txt")?;
        run(&["checkout", "-q", "main"])?;
        for tag in ["dup", "origin/dup"] {
            run(&["update-ref", &format!("refs/tags/{tag}"), "main"])?;
        }
        let at = |name: &str| run(&["rev-parse", name]).map(|oid| oid.trim().to_string());
        let (tag, local, remote) = (at("refs/tags/dup")?, at("refs/heads/dup")?, at("refs/remotes/origin/dup")?);
        let root = dir.to_string_lossy().into_owned();
        Some(SameName { dir, bare, host: host::local(), root, tag, local, remote })
    }

    fn at(&self, dir: &std::path::Path, args: &[&str]) -> String {
        let out = crate::test_git::git().args(args).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn git(&self, args: &[&str]) -> String {
        self.at(&self.dir, args)
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }
}

impl Drop for SameName {
    fn drop(&mut self) {
        for dir in [&self.dir, &self.bare] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The question said "fully merged" of the tag, and the only name of an unmerged commit went.
#[test]
fn deleting_a_branch_counts_its_own_commits() {
    let Some(r) = SameName::new("delete") else { return };
    assert_eq!(unmerged_commits(&r.host, &r.root, "dup"), Ok(1));
    assert!(delete_branch(&r.host, &r.root, "dup", 0).unwrap_err().contains("in the meantime"));
    assert_eq!(r.git(&["rev-parse", "refs/heads/dup"]), r.local);
    assert_eq!(delete_branch(&r.host, &r.root, "dup", 1), Ok(()));
    assert_eq!(r.git(&["rev-parse", "refs/tags/dup"]), r.tag, "the tag stays");
}

#[test]
fn merge_and_rebase_take_the_branch() {
    let Some(r) = SameName::new("merge") else { return };
    r.git(&["commit", "-q", "--allow-empty", "-m", "own"]);
    let own = r.head();
    assert_eq!(merge(&r.host, &r.root, "dup"), Ok(false));
    assert_eq!(r.git(&["rev-parse", "HEAD^2"]), r.local);
    r.git(&["reset", "-q", "--hard", &own]);
    assert_eq!(rebase(&r.host, &r.root, "dup"), Ok(false));
    assert_eq!(r.git(&["rev-parse", "HEAD^"]), r.local);
    // The usual case keeps the message git writes itself.
    r.git(&["branch", "plain", &r.remote]);
    assert_eq!(merge(&r.host, &r.root, "plain"), Ok(false));
    assert_eq!(r.git(&["log", "-1", "--format=%s"]), "Merge branch 'plain'");
}

#[test]
fn switching_takes_the_branch() {
    let Some(r) = SameName::new("switch") else { return };
    assert_eq!(checkout(&r.host, &r.root, "dup", false, false), Ok(()));
    assert_eq!((r.git(&["symbolic-ref", "HEAD"]).as_str(), r.head()), ("refs/heads/dup", r.local.clone()));
    r.git(&["checkout", "-q", "main"]);
    let worktree = r.dir.with_extension("worktree");
    let _ = std::fs::remove_dir_all(&worktree);
    assert_eq!(add_worktree(&r.host, &r.root, &worktree.to_string_lossy(), "dup"), Ok(()));
    assert_eq!(r.at(&worktree, &["symbolic-ref", "HEAD"]), "refs/heads/dup");
    r.git(&["worktree", "remove", "--force", &worktree.to_string_lossy()]);
    // A remote branch: a branch of the same name that follows it.
    r.git(&["branch", "-D", "dup"]);
    assert_eq!(checkout(&r.host, &r.root, "origin/dup", true, false), Ok(()));
    assert_eq!((r.git(&["symbolic-ref", "HEAD"]).as_str(), r.head()), ("refs/heads/dup", r.remote.clone()));
    assert_eq!(r.git(&["config", "branch.dup.merge"]), "refs/heads/dup");
}

/// A file with the name of the branch: the switch must not throw its changes away instead.
#[test]
fn switching_leaves_a_file_of_that_name_alone() {
    let Some((dir, run)) = repo("same-name-file") else { return };
    let root = dir.to_string_lossy().into_owned();
    std::fs::write(dir.join("notes"), "committed\n").unwrap();
    run(&["add", "-A"]).unwrap();
    run(&["commit", "-q", "-m", "notes"]).unwrap();
    std::fs::write(dir.join("notes"), "changed\n").unwrap();
    // The branch was deleted after the list was shown.
    assert!(checkout(&host::local(), &root, "notes", false, false).is_err());
    assert_eq!(std::fs::read_to_string(dir.join("notes")).unwrap(), "changed\n");
}

#[test]
fn the_upstream_is_the_remote_branch() {
    let Some(r) = SameName::new("upstream") else { return };
    r.git(&["checkout", "-q", "dup"]);
    assert_eq!(set_upstream(&r.host, &r.root, "origin/dup"), Ok(()));
    assert_eq!(r.git(&["config", "branch.dup.merge"]), "refs/heads/dup");
    let infos = branch_infos(&r.host, &r.root).unwrap();
    let dup = infos.iter().find(|b| b.name == "dup").unwrap();
    assert_eq!((dup.upstream.as_deref(), dup.ahead, dup.behind), (Some("origin/dup"), 1, 1));
    // The branch's own setting is found.
    r.git(&["config", "branch.dup.rebase", "true"]);
    assert_eq!(sync(&r.host, &r.root, &SyncOp::Pull, SyncOptions::default()), Ok(SyncStep::Done));
    assert_eq!(r.git(&["rev-parse", "HEAD^"]), r.remote, "rebased, not merged");
    // Of the commit nobody else has, the branch itself is no copy.
    assert_eq!(undoing(&r.host, &r.root).map(|leaving| (leaving.count, leaving.pushed, leaving.only_here)), Ok((1, 0, 1)));
    let target = force_target(&r.host, &r.root).unwrap();
    assert_eq!((target.remote.as_str(), target.branch.as_str(), &target.seen), ("origin", "dup", &r.remote));
    r.git(&["commit", "-q", "--amend", "-m", "amended"]);
    let target = ForceTarget { head: r.head(), ..target };
    assert_eq!(sync(&r.host, &r.root, &SyncOp::ForcePush(target), SyncOptions::default()), Ok(SyncStep::Done));
    assert_eq!(r.at(&r.bare, &["rev-parse", "refs/heads/dup"]), r.head());
}

/// The tag is on the remote too: there as well it comes before the branch.
#[test]
fn a_fetch_from_a_remote_takes_its_branch() {
    let Some(r) = SameName::new("fetch") else { return };
    r.git(&["push", "-q", "origin", "refs/tags/dup"]);
    assert_eq!(checkout_fetched(&r.host, &r.root, "origin", "dup", "request"), Ok(()));
    assert_eq!(r.head(), r.remote);
    r.git(&["checkout", "-q", "main"]);
    assert_eq!(checkout_fetched(&r.host, &r.root, "origin", "refs/tags/dup", "request"), Ok(()), "a full name is taken as it is");
    assert_eq!(r.head(), r.tag);
    r.git(&["checkout", "-q", "main"]);
    assert_eq!(sync(&r.host, &r.root, &SyncOp::PullFrom { remote: "origin".into(), branch: "dup".into() }, SyncOptions::default()), Ok(SyncStep::Done));
    assert_eq!(r.head(), r.remote);
}

#[test]
fn publishing_and_renaming_move_the_branch() {
    let Some(r) = SameName::new("publish") else { return };
    r.git(&["push", "-q", "origin", ":refs/heads/dup"]);
    r.git(&["checkout", "-q", "dup"]);
    assert_eq!(publish_branch(&r.host, &r.root).as_deref(), Ok("origin"));
    assert_eq!(r.at(&r.bare, &["for-each-ref", "--format=%(objectname) %(refname)"]), format!("{} refs/heads/dup", r.local));
    assert_eq!(rename_branch(&r.host, &r.root, "dup", "moved"), Ok(()));
    assert_eq!((r.git(&["rev-parse", "refs/heads/moved"]), r.git(&["rev-parse", "refs/tags/dup"])), (r.local.clone(), r.tag.clone()));
}

/// Names git takes for an option are refused with the same words everywhere.
#[test]
fn a_name_that_starts_with_a_dash_goes_to_no_command() {
    let Some(r) = SameName::new("dash") else { return };
    r.git(&["update-ref", "refs/remotes/origin/-f", "main"]);
    r.git(&["update-ref", "refs/remotes/-f/x", "main"]);
    assert_eq!(branches(&r.host, &r.root).unwrap().1, ["origin/dup"]);
    let refused = [
        rename_branch(&r.host, &r.root, "-f", "x"),
        rename_branch(&r.host, &r.root, "dup", "-f"),
        unmerged_commits(&r.host, &r.root, "-f").map(drop),
        add_worktree(&r.host, &r.root, "x", "-f"),
        merge(&r.host, &r.root, "-f").map(drop),
        rebase(&r.host, &r.root, "-f").map(drop),
        set_upstream(&r.host, &r.root, "-f"),
    ];
    for (n, result) in refused.iter().enumerate() {
        assert!(result.as_ref().is_err_and(|why| why.contains("not a usable")), "{n}: {result:?}");
    }
}

/// `HEAD` can be a file too, and on many disks a folder called `head` is one: git refuses to guess which is meant.
#[test]
fn a_file_called_head_is_not_the_commit() {
    let Some((dir, run)) = repo("same-name-head") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    for (text, message) in [("first\n", "add"), ("a file\n", "fixup! add")] {
        std::fs::write(dir.join("HEAD"), text).unwrap();
        run(&["add", "-A"]).unwrap();
        run(&["commit", "-q", "-m", message]).unwrap();
    }
    std::fs::write(dir.join("HEAD"), "changed\n").unwrap();
    let commits = crate::graph::log(&host, &root, 5, crate::graph::Scope::All);
    let leaving = undoing(&host, &root);
    let patch = changes_patch(&host, &root);
    let tip = run(&["rev-parse", "HEAD", "--"]).unwrap().lines().next().unwrap().to_string();
    let folded = rewrite(&host, &root, &tip, &Rewrite::Autosquash);
    let results = (commits.map(|commits| commits.len()), leaving.map(|leaving| leaving.count), patch.map(|patch| patch.contains("+changed")), folded.map(drop));
    assert_eq!(results, (Ok(3), Ok(1), Ok(true), Ok(())));
}

/// The branch was deleted after the list was shown, and another one is below its name: that one was not picked.
#[test]
fn a_deleted_branch_is_not_the_one_below_its_name() {
    let Some((dir, run)) = repo("same-name-below") else { return };
    run(&["checkout", "-q", "-b", "gone/child"]).unwrap();
    run(&["commit", "-q", "--allow-empty", "-m", "child"]).unwrap();
    run(&["checkout", "-q", "main"]).unwrap();
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    let before = head(&host, &root);
    let merged = merge(&host, &root, "gone");
    assert_eq!(head(&host, &root), before, "{merged:?}");
    assert!(merged.is_err());
}
