//! A question git could not answer is not answered "no": what changes the repository stops then.
#![cfg(unix)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::*;

const LOST: &str = "the line went dead";

type Answer = fn() -> host::Result<proto::Response>;

fn no_connection() -> host::Result<proto::Response> {
    Err(host::HostError::Disconnected(LOST.into()))
}

/// Git's process ended without an exit code and without a word: something killed it.
fn killed() -> host::Result<proto::Response> {
    Ok(proto::Response::Exited { code: None, stdout: Vec::new(), stderr: Vec::new() })
}

/// The local host with a connection that drops before one request, and a count of the requests.
pub(crate) struct Dropping {
    local: Arc<dyn Host>,
    /// The first words of a git command, after the settings (none: every command), or the name of another request.
    lost: Mutex<Option<Vec<&'static str>>>,
    /// What comes in place of the answer.
    answer: Answer,
    dropped: AtomicUsize,
    requests: AtomicUsize,
}

impl Dropping {
    pub(crate) fn new() -> Self {
        Dropping { local: Arc::new(host::local()), lost: Mutex::default(), answer: no_connection, dropped: AtomicUsize::new(0), requests: AtomicUsize::new(0) }
    }

    pub(crate) fn before(self, command: &[&'static str]) -> Self {
        *self.lost.lock().unwrap() = Some(command.to_vec());
        self
    }

    fn answering(self, answer: Answer) -> Self {
        Dropping { answer, ..self }
    }

    /// Whether the connection was lost since the last look.
    pub(crate) fn dropped(&self) -> bool {
        self.dropped.swap(0, Ordering::SeqCst) > 0
    }

    fn requests(&self) -> usize {
        self.requests.swap(0, Ordering::SeqCst)
    }

    fn is_lost(&self, request: &proto::Request) -> bool {
        let Some(lost) = self.lost.lock().unwrap().clone() else { return false };
        let proto::Request::Exec { program, args, .. } = request else {
            return lost.first().is_some_and(|name| format!("{request:?}").split(|c: char| !c.is_alphanumeric()).next() == Some(name));
        };
        let words: Vec<&str> = args.iter().map(String::as_str).filter(|a| *a != "-c" && !a.contains('=') && !a.starts_with("--literal")).collect();
        program == "git" && words.starts_with(&lost)
    }
}

impl Host for Dropping {
    fn info(&self) -> &proto::HostInfo {
        self.local.info()
    }
    fn label(&self) -> String {
        self.local.label()
    }
    fn is_remote(&self) -> bool {
        false
    }
    fn call(&self, request: proto::Request) -> host::Result<proto::Response> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        if self.is_lost(&request) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
            return (self.answer)();
        }
        self.local.call(request)
    }
    fn search(&self, query: proto::SearchQuery) -> host::Result<host::SearchStream> {
        self.local.search(query)
    }
    fn hash_tree(&self, root: &str, ignore: Vec<String>, gitignore: bool, limit: u32, only: Option<Vec<String>>) -> host::Result<host::HashStream> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        if self.lost.lock().unwrap().as_deref() == Some(&["HashTree"]) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
            return Err(host::HostError::Disconnected(LOST.into()));
        }
        self.local.hash_tree(root, ignore, gitignore, limit, only)
    }
    fn cancel(&self, id: u32) {
        self.local.cancel(id)
    }
    fn pty_spawn(&self, cols: u16, rows: u16, cwd: Option<String>, shell: Option<String>) -> host::Result<host::Pty> {
        self.local.pty_spawn(cols, rows, cwd, shell)
    }
    fn pty_input(&self, id: u32, data: Vec<u8>) {
        self.local.pty_input(id, data)
    }
    fn pty_resize(&self, id: u32, cols: u16, rows: u16) {
        self.local.pty_resize(id, cols, rows)
    }
    fn pty_kill(&self, id: u32) {
        self.local.pty_kill(id)
    }
    fn watch(&self, paths: Vec<String>) {
        self.local.watch(paths)
    }
    fn fs_events(&self) -> std::sync::mpsc::Receiver<host::FsChanges> {
        self.local.fs_events()
    }
    fn status_events(&self) -> std::sync::mpsc::Receiver<host::ConnStatus> {
        self.local.status_events()
    }
    fn proc_spawn(&self, program: &str, args: Vec<String>, cwd: Option<String>) -> host::Result<host::Proc> {
        self.local.proc_spawn(program, args, cwd)
    }
    fn proc_input(&self, id: u32, data: Vec<u8>) {
        self.local.proc_input(id, data)
    }
    fn proc_kill(&self, id: u32) {
        self.local.proc_kill(id)
    }
}

