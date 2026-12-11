use super::*;

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("codeyard-restart-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

fn handover() -> Handover {
    Handover {
        to: "0.2.0".into(),
        windows: vec![
            Folder { host: None, path: "/Users/a/My \"Project\"; rm -rf $HOME".into(), group: 0 },
            Folder { host: Some("build-box".into()), path: "/srv/app".into(), group: 0 },
            Folder { host: None, path: "/tmp/ü ı".into(), group: 0 },
        ],
        focused: 1,
        old_daemon_pid: Some(4242),
    }
}

fn raw(dir: &Path, text: &str) {
    std::fs::write(file(dir), text).unwrap();
}

#[test]
fn update_restart_hands_the_windows_over_exactly_and_only_once() {
    let dir = scratch("roundtrip");
    write(&dir, &handover(), at(1000)).unwrap();
    assert_eq!(take(&dir, "0.2.0", at(1005)).unwrap(), Some(handover()));
    assert!(!file(&dir).exists(), "consumed");
    assert_eq!(take(&dir, "0.2.0", at(1006)).unwrap(), None, "a second start finds nothing");
}

/// The version before an update hands over its terminal daemon's pid; 0.14.0 wrote no such field, and its windows still come
/// back (with no daemon to end).
#[test]
fn the_old_daemons_pid_is_handed_over_and_optional() {
    let dir = scratch("pid");
    let written = |pid: &str| format!(r#"{{"schema":1,"to":"0.2.0","written_ms":1000000,"focused":0,"windows":[{{"host":null,"path":"/p"}}]{pid}}}"#);
    for (field, want) in [
        ("", None),
        (r#","old_daemon_pid":null"#, None),
        (r#","old_daemon_pid":77"#, Some(77)),
        (r#","old_daemon_pid":-3"#, None),
        (r#","old_daemon_pid":1"#, None),
        (r#","old_daemon_pid":99999999999"#, None),
    ] {
        raw(&dir, &written(field));
        let h = take(&dir, "0.2.0", at(1001)).unwrap().unwrap_or_else(|| panic!("{field}"));
        assert_eq!((h.windows.len(), h.old_daemon_pid), (1, want), "{field}");
    }
}

#[test]
fn update_restart_without_a_file_is_not_an_error() {
    assert_eq!(take(&scratch("none"), "0.2.0", at(1)).unwrap(), None);
}

#[test]
fn update_restart_write_replaces_an_earlier_file_and_leaves_no_temp_file() {
    let dir = scratch("replace");
    write(&dir, &Handover { windows: vec![Folder { host: None, path: "/old".into(), group: 0 }], focused: 0, ..handover() }, at(1)).unwrap();
    write(&dir, &handover(), at(2)).unwrap();
    assert_eq!(take(&dir, "0.2.0", at(3)).unwrap(), Some(handover()));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "the atomic write's temp file is gone");
}

#[test]
fn update_restart_ignores_a_file_older_than_ten_minutes_or_from_the_future_and_removes_it() {
    for (now, why) in [(1000 + 601, "stale"), (999, "from the future")] {
        let dir = scratch("age");
        write(&dir, &handover(), at(1000)).unwrap();
        assert!(matches!(take(&dir, "0.2.0", at(now)), Err(HandoverError::Stale)), "{why}");
        assert!(!file(&dir).exists(), "{why}: removed all the same");
    }
    let dir = scratch("age-edge");
    write(&dir, &handover(), at(1000)).unwrap();
    assert!(take(&dir, "0.2.0", at(1600)).unwrap().is_some(), "ten minutes exactly is still fresh");
}

#[test]
fn update_restart_ignores_a_file_written_for_another_version() {
    let dir = scratch("version");
    write(&dir, &handover(), at(1000)).unwrap();
    let err = take(&dir, "0.3.0", at(1001)).unwrap_err();
    assert!(matches!(&err, HandoverError::WrongVersion { found, running } if found == "0.2.0" && running == "0.3.0"), "{err}");
    assert!(!file(&dir).exists());
}

#[test]
fn update_restart_treats_every_malformed_file_as_corrupt_and_removes_it() {
    let ok = |extra: &str| format!(r#"{{"schema":1,"to":"0.2.0","written_ms":1000000,{extra}}}"#);
    let cases = [
        "".to_string(),
        "not json".to_string(),
        "[]".to_string(),
        r#"{"schema":2,"to":"0.2.0","written_ms":1000000,"windows":[{"host":null,"path":"/a"}]}"#.to_string(),
        r#"{"to":"0.2.0","written_ms":1000000,"windows":[{"host":null,"path":"/a"}]}"#.to_string(),
        r#"{"schema":1,"written_ms":1000000,"windows":[{"host":null,"path":"/a"}]}"#.to_string(),
        r#"{"schema":1,"to":"0.2.0","windows":[{"host":null,"path":"/a"}]}"#.to_string(),
        ok(r#""windows":[]"#),
        ok(r#""windows":"/a""#),
        ok(r#""windows":[{"host":null,"path":""}]"#),
        ok(r#""windows":[{"host":null}]"#),
        ok(r#""windows":[{"host":null,"path":"/a\u0000b"}]"#),
        ok(r#""windows":[{"host":7,"path":"/a"}]"#),
        ok(r#""windows":[{"host":"","path":"/a"}]"#),
        ok(r#""windows":[{"host":"-oProxyCommand=x","path":"/a"}]"#),
        ok(r#""windows":[{"host":null,"path":"/a"},{"host":null,"path":5}]"#),
    ];
    for (i, text) in cases.iter().enumerate() {
        let dir = scratch("corrupt");
        raw(&dir, text);
        let r = take(&dir, "0.2.0", at(1000));
        assert!(matches!(r, Err(HandoverError::Corrupt(_))), "case {i}: {text}: {r:?}");
        assert!(!file(&dir).exists(), "case {i}: removed");
    }
}

#[test]
fn update_restart_reads_what_the_window_list_allows_and_falls_back_on_the_focus() {
    let dir = scratch("lenient");
    raw(&dir, r#"{"schema":1,"to":"0.2.0","written_ms":1000000,"focused":9,"windows":[{"host":null,"path":"/a"},{"host":"h","path":"/b"}],"extra":true}"#);
    let h = take(&dir, "0.2.0", at(1000)).unwrap().unwrap();
    assert_eq!((h.windows.len(), h.focused), (2, 0), "a focus outside the list is the first window");

    let many: Vec<String> = (0..40).map(|i| format!(r#"{{"host":null,"path":"/w{i}"}}"#)).collect();
    raw(&dir, &format!(r#"{{"schema":1,"to":"0.2.0","written_ms":1000000,"focused":39,"windows":[{}]}}"#, many.join(",")));
    let h = take(&dir, "0.2.0", at(1000)).unwrap().unwrap();
    assert_eq!((h.windows.len(), h.focused), (MAX_WINDOWS, 0), "a runaway list is cut and the focus follows");
}

#[test]
fn update_restart_discard_removes_the_file_and_tolerates_none() {
    let dir = scratch("discard");
    discard(&dir);
    write(&dir, &handover(), at(1)).unwrap();
    discard(&dir);
    assert!(!file(&dir).exists());
}

#[test]
fn update_restart_unreadable_file_is_an_io_error_not_a_panic() {
    let dir = scratch("io");
    std::fs::create_dir(file(&dir)).unwrap(); // a directory where the file should be
    assert!(matches!(take(&dir, "0.2.0", at(1)), Err(HandoverError::Io(_))));
}

/// An update restart keeps the terminals (agents among them) for an hour, so a slow restart still finds them running; an
/// ordinary quit keeps `terminal.persistentSessionTimeout`, and 0 ("do not keep") holds for both.
#[gpui::test]
fn only_the_update_restart_keeps_terminals_for_an_hour(cx: &mut gpui::TestAppContext) {
    assert_eq!(UPDATE_KEEP, Duration::from_secs(3600));
    assert_eq!((keep_secs(5, false), keep_secs(5, true)), (300, 3600));
    assert_eq!(keep_secs(90, true), 90 * 60, "a longer setting is kept as it is");
    assert_eq!((keep_secs(0, false), keep_secs(0, true)), (0, 0));
    cx.update(|cx| {
        assert_eq!(terminal_keep_secs(5, cx), 300, "an ordinary quit");
        mark_restarting(cx);
        assert_eq!(terminal_keep_secs(5, cx), 3600, "a quit for an update");
        // A restart that did not quit after all: a later ordinary quit keeps the setting again.
        let long_ago = std::time::Instant::now().checked_sub(Duration::from_secs(120)).expect("a time two minutes ago");
        mark_restarting_at(long_ago, cx);
        assert_eq!(terminal_keep_secs(5, cx), 300, "an old mark does not count");
    });
}

/// The same folder on two SSH hosts is two projects: each comes back on its own host, the first in the window asking when it
/// is empty, the others in windows of their own.
#[test]
fn the_same_folder_on_two_hosts_reopens_as_two_projects() {
    let key = |host: Option<&str>, path: &str| (host.map(str::to_owned), path.to_owned());
    let last = vec![key(Some("mess-d"), "/home/k/mess"), key(Some("messd-03"), "/home/k/mess"), key(None, "/Users/a/app")];
    let (here, others) = split_last(last.clone(), true);
    assert_eq!(here, Some(key(Some("mess-d"), "/home/k/mess")));
    assert_eq!(others, [key(Some("messd-03"), "/home/k/mess"), key(None, "/Users/a/app")]);
    assert_eq!(split_last(last.clone(), false), (None, last), "a window that holds a project keeps it");
    assert_eq!(split_last(Vec::new(), true), (None, Vec::new()));
}

/// Each window's set of projects goes over and comes back; a file of a version that wrote no set reads as one set.
#[test]
fn update_restart_hands_each_windows_set_over_and_an_old_file_is_one_set() {
    let dir = scratch("sets");
    let h = Handover {
        windows: vec![
            Folder { host: None, path: "/a".into(), group: 0 },
            Folder { host: None, path: "/b".into(), group: 1 },
            Folder { host: Some("mess-d".into()), path: "/mess".into(), group: 0 },
        ],
        focused: 1,
        ..handover()
    };
    write(&dir, &h, at(1000)).unwrap();
    assert_eq!(take(&dir, "0.2.0", at(1001)).unwrap(), Some(h));
    raw(&dir, r#"{"schema":1,"to":"0.2.0","written_ms":1000000,"focused":0,"windows":[{"host":null,"path":"/a"},{"host":"h","path":"/b"}]}"#);
    let old = take(&dir, "0.2.0", at(1001)).unwrap().unwrap();
    assert!(old.windows.iter().all(|w| w.group == 0), "{:?}", old.windows);
}
