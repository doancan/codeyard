use std::os::unix::fs::PermissionsExt;

use super::*;

fn temp(name: &str) -> PathBuf {
    // Gone with this test process.
    let dir = test_home::home().join(format!("command-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|w| w.to_string()).collect()
}

fn target(name: &str) -> Target {
    Target { name: name.into(), goto: false, wait: false }
}

#[test]
fn the_command_line_takes_one_file() {
    assert_eq!(parse(&words(&["a.rs"])), Ok(Asked::Open(target("a.rs"))));
    assert_eq!(parse(&words(&["--wait", "-g", "a.rs:3"])), Ok(Asked::Open(Target { name: "a.rs:3".into(), goto: true, wait: true })));
    assert_eq!(parse(&words(&["-w", "--", "--odd name"])), Ok(Asked::Open(Target { name: "--odd name".into(), goto: false, wait: true })));
    assert_eq!(parse(&words(&["--help"])), Ok(Asked::Help));
    for (line, says) in [
        (&[][..], "no file"),
        (&["--wait"], "no file"),
        (&["-"], "standard input"),
        (&["--diff", "a", "b"], "--diff"),
        (&["a", "b"], "one file"),
        (&["--connect", "box"], "unknown option --connect"),
    ] {
        let why = parse(&words(line)).unwrap_err();
        assert!(why.contains(says), "{line:?}: {why}");
    }
}

#[test]
fn a_file_is_named_from_the_shells_folder() {
    let dir = temp("names");
    std::fs::write(dir.join("ığ ü.rs"), "").unwrap();
    std::fs::write(dir.join("odd:3"), "").unwrap();
    let at = |name: &str| file_in(&dir, &target(name)).map(|f| (f.path, f.goto));
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    assert_eq!(at("ığ ü.rs"), Ok((path("ığ ü.rs"), None)));
    assert_eq!(at("./ığ ü.rs:12:5"), Ok((path("ığ ü.rs"), Some((12, 5)))));
    assert_eq!(at("odd:3"), Ok((path("odd:3"), None)), "a file of that whole name is meant");
    assert_eq!(file_in(&dir, &Target { goto: true, ..target("odd:3") }).map(|f| (f.path, f.goto)), Ok((path("odd"), Some((3, 1)))), "unless -g says otherwise");
    assert_eq!(at("new.rs:7"), Ok((path("new.rs"), Some((7, 1)))), "a new file");
}

#[test]
fn what_cannot_be_opened_is_said_at_once() {
    let dir = temp("refused");
    std::fs::create_dir(dir.join("folder")).unwrap();
    std::fs::write(dir.join("secret"), "").unwrap();
    std::fs::set_permissions(dir.join("secret"), std::fs::Permissions::from_mode(0o000)).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(dir.join("s")).unwrap();
    for (name, says) in [
        ("folder", "is a folder"),
        (".", "is a folder"),
        ("s", "not a regular file"),
        ("missing/new.rs", "folder does not exist"),
        ("missing/", "missing"),
        ("a\nb", "control characters"),
        ("a\x1b]0;x\x07", "control characters"),
    ] {
        let why = file_in(&dir, &target(name)).unwrap_err();
        assert!(why.contains(says) && !why.chars().any(char::is_control), "{name:?}: {why}");
    }
    // SAFETY: geteuid has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        assert!(file_in(&dir, &target("secret")).unwrap_err().contains("ermission"));
    }
}

#[test]
fn the_link_is_made_in_a_private_folder_of_its_own() {
    let dir = temp("link");
    let agent = dir.join("agent-v19-0123");
    let folder = install_beside(&agent).unwrap();
    assert_eq!(folder, dir.join("agent-v19-0123.bin"));
    assert_eq!(std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::read_link(folder.join(NAME)).unwrap(), agent);
    // Something else in its place is replaced, not run.
    std::fs::remove_file(folder.join(NAME)).unwrap();
    std::fs::write(folder.join(NAME), "#!/bin/sh\n").unwrap();
    install_beside(&agent).unwrap();
    assert_eq!(std::fs::read_link(folder.join(NAME)).unwrap(), agent);
    // A folder that is a link to somewhere else is not used.
    let other = dir.join("agent-v19-4567");
    std::os::unix::fs::symlink(&folder, dir.join("agent-v19-4567.bin")).unwrap();
    assert!(install_beside(&other).is_err());
}

#[test]
fn a_terminal_gets_the_folder_first_and_git_the_editor() {
    let env = |folder: &str, profile: &[(String, String)]| environment(Path::new(folder), Path::new("/r/a.sock"), "t0ken", profile);
    let get = |env: &[(String, String)], name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let own = env("/r/a.bin", &[("PATH".into(), "/mine".into()), ("GIT_EDITOR".into(), "ed".into())]);
    assert_eq!(get(&own, "PATH").as_deref(), Some("/r/a.bin:/mine"));
    assert_eq!(get(&own, "GIT_EDITOR"), None, "the profile's own stays");
    assert_eq!(get(&own, TOKEN).as_deref(), Some("t0ken"));
    let spaced = env("/my files/it's.bin", &[]);
    if std::env::var_os("GIT_EDITOR").is_none() {
        assert_eq!(get(&spaced, "GIT_EDITOR").as_deref(), Some(r"'/my files/it'\''s.bin/codeyard' --git-editor"));
    }
    assert!(env("/a:b", &[]).is_empty(), "no PATH can hold it");
}