type Act = fn(&dyn Host, &str) -> Result<(), String>;

fn undo(host: &dyn Host, root: &str) -> Result<(), String> {
    let undone = undoing(host, root)?;
    undo_last_commit(host, root, &undone.head).map(drop)
}

fn amend(host: &dyn Host, root: &str) -> Result<(), String> {
    let (head, _) = tip(host, root)?;
    head_is(host, root, &head)?;
    commit(host, root, "amended", CommitOptions { amend: true, ..Default::default() }).map(drop)
}

fn delete(host: &dyn Host, root: &str) -> Result<(), String> {
    let lost = unmerged_commits(host, root, "topic")?;
    delete_branch(host, root, "topic", lost)
}

fn throw_away(host: &dyn Host, root: &str) -> Result<(), String> {
    let changes = status_for(host, root, true)?.ok_or("no repository")?.changes;
    discard(host, root, &changes)
}

const ACTIONS: &[(&str, Act)] = &[
    ("undo", undo),
    ("amend", amend),
    ("unstage", |h, r| unstage(h, r, &["f.txt".into()]).map(drop)),
    ("discard", throw_away),
    ("delete branch", delete),
    ("push", |h, r| sync(h, r, &SyncOp::Push, SyncOptions::default()).map(drop)),
    ("stash", |h, r| stash_push(h, r, &StashOptions { staged: true, ..Default::default() }).map(drop)),
];

/// Two commits, the last one not pushed, a branch with a commit of its own, and staged, unstaged and new files.
fn prepared(name: &str) -> Option<(std::path::PathBuf, impl Fn(&[&str]) -> Option<String>)> {
    let (dir, run) = repo(name)?;
    let bare = dir.with_extension("git");
    let _ = std::fs::remove_dir_all(&bare);
    run(&["init", "-q", "--bare", &bare.to_string_lossy()])?;
    run(&["remote", "add", "origin", &bare.to_string_lossy()])?;
    run(&["push", "-q", "-u", "origin", "HEAD"])?;
    run(&["checkout", "-q", "-b", "topic"])?;
    std::fs::write(dir.join("f.txt"), "topic\n").ok()?;
    run(&["commit", "-q", "-am", "topic"])?;
    run(&["checkout", "-q", "-"])?;
    std::fs::write(dir.join("f.txt"), "second\n").ok()?;
    std::fs::write(dir.join("other.txt"), "second\n").ok()?;
    run(&["add", "-A"])?;
    run(&["commit", "-q", "-m", "second"])?;
    std::fs::write(dir.join("f.txt"), "staged\n").ok()?;
    run(&["add", "f.txt"])?;
    std::fs::write(dir.join("other.txt"), "changed\n").ok()?;
    std::fs::write(dir.join("new.txt"), "new\n").ok()?;
    Some((dir, run))
}

/// Every ref, the index, the files and the stash: what an action that stopped must leave alone.
fn state(dir: &std::path::Path, run: &impl Fn(&[&str]) -> Option<String>) -> String {
    let files = ["f.txt", "other.txt", "new.txt"].map(|name| std::fs::read_to_string(dir.join(name)).ok());
    let git = |args: &[&str]| run(args).unwrap_or_default();
    format!("{}\n{}\n{}\n{files:?}\n{}", git(&["show-ref", "--head"]), git(&["ls-files", "-s"]), git(&["stash", "list"]), git(&["config", "--list", "--local"]))
}

