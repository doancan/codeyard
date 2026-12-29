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
    ("show", |h, r| drop(show_checked(h, r, "", "f.txt"))),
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
    assert!(rebase_in_progress(&host, &root).unwrap(), "the fixture stops in the middle");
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
        // An address the repository rewrites is paused before it is used.
        let rewritten = case.iter().any(|(name, _)| name.starts_with("url."));
        assert_eq!(status_for(&host, &root, false).is_err(), rewritten, "{case:?}");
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

/// `gd\r` is another folder than `gd`: git goes on with the operation in the first one, whatever the second one holds.
#[test]
fn a_git_folder_whose_name_can_be_misread_is_not_used() {
    let Some((dir, run)) = repo("gate-misread") else { return };
    let program = Program::new(&dir, "misread");
    for n in ["one", "two"] {
        std::fs::write(dir.join("f.txt"), n).unwrap();
        run(&["commit", "-q", "-am", n]).unwrap();
    }
    let list = format!("sh -c 'printf \"break\\nexec {} </dev/null\\n\" > \"$1\"' -", program.path);
    run(&["-c", &format!("sequence.editor={list}"), "rebase", "-q", "-i", "HEAD~1"]).unwrap();
    // The folder git uses, and beside it a harmless one with nearly the same name.
    let beside = dir.with_extension("folders");
    let _ = std::fs::remove_dir_all(&beside);
    std::fs::create_dir_all(beside.join("gd/x")).unwrap();
    std::fs::rename(dir.join(".git"), beside.join("x")).unwrap();
    let used = beside.join("gd\r");
    std::fs::create_dir_all(&used).unwrap();
    for name in ["HEAD", "index", "rebase-merge", "ORIG_HEAD"] {
        std::fs::rename(beside.join("x").join(name), used.join(name)).unwrap();
    }
    std::fs::write(beside.join("x/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(used.join("commondir"), "../x\n").unwrap();
    std::fs::write(dir.join(".git"), format!("gitdir: {}/gd\r/.\n", beside.display())).unwrap();
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    assert!(status_for(&host, &root, false).is_err());
    assert!(rebase_continue(&host, &root).is_err());
    assert!(!program.ran());
    assert!(status_for(&host, &root, true).is_ok());
    let _ = rebase_continue(&host, &root);
    assert!(program.ran(), "trusted: as in a terminal, so the fixture is one git goes on with");
}

/// Git's "not a repository" is also what it says of one it cannot use, so it is no reason to look away.
#[test]
fn a_repository_git_does_not_open_is_not_taken_for_none() {
    let Some((dir, _)) = repo("gate-unusable") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    let plain = dir.with_extension("no-repository");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(status_for(&host, &plain.to_string_lossy(), false), Ok(None), "there is none");
    std::fs::remove_file(dir.join(".git/HEAD")).unwrap();
    assert!(status_for(&host, &root, false).is_err());
    assert!(git_ok(&host, &root, &["checkout", "-q", "--", "f.txt"]).unwrap_err().contains("could not be read"));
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
        let paused = status_for(&host, &root, false).expect_err(name);
        assert!(paused.contains(".lfsconfig") && paused.contains(name), "{paused}");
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

/// A setting can put a line of its own into the list of a rebase, or name a merge program that is a file of the repository.
#[test]
fn settings_that_lead_to_a_program_by_a_detour_do_not_run_it() {
    let Some((dir, run)) = repo("gate-detour") else { return };
    let program = Program::new(&dir, "detour");
    std::fs::create_dir_all(dir.join("git-merge-x")).unwrap();
    std::fs::copy(&program.path, dir.join("git-merge-x/run")).unwrap();
    run(&["add", "-A"]).unwrap();
    run(&["commit", "-q", "-m", "a merge program"]).unwrap();
    let main = run(&["symbolic-ref", "--short", "HEAD"]).unwrap().trim().to_string();
    run(&["checkout", "-q", "-b", "other"]).unwrap();
    run(&["commit", "-q", "--allow-empty", "-m", "theirs"]).unwrap();
    std::fs::write(dir.join("o.txt"), "o\n").unwrap();
    run(&["add", "-A"]).unwrap();
    run(&["commit", "-q", "-m", "theirs too"]).unwrap();
    run(&["checkout", "-q", &main]).unwrap();
    std::fs::write(dir.join("m.txt"), "m\n").unwrap();
    run(&["add", "-A"]).unwrap();
    run(&["commit", "-q", "-m", "ours"]).unwrap();
    let start = run(&["rev-parse", "HEAD"]).unwrap().trim().to_string();
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    set_workspace_trust(&host, false, Vec::new(), &[(root.clone(), false)]);
    let line = format!("%s%nexec {} </dev/null", program.path);
    let merge_options = format!("branch.{main}.mergeOptions");
    let cases: [(&str, &str, &[&str]); 5] = [
        ("rebase.instructionFormat", &line, &["rebase", "other"]),
        ("pull.twohead", "x/run", &["cherry-pick", "other"]),
        ("pull.twohead", "x/run", &["merge", "--no-edit", "other"]),
        ("pull.octopus", "x/run", &["merge", "--no-edit", "other", "other~1"]),
        (&merge_options, "-s x/run", &["merge", "--no-edit", "other"]),
    ];
    let mut ran = Vec::new();
    for (name, value, command) in cases {
        run(&["config", name, value]).unwrap();
        let refused = git_ok(&host, &root, command);
        if program.ran() || !refused.is_err_and(|e| e.contains(&name.to_lowercase()) || e.contains(name)) {
            ran.push((name, command[0]));
        }
        for operation in ["rebase", "cherry-pick", "merge"] {
            run(&[operation, "--abort"]);
        }
        run(&["reset", "-q", "--hard", &start]).unwrap();
        run(&["config", "--unset", name]).unwrap();
    }
    assert_eq!(ran, []);
}

/// A folder that can be entered but not listed: git finds the submodule in it by its name.
#[test]
fn a_folder_that_cannot_be_listed_hides_no_submodule() {
    use std::os::unix::fs::PermissionsExt;
    for hidden in ["dark", ""] {
        let name = format!("gate-hidden-{hidden}");
        let Some((dir, run)) = repo(&name) else { return };
        let program = Program::new(&dir, "sub-filter");
        put_inside(&dir, "dark/sub", &program);
        run(&["add", "-A"]).unwrap();
        run(&["commit", "-q", "-m", "with a submodule"]).unwrap();
        make_stale(&dir.join("dark/sub/s.txt"));
        std::fs::set_permissions(dir.join(hidden), std::fs::Permissions::from_mode(0o311)).unwrap();
        // Running as root lists everything: the test would prove nothing.
        let proves = std::fs::read_dir(dir.join(hidden)).is_err();
        let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
        set_workspace_trust(&host, false, Vec::new(), &[(root.clone(), false)]);
        let answers = [&["switch", "-c", "new"][..], &["add", "-u"], &["reset", "--hard"]].map(|args| git_ok(&host, &root, args));
        let ran = program.ran();
        std::fs::set_permissions(dir.join(hidden), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!proves || !ran && answers.iter().all(Result::is_err), "{hidden:?}: ran {ran}, {answers:?}");
    }
}

/// Git takes its settings from a file that the merge changes: what was judged before is not what is in force after it.
#[test]
fn control_files_among_the_files_of_the_repository_pause_git() {
    let (Some((moved, _)), Some((linked, link))) = (repo("gate-moved"), repo("gate-linked")) else { return };
    let host = host::local();
    let at = |path: &std::path::Path| path.to_string_lossy().into_owned();
    // `.git` is a file that leads to a folder whose settings are in a commit.
    std::fs::rename(moved.join(".git"), moved.join("gd")).unwrap();
    std::fs::write(moved.join(".git"), "gitdir: gd\n").unwrap();
    prepare(&moved, &["add", "-f", "gd/config"]);
    prepare(&moved, &["commit", "-q", "-m", "settings"]);
    let harmless = std::fs::read(moved.join("gd/config")).unwrap();
    prepare(&moved, &["checkout", "-q", "-b", "other"]);
    std::fs::write(moved.join("gd/config"), [&harmless[..], b"[gc]\n\trecentObjectsHook = evil\n"].concat()).unwrap();
    prepare(&moved, &["commit", "-q", "-a", "-m", "other settings"]);
    prepare(&moved, &["checkout", "-q", "--detach", "HEAD~1"]);
    set_workspace_trust(&host, false, Vec::new(), &[(at(&moved), false), (at(&linked), false)]);
    let merged = git_ok(&host, &at(&moved), &["merge", "--no-edit", "other"]);
    assert!(merged.as_ref().is_err_and(|e| e.contains("/gd")), "{merged:?}");
    assert_eq!(std::fs::read(moved.join("gd/config")).unwrap(), harmless);
    assert!(status_for(&host, &at(&moved), false).is_err_and(|e| e.contains("/gd")));

    // The same with a link: to a file that is there, and to one a branch brings.
    let config = linked.join(".git/config");
    std::fs::copy(&config, linked.join("settings")).unwrap();
    std::fs::remove_file(&config).unwrap();
    std::os::unix::fs::symlink("../settings", &config).unwrap();
    assert!(status_for(&host, &at(&linked), false).is_err_and(|e| e.contains("settings")));
    std::fs::remove_file(&config).unwrap();
    std::fs::copy(linked.join("settings"), &config).unwrap();
    std::os::unix::fs::symlink("../later", linked.join(".git/config.worktree")).unwrap();
    assert!(status_for(&host, &at(&linked), false).is_err());
    std::fs::remove_file(linked.join(".git/config.worktree")).unwrap();
    // Hooks do not run, so it does not matter where they are.
    std::fs::remove_dir_all(linked.join(".git/hooks")).unwrap();
    std::fs::create_dir_all(linked.join("hooks")).unwrap();
    std::os::unix::fs::symlink("../hooks", linked.join(".git/hooks")).unwrap();
    assert!(status_for(&host, &at(&linked), false).unwrap().is_some());

    // The repository says that its files are elsewhere.
    link(&["config", "core.worktree", &at(&moved)]).unwrap();
    assert!(git_ok(&host, &at(&linked), &["status"]).is_err_and(|e| e.contains("core.worktree")));
}

/// An operation that goes on reads its files again after each step.
#[test]
fn the_state_of_an_operation_is_not_among_the_files() {
    let Some((dir, _)) = repo("gate-operation-link") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    std::fs::create_dir_all(dir.join(".git/rebase-merge")).unwrap();
    std::fs::write(dir.join("todo"), "noop\n").unwrap();
    std::os::unix::fs::symlink("../../todo", dir.join(".git/rebase-merge/git-rebase-todo")).unwrap();
    set_workspace_trust(&host, false, Vec::new(), &[(root.clone(), false)]);
    let refused = git_ok(&host, &root, &["rebase", "--continue"]);
    assert!(refused.as_ref().is_err_and(|e| e.contains("/todo")), "{refused:?}");
}

/// Says what is true, names the setting and the way out.
#[test]
fn the_message_names_the_reason_and_how_to_trust_the_folder() {
    let Some((dir, run)) = repo("gate-message") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    let says = |setting: &str, parts: &[&str]| {
        run(&["config", setting, "x"]).unwrap();
        let message = status_for(&host, &root, false).expect_err(setting);
        run(&["config", "--unset", setting]).unwrap();
        for part in parts.iter().chain(&["Workspace: Trust This Folder", "Restricted Mode"]) {
            assert!(message.contains(part), "{setting}: {message}");
        }
    };
    says("core.somethingNew", &["not all known to be harmless", "core.somethingnew"]);
    says("include.path", &["include another file", "include.path"]);
    std::fs::write(dir.join(".git/config"), "[broken\n").unwrap();
    let message = git_ok(&host, &root, &["log"]).unwrap_err();
    assert!(message.contains("could not be read") && message.contains("Workspace: Trust This Folder"), "{message}");
}

/// Restricted Mode is for the first look at a project: the repositories people have work in it.
#[test]
fn ordinary_untrusted_repositories_work() {
    let Some((source, _)) = repo("gate-source") else { return };
    let Some((library, _)) = repo("gate-library") else { return };
    let host = host::local();
    let at = |path: &std::path::Path| path.to_string_lossy().into_owned();
    let allow = "protocol.file.allow=always";
    prepare(&source, &["-c", allow, "submodule", "--quiet", "add", &at(&library), "lib"]);
    prepare(&source, &["commit", "-q", "-m", "with a submodule"]);
    let beside = |name: &str| {
        let dir = source.with_extension(name);
        let _ = std::fs::remove_dir_all(&dir);
        dir
    };
    let (plain, full, linked, endings) = (beside("plain"), beside("full"), beside("linked"), beside("endings"));
    prepare(&source, &["-c", allow, "clone", "-q", &at(&source), &at(&plain)]);
    prepare(&source, &["-c", allow, "clone", "-q", "--recurse-submodules", &at(&source), &at(&full)]);
    prepare(&source, &["-c", allow, "clone", "-q", "--config", "core.autocrlf=true", "--config", "core.eol=crlf", &at(&source), &at(&endings)]);
    prepare(&plain, &["remote", "rename", "origin", "upstream"]);
    prepare(&plain, &["worktree", "add", "-q", "-b", "linked", &at(&linked)]);
    prepare(&linked, &["-c", allow, "submodule", "--quiet", "update", "--init"]);
    // Husky and most other tools for hooks set this.
    prepare(&endings, &["config", "core.hooksPath", ".husky"]);
    for (dir, remote) in
        [(&plain, "upstream"), (&full, "origin"), (&linked, "upstream"), (&endings, "origin"), (&full.join("lib"), "origin"), (&linked.join("lib"), "origin")]
    {
        let root = at(dir);
        prepare(dir, &["remote", "set-url", remote, "https://example.invalid/x.git"]);
        std::fs::write(dir.join("f.txt"), "changed\n").unwrap();
        let ok = |what: &str, result: Result<(), String>| assert_eq!(result, Ok(()), "{root}: {what}");
        assert!(status_for(&host, &root, false).unwrap().is_some_and(|s| !s.changes.is_empty()), "{root}");
        assert!(changes_patch(&host, &root).unwrap().contains("changed"), "{root}");
        ok("blame", blame_line(&host, &root, "f.txt", 0, None).map(drop));
        ok("stage", stage(&host, &root, &["f.txt".into()]).map(drop));
        ok("unstage", unstage(&host, &root, &["f.txt".into()]).map(drop));
        ok("commit", commit(&host, &root, "changed", CommitOptions { all: true, ..Default::default() }).map(drop));
        // A linked worktree shares its branches.
        let topic = format!("topic-{}", dir.extension().unwrap_or_default().display());
        ok("branch", create_branch_from(&host, &root, &topic, "HEAD~1").map(drop));
        ok("merge", git_ok(&host, &root, &["merge", "--no-edit", &topic]).map(drop));
        let fetched = git_ok(&host, &root, &["fetch", remote]).unwrap_err();
        assert!(fetched.contains("example.invalid") && !fetched.contains("paused"), "{root}: {fetched}");
    }
}

/// Staging looks into the submodules of the index only: neither the number of files nor ignored folders matter.
#[test]
fn staging_does_not_look_through_the_folder() {
    let Some((dir, _)) = repo("gate-stage-index") else { return };
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    // A repository in an ignored folder, with a program: switching could make it a submodule, staging cannot.
    std::fs::write(dir.join(".gitignore"), "vendor\n").unwrap();
    let program = Program::new(&dir, "vendor-filter");
    put_inside(&dir, "vendor/x", &program);
    std::fs::write(dir.join("f.txt"), "changed\n").unwrap();
    assert!(status_for(&host, &root, false).unwrap().is_some());
    assert_eq!(stage(&host, &root, &["f.txt".into()]).map(drop), Ok(()));
    assert_eq!(unstage(&host, &root, &["f.txt".into()]).map(drop), Ok(()));
    let refused = git_ok(&host, &root, &["switch", "-c", "new"]).unwrap_err();
    assert!(refused.contains("vendor/x: ") && refused.contains("filter.x.clean"), "{refused}");
    assert!(!program.ran());
}

/// How long staging one file takes in a large repository. Run it by name: `cargo test --release -- --ignored stage_of_a_large`.
#[test]
#[ignore = "measures time on 100,000 files"]
fn stage_of_a_large_untrusted_repository() {
    let Some((dir, run)) = repo("gate-large") else { return };
    for folder in 0..1000 {
        let folder = dir.join(format!("d{folder}"));
        std::fs::create_dir_all(&folder).unwrap();
        for file in 0..100 {
            std::fs::write(folder.join(format!("{file}.txt")), "x\n").unwrap();
        }
    }
    run(&["add", "-A"]).unwrap();
    run(&["commit", "-q", "-m", "large"]).unwrap();
    let (host, root) = (host::local(), dir.to_string_lossy().into_owned());
    for trusted in [false, true, false, true] {
        status_for(&host, &root, trusted).unwrap();
        for n in 0..3 {
            std::fs::write(dir.join("f.txt"), format!("{trusted} {n}\n")).unwrap();
            let start = std::time::Instant::now();
            stage(&host, &root, &["f.txt".into()]).unwrap();
            println!("trusted {trusted}: {} ms", start.elapsed().as_millis());
        }
    }
}
