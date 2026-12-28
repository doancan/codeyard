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
    assert!(rebase_continue(&host, &root).unwrap_err().contains("exec"));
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
    trust_changed(&host, &at("/a"), false);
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
