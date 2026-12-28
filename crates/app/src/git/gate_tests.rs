//! Restricted Mode: no git command of the app runs a program the repository names.
#![cfg(unix)]

use super::*;

/// A program that leaves a marker beside the repository and passes its input on.
struct Program {
    marker: std::path::PathBuf,
    path: String,
}

impl Program {
    fn new(dir: &std::path::Path, name: &str) -> Self {
        let marker = dir.with_extension(format!("{name}-ran"));
        let _ = std::fs::remove_file(&marker);
        let script = dir.with_extension(format!("{name}.sh"));
        std::fs::write(&script, format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display())).unwrap();
        crate::test_files::make_executable(&script);
        Program { marker, path: script.to_string_lossy().into_owned() }
    }

    /// Whether it ran since the last look.
    fn ran(&self) -> bool {
        std::fs::remove_file(&self.marker).is_ok()
    }
}

/// Make the index look out of date, as in a folder that was just extracted or copied: git then reads the files again.
fn make_stale(file: &std::path::Path) {
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options().write(true).open(file).unwrap().set_modified(later).unwrap();
}

type Command = (&'static str, fn(&dyn Host, &str));

/// What the app runs by itself or on a click in Source Control, the editor and the Timeline.
const COMMANDS: &[Command] = &[
    ("status", |h, r| drop(status_for(h, r, false))),
    ("one file's status", |h, r| drop(path_status(h, r, "f.txt"))),
    ("blame", |h, r| drop(blame_line(h, r, "f.txt", 0, None))),
    ("blame of unsaved text", |h, r| drop(blame_line(h, r, "f.txt", 0, Some("x\n".into())))),
    ("file history", |h, r| drop(file_log(h, r, "f.txt", 5))),
    ("graph", |h, r| drop(crate::graph::log(h, r, 5, Default::default()))),
    ("show", |h, r| drop(show(h, r, "", "f.txt"))),
    ("changes patch", |h, r| drop(changes_patch(h, r))),
    ("stage", |h, r| drop(stage(h, r, &["f.txt".into()]))),
    ("unstage", |h, r| drop(unstage(h, r, &["f.txt".into()]))),
    ("commit", |h, r| drop(commit(h, r, "message", CommitOptions { all: true, ..Default::default() }))),
    ("stash", |h, r| drop(stash(h, r, false))),
    ("stash pop", |h, r| drop(stash_apply(h, r, "stash@{0}", true))),
    ("checkout", |h, r| drop(create_branch_from(h, r, "other", "HEAD"))),
];

/// Runs every command after a change to `f.txt`, and names those that ran the program.
fn that_run(program: &Program, host: &dyn Host, dir: &std::path::Path, root: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    for (n, (name, run)) in COMMANDS.iter().enumerate() {
        std::fs::write(dir.join("f.txt"), format!("change {n}\n")).unwrap();
        make_stale(&dir.join("f.txt"));
        run(host, root);
        if program.ran() {
            found.push(*name);
        }
    }
    found
}

#[test]
fn no_command_runs_the_fsmonitor_program_of_an_untrusted_repository() {
    let Some((dir, run)) = repo("gate-fsmonitor") else { return };
    let program = Program::new(&dir, "fsmonitor");
    run(&["config", "core.fsmonitor", &program.path]).unwrap();
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    assert!(status_for(&host, &root, false).unwrap().is_some(), "git itself still works");
    assert_eq!(that_run(&program, &host, &dir, &root), Vec::<&str>::new());
    // Trusted: as in a terminal (this also proves that the program would have been noticed).
    assert!(status_for(&host, &root, true).unwrap().is_some());
    std::fs::write(dir.join("f.txt"), "trusted\n").unwrap();
    stage(&host, &root, &["f.txt".into()]).unwrap();
    assert!(program.ran(), "a trusted folder keeps its file system monitor");
}

#[test]
fn no_command_runs_a_hook_of_an_untrusted_repository() {
    let Some((dir, run)) = repo("gate-hooks") else { return };
    let program = Program::new(&dir, "hook");
    for hook in ["post-index-change", "pre-commit", "post-checkout", "reference-transaction"] {
        std::fs::copy(&program.path, dir.join(".git/hooks").join(hook)).unwrap();
    }
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    assert!(status_for(&host, &root, false).unwrap().is_some());
    program.ran();
    assert_eq!(that_run(&program, &host, &dir, &root), Vec::<&str>::new());
    assert!(run(&["log", "--format=%s", "-1"]).unwrap().starts_with("message"), "committing still works");
    assert!(status_for(&host, &root, true).unwrap().is_some());
    std::fs::write(dir.join("f.txt"), "trusted\n").unwrap();
    commit(&host, &root, "trusted", CommitOptions { all: true, ..Default::default() }).unwrap();
    assert!(program.ran(), "a trusted folder keeps its hooks");
}

/// Programs that git would start from a setting: such a repository gets no git at all, and the message names the setting.
#[test]
fn settings_that_name_a_program_pause_git_in_an_untrusted_folder() {
    let Some((dir, run)) = repo("gate-settings") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    for setting in [
        "gpg.ssh.defaultkeycommand",
        "gc.recentobjectshook",
        "hook.lint.command",
        "core.alternaterefscommand",
        "remote.origin.uploadpack",
        "remote.origin.receivepack",
        "trailer.sign.command",
        "trailer.sign.cmd",
        "filter.x.clean",
    ] {
        run(&["config", setting, "true"]).unwrap();
        let status = status_for(&host, &root, false).expect_err(setting);
        assert!(status.contains(setting), "{setting}: {status}");
        let other = file_log(&host, &root, "f.txt", 1).expect_err("every other command too");
        assert_eq!(other, status);
        run(&["config", "--unset", setting]).unwrap();
        assert!(status_for(&host, &root, false).unwrap().is_some(), "{setting} is gone");
    }
}

/// A folder copied in the middle of a rebase can bring commands to run with it.
#[test]
fn continuing_a_rebase_of_an_untrusted_repository_does_not_run_its_commands() {
    let Some((dir, run)) = repo("gate-rebase") else { return };
    let program = Program::new(&dir, "rebase");
    for n in ["one", "two"] {
        std::fs::write(dir.join("f.txt"), n).unwrap();
        run(&["commit", "-q", "-am", n]).unwrap();
    }
    // `break` stops it, as a conflict would.
    let list = format!("sh -c 'printf \"break\\nexec {} </dev/null\\n\" > \"$1\"' -", program.path);
    run(&["-c", &format!("sequence.editor={list}"), "rebase", "-q", "-i", "HEAD~1"]).unwrap();
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    assert!(rebase_in_progress(&host, &root), "the fixture stops in the middle");
    assert!(status_for(&host, &root, false).unwrap().is_some());
    assert!(rebase_continue(&host, &root).unwrap_err().contains("git-rebase-todo"));
    assert!(!program.ran());
    assert!(status_for(&host, &root, true).unwrap().is_some());
    let _ = rebase_continue(&host, &root);
    assert!(program.ran(), "trusted: as in a terminal");
}

/// The closest folder around the command decides; commands also run at the top of a repository whose subfolder is open.
#[test]
fn trust_follows_the_closest_folder_and_its_repository() {
    let Some((dir, _)) = repo("gate-closest") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    let at = |rest: &str| format!("{root}{rest}");
    for sub in ["a/deep", "b"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    status_for(&host, &at("/b"), false).unwrap();
    assert!(!gate::is_trusted(&host, &root) && !gate::is_trusted(&host, &at("/a")), "the repository around an untrusted folder");
    status_for(&host, &at("/a"), true).unwrap();
    assert!(gate::is_trusted(&host, &at("/a/deep")) && gate::is_trusted(&host, &root));
    assert!(!gate::is_trusted(&host, &at("/b")));
    status_for(&host, &at("/a/deep"), true).unwrap();
    trust_withdrawn(&at("/a"));
    assert!(!gate::is_trusted(&host, &at("/a/deep")) && !gate::is_trusted(&host, &root), "no longer trusted, with what is below");
}

/// Git looks into the submodules of a repository, each with settings of its own.
#[test]
fn reading_an_untrusted_repository_does_not_run_the_programs_of_its_submodules() {
    let Some((dir, run)) = repo("gate-submodule") else { return };
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let in_sub = |args: &[&str]| assert!(crate::test_git::git().args(args).current_dir(&sub).output().unwrap().status.success(), "git {args:?}");
    in_sub(&["init", "-q"]);
    std::fs::write(sub.join(".gitattributes"), "* filter=x\n").unwrap();
    std::fs::write(sub.join("s.txt"), "sub\n").unwrap();
    in_sub(&["add", "-A"]);
    in_sub(&["commit", "-q", "-m", "sub"]);
    // The repository itself asks for its submodules to be looked at, whatever the default is.
    std::fs::write(dir.join(".gitmodules"), "[submodule \"sub\"]\n\tpath = sub\n\turl = ./sub\n\tignore = none\n").unwrap();
    run(&["add", "-A"]).unwrap();
    run(&["commit", "-q", "-m", "with a submodule"]).unwrap();
    let program = Program::new(&dir, "sub-filter");
    in_sub(&["config", "filter.x.clean", &program.path]);
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    let read = |trusted: bool| {
        make_stale(&sub.join("s.txt"));
        assert!(status_for(&host, &root, trusted).unwrap().is_some());
        let status = program.ran();
        make_stale(&sub.join("s.txt"));
        changes_patch(&host, &root).unwrap();
        (status, program.ran())
    };
    assert_eq!(read(false), (false, false), "untrusted");
    assert_eq!(read(true), (true, true), "trusted: as in a terminal");
}

/// Runs `args` in `dir` as the attacker who prepared it.
fn prepare(dir: &std::path::Path, args: &[&str]) {
    let out = crate::test_git::git().args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// The name between the section and the last part is the repository's to choose: nothing, or bytes that are no text.
#[test]
fn a_filter_without_a_readable_name_does_not_run() {
    for (n, name) in [&b""[..], b"\xff\xfe"].into_iter().enumerate() {
        let fixture = format!("gate-filter-name-{n}");
        let Some((dir, _)) = repo(&fixture) else { return };
        let program = Program::new(&dir, "filter");
        let mut config = std::fs::read(dir.join(".git/config")).unwrap();
        config.extend([b"[filter \"", name, b"\"]\n\tclean = ", program.path.as_bytes(), b"\n"].concat());
        std::fs::write(dir.join(".git/config"), config).unwrap();
        std::fs::write(dir.join(".gitattributes"), [b"f.txt filter=", name, b"\n"].concat()).unwrap();
        let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
        assert_eq!(that_run(&program, &host, &dir, &root), Vec::<&str>::new(), "name {n}");
        assert!(status_for(&host, &root, false).is_err(), "name {n}");
        status_for(&host, &root, true).unwrap();
        stage(&host, &root, &["f.txt".into()]).unwrap();
        assert!(program.ran(), "name {n}: trusted, as in a terminal");
    }
}

/// An untrusted repository that has the repository `inside` it, which names `program` as a filter.
fn put_inside(dir: &std::path::Path, inside: &str, program: &Program) {
    let sub = dir.join(inside);
    std::fs::create_dir_all(&sub).unwrap();
    prepare(&sub, &["init", "-q"]);
    std::fs::write(sub.join(".gitattributes"), "* filter=x\n").unwrap();
    std::fs::write(sub.join("s.txt"), "sub\n").unwrap();
    prepare(&sub, &["add", "-A"]);
    prepare(&sub, &["commit", "-q", "-m", "sub"]);
    prepare(&sub, &["config", "filter.x.clean", &program.path]);
}

/// Every command that can look at the files of a submodule leaves them, or does not run: a submodule, one inside a submodule,
/// and a repository that only another branch has as a submodule.
#[test]
fn no_command_runs_the_programs_of_a_repository_inside_an_untrusted_one() {
    let changing: &[Command] = &[
        ("add all", |h, r| drop(git_ok(h, r, &["add", "-A"]))),
        ("add tracked", |h, r| drop(git_ok(h, r, &["add", "-u"]))),
        ("stage the submodule", |h, r| drop(stage(h, r, &["sub".into()]))),
        ("switch", |h, r| drop(git_ok(h, r, &["switch", "other"]))),
        ("cherry-pick", |h, r| drop(git_ok(h, r, &["cherry-pick", "other"]))),
        ("merge", |h, r| drop(git_ok(h, r, &["-c", "merge.autostash=true", "merge", "--no-edit", "other"]))),
        ("rebase", |h, r| drop(git_ok(h, r, &["-c", "rebase.autostash=true", "rebase", "other"]))),
        ("reset", |h, r| drop(git_ok(h, r, &["reset", "--hard"]))),
    ];
    for shape in ["submodule", "nested", "of another branch"] {
        let name = format!("gate-inside-{}", shape.replace(' ', "-"));
        let Some((dir, run)) = repo(&name) else { return };
        let program = Program::new(&dir, "sub-filter");
        put_inside(&dir, "sub", &program);
        let stale = if shape == "nested" {
            prepare(&dir.join("sub"), &["config", "--unset", "filter.x.clean"]);
            put_inside(&dir, "sub/deep", &program);
            prepare(&dir.join("sub"), &["add", "deep"]);
            prepare(&dir.join("sub"), &["commit", "-q", "-m", "deep"]);
            dir.join("sub/deep/s.txt")
        } else {
            dir.join("sub/s.txt")
        };
        run(&["checkout", "-q", "-b", "other"]).unwrap();
        std::fs::write(dir.join(".gitmodules"), "[submodule \"sub\"]\n\tpath = sub\n\turl = ./sub\n\tignore = none\n").unwrap();
        run(&["add", ".gitmodules", "sub"]).unwrap();
        run(&["commit", "-q", "-m", "with a submodule"]).unwrap();
        if shape == "of another branch" {
            run(&["checkout", "-q", "-"]).unwrap();
        }
        let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
        status_for(&host, &root, false).unwrap();
        program.ran();
        for (name, run) in COMMANDS.iter().chain(changing) {
            std::fs::write(dir.join("f.txt"), format!("before {name}\n")).unwrap();
            make_stale(&stale);
            run(&host, &root);
            assert!(!program.ran(), "{shape}: {name}");
        }
    }
}

/// A push to a path runs the hooks of the repository there, and that can be one the folder brings along.
#[test]
fn an_untrusted_repository_reaches_no_repository_on_the_disk() {
    let Some((dir, run)) = repo("gate-transport") else { return };
    let program = Program::new(&dir, "receive");
    let evil = dir.join("evil.git");
    prepare(&dir, &["init", "-q", "--bare", "evil.git"]);
    std::fs::copy(&program.path, evil.join("hooks/post-receive")).unwrap();
    let branch = run(&["symbolic-ref", "--short", "HEAD"]).unwrap().trim().to_string();
    let path = evil.to_string_lossy().into_owned();
    let marker = program.marker.to_string_lossy().into_owned();
    let file = format!("file://{path}");
    let ext = format!("ext::touch {marker}");
    let instead = |kind: &str| (format!("url.{path}.{kind}"), "https://example.invalid/x".to_string());
    let set = |name: &str, value: &str| (name.to_string(), value.to_string());
    let origin = set("remote.origin.url", "https://example.invalid/x");
    let cases = [
        vec![set("remote.origin.url", "./evil.git")],
        vec![set("remote.origin.url", &path)],
        vec![set("remote.origin.url", &file)],
        vec![set("remote.origin.url", &ext)],
        vec![origin.clone(), instead("insteadOf")],
        vec![origin.clone(), instead("pushInsteadOf")],
        vec![origin.clone(), set("remote.origin.pushurl", "./evil.git")],
        vec![origin.clone(), set("remote.pushDefault", "./evil.git")],
        vec![origin.clone(), set(&format!("branch.{branch}.remote"), "./evil.git"), set(&format!("branch.{branch}.merge"), &format!("refs/heads/{branch}"))],
        vec![origin, set(&format!("branch.{branch}.pushRemote"), "./evil.git")],
    ];
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    for case in &cases {
        for allowed in ["protocol.allow", "protocol.file.allow", "protocol.ext.allow"] {
            run(&["config", allowed, "always"]).unwrap();
        }
        for (name, value) in case {
            run(&["config", name, value]).unwrap();
        }
        assert!(status_for(&host, &root, false).unwrap().is_some(), "{case:?}");
        // Named and not named: both ways lead through the settings above. An address that does not exist fails at once.
        for args in
            [&["push", "origin", "HEAD:refs/heads/new"][..], &["push", "-u", "origin", "HEAD"], &["push"], &["fetch", "origin"], &["ls-remote", "origin"]]
        {
            let _ = git_ok(&host, &root, args);
            assert!(!program.ran(), "{case:?}: {args:?}");
        }
        assert!(!evil.join("refs/heads/new").exists(), "{case:?}: nothing arrived");
        for (name, _) in case {
            run(&["config", "--unset", name]).unwrap();
        }
    }
    assert!(status_for(&host, &root, true).unwrap().is_some());
    run(&["config", "remote.origin.url", "./evil.git"]).unwrap();
    git_ok(&host, &root, &["push", "origin", "HEAD:refs/heads/new"]).unwrap();
    assert!(program.ran(), "trusted: as in a terminal");
}

/// What a half-done operation brings along is judged like the settings, and what cannot be read is not run.
#[test]
fn an_operation_that_cannot_be_judged_does_not_go_on() {
    let Some((dir, run)) = repo("gate-operation") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    std::fs::create_dir_all(dir.join(".git/rebase-merge")).unwrap();
    std::fs::create_dir_all(dir.join(".git/sequencer")).unwrap();
    assert!(status_for(&host, &root, false).unwrap().is_some());
    let paused = |what: &str| {
        let refused = |args: &[&str]| git_ok(&host, &root, args).unwrap_err().contains(what);
        refused(&["rebase", "--continue"]) && refused(&["cherry-pick", "--continue"])
    };
    // Longer than the host reads: the command is past the end of what is seen.
    let todo = dir.join(".git/rebase-merge/git-rebase-todo");
    let mut long = vec![b'#'; 33 * 1024 * 1024];
    long.extend(b"\nexec true\n");
    std::fs::write(&todo, long).unwrap();
    assert!(paused("git-rebase-todo"));
    std::fs::write(&todo, "pick 1\n\t x\ttrue\n").unwrap();
    assert!(paused("git-rebase-todo"));
    std::fs::remove_file(&todo).unwrap();
    // git runs `git merge-<strategy>`, and the name can lead back into the repository.
    let strategy = dir.join(".git/rebase-merge/strategy");
    std::fs::write(&strategy, "../../evil\n").unwrap();
    assert!(paused("strategy"));
    std::fs::write(&strategy, "ort\n").unwrap();
    assert!(!paused("strategy"));
    std::fs::write(dir.join(".git/sequencer/opts"), "[options]\n\tstrategy = ../../evil\n").unwrap();
    assert!(paused("sequencer/opts"));
    drop(run);
}

/// Git LFS, set up for all of the user's repositories, reads more settings from the repository.
#[test]
fn programs_for_git_lfs_pause_git_in_an_untrusted_folder() {
    let Some((dir, run)) = repo("gate-lfs") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    for name in ["lfs.extension.x.clean", "lfs.extension.x.smudge", "lfs.customtransfer.x.path", "lfs.standalonetransferagent"] {
        run(&["config", name, "true"]).unwrap();
        assert!(status_for(&host, &root, false).expect_err(name).contains(name));
        run(&["config", "--unset", name]).unwrap();
        run(&["config", "--file", ".lfsconfig", name, "true"]).unwrap();
        assert!(status_for(&host, &root, false).expect_err(name).contains(&format!(".lfsconfig: {name}")));
        std::fs::remove_file(dir.join(".lfsconfig")).unwrap();
    }
    run(&["config", "--file", ".lfsconfig", "lfs.url", "https://example.invalid/lfs"]).unwrap();
    assert!(status_for(&host, &root, false).unwrap().is_some(), "an address is no program");
    std::fs::write(dir.join(".lfsconfig"), "[broken\n").unwrap();
    assert!(status_for(&host, &root, false).is_err());
}

/// What the user decided counts, not whether a status ran in the folder before.
#[test]
fn trust_reaches_worktrees_and_folders_that_are_not_open() {
    let (Some((dir, run)), Some((other, _))) = (repo("gate-worktree"), repo("gate-recorded")) else { return };
    let (linked, foreign) = (dir.with_extension("linked"), dir.with_extension("foreign"));
    let _ = std::fs::remove_dir_all(&linked);
    let at = |path: &std::path::Path| path.to_string_lossy().into_owned();
    run(&["worktree", "add", "-q", "-b", "linked", &at(&linked)]).unwrap();
    run(&["config", "filter.x.clean", "cat"]).unwrap();
    let host = host::local();
    gate::AS_IN_THE_APP.set(true);
    let works = |path: &std::path::Path| git_ok(&host, &at(path), &["status", "--porcelain"]).is_ok();
    assert!(!works(&linked) && !works(&dir), "nothing is known yet");
    status_for(&host, &at(&dir), true).unwrap();
    assert!(works(&linked), "the worktree of a trusted repository");
    assert!(status_for(&host, &at(&dir), false).is_err());
    assert!(!works(&linked), "the worktree of an untrusted one");
    // A folder that only says it belongs to the trusted repository has settings of its own.
    status_for(&host, &at(&dir), true).unwrap();
    std::fs::create_dir_all(foreign.join("git/worktrees/x")).unwrap();
    std::fs::write(foreign.join("git/worktrees/x/commondir"), at(&dir.join(".git"))).unwrap();
    std::fs::write(foreign.join("git/worktrees/x/HEAD"), "ref: refs/heads/linked\n").unwrap();
    std::fs::write(foreign.join(".git"), "gitdir: git/worktrees/x\n").unwrap();
    assert!(!gate::is_trusted(&host, &at(&foreign)));
    assert!(!gate::is_trusted(&host, &at(&other)));
    set_workspace_trust(&host, false, vec![at(&other)], &[]);
    let recorded = gate::is_trusted(&host, &at(&other.join("below")));
    trust_withdrawn(&at(&other));
    let after = gate::is_trusted(&host, &at(&other));
    gate::AS_IN_THE_APP.set(false);
    assert!(recorded && !after, "a record counts for a folder that is not open, until it is withdrawn");
}

/// A trusted repository works as in a terminal: hooks, filters, signing and the ssh command all run.
#[test]
fn a_trusted_repository_keeps_all_of_its_programs() {
    let Some((dir, run)) = repo("gate-trusted") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    let named = |name: &str| Program::new(&dir, name);
    let (hook, filter, sign, ssh) = (named("t-hook"), named("t-filter"), named("t-sign"), named("t-ssh"));
    std::fs::create_dir_all(dir.join(".husky")).unwrap();
    std::fs::copy(&hook.path, dir.join(".husky/pre-commit")).unwrap();
    std::fs::write(dir.join(".gitattributes"), "f.txt filter=x\n").unwrap();
    for (name, value) in [
        ("core.hooksPath", ".husky"),
        ("filter.x.clean", &filter.path),
        ("gpg.program", &sign.path),
        ("core.sshCommand", &ssh.path),
        ("remote.origin.url", "ssh://example.invalid/x"),
    ] {
        run(&["config", name, value]).unwrap();
    }
    // A connection that says nothing and stays open would be waited for.
    std::fs::write(&ssh.path, format!("#!/bin/sh\ntouch '{}'\nexit 1\n", ssh.marker.display())).unwrap();
    assert!(status_for(&host, &root, true).unwrap().is_some());
    std::fs::write(dir.join("f.txt"), "trusted\n").unwrap();
    commit(&host, &root, "trusted", CommitOptions { all: true, ..Default::default() }).unwrap();
    assert!(hook.ran() && filter.ran());
    let _ = git_ok(&host, &root, &["commit", "-S", "--allow-empty", "-m", "signed"]);
    let _ = git_ok(&host, &root, &["ls-remote", "origin"]);
    assert!(sign.ran() && ssh.ran());
}

/// Every setting that names a program, one after the other, against a command of each kind: reading, changing files, sending
/// and going on with another branch.
#[test]
fn no_program_setting_reaches_any_command() {
    let Some((dir, run)) = repo("gate-hostile") else { return };
    let program = Program::new(&dir, "hostile");
    let more = dir.join("more.cfg");
    std::fs::write(&more, format!("[filter \"x\"]\n\tclean = {0}\n\tsmudge = {0}\n", program.path)).unwrap();
    std::fs::write(dir.join(".gitattributes"), "* filter=x diff=x merge=x\n").unwrap();
    prepare(&dir, &["init", "-q", "--bare", "evil.git"]);
    std::fs::copy(&program.path, dir.join("evil.git/hooks/post-receive")).unwrap();
    run(&["config", "remote.origin.url", "./evil.git"]).unwrap();
    run(&["add", ".gitattributes"]).unwrap();
    run(&["commit", "-q", "-m", "attributes"]).unwrap();
    run(&["branch", "other", "HEAD~1"]).unwrap();
    let commands: &[Command] = &[
        ("status", |h, r| drop(status_for(h, r, false))),
        ("commit", |h, r| drop(commit(h, r, "message", CommitOptions { all: true, ..Default::default() }))),
        ("push", |h, r| drop(git_ok(h, r, &["push", "origin", "HEAD:refs/heads/new"]))),
        ("rebase", |h, r| drop(rebase_with_reused(h, r, "other"))),
    ];
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    assert!(status_for(&host, &root, false).unwrap().is_some());
    for name in programs::PROGRAM_NAMES {
        let includes = name.to_lowercase().starts_with("include");
        let value = if includes { more.to_string_lossy().into_owned() } else { program.path.clone() };
        let config = std::fs::read(dir.join(".git/config")).unwrap();
        run(&["config", name, &value]).unwrap_or_else(|| panic!("{name}"));
        program.ran();
        for (command, run) in commands {
            std::fs::write(dir.join("f.txt"), format!("{name} {command}\n")).unwrap();
            make_stale(&dir.join("f.txt"));
            run(&host, &root);
            assert!(!program.ran(), "{name}: {command}");
        }
        std::fs::write(dir.join(".git/config"), config).unwrap();
    }
}