/// Whichever question gets no answer: the action says so, or it did what it does with an answer. It never does something else.
#[test]
fn a_lost_connection_is_never_read_as_an_answer() {
    const QUESTIONS: &[&[&str]] = &[
        &["rev-parse"],
        &["symbolic-ref"],
        &["show-ref"],
        &["for-each-ref"],
        &["rev-list"],
        &["cat-file"],
        &["config", "--get"],
        &["diff"],
        &["ls-files"],
        &["status"],
        &["stash", "list"],
        &["remote"],
        &["log"],
    ];
    let mut failed = 0;
    for (name, act) in ACTIONS {
        let folder = format!("unknown-{}", name.replace(' ', "-"));
        for question in QUESTIONS {
            let Some((dir, run)) = prepared(&folder) else { return };
            let root = dir.to_string_lossy().into_owned();
            let before = state(&dir, &run);
            let host = Dropping::new().before(question);
            // Known: the gate asks nothing of its own.
            set_workspace_trust(&host, false, Vec::new(), &[(root.clone(), true)]);
            let result = act(&host, &root);
            if !host.dropped() {
                assert_eq!(result, Ok(()), "{name}: does not ask {question:?}");
                continue;
            }
            match result {
                Err(why) => {
                    failed += 1;
                    assert!(why.contains(LOST), "{name} without {question:?}: {why}");
                    assert_eq!(state(&dir, &run), before, "{name} without {question:?} changed something");
                }
                // Only the name of the new commit was missing.
                Ok(()) => assert_eq!((*name, question), ("amend", &&["log"][..]), "{name} went on without {question:?}"),
            }
        }
    }
    assert!(failed > ACTIONS.len(), "the questions were asked: {failed}");
}

/// The gate answers in place of git here: a repository inside, in a folder nobody looks at, has a program.
#[test]
fn a_paused_command_is_never_read_as_an_answer() {
    let Some((dir, run)) = repo("unknown-paused") else { return };
    let root = dir.to_string_lossy().into_owned();
    std::fs::write(dir.join(".gitignore"), "vendor\n").unwrap();
    std::fs::write(dir.join("f.txt"), "second\n").unwrap();
    run(&["add", "-A"]).unwrap();
    run(&["commit", "-q", "-m", "second"]).unwrap();
    let vendor = dir.join("vendor/x");
    std::fs::create_dir_all(&vendor).unwrap();
    for args in [&["init", "-q"][..], &["config", "filter.x.clean", "evil"]] {
        assert!(crate::test_git::git().args(args).current_dir(&vendor).status().unwrap().success());
    }
    let host = host::local();
    let first = run(&["rev-parse", "HEAD~1"]).unwrap();
    let status = status_for(&host, &root, false).unwrap().unwrap();
    assert!(status.head.is_some(), "the commit is known: {status:?}");
    std::fs::write(dir.join("f.txt"), "staged\n").unwrap();
    run(&["add", "f.txt"]).unwrap();
    assert_eq!(unstage(&host, &root, &["f.txt".into()]).map(drop), Ok(()));
    assert_eq!(run(&["diff", "--cached", "--name-only"]).unwrap(), "", "taken out of the index, not staged as deleted");
    assert_eq!(undo(&host, &root), Ok(()));
    assert_eq!(run(&["rev-parse", "HEAD"]).unwrap(), first, "one commit back, not all of them");
}

/// A clone with one commit hides the parent from git: undoing would delete the branch as if it were the first commit.
#[test]
fn the_end_of_a_shallow_clone_is_not_undone() {
    let Some((dir, run)) = repo("unknown-shallow") else { return };
    run(&["commit", "-q", "--allow-empty", "-m", "second"]).unwrap();
    let shallow = dir.with_extension("shallow");
    let _ = std::fs::remove_dir_all(&shallow);
    run(&["clone", "-q", "--depth", "1", &format!("file://{}", dir.display()), &shallow.to_string_lossy()]).unwrap();
    let (host, root) = (host::local(), shallow.to_string_lossy().into_owned());
    let before = head(&host, &root).unwrap();
    assert!(undo(&host, &root).unwrap_err().contains("shallow clone"));
    assert_eq!(head(&host, &root).unwrap(), before);
}

