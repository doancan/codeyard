use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use ext_api::value::{self as v, Completion, Start, StreamEvent};
use ext_manifest::Permissions;

use super::*;

fn root(name: &str) -> String {
    let d = crate::test_tmp::root().join(format!("broker-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(d.join("vercel.json"), b"{}").unwrap();
    std::fs::write(d.join(".env"), b"SECRET=1").unwrap();
    std::fs::write(d.join("src/a.rs"), b"fn main() { needle(); }\n").unwrap();
    crate::ui::canonical_for_test(&d).to_string_lossy().replace('\\', "/")
}

fn scope(root: &str, p: Permissions, trusted: bool) -> Scope {
    let eff = Permissions { ..p };
    Scope {
        extension: "you.ext".into(),
        permissions: eff,
        roots: vec![root.to_string()],
        trusted,
        dependencies: vec!["you.lib".into()],
        revoked: Permissions::default(),
        programs: None,
    }
}

fn perms(read: &[&str], write: &[&str], run: &[&str]) -> Permissions {
    let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect();
    Permissions { read: s(read), write: s(write), run: s(run), ..Default::default() }
}

#[derive(Default)]
struct Collect(Mutex<Vec<StreamEvent>>);

impl Sink for Collect {
    fn event(&self, e: StreamEvent) {
        self.0.lock().unwrap().push(e);
    }
}

fn call(scope: &Scope, c: Start) -> (Completion, Vec<StreamEvent>) {
    let host = host::local();
    let sink = Collect::default();
    let done = run(&host, scope, &c, &sink, &AtomicBool::new(false)).expect("handled here");
    (done, sink.0.into_inner().unwrap())
}

fn denied_why(c: &Completion) -> Option<v::Why> {
    match c {
        Completion::Failed(v::Error::Denied(d)) => Some(d.why),
        _ => None,
    }
}

#[test]
fn a_declared_file_is_read_and_another_is_denied() {
    let r = root("read");
    let s = scope(&r, perms(&["vercel.json"], &[], &[]), true);
    assert_eq!(call(&s, Start::ReadFile { uri: uri(&format!("{r}/vercel.json")) }).0, Completion::Bytes(b"{}".to_vec()));
    let (c, _) = call(&s, Start::ReadFile { uri: uri(&format!("{r}/src/a.rs")) });
    assert_eq!(denied_why(&c), Some(v::Why::NotDeclared));
    match c {
        Completion::Failed(v::Error::Denied(d)) => assert_eq!(d.permission, "read = [\"src/a.rs\"]"),
        _ => unreachable!(),
    }
    // Outside the workspace, and escaping it with `..`, are refused before the host is asked.
    let (c, _) = call(&s, Start::ReadFile { uri: uri(&format!("{r}/../etc/passwd")) });
    assert!(denied_why(&c).is_some(), "{c:?}");
    let (c, _) = call(&s, Start::ReadFile { uri: "file:///etc/passwd".into() });
    assert!(denied_why(&c).is_some(), "{c:?}");
}

/// #108: a file whose `read` entry the user turned off is denied as `revoked-by-user`, naming that entry.
#[test]
fn a_permission_the_user_turned_off_is_revoked_by_user() {
    let r = root("revoked");
    let s = Scope { revoked: perms(&["src/**"], &[], &[]), ..scope(&r, perms(&["vercel.json"], &[], &[]), true) };
    match call(&s, Start::ReadFile { uri: uri(&format!("{r}/src/a.rs")) }).0 {
        Completion::Failed(v::Error::Denied(d)) => assert_eq!((d.permission.as_str(), d.why), ("read = [\"src/**\"]", v::Why::RevokedByUser)),
        other => panic!("{other:?}"),
    }
    assert!(matches!(s.may_run("vercel"), Err(v::Error::Denied(v::Denied { why: v::Why::NotDeclared, .. }))));
}

#[test]
fn credentials_must_be_named() {
    let r = root("env");
    let wide = scope(&r, perms(&["**"], &[], &[]), true);
    assert!(denied_why(&call(&wide, Start::ReadFile { uri: uri(&format!("{r}/.env")) }).0).is_some());
    assert!(matches!(call(&wide, Start::ReadFile { uri: uri(&format!("{r}/src/a.rs")) }).0, Completion::Bytes(_)));
    let named = scope(&r, perms(&[".env"], &[], &[]), true);
    assert!(matches!(call(&named, Start::ReadFile { uri: uri(&format!("{r}/.env")) }).0, Completion::Bytes(_)));
}

/// A code action the user chose edits the document it was asked for; any other file needs `write`, so an action
/// cannot slip a change into `.git/hooks` or a file outside the workspace.
#[test]
fn a_code_action_edits_its_document_and_other_files_need_write() {
    let r = root("edit");
    let doc = format!("{r}/src/a.rs");
    let none = scope(&r, perms(&[], &[], &[]), true);
    assert_eq!(none.may_edit(&doc, &uri(&doc)).unwrap(), doc);
    assert_eq!(none.may_edit(&doc, &format!("{r}/src/./a.rs")).unwrap(), doc, "the same file, spelled differently");
    for other in [format!("{r}/vercel.json"), format!("{r}/.git/hooks/pre-commit"), format!("{r}/src/../../escape.rs"), "/etc/passwd".into()] {
        assert!(matches!(none.may_edit(&doc, &uri(&other)), Err(v::Error::Denied(_))), "{other}");
    }
    let json = scope(&r, perms(&[], &["*.json"], &[]), true);
    assert_eq!(json.may_edit(&doc, &uri(&format!("{r}/vercel.json"))).unwrap(), format!("{r}/vercel.json"));
    // In an untrusted folder (`write` already masked away) the other file is refused for that reason, the document not.
    let untrusted = scope(&r, perms(&[], &[], &[]), false);
    assert!(matches!(untrusted.may_edit(&doc, &uri(&format!("{r}/vercel.json"))), Err(v::Error::Denied(v::Denied { why: v::Why::UntrustedWorkspace, .. }))));
    assert!(untrusted.may_edit(&doc, &uri(&doc)).is_ok());
    // A document that does not normalize grants nothing.
    assert!(none.may_edit("relative/a.rs", "relative/a.rs").is_err());
}

#[test]
fn writes_need_write_and_trust() {
    let r = root("write");
    let target = uri(&format!("{r}/out.txt"));
    let s = scope(&r, perms(&[], &["out.txt"], &[]), true);
    assert_eq!(call(&s, Start::WriteFile { uri: target.clone(), contents: b"x".to_vec() }).0, Completion::Done);
    assert_eq!(std::fs::read(format!("{r}/out.txt")).unwrap(), b"x");
    // The effective permissions of an untrusted folder have no `write` (ext_core::trust); the reason says why.
    let untrusted = scope(&r, perms(&[], &[], &[]), false);
    let (c, _) = call(&untrusted, Start::WriteFile { uri: target, contents: b"y".to_vec() });
    assert_eq!(denied_why(&c), Some(v::Why::UntrustedWorkspace));
}

fn denied_permission(c: &Completion) -> String {
    match c {
        Completion::Failed(v::Error::Denied(d)) => d.permission.clone(),
        other => panic!("not denied: {other:?}"),
    }
}

/// A file outside the workspace: no manifest line reaches it, so the denial says it cannot be granted.
#[test]
fn outside_the_workspace_cannot_be_granted() {
    let r = root("outside");
    let s = scope(&r, perms(&["**"], &["**"], &[]), true);
    let (c, _) = call(&s, Start::ReadFile { uri: "file:///etc/passwd".into() });
    let p = denied_permission(&c);
    let (what, reason) = ext_manifest::parse_ungrantable_line(&p).unwrap_or_else(|| panic!("{p}"));
    assert_eq!(what, "read file:///etc/passwd");
    assert!(reason.contains("outside the workspace"), "{reason}");
    let (c, _) = call(&s, Start::WriteFile { uri: "file:///tmp/x".into(), contents: Vec::new() });
    assert!(denied_permission(&c).starts_with("write file:///tmp/x (cannot be granted: "), "{c:?}");
}

/// Links inside the workspace are followed on the host before anything is reached: one leading out of it is refused
/// for every kind of call, and one leading to a file the rules do not allow (`.env`) is checked as that file.
#[cfg(unix)]
#[test]
fn symbolic_links_do_not_lead_out_of_the_workspace() {
    use std::os::unix::fs::symlink;
    let r = root("links");
    let away = crate::test_tmp::root().join("broker-away");
    let _ = std::fs::remove_dir_all(&away);
    std::fs::create_dir_all(&away).unwrap();
    std::fs::write(away.join("passwd"), "root:x:0:0\n").unwrap();
    let away = std::fs::canonicalize(&away).unwrap().to_string_lossy().into_owned();
    symlink(&away, format!("{r}/src/link-out")).unwrap();
    symlink("/etc", format!("{r}/src/etc")).unwrap();
    symlink("../.env", format!("{r}/src/settings.txt")).unwrap();
    symlink("a.rs", format!("{r}/src/alias.rs")).unwrap();
    symlink(format!("{away}/planted.sh"), format!("{r}/src/dangling")).unwrap();
    let s = scope(&r, perms(&["src/**"], &["src/**"], &[]), true);
    let file = |rel: &str| uri(&format!("{r}/{rel}"));

    // Reads, stats and many-file reads.
    for rel in ["src/link-out/passwd", "src/etc/passwd"] {
        let (c, _) = call(&s, Start::ReadFile { uri: file(rel) });
        let p = denied_permission(&c);
        assert!(p.starts_with(&format!("read {r}/{rel} (cannot be granted: it leads through a symbolic link to ")), "{p}");
        assert_eq!(denied_why(&call(&s, Start::Stat { uri: file(rel) }).0), Some(v::Why::NotDeclared));
    }
    let (c, _) = call(&s, Start::ReadFile { uri: file("src/settings.txt") });
    assert_eq!(denied_permission(&c), "read = [\".env\"]", "checked as the file it leads to, which must be named");
    assert_eq!(call(&s, Start::ReadFile { uri: file("src/alias.rs") }).0, Completion::Bytes(b"fn main() { needle(); }\n".to_vec()));
    let (c, _) = call(&s, Start::ReadMany { uris: vec![file("src/a.rs"), file("src/link-out/passwd"), file("src/settings.txt")] });
    let Completion::Files(files) = c else { panic!("{c:?}") };
    assert!(files[0].contents.is_ok());
    assert!(matches!(files[1].contents, Err(v::Error::Denied(_))), "{:?}", files[1]);
    assert!(matches!(files[2].contents, Err(v::Error::Denied(_))), "{:?}", files[2]);

    // Listing and search report no file behind a link that leads out or to `.env`.
    std::fs::write(format!("{away}/needle.rs"), "needle").unwrap();
    std::fs::write(format!("{r}/.env"), "needle").unwrap();
    let (c, _) = call(&s, Start::FindFiles { glob: "**".into(), max: 100 });
    let Completion::Uris(found) = c else { panic!("{c:?}") };
    assert!(found.contains(&file("src/a.rs")), "{found:?}");
    assert!(!found.iter().any(|u| u.contains("settings.txt") || u.contains("link-out") || u.contains("/etc/") || u.contains("dangling")), "{found:?}");
    let q = v::SearchQuery { pattern: "needle".into(), regex: false, case_sensitive: true, whole_word: false, include: vec![], max: 100 };
    let (_, events) = call(&s, Start::Search { query: q });
    for e in &events {
        let StreamEvent::SearchMatch(m) = e else { continue };
        assert!(!m.uri.contains("settings.txt") && !m.uri.contains("link-out") && !m.uri.contains("/etc/"), "{events:?}");
    }

    // Writes through a link, or through a dangling one, never land outside.
    let (c, _) = call(&s, Start::WriteFile { uri: file("src/link-out/new.txt"), contents: b"x".to_vec() });
    assert!(denied_permission(&c).contains("cannot be granted"), "{c:?}");
    let (c, _) = call(&s, Start::WriteFile { uri: file("src/dangling"), contents: b"x".to_vec() });
    assert!(denied_permission(&c).contains("cannot be granted"), "{c:?}");
    assert!(!std::path::Path::new(&format!("{away}/planted.sh")).exists());
    let (c, _) = call(&s, Start::CreateDirectory { uri: file("src/link-out/made") });
    assert!(denied_permission(&c).contains("cannot be granted"), "{c:?}");
    let (c, _) = call(&s, Start::Rename { from: file("src/a.rs"), to: file("src/link-out/a.rs") });
    assert!(denied_permission(&c).contains("cannot be granted"), "{c:?}");
    let (c, _) = call(&s, Start::Delete { uri: file("src/link-out/passwd") });
    assert!(denied_permission(&c).contains("cannot be granted"), "{c:?}");
    assert!(std::path::Path::new(&format!("{away}/passwd")).exists());
    // Deleting the link itself removes the link, not what it points to.
    assert_eq!(call(&s, Start::Delete { uri: file("src/settings.txt") }).0, Completion::Done);
    assert!(std::fs::symlink_metadata(format!("{r}/src/settings.txt")).is_err());
    assert_eq!(std::fs::read(format!("{r}/.env")).unwrap(), b"needle");

    // A workspace opened through a link of its own still works.
    let via = format!("{away}/ws-link");
    symlink(&r, &via).unwrap();
    let s = scope(&via, perms(&["src/**"], &[], &[]), true);
    assert_eq!(call(&s, Start::ReadFile { uri: uri(&format!("{via}/src/a.rs")) }).0, Completion::Bytes(b"fn main() { needle(); }\n".to_vec()));
}

#[test]
fn find_files_and_search_report_only_readable_files() {
    let r = root("find");
    let s = scope(&r, perms(&["src/**"], &[], &[]), true);
    let (c, _) = call(&s, Start::FindFiles { glob: "**".into(), max: 100 });
    assert_eq!(c, Completion::Uris(vec![uri(&format!("{r}/src/a.rs"))]));
    let q = v::SearchQuery { pattern: "needle".into(), regex: false, case_sensitive: true, whole_word: false, include: vec![], max: 10 };
    let (c, events) = call(&s, Start::Search { query: q });
    assert_eq!(c, Completion::Done);
    assert_eq!(events.len(), 1, "{events:?}");
    let StreamEvent::SearchMatch(m) = &events[0] else { panic!() };
    assert_eq!(m.uri, uri(&format!("{r}/src/a.rs")));
    assert_eq!(m.range.start, v::Position { line: 0, character: 12 });
}

#[test]
fn a_search_match_that_spans_lines_ends_on_its_last_line() {
    let r = root("find-lines");
    std::fs::write(format!("{r}/src/b.rs"), "x\r\n  ğa\r\nşb c\r\n").unwrap();
    let s = scope(&r, perms(&["src/**"], &[], &[]), true);
    let q = v::SearchQuery { pattern: "ğa\nşb".into(), regex: false, case_sensitive: true, whole_word: false, include: vec![], max: 10 };
    let (_, events) = call(&s, Start::Search { query: q });
    let [StreamEvent::SearchMatch(m)] = &events[..] else { panic!("{events:?}") };
    assert_eq!((m.range.start, m.range.end), (v::Position { line: 1, character: 2 }, v::Position { line: 2, character: 2 }));
    assert_eq!(m.line, "ğa\nşb c");
}

#[cfg(unix)]
#[test]
fn programs_come_from_run_and_never_from_the_workspace() {
    let r = root("run");
    let s = scope(&r, perms(&[], &[], &["echo"]), true);
    let cmd = |program: &str| v::Command { program: program.into(), args: vec!["hi".into()], cwd: None, env: vec![], stdin: None };
    // The user's environment does not reach the program; what the extension passes does.
    let s_env = scope(&r, perms(&[], &[], &["env"]), true);
    let probe = v::Command { program: "env".into(), args: vec![], cwd: None, env: vec![("DEPLOY".into(), "yes".into())], stdin: None };
    let (c, out) = call(&s_env, Start::Spawn { command: probe });
    assert_eq!(c, Completion::Exit(Some(0)));
    let text: Vec<u8> = out.into_iter().flat_map(|e| if let StreamEvent::Stdout(b) = e { b } else { vec![] }).collect();
    let text = String::from_utf8_lossy(&text);
    assert!(text.contains("DEPLOY=yes"), "{text}");
    assert!(!text.contains("CARGO") && !text.contains("RUST"), "the test runner's environment leaked: {text}");
    let (c, out) = call(&s, Start::Spawn { command: cmd("echo") });
    assert_eq!(c, Completion::Exit(Some(0)));
    let text: Vec<u8> = out.into_iter().flat_map(|e| if let StreamEvent::Stdout(b) = e { b } else { vec![] }).collect();
    assert_eq!(String::from_utf8_lossy(&text).trim(), "hi");
    let (c, _) = call(&s, Start::Spawn { command: cmd("ls") });
    assert_eq!(denied_why(&c), Some(v::Why::NotDeclared));
    // A program planted inside the workspace is refused even when its name is declared.
    let planted = format!("{r}/tool");
    std::fs::write(&planted, "#!/bin/sh\necho owned\n").unwrap();
    let s = scope(&r, perms(&[], &[], &[&planted]), true);
    let (c, _) = call(&s, Start::Spawn { command: cmd(&planted) });
    assert!(denied_why(&c).is_some(), "{c:?}");
}

#[test]
fn commands_are_own_dependencies_or_listed_core() {
    let s = Scope {
        extension: "you.ext".into(),
        permissions: Permissions { commands: vec!["core:workbench.toggleZenMode".into()], ..Default::default() },
        roots: vec![],
        trusted: true,
        dependencies: vec!["you.lib".into()],
        revoked: Permissions::default(),
        programs: None,
    };
    assert!(s.may_execute("you.ext.refresh").is_ok());
    assert!(s.may_execute("you.lib.go").is_ok());
    assert!(s.may_execute("core:workbench.toggleZenMode").is_ok());
    // Listed for extensions but not in this manifest: the line to add. Not listed for extensions: refused with where
    // the list is.
    assert!(matches!(s.may_execute("core:workbench.saveAll"), Err(v::Error::Denied(d)) if d.permission == "commands = [\"core:workbench.saveAll\"]"));
    assert!(matches!(s.may_execute("core:workbench.quit"), Err(v::Error::Invalid(m)) if m.contains("core-commands.md")));
    assert!(s.may_execute("you.extra.go").is_err(), "a prefix of the id is not the id");
    assert!(s.may_execute("them.ext.go").is_err());
}

#[test]
fn core_commands_need_what_they_imply() {
    use ext_manifest::core_commands::Implies;
    let r = root("imply");
    let s = scope(&r, perms(&["docs/**"], &["src/**"], &["cargo"]), true);
    let file = |rel: &str| format!("{r}/{rel}");
    assert!(s.may_imply(Implies::Nothing, &[file("anything")]).is_ok());
    assert!(s.may_imply(Implies::ReadArgument, &[file("docs/a.md")]).is_ok());
    assert!(denied_why(&Completion::Failed(s.may_imply(Implies::ReadArgument, &[file("src/a.rs")]).unwrap_err())).is_some());
    assert!(s.may_imply(Implies::WriteUnsaved, &[file("src/a.rs"), file("src/b.rs")]).is_ok());
    // One file it may not write is enough to refuse the whole command.
    let e = s.may_imply(Implies::WriteUnsaved, &[file("src/a.rs"), file("Cargo.toml")]).unwrap_err();
    assert!(matches!(&e, v::Error::Denied(d) if d.permission == "write = [\"Cargo.toml\"]"), "{e:?}");
    assert!(s.may_imply(Implies::RunTask, &["cargo".into()]).is_ok());
    assert!(s.may_imply(Implies::RunTask, &["make".into()]).is_err());
    // An untrusted folder's permissions have no `write` or `run` (ext_core::trust), and the denial says why.
    let untrusted = scope(&r, perms(&["docs/**"], &[], &[]), false);
    let e = untrusted.may_imply(Implies::WriteActiveFile, &[file("src/a.rs")]).unwrap_err();
    assert_eq!(denied_why(&Completion::Failed(e)), Some(v::Why::UntrustedWorkspace));
}

#[test]
fn uris_normalize() {
    assert_eq!(normalize("file:///a/b/../c/./d"), Some("/a/c/d".into()));
    assert_eq!(normalize("file:///a%20b"), Some("/a b".into()));
    assert_eq!(normalize("file:///C:/x/y"), Some("C:/x/y".into()));
    assert_eq!(normalize("relative/path"), None);
    assert_eq!(normalize("file:///../.."), None);
    assert_eq!(normalize("file:///a%00b"), None, "a NUL is never a path");
}

/// AC2 of #101 over SSH: the same broker, asked through the window's remote host, reads the file the extension declared, denies
/// `not-declared` for another one and refuses what leaves the workspace; the answers are those of the local host.
#[gpui::test]
fn a_declared_file_is_read_and_another_is_denied_over_ssh(cx: &mut gpui::TestAppContext) {
    let Some(_sshd) = crate::test_sshd::start("broker-ssh") else { return };
    let r = root("read-ssh");
    crate::qa_workbench_tests::globals(cx);
    let (wb, wcx) = crate::qa_workbench_tests::setup(cx);
    wb.update_in(wcx, |wb, window, cx| wb.connect(crate::test_sshd::ALIAS.into(), window, cx));
    crate::qa_integration_tests::wait_ticking(wcx, "connected", |cx| {
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        wb.read_with(cx, |wb, _| wb.ports_ready())
    });
    let host = wb.read_with(wcx, |wb, _| wb.remote_host_for_test());
    assert_eq!(wb.read_with(wcx, |wb, _| wb.remote_host_label_for_test()), Some(format!("ssh://{}", crate::test_sshd::ALIAS)));
    let s = scope(&r, perms(&["vercel.json"], &[], &[]), true);
    let ask = |c: Start| {
        let sink = Collect::default();
        run(host.as_ref(), &s, &c, &sink, &AtomicBool::new(false)).expect("handled here")
    };
    assert_eq!(ask(Start::ReadFile { uri: uri(&format!("{r}/vercel.json")) }), Completion::Bytes(b"{}".to_vec()), "the declared file, over SSH");
    let denied = ask(Start::ReadFile { uri: uri(&format!("{r}/src/a.rs")) });
    assert_eq!(denied_why(&denied), Some(v::Why::NotDeclared));
    match denied {
        Completion::Failed(v::Error::Denied(d)) => assert_eq!(d.permission, "read = [\"src/a.rs\"]", "the same message as locally"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        denied_why(&ask(Start::ReadFile { uri: uri(&format!("{r}/.env")) })),
        Some(v::Why::NotDeclared),
        "a secret file is not named, so it is not read"
    );
    assert!(denied_why(&ask(Start::ReadFile { uri: uri(&format!("{r}/../etc/passwd")) })).is_some(), "leaving the workspace is refused");
}

/// #338: a call that needs the host while the SSH connection is gone fails as `host unavailable` (not as a bare `other` an
/// extension would have to match on its text), and the same call answers again once the connection is back. The broker
/// holds no state of its own, so the extension instance has nothing to lose; the instance itself is checked in
/// ext_prompts_ui_tests (`an_extension_keeps_running_while_the_ssh_host_is_away`).
#[gpui::test]
fn a_host_call_while_ssh_is_away_is_host_unavailable_and_works_again_after_the_reconnect(cx: &mut gpui::TestAppContext) {
    let Some(mut sshd) = crate::test_sshd::start("broker-away") else { return };
    let r = root("read-away");
    crate::qa_workbench_tests::globals(cx);
    let (wb, wcx) = crate::qa_workbench_tests::setup(cx);
    wb.update_in(wcx, |wb, window, cx| wb.connect(crate::test_sshd::ALIAS.into(), window, cx));
    crate::qa_integration_tests::wait_ticking(wcx, "connected", |cx| {
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        wb.read_with(cx, |wb, _| wb.ports_ready())
    });
    let host = wb.read_with(wcx, |wb, _| wb.remote_host_for_test());
    let s = scope(&r, perms(&["vercel.json"], &[], &[]), true);
    let read = |host: &dyn host::Host| {
        let sink = Collect::default();
        run(host, &s, &Start::ReadFile { uri: uri(&format!("{r}/vercel.json")) }, &sink, &AtomicBool::new(false)).expect("handled here")
    };
    assert_eq!(read(host.as_ref()), Completion::Bytes(b"{}".to_vec()), "while connected");

    sshd.stop_server();
    let mut away = None;
    crate::qa_integration_tests::wait_secs(wcx, 60, "the dropped connection to fail a call", |_| {
        away = Some(read(host.as_ref()));
        matches!(&away, Some(Completion::Failed(e)) if e.is_host_unavailable())
    });
    match away {
        Some(Completion::Failed(e)) => assert!(e.to_string().starts_with("host unavailable: "), "{e}"),
        other => panic!("{other:?}"),
    }
    // A refusal is still a refusal: the scope is checked before the host is asked, so a denied path is `denied`, not away.
    let sink = Collect::default();
    let denied = run(host.as_ref(), &s, &Start::ReadFile { uri: uri(&format!("{r}/.env")) }, &sink, &AtomicBool::new(false)).expect("handled here");
    assert_eq!(denied_why(&denied), Some(v::Why::NotDeclared));

    // The server is back. The window reconnects on its own when its attempt lands after that; when it had already given
    // up (a refused connection is not retried for ever), the user's Reconnect does it. Either way the call works again.
    sshd.restart_server();
    let mut asked = false;
    crate::qa_integration_tests::wait_secs_describing(
        wcx,
        120,
        "reconnected",
        |cx| wb.read_with(cx, |wb, _| wb.conn_for_test()),
        |cx| {
            cx.executor().advance_clock(std::time::Duration::from_secs(1));
            let conn = wb.read_with(cx, |wb, _| wb.conn_for_test());
            if conn.starts_with("failed") && !asked {
                asked = true;
                wb.update_in(cx, |wb, window, cx| wb.reconnect_lost_for_test(window, cx));
            }
            conn == "connected"
        },
    );
    let host = wb.read_with(wcx, |wb, _| wb.remote_host_for_test());
    assert_eq!(read(host.as_ref()), Completion::Bytes(b"{}".to_vec()), "the same call, after the reconnect");
}

/// An SSH connection measures its round trip with the liveness probe it makes when it opens, and provider deadlines over it get
/// the allowance for it (the design: up to 4 round trips); the local host has none.
#[gpui::test]
fn an_ssh_host_has_a_measured_round_trip_and_the_local_host_none(cx: &mut gpui::TestAppContext) {
    let Some(_sshd) = crate::test_sshd::start("rtt-ssh") else { return };
    crate::qa_workbench_tests::globals(cx);
    let (wb, wcx) = crate::qa_workbench_tests::setup(cx);
    assert_eq!(wb.read_with(wcx, |wb, _| wb.remote_host_for_test()).round_trip(), None, "the local host");
    wb.update_in(wcx, |wb, window, cx| wb.connect(crate::test_sshd::ALIAS.into(), window, cx));
    crate::qa_integration_tests::wait_ticking(wcx, "connected", |cx| {
        cx.executor().advance_clock(std::time::Duration::from_millis(300));
        wb.read_with(cx, |wb, _| wb.ports_ready())
    });
    let host = wb.read_with(wcx, |wb, _| wb.remote_host_for_test());
    crate::qa_integration_tests::wait_ticking(wcx, "the first probe", |_| host.round_trip().is_some());
    let rtt = host.round_trip().unwrap();
    assert!(rtt > std::time::Duration::ZERO && rtt < std::time::Duration::from_secs(5), "{rtt:?}");
    assert_eq!(
        crate::workbench::round_trip_allowance_for_test(host.as_ref()),
        (rtt * 4).min(std::time::Duration::from_millis(ext_manifest::limits::ACTIVATE_MILLIS)),
        "up to four round trips"
    );
}