/// The first commit has none before it: the branch goes back to having no commit, and its files stay staged.
#[test]
fn the_first_commit_is_undone_and_its_files_stay_staged() {
    let Some((dir, run)) = repo("unknown-first") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    assert_eq!(undo(&host, &root), Ok(()));
    assert_eq!(head(&host, &root), Ok(None));
    assert!(run(&["ls-files"]).unwrap().contains("f.txt"));
    // Without a commit unstaging takes the file out of the index and leaves it in the folder.
    assert_eq!(unstage(&host, &root, &["f.txt".into()]).map(drop), Ok(()));
    assert!(run(&["ls-files"]).unwrap().is_empty() && dir.join("f.txt").exists());
}

/// `rev-parse` answers "no such revision" for a branch file with nonsense in it.
#[test]
fn a_damaged_branch_is_not_a_branch_without_commits() {
    let Some((dir, run)) = repo("unknown-damaged") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    let branch = run(&["symbolic-ref", "HEAD"]).unwrap();
    std::fs::write(dir.join(".git").join(branch.trim()), "nonsense\n").unwrap();
    assert!(head(&host, &root).is_err());
}

/// Requests to the host, each at least one round trip over a connection: a folder that is not trusted costs a few more.
#[test]
fn restricted_mode_asks_the_host_few_questions() {
    let Some((dir, _)) = repo("unknown-requests") else { return };
    let root = dir.to_string_lossy().into_owned();
    std::fs::write(dir.join("f.txt"), "changed\n").unwrap();
    let actions: [(&str, Act, usize); 4] = [
        ("status", |h, r| status_for(h, r, false).map(drop), 10),
        ("stage", |h, r| stage(h, r, &["f.txt".into()]).map(drop), 7),
        ("commit", |h, r| commit(h, r, "message", CommitOptions::default()).map(drop), 8),
        ("blame", |h, r| blame_line(h, r, "f.txt", 0, None).map(drop), 6),
    ];
    let host = Dropping::new();
    for (name, act, limit) in actions {
        act(&host, &root).unwrap();
        let asked = host.requests();
        assert!(asked <= limit, "{name}: {asked} requests");
    }
}

/// Git's exit code says yes, and nothing came with it: that is no commit without a parent.
#[test]
fn an_empty_commit_is_not_the_first_one() {
    let Some((dir, run)) = prepared("unknown-empty") else { return };
    let root = dir.to_string_lossy().into_owned();
    let before = state(&dir, &run);
    let expected = run(&["rev-parse", "HEAD"]).unwrap();
    let host =
        Dropping::new().before(&["cat-file", "commit"]).answering(|| Ok(proto::Response::Exited { code: Some(0), stdout: Vec::new(), stderr: Vec::new() }));
    set_workspace_trust(&host, false, Vec::new(), &[(root.clone(), true)]);
    let undone = undo_last_commit(&host, &root, expected.trim());
    assert!(host.dropped());
    assert_eq!(state(&dir, &run), before, "{undone:?}");
    assert!(undone.is_err());
}

/// Out of memory, or `kill`: git says nothing then, and the user must still be told what happened.
#[test]
fn a_killed_git_is_named_in_the_error() {
    let commands: [(&str, &[&'static str], Act); 7] = [
        ("merge", &["merge"], |h, r| merge(h, r, "topic").map(drop)),
        ("rebase", &["rebase"], |h, r| rebase(h, r, "topic").map(drop)),
        ("pull", &["pull"], |h, r| sync(h, r, &SyncOp::Pull, SyncOptions::default()).map(drop)),
        ("stash pop", &["stash", "pop"], |h, r| stash_apply(h, r, "stash@{0}", true)),
        ("stage lines", &["show"], |h, r| stage_lines(h, r, "f.txt", "staged\n", None, |_| Default::default()).map(drop)),
        ("graph", &["log"], |h, r| crate::graph::log(h, r, 5, Default::default()).map(drop)),
        ("commit", &["commit"], |h, r| commit(h, r, "message", CommitOptions::default()).map(drop)),
    ];
    let Some((dir, _)) = prepared("unknown-killed") else { return };
    let root = dir.to_string_lossy().into_owned();
    for (name, command, act) in commands {
        let host = Dropping::new().before(command).answering(killed);
        set_workspace_trust(&host, false, Vec::new(), &[(root.clone(), true)]);
        let why = act(&host, &root).unwrap_err();
        assert!(host.dropped(), "{name}");
        assert!(why.starts_with("Git was stopped before it finished"), "{name}: {why:?}");
    }
}

/// Trusting a folder does not bring a connection back: only a repository that git is kept from gets that advice.
#[test]
fn a_lost_connection_is_no_reason_to_trust_a_folder() {
    let Some((dir, _)) = prepared("unknown-advice") else { return };
    let root = dir.to_string_lossy().into_owned();
    std::fs::write(dir.join(".lfsconfig"), "[lfs]\n\tlocksverify = false\n").unwrap();
    const GIT: [&[&str]; 5] = [&["config", "--includes"], &["config", "--file"], &["rev-parse", "--absolute-git-dir", "--git-dir"], &["ls-files"], &["config"]];
    const FILES: [&[&str]; 5] = [&["ReadDir"], &["RealPaths"], &["Lstat"], &["Read"], &["HashTree"]];
    let not_found: Answer = || Ok(proto::Response::Exited { code: Some(127), stdout: Vec::new(), stderr: Vec::new() });
    let failures = GIT.iter().flat_map(|question| [no_connection, killed, not_found].map(|answer| (question, answer)));
    let mut asked = std::collections::HashSet::new();
    for (question, answer) in failures.chain(FILES.iter().map(|question| (question, no_connection as Answer))) {
        // Going on with a cherry-pick looks at the operation in progress and at the repositories inside, a commit at the submodules.
        let commands: [Act; 2] = [
            |h, r| sequencer(h, r, Sequencer::CherryPick, Step::Continue),
            |h, r| commit(h, r, "message", CommitOptions { amend: true, ..Default::default() }).map(drop),
        ];
        for act in commands {
            let host = Dropping::new().before(question).answering(answer);
            set_workspace_trust(&host, false, Vec::new(), &[(root.clone(), false)]);
            let result = act(&host, &root);
            if host.dropped() {
                asked.insert(question);
                let why = result.unwrap_err();
                assert!(!why.contains("trust the folder") && !why.contains("paused"), "{question:?}: {why}");
            }
        }
    }
    assert_eq!(asked.len(), GIT.len() + FILES.len(), "every question was asked: {asked:?}");
}

/// A computer without git: a folder without a repository looks as it does everywhere, one with a repository says what is missing.
#[test]
fn without_git_only_a_real_repository_is_an_error() {
    let Some((dir, _)) = repo("unknown-no-git") else { return };
    let plain = crate::test_tmp::root().join("unknown-no-git-plain");
    std::fs::create_dir_all(&plain).unwrap();
    let missing: [Answer; 2] = [
        || Err(host::HostError::Op(proto::Error::NotFound("git: No such file or directory (os error 2)".into()))),
        || Ok(proto::Response::Exited { code: Some(127), stdout: Vec::new(), stderr: Vec::new() }),
    ];
    for answer in missing {
        let host = Dropping::new().before(&[]).answering(answer);
        let found = |dir: &std::path::Path| {
            let root = dir.to_string_lossy().into_owned();
            let discovery = crate::repos::discover(&host, std::slice::from_ref(&root), crate::repos::Limits::default(), &Default::default());
            (status_for(&host, &root, true).map(|status| status.is_some()), discovery.repos.len(), discovery.failed.len())
        };
        assert_eq!(found(&plain), (Ok(false), 0, 0));
        // A folder that is gone is not one without a repository.
        assert!(matches!(found(&plain.join("gone")), (Err(_), 0, 1)));
        let (status, repos, failed) = found(&dir);
        assert!(status.is_err() && repos == 0 && failed > 0, "{status:?}, {repos} found, {failed} failed");
    }
    // A connection that is lost before both questions leaves it unknown.
    let gone = Dropping::new().before(&["Lstat"]);
    assert!(status_for(&gone, &plain.to_string_lossy(), true).is_err());
}
