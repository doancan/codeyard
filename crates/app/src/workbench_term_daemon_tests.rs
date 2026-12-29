//! Terminals that outlive the window: a window's terminal runs on a terminal daemon (here on a thread of the test, as
//! the real one is a process of its own), the window goes away as when the app quits or is killed, and the next window
//! of that folder takes the same shell back; a token that does not match brings a new shell instead.

use super::*;
use crate::qa_integration_tests::wait_ticking;

fn restore_on(cx: &mut gpui::VisualTestContext) {
    cx.update(|_, cx| {
        let mut s = cx.global::<Settings>().clone();
        s.restore_session = true;
        s.terminal_persistent_scrollback = 0;
        cx.set_global(s);
    });
}

fn text(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) -> String {
    wb.read_with(cx, |wb, cx| wb.terminals.first().map(|t| t.read(cx).scrollback_text()).unwrap_or_default())
}

fn daemon(name: &str) -> std::path::PathBuf {
    daemon_with_registry(name).0
}

/// [`daemon`], and its registry: a test that must know when the daemon has noticed a window going away waits on it.
fn daemon_with_registry(name: &str) -> (std::path::PathBuf, std::sync::Arc<agent::daemon::Registry>) {
    let dir = crate::test_tmp::root().join(format!("app-termd-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let sock = dir.join("d.sock");
    let s2 = sock.clone();
    let registry = std::sync::Arc::new(agent::daemon::Registry::default());
    let shared = registry.clone();
    std::thread::spawn(move || agent::daemon::run_with(&s2, shared));
    (sock, registry)
}

/// Waits (on the real clock: the daemon is another thread) until no connection of the daemon is attached: it has noticed that
/// the window's connection ended, so what a shell prints from now on is kept for the next window.
fn wait_for_detach(registry: &agent::daemon::Registry) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20 * crate::test_sshd::timeout_scale());
    while registry.any_attached() {
        assert!(std::time::Instant::now() < deadline, "the daemon still has the closed window attached");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// A window of `dir` on the terminal daemon `sock`, with its terminals restored.
fn window<'a>(
    cx: &'a mut gpui::TestAppContext,
    home: &std::path::Path,
    dir: &std::path::Path,
    sock: &std::path::Path,
) -> (Entity<Workbench>, &'a mut gpui::VisualTestContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, home);
    restore_on(cx);
    let sock = sock.to_path_buf();
    wb.update(cx, |wb, _| wb.use_terminal_daemon_for_test(sock));
    crate::qa_workbench_tests::open(&wb, dir, cx);
    wait_ticking(cx, "the window's daemon session", |cx| wb.read_with(cx, |wb, _| wb.persist.term_daemon.is_some()));
    (wb, cx)
}

fn make_fifo(path: &std::path::Path) {
    let made = std::process::Command::new("mkfifo").arg(path).status().is_ok_and(|s| s.success());
    assert!(made, "mkfifo {}", path.display());
}

/// Waits (on the real clock: a process outside the test creates it) until `path` exists.
fn wait_for_file(path: &std::path::Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20 * crate::test_sshd::timeout_scale());
    while !path.exists() {
        assert!(std::time::Instant::now() < deadline, "waited for {}", path.display());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Waits until the test sshd's bridge processes (one per connection that is still attached) are gone: the host has
/// noticed that the window's connection ended.
fn wait_for_bridge_gone(sshd: &crate::test_sshd::Sshd) {
    let pattern = format!("{}/remote/agent.*--attach", sshd.dir.display());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20 * crate::test_sshd::timeout_scale());
    while std::process::Command::new("pgrep").arg("-f").arg(&pattern).output().is_ok_and(|o| o.status.success()) {
        assert!(std::time::Instant::now() < deadline, "the bridge of the closed connection is still there");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The pid the shell writes to `file`.
fn shell_pid(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, file: &std::path::Path) -> String {
    let line = format!("echo $$ > {}\n", file.display());
    // Typed again every few seconds until it has run: a shell that is still starting, over ssh or on a busy machine, may not have
    // taken the first one. Writing the pid again changes nothing.
    let mut sent = None::<std::time::Instant>;
    crate::qa_integration_tests::wait_secs_describing(
        cx,
        20,
        "the shell wrote its pid",
        |cx| format!("the terminal shows {:?}", text(wb, cx)),
        |cx| {
            cx.executor().advance_clock(std::time::Duration::from_millis(300));
            if sent.is_none_or(|at| at.elapsed() > std::time::Duration::from_secs(3)) {
                wb.update(cx, |wb, cx| wb.terminals[0].update(cx, |t, _| t.send(&line)));
                sent = Some(std::time::Instant::now());
            }
            std::fs::read_to_string(file).is_ok_and(|s| s.ends_with('\n'))
        },
    );
    std::fs::read_to_string(file).unwrap().trim().to_string()
}

/// The window closes on purpose: its terminal daemon session ends.
fn close(wb: Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
    drop(wb);
    cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
}

/// The app quits (what `on_app_quit` does to every window, then the windows go): the session stays for the next start. The ssh
/// connections of tests that run at the same time are left alone; `quit_over_ssh` closes them too.
fn quit(wb: Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
    cx.cx.update(tell_servers);
    close(wb, cx);
}

/// Wait until the window shows the notice `want`. Info notices leave after 8 s and `wait_ticking` moves the clock on
/// by 300 ms per look, so a notice read once after a longer wait may already be gone.
fn wait_notice(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, want: &str) {
    wait_ticking(cx, &format!("the notice {want:?}"), |cx| wb.read_with(cx, |wb, _| wb.notice_for_test()).is_some_and(|(_, t)| t == want));
}

fn alive(pid: &str) -> bool {
    // SAFETY: signal 0 only checks whether the process exists.
    unsafe { libc::kill(pid.parse().unwrap(), 0) == 0 }
}

/// A window with one terminal on the daemon, and its shell's pid (written to `pid_file` in `dir`, which must not exist
/// yet: a pid left there by an earlier shell would be read instead).
fn window_with_terminal<'a>(
    cx: &'a mut gpui::TestAppContext,
    home: &std::path::Path,
    dir: &std::path::Path,
    sock: &std::path::Path,
    pid_file: &str,
) -> (Entity<Workbench>, &'a mut gpui::VisualTestContext, String) {
    let (wb, vcx) = window(cx, home, dir, sock);
    wb.update_in(vcx, |wb, window, cx| wb.new_terminal_launch(None, crate::terminal::Launch::default(), window, cx));
    wait_ticking(vcx, "its token is saved", |cx| wb.read_with(cx, |wb, cx| wb.terminals[0].read(cx).token().is_some()));
    let pid = shell_pid(&wb, vcx, &dir.join(pid_file));
    (wb, vcx, pid)
}

#[gpui::test]
fn a_terminal_outlives_its_window_and_the_next_window_takes_the_same_shell_back(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-home");
    let dir = crate::qa_workbench_tests::project("termd");
    let (sock, registry) = daemon_with_registry("reattach");
    let first = {
        let (wb, vcx) = window(cx, &home, &dir, &sock);
        wb.update_in(vcx, |wb, window, cx| wb.new_terminal_launch(None, crate::terminal::Launch::default(), window, cx));
        wait_ticking(vcx, "its token is saved", |cx| wb.read_with(cx, |wb, cx| wb.terminals[0].read(cx).token().is_some()));
        let pid = shell_pid(&wb, vcx, &dir.join("pid-1"));
        // Output while no window is attached is kept for the next one.
        // The shell prints only when the test releases it (after the window is gone), then says so with a file.
        let (release, printed) = (dir.join("release"), dir.join("printed"));
        make_fifo(&release);
        let line = format!("read _ < {}; echo printed-while-closed; touch {}\n", release.display(), printed.display());
        wb.update(vcx, |wb, cx| wb.terminals[0].update(cx, |t, _| t.send(&line)));
        quit(wb, vcx);
        wait_for_detach(&registry);
        std::fs::write(&release, "go\n").unwrap();
        wait_for_file(&printed);
        pid
    };

    let (wb, cx) = window(cx, &home, &dir, &sock);
    wait_ticking(cx, "the terminal taken back", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 1));
    wait_notice(&wb, cx, "Reconnected to terminal session");
    crate::qa_integration_tests::wait_secs_describing(
        cx,
        10,
        "the buffered output",
        |cx| format!("the screen shows {:?}", text(&wb, cx)),
        |cx| {
            cx.executor().advance_clock(std::time::Duration::from_millis(300));
            text(&wb, cx).contains("printed-while-closed")
        },
    );
    let shown = text(&wb, cx);
    assert!(shown.contains("Reconnected to terminal session") && !shown.contains("Previous session ended"), "{shown}");
    assert_eq!(shell_pid(&wb, cx, &dir.join("pid-2")), first, "the same shell process");
}

#[gpui::test]
fn a_token_that_does_not_match_brings_a_new_shell_and_ends_the_old_one(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-stale-home");
    let dir = crate::qa_workbench_tests::project("termd-stale");
    let sock = daemon("stale");
    let first = {
        let (wb, vcx) = window(cx, &home, &dir, &sock);
        wb.update_in(vcx, |wb, window, cx| wb.new_terminal_launch(None, crate::terminal::Launch::default(), window, cx));
        wait_ticking(vcx, "its token is saved", |cx| wb.read_with(cx, |wb, cx| wb.terminals[0].read(cx).token().is_some()));
        let pid = shell_pid(&wb, vcx, &dir.join("pid-1"));
        // The saved secret is replaced (a stale or forged token).
        wb.update(vcx, |wb, cx| {
            let key = saved_terminals_key(wb.persist.workspace_id.unwrap());
            let s = wb.persist.state.as_ref().unwrap();
            let mut saved = crate::terminal_session::SavedTerminals::parse(&s.get(&key).unwrap(), 0).unwrap();
            saved.terminals[0].token.as_mut().unwrap().secret = "0".repeat(32);
            let _ = s.set(&key, &saved.to_json().unwrap());
            let _ = cx;
        });
        quit(wb, vcx);
        pid
    };
    let (wb, cx) = window(cx, &home, &dir, &sock);
    wait_ticking(cx, "a new shell", |cx| wb.read_with(cx, |wb, cx| wb.terminals.len() == 1 && wb.terminals[0].read(cx).pty_handle().is_some()));
    let shown = text(&wb, cx);
    assert!(!shown.contains("Previous session ended") && !shown.contains("Reconnected"), "{shown}");
    assert_ne!(shell_pid(&wb, cx, &dir.join("pid-2")), first, "not the old process");
    // The old shell was in the session but no window can reach it: it is ended.
    let old: i32 = first.parse().unwrap();
    wait_ticking(cx, "the unreachable shell ended", |_| {
        // SAFETY: signal 0 only checks whether the process exists.
        unsafe { libc::kill(old, 0) != 0 }
    });
}

/// Closing the window is deliberate: the shell ends at once, as without the daemon. Opening another folder keeps the
/// panel's terminals (as without the daemon), so their session stays until the window closes, and then ends at once.
#[gpui::test]
fn closing_the_window_ends_its_terminals_at_once(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-close-home");
    let dir = crate::qa_workbench_tests::project("termd-close");
    let other = crate::qa_workbench_tests::project("termd-close-other");
    let sock = daemon("close");
    let (wb, vcx, pid) = window_with_terminal(cx, &home, &dir, &sock, "pid-1");
    close(wb, vcx);
    wait_ticking(vcx, "the closed window's shell ended", |_| !alive(&pid));

    let (wb, vcx, pid) = window_with_terminal(cx, &home, &dir, &sock, "pid-2");
    crate::qa_workbench_tests::open(&wb, &other, vcx);
    assert!(alive(&pid), "the panel's terminal still runs in the other folder");
    close(wb, vcx);
    wait_ticking(vcx, "the closed window's shell ended after a folder switch", |_| !alive(&pid));
}

/// Another Codeyard instance holds the window's session: the window does not take it over. It starts new shells and
/// says why, and the other instance keeps its terminal.
#[gpui::test]
fn a_session_held_by_another_instance_is_not_taken_over(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-held-home");
    let dir = crate::qa_workbench_tests::project("termd-held");
    let sock = daemon("held");
    let (wb, vcx, pid) = window_with_terminal(cx, &home, &dir, &sock, "pid-1");
    let session = wb.read_with(vcx, |wb, _| wb.persist.term_daemon.as_ref().unwrap().session.clone());
    quit(wb, vcx);
    // "Another instance" takes the session (as it would after its own restart) and keeps its connection. The daemon
    // refuses it until it has seen the quit window's connection end, which is not at once: try again meanwhile, as the
    // app does.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let (other, resumed) = loop {
        let stream = std::os::unix::net::UnixStream::connect(&sock).unwrap();
        let closer = stream.try_clone().unwrap();
        let transport = host::Transport::pipes(Box::new(stream.try_clone().unwrap()), Box::new(stream));
        let close_other = Box::new(move || drop(closer.shutdown(std::net::Shutdown::Both)));
        match host::RemoteHost::attach_session(transport, close_other, &session, "Local") {
            Err(host::HostError::Op(proto::Error::PermissionDenied(_))) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            r => break r.unwrap(),
        }
    };
    assert!(resumed);

    let (wb, cx) = window(cx, &home, &dir, &sock);
    wait_notice(&wb, cx, "Terminal session could not be restored: another Codeyard window has them; started new shells");
    wait_ticking(cx, "a new shell", |cx| wb.read_with(cx, |wb, cx| wb.terminals.len() == 1 && wb.terminals[0].read(cx).pty_handle().is_some()));
    assert_ne!(wb.read_with(cx, |wb, _| wb.persist.term_daemon.as_ref().map(|d| d.session.clone())), Some(session), "a session of its own");
    assert!(alive(&pid), "the other instance keeps its terminal");
    other.end_session();
}

/// The pid a terminal's shell writes to `file`.
fn pid_of(term: &Entity<crate::terminal::TerminalView>, cx: &mut gpui::VisualTestContext, file: &std::path::Path) -> String {
    let line = format!("echo $$ > {}\n", file.display());
    term.update(cx, |t, _| t.send(&line));
    wait_ticking(cx, "the shell wrote its pid", |_| std::fs::read_to_string(file).is_ok_and(|s| s.ends_with('\n')));
    std::fs::read_to_string(file).unwrap().trim().to_string()
}

/// Every window of the app goes, as at quit (the main one marked to keep its terminals first).
fn quit_all(wb: Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
    wb.update(cx, |wb, cx| wb.persist_session(cx));
    cx.cx.update(tell_servers);
    close_every_window(wb, cx);
}

/// The whole of a quit with SSH folders open, as `main` does it. Only for tests that hold the test sshd.
fn quit_over_ssh(wb: Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
    wb.update(cx, |wb, cx| wb.persist_session(cx));
    cx.cx.update(leave_servers);
    close_every_window(wb, cx);
}

fn close_every_window(wb: Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
    drop(wb);
    cx.update(|window, _| window.remove_window());
    // The terminal windows go too, as every window does when the app quits.
    for w in cx.cx.windows() {
        let _ = gpui::AppContext::update_window(&mut cx.cx, w, |_, window, _| window.remove_window());
    }
    cx.run_until_parked();
}

/// A terminal moved into an editor group and one in a window of its own come back to their places as the same shells,
/// next to the panel's own.
#[gpui::test]
fn terminals_outside_the_panel_are_taken_back_into_their_places(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-moved-home");
    let dir = crate::qa_workbench_tests::project("termd-moved");
    let sock = daemon("moved");
    let (in_group, in_window, in_panel) = {
        let (wb, vcx) = window(cx, &home, &dir, &sock);
        for _ in 0..3 {
            wb.update_in(vcx, |wb, window, cx| wb.new_terminal_launch(None, crate::terminal::Launch::default(), window, cx));
        }
        wait_ticking(vcx, "their tokens", |cx| wb.read_with(cx, |wb, cx| wb.terminals.iter().all(|t| t.read(cx).token().is_some())));
        let terms = wb.read_with(vcx, |wb, _| wb.terminals.clone());
        let pids =
            (pid_of(&terms[0], vcx, &dir.join("pid-group")), pid_of(&terms[1], vcx, &dir.join("pid-window")), pid_of(&terms[2], vcx, &dir.join("pid-panel")));
        // The second goes to a window of its own, the first into the editor area; the third stays in the panel.
        wb.update_in(vcx, |wb, window, cx| {
            wb.active_terminal = 1;
            wb.detach_terminal(window, cx);
        });
        wait_ticking(vcx, "the terminal window", |cx| wb.read_with(cx, |wb, _| wb.chrome.detached.len() == 1));
        wb.update_in(vcx, |wb, window, cx| {
            wb.active_terminal = 0;
            wb.move_terminal_into_editor(window, cx);
        });
        wait_ticking(vcx, "in the editor area", |cx| wb.read_with(cx, |wb, _| wb.editor_terminal_count() == 1 && wb.terminals.len() == 1));
        quit_all(wb, vcx);
        pids
    };
    let (wb, cx) = window(cx, &home, &dir, &sock);
    wait_ticking(cx, "all back in their places", |cx| {
        wb.read_with(cx, |wb, _| wb.editor_terminal_count() == 1 && wb.chrome.detached.len() == 1 && wb.terminals.len() == 1)
    });
    let (group_term, window_term, panel_term) =
        wb.read_with(cx, |wb, _| (wb.editor_terminals_for_test()[0].clone(), wb.chrome.detached[0].term.clone(), wb.terminals[0].clone()));
    for term in [&group_term, &window_term, &panel_term] {
        let shown = cx.update(|_, cx| term.read(cx).scrollback_text() + &term.read(cx).screen_text());
        assert!(shown.contains("Reconnected to terminal session") && !shown.contains("Previous session ended"), "{shown}");
    }
    assert_eq!(pid_of(&group_term, cx, &dir.join("pid-group-2")), in_group, "the editor group's terminal is the same shell");
    assert_eq!(pid_of(&window_term, cx, &dir.join("pid-window-2")), in_window, "the window's terminal is the same shell");
    assert_eq!(pid_of(&panel_term, cx, &dir.join("pid-panel-2")), in_panel, "the panel's terminal is the same shell");
}

/// `terminal.persistentSessionTimeout: 0`: quitting does not keep the terminals; the next start has a new shell.
#[gpui::test]
fn a_timeout_of_zero_does_not_keep_terminals(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-zero-home");
    let dir = crate::qa_workbench_tests::project("termd-zero");
    let sock = daemon("zero");
    let (wb, vcx, pid) = window_with_terminal(cx, &home, &dir, &sock, "pid-1");
    vcx.update(|_, cx| {
        let mut s = cx.global::<Settings>().clone();
        s.terminal_persistent_session_timeout = 0;
        cx.set_global(s);
    });
    quit(wb, vcx);
    wait_ticking(vcx, "the shell ended with the app", |_| !alive(&pid));
}

/// A window of the SSH folder `path` on the test host, connected with the folder's saved session if there is one.
fn ssh_window<'a>(cx: &'a mut gpui::TestAppContext, home: &std::path::Path, path: &str) -> (Entity<Workbench>, &'a mut gpui::VisualTestContext) {
    let (wb, vcx) = crate::qa_workbench_tests::setup_persistent(cx, home);
    restore_on(vcx);
    let p = path.to_string();
    wb.update_in(vcx, |wb, window, cx| {
        wb.remote.pending_path = Some(p);
        wb.connect(crate::test_sshd::ALIAS.into(), window, cx);
    });
    crate::qa_integration_tests::wait_secs(vcx, 60, "connected", |cx| wb.read_with(cx, |wb, cx| wb.remote.host.is_remote() && wb.root(cx).is_some()));
    (wb, vcx)
}

/// An SSH folder: after a restart, the window resumes its session on the host's agent daemon and takes its terminal
/// back, the same process; the window it replaced was gone (no `Bye`), so the session was kept.
#[gpui::test]
fn an_ssh_folders_terminal_is_taken_back_after_a_restart(cx: &mut gpui::TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("term-reattach-ssh") else { return };
    let home = crate::qa_workbench_tests::fresh("termd-ssh-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.to_string_lossy().into_owned();
    let first = {
        let (wb, vcx) = ssh_window(cx, &home, &path);
        wb.update_in(vcx, |wb, window, cx| wb.new_terminal_launch(None, crate::terminal::Launch::default(), window, cx));
        crate::qa_integration_tests::wait_secs(vcx, 30, "its token", |cx| {
            wb.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).token().is_some()))
        });
        let term = wb.read_with(vcx, |wb, _| wb.terminals[0].clone());
        let pid = pid_of(&term, vcx, &dir.join("pid-1"));
        // The shell prints only when the test releases it, after the window is gone.
        let (release, printed) = (dir.join("release"), dir.join("printed"));
        make_fifo(&release);
        term.update(vcx, |t, _| t.send(&format!("read _ < {}; echo printed-while-away; touch {}\n", release.display(), printed.display())));
        // The command reached the host (the shell echoed it) before the app goes.
        crate::qa_integration_tests::wait_secs(vcx, 30, "the command echoed", |cx| {
            cx.update(|_, cx| term.read(cx).scrollback_text() + &term.read(cx).screen_text()).contains("read _")
        });
        // Nothing of the window may outlive it here: its connection must go as a quitting app's does.
        drop(term);
        quit_over_ssh(wb, vcx);
        wait_for_bridge_gone(&sshd);
        std::fs::write(&release, "go\n").unwrap();
        wait_for_file(&printed);
        pid
    };
    let (wb, cx) = ssh_window(cx, &home, &path);
    crate::qa_integration_tests::wait_secs(cx, 30, "the terminal taken back", |cx| text(&wb, cx).contains("printed-while-away"));
    let shown = text(&wb, cx);
    assert!(shown.contains("Reconnected to terminal session") && !shown.contains("Previous session ended"), "{shown}");
    let term = wb.read_with(cx, |wb, _| wb.terminals[0].clone());
    assert_eq!(pid_of(&term, cx, &dir.join("pid-2")), first, "the same shell process on the host");
}

/// An SSH workspace file with two folders: after a restart, reopening the workspace file (as Recents and a restart do)
/// resumes the session its terminals were kept in, not only reopening a single folder.
#[gpui::test]
fn an_ssh_workspaces_terminal_is_taken_back_after_a_restart(cx: &mut gpui::TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("term-reattach-ssh-ws") else { return };
    let home = crate::qa_workbench_tests::fresh("termd-ssh-ws-home");
    let dir = sshd.dir.join("wsproject");
    for d in ["a", "b"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let file = dir.join("both.code-workspace");
    std::fs::write(&file, "{ \"folders\": [ { \"path\": \"a\" }, { \"path\": \"b\" } ] }\n").unwrap();
    let path = file.to_string_lossy().into_owned();
    let both_open = |wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext| wb.read_with(cx, |wb, cx| wb.all_roots(cx).len() == 2);
    let first = {
        let (wb, vcx) = ssh_window(cx, &home, &path);
        crate::qa_integration_tests::wait_secs(vcx, 30, "both folders", |cx| both_open(&wb, cx));
        wb.update_in(vcx, |wb, window, cx| wb.new_terminal_launch(None, crate::terminal::Launch::default(), window, cx));
        crate::qa_integration_tests::wait_secs(vcx, 30, "its token", |cx| {
            wb.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).token().is_some()))
        });
        let term = wb.read_with(vcx, |wb, _| wb.terminals[0].clone());
        let pid = pid_of(&term, vcx, &dir.join("pid-1"));
        drop(term);
        quit_over_ssh(wb, vcx);
        wait_for_bridge_gone(&sshd);
        pid
    };
    let (wb, cx) = ssh_window(cx, &home, &path);
    crate::qa_integration_tests::wait_secs(cx, 30, "the terminal taken back", |cx| text(&wb, cx).contains("Reconnected to terminal session"));
    let term = wb.read_with(cx, |wb, _| wb.terminals[0].clone());
    assert_eq!(pid_of(&term, cx, &dir.join("pid-2")), first, "the same shell process on the host");
}

/// The host side of an SSH restart, without a window: a connection kept for the next start (no `Bye`) leaves its shell
/// and that shell's output to the host's agent daemon; a new connection to the same session adopts the shell with its
/// token and gets what it printed meanwhile.
#[test]
fn an_ssh_session_kept_for_a_restart_hands_its_shell_to_the_next_connection() {
    let Some(sshd) = crate::test_sshd::start("term-adopt-ssh") else { return };
    let bundle = crate::bundled_agents::discover();
    let session = host::random_token();
    let marker = sshd.dir.join("adopt-marker");
    let read_until = |pty: &host::Pty, want: &str| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut seen = String::new();
        while !seen.contains(want) {
            assert!(std::time::Instant::now() < deadline, "waited for {want:?}, got {seen:?}");
            if let Ok(host::PtyEvent::Output(d)) = pty.events.recv_timeout(std::time::Duration::from_millis(200)) {
                seen.push_str(&String::from_utf8_lossy(&d));
            }
        }
    };
    let spec = || host::PtySpec { cols: 80, rows: 24, shell: Some("/bin/sh".into()), ..Default::default() };
    let (id, token) = {
        let first = host::ssh::connect_session(crate::test_sshd::ALIAS, &bundle, Some(session.clone()), |_| {}).unwrap();
        let pty = first.pty_spawn_ex(spec()).unwrap();
        let token = first.pty_token(pty.id).unwrap();
        let release = sshd.dir.join("release");
        make_fifo(&release);
        first.pty_input(pty.id, format!("echo $$ > {}; read _ < {}; echo printed-while-away\n", marker.display(), release.display()).into_bytes());
        read_until(&pty, "read _");
        first.keep_for(300);
        first.keep_session();
        (pty.id, token)
    };
    wait_for_bridge_gone(&sshd);
    std::fs::write(sshd.dir.join("release"), "go\n").unwrap();
    let second = host::ssh::connect_session(crate::test_sshd::ALIAS, &bundle, Some(session), |_| {}).unwrap();
    let host::TakenBack { pty: back, .. } = second.pty_adopt(id, token.0, token.1).unwrap();
    read_until(&back, "printed-while-away");
    let pid = std::fs::read_to_string(&marker).unwrap().trim().to_string();
    second.pty_input(id, b"echo still-the-same-$$\n".to_vec());
    read_until(&back, &format!("still-the-same-{pid}"));
}

/// A daemon connection whose answers the test chooses: what it lists, and what taking each terminal back gives.
struct ScriptedDaemon {
    info: proto::HostInfo,
    listed: Vec<u32>,
    refuse_with: fn() -> host::HostError,
    killed: Mutex<Vec<u32>>,
}

impl ScriptedDaemon {
    fn new(listed: Vec<u32>, refuse_with: fn() -> host::HostError) -> Self {
        let info = proto::HostInfo { version: 0, os: "linux".into(), arch: "x86_64".into(), home: "/".into(), hostname: "d".into(), resumed: true };
        Self { info, listed, refuse_with, killed: Mutex::new(Vec::new()) }
    }
}

impl Host for ScriptedDaemon {
    fn info(&self) -> &proto::HostInfo {
        &self.info
    }
    fn label(&self) -> String {
        "scripted".into()
    }
    fn is_remote(&self) -> bool {
        false
    }
    fn call(&self, req: proto::Request) -> host::Result<proto::Response> {
        match req {
            proto::Request::PtyList => Ok(proto::Response::PtyList(self.listed.clone())),
            other => unimplemented!("{other:?}"),
        }
    }
    fn search(&self, _: proto::SearchQuery) -> host::Result<host::SearchStream> {
        unimplemented!()
    }
    fn hash_tree(&self, _: &str, _: Vec<String>, _: bool, _: u32, _: Option<Vec<String>>) -> host::Result<host::HashStream> {
        unimplemented!()
    }
    fn cancel(&self, _: u32) {}
    fn pty_spawn(&self, _: u16, _: u16, _: Option<String>, _: Option<String>) -> host::Result<host::Pty> {
        unimplemented!()
    }
    fn pty_adopt(&self, _: u32, _: String, _: String) -> host::Result<host::TakenBack> {
        Err((self.refuse_with)())
    }
    fn pty_input(&self, _: u32, _: Vec<u8>) {}
    fn pty_resize(&self, _: u32, _: u16, _: u16) {}
    fn pty_kill(&self, pty: u32) {
        self.killed.lock().unwrap().push(pty);
    }
    fn watch(&self, _: Vec<String>) {}
    fn fs_events(&self) -> std::sync::mpsc::Receiver<host::FsChanges> {
        std::sync::mpsc::channel().1
    }
    fn status_events(&self) -> std::sync::mpsc::Receiver<host::ConnStatus> {
        std::sync::mpsc::channel().1
    }
    fn proc_spawn(&self, _: &str, _: Vec<String>, _: Option<String>) -> host::Result<host::Proc> {
        unimplemented!()
    }
    fn proc_input(&self, _: u32, _: Vec<u8>) {}
    fn proc_kill(&self, _: u32) {}
}

/// A shell is ended only when the daemon says it is not this window's. A connection that failed while taking it back proves
/// nothing, and the user's running programs must survive it.
#[test]
fn a_failed_connection_never_ends_the_shells_it_could_not_take_back() {
    let token = |pty| (Slot::Panel(0), SavedPty { pty, instance: "i".into(), secret: "s".into() });
    let tokens = [token(1)];

    let hiccup = ScriptedDaemon::new(vec![1, 2], || host::HostError::Disconnected("pipe closed".into()));
    let adopted = adopt_all(&hiccup, &tokens);
    assert!(adopted.back.is_empty() && adopted.gone.is_empty(), "nothing taken back, nothing proven gone");
    assert!(hiccup.killed.lock().unwrap().is_empty(), "nothing was proven about shell 1: it lives");

    let refused = ScriptedDaemon::new(vec![1, 2], || host::HostError::Op(proto::Error::PermissionDenied("not this session's".into())));
    let adopted = adopt_all(&refused, &tokens);
    assert!(adopted.back.is_empty());
    assert_eq!(adopted.gone, vec![Slot::Panel(0)], "refused: its process is not one of the daemon's");

    let elsewhere = ScriptedDaemon::new(vec![1], || host::HostError::Op(proto::Error::AlreadyExists("another connection has it".into())));
    assert!(adopt_all(&elsewhere, &tokens).gone.is_empty(), "another connection has it: it runs");
    assert_eq!(*refused.killed.lock().unwrap(), vec![1], "refused: no window can reach it; shell 2 is newer than the saved ones and stays");
}

/// A window on a new SSH session (nothing to resume) holds it as it holds a resumed one. Another window that finds the same id
/// under its folder's key (one window opened both folders in turn, so both keys name its session) gets a session of its own
/// instead of taking over the first window's terminals.
#[gpui::test]
fn a_new_ssh_session_is_not_taken_over_by_another_window(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let open = |cx: &mut gpui::TestAppContext| {
        cx.update(|cx| {
            cx.open_window(gpui::WindowOptions::default(), |window, cx| cx.new(|cx| Workbench::with_state(state::State::in_memory().ok(), None, window, cx)))
                .unwrap()
        })
    };
    let (first, second) = (open(cx), open(cx));
    let session = host::random_token();
    let (one, two) =
        (ui::local_path(&crate::qa_workbench_tests::fresh("new-session-one")), ui::local_path(&crate::qa_workbench_tests::fresh("new-session-two")));
    first
        .update(cx, |wb, window, cx| {
            wb.remote.pending_path = Some(one);
            wb.attach_host(crate::container_monitor::tests::FixtureHost::with_session(&session), "mess-d".into(), window, cx);
        })
        .unwrap();
    let taken = second
        .update(cx, |wb, _, _| {
            wb.persist.state.as_ref().unwrap().set(&remote_session_key("mess-d", &two), &session).unwrap();
            wb.claim_remote_session("mess-d", Some(&two))
        })
        .unwrap();
    assert_eq!(taken, None, "the first window's session stays the first window's");
}

/// Reconnecting resumes the session the window holds, even when its folder's key names another (an older window's).
#[gpui::test]
fn reconnecting_resumes_the_session_the_window_holds(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let (held, older) = (host::random_token(), host::random_token());
    let dir = ui::local_path(&crate::qa_workbench_tests::fresh("reconnect-held-session"));
    let resumed = wb.update_in(cx, |wb, window, cx| {
        wb.remote.pending_path = Some(dir.clone());
        wb.attach_host(crate::container_monitor::tests::FixtureHost::with_session(&held), "mess-d".into(), window, cx);
        wb.persist.state.as_ref().unwrap().set(&remote_session_key("mess-d", &dir), &older).unwrap();
        wb.claim_remote_session("mess-d", Some(&dir))
    });
    assert_eq!(resumed, Some(held));
}

/// A clone is never kept on the terminal daemon (its token is never saved, so nobody would take it back): it runs on the
/// project's own host and ends with the app instead of going on unseen at a password prompt.
#[gpui::test]
fn a_clone_runs_outside_the_daemon_session(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-clone-home");
    let dir = crate::qa_workbench_tests::project("termd-clone");
    let sock = daemon("clone");
    let (wb, cx) = window(cx, &home, &dir, &sock);
    let source = dir.join("no-such-repo").to_string_lossy().into_owned();
    let target = dir.join("cloned").to_string_lossy().into_owned();
    wb.update_in(cx, |wb, window, cx| wb.start_clone(source, target, window, cx));
    // Its end, not its start: git refuses a missing repository at once, and a look in between may come too late to see it run.
    wait_ticking(cx, "git ended", |cx| wb.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).exit_code().is_some())));
    let on_daemon = wb.read_with(cx, |wb, cx| !Arc::ptr_eq(&wb.terminals[0].read(cx).host_for_test(), &wb.remote.host));
    assert!(!on_daemon, "the clone runs on the project's own host, not on the daemon session");
}

/// An agent started from the Agents panel runs on the daemon like a shell: the app quits, and the next window of the folder takes
/// the same process back as its agent (project lock, end observed, history watched), with what is saved of it free of its
/// arguments and environment. A script stands in for the CLI: it writes its pid and waits.
#[gpui::test]
fn an_agent_outlives_its_window_and_comes_back_as_the_windows_agent(cx: &mut gpui::TestAppContext) {
    use super::claude_store::{HistoryMode, Project, Provider};
    let home = crate::qa_workbench_tests::fresh("termd-agent-home");
    let dir = crate::qa_workbench_tests::project("termd-agent");
    let (sock, registry) = daemon_with_registry("agent");
    let cli = home.join("fake-agent");
    let pids = dir.join("agent-pids");
    std::fs::write(&cli, format!("#!/bin/sh\necho \"$CLAUDE_CONFIG_DIR\" > '{}.env'\necho $$ >> '{}'\nexec cat\n", pids.display(), pids.display())).unwrap();
    std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let started = |pids: &std::path::Path| std::fs::read_to_string(pids).unwrap_or_default().lines().map(str::to_owned).collect::<Vec<_>>();

    let (token, agent) = {
        let (wb, vcx) = window(cx, &home, &dir, &sock);
        wb.update_in(vcx, |wb, window, cx| {
            wb.open_agents(cx);
            wb.launch_test_agent(cli.clone(), window, cx);
        });
        wait_ticking(vcx, "the agent's token is saved", |cx| wb.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).token().is_some())));
        wait_for_file(&pids);
        let (term, agent) = wb.read_with(vcx, |wb, _| wb.agent_run_for_test()).expect("the agent runs");
        assert_eq!((agent.provider.as_str(), agent.profile, agent.mode.as_str()), ("claude", 0, "private"));
        assert!(agent.session_id.is_some(), "a new Claude Code session has its id from the start");
        let token = wb.read_with(vcx, |wb, cx| {
            assert_eq!(wb.terminals[0], term);
            wb.terminals[0].read(cx).token().cloned().unwrap()
        });
        // The view holds the daemon connection: nothing of the window may outlive it.
        drop(term);
        let json = wb.read_with(vcx, |wb, _| wb.persist.state.as_ref().unwrap().get(&saved_terminals_key(wb.persist.workspace_id.unwrap())).unwrap());
        let saved = SavedTerminals::parse(&json, 0).unwrap();
        assert_eq!(saved.terminals[0].agent.as_ref(), Some(&agent));
        assert_eq!((saved.terminals[0].shell.as_deref(), saved.terminals[0].args.as_ref()), (None, None), "{json}");
        assert!(!json.contains("--settings") && !json.contains("CLAUDE_CONFIG_DIR") && !json.contains("fake-agent"), "{json}");
        quit(wb, vcx);
        wait_for_detach(&registry);
        (token, agent)
    };
    // The account's environment reaches the agent on the daemon (the profile folder, never saved).
    let profile = Project::new(&home, &dir, Provider::Claude).unwrap().profile(0).canonicalize().unwrap();
    let env = std::fs::read_to_string(dir.join("agent-pids.env")).unwrap();
    assert_eq!(env.trim(), profile.to_string_lossy(), "CLAUDE_CONFIG_DIR is the chosen account's");
    let first = started(&pids);
    assert_eq!(first.len(), 1);
    assert!(alive(&first[0]), "quitting leaves the agent running");

    let (wb, cx) = window(cx, &home, &dir, &sock);
    wait_ticking(cx, "the agent taken back", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 1 && wb.agent_run_for_test().is_some()));
    let (term, back) = wb.read_with(cx, |wb, _| wb.agent_run_for_test()).unwrap();
    wb.read_with(cx, |wb, cx| {
        assert_eq!(wb.terminals[0], term, "the panel's agent is the terminal taken back");
        assert_eq!(term.read(cx).token(), Some(&token), "the same PTY");
    });
    assert_eq!(back, agent, "same CLI, account, history and conversation");
    assert_eq!(started(&pids), first, "the same process: nothing was started again");
    let project = Project::new(&home, &dir, Provider::Claude).unwrap();
    assert!(project.lock().is_err(), "the project is locked while its agent runs");

    // Its history is watched again: the conversation's transcript appearing shows up in the panel.
    let id = agent.session_id.clone().unwrap();
    let transcript = project.watch_paths(0, HistoryMode::Private, Some(&id))[1].1.clone();
    std::fs::write(&transcript, "").unwrap();
    wait_ticking(cx, "the panel lists the conversation", |cx| wb.read_with(cx, |wb, _| wb.agent_session_ids_for_test().contains(&id)));

    // Its end is observed again: the panel's run is over and the lock is released.
    wb.update(cx, |wb, cx| wb.terminals[0].read(cx).kill());
    wait_ticking(cx, "the agent's end is noticed", |cx| wb.read_with(cx, |wb, _| wb.agent_run_for_test().is_none()));
    assert!(project.lock().is_ok());
}

/// The update from 0.14.0 while its Claude Code tab runs: the daemon kept the process, and 0.14.0 saved the tab as an ordinary
/// terminal (the CLI and its account's arguments). The next window takes the same process back as its agent, on the account its
/// arguments name, and saves it as the agent from then on, never as the CLI with its arguments.
#[gpui::test]
fn a_running_claude_tab_saved_by_0_14_comes_back_as_the_windows_agent(cx: &mut gpui::TestAppContext) {
    use super::claude_store::{HistoryMode, Project, Provider};
    let home = crate::qa_workbench_tests::fresh("termd-agent014-home");
    let dir = crate::qa_workbench_tests::project("termd-agent014");
    let (sock, registry) = daemon_with_registry("agent014");
    std::fs::create_dir_all(home.join("bin")).unwrap();
    let cli = home.join("bin").join("claude");
    let pids = dir.join("agent014-pids");
    std::fs::write(&cli, format!("#!/bin/sh\necho $$ >> '{}'\nexec cat\n", pids.display())).unwrap();
    std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let id = "8c0c2a3e-1111-4222-8333-944455556666";
    let project = Project::new(&home, &dir, Provider::Claude).unwrap();
    let args = vec!["--settings".to_string(), project.settings(1, HistoryMode::Private).to_string(), "--session-id".into(), id.into()];
    {
        let (wb, vcx) = window(cx, &home, &dir, &sock);
        let launch = crate::terminal::Launch { shell: Some(ui::local_path(&cli)), args: Some(args), env: Vec::new(), color: None };
        wb.update_in(vcx, |wb, window, cx| wb.new_terminal_launch(Some(ui::local_path(&dir)), launch, window, cx));
        wait_ticking(vcx, "its token is saved", |cx| wb.read_with(cx, |wb, cx| wb.terminals[0].read(cx).token().is_some()));
        wait_for_file(&pids);
        let json = saved_json(&wb, vcx);
        assert!(json.contains("--session-id") && !json.contains("\"agent\""), "saved as 0.14.0 did: {json}");
        quit(wb, vcx);
        wait_for_detach(&registry);
    }
    let first = std::fs::read_to_string(&pids).unwrap();
    let (wb, cx) = window(cx, &home, &dir, &sock);
    crate::qa_integration_tests::wait_secs_describing(
        cx,
        10,
        "the agent taken back",
        |cx| {
            wb.read_with(cx, |wb, cx| {
                format!(
                    "{} terminals, token {:?}, {:?}",
                    wb.terminals.len(),
                    wb.terminals.first().map(|t| t.read(cx).token().is_some()),
                    wb.persist.state.as_ref().unwrap().get(&saved_terminals_key(wb.persist.workspace_id.unwrap()))
                )
            })
        },
        |cx| {
            cx.executor().advance_clock(std::time::Duration::from_millis(300));
            wb.read_with(cx, |wb, _| wb.terminals.len() == 1 && wb.agent_run_for_test().is_some())
        },
    );
    let (_, back) = wb.read_with(cx, |wb, _| wb.agent_run_for_test()).unwrap();
    assert_eq!(back, crate::terminal_session::AgentRef { provider: "claude".into(), profile: 1, mode: "private".into(), session_id: Some(id.into()) });
    assert_eq!(std::fs::read_to_string(&pids).unwrap(), first, "the same process: nothing was started again");
    wb.update(cx, |wb, cx| wb.persist_terminals(cx));
    let json = saved_json(&wb, cx);
    assert!(!json.contains("--settings") && !json.contains("--session-id") && !json.contains("bin/claude"), "{json}");
}

/// A script that stands in for an agent CLI: it waits for input.
fn fake_cli(home: &std::path::Path) -> std::path::PathBuf {
    let cli = home.join("fake-agent");
    std::fs::write(&cli, "#!/bin/sh\nexec cat\n").unwrap();
    std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    cli
}

/// What the window saved of its panel's terminals.
fn saved_json(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) -> String {
    wb.read_with(cx, |wb, _| wb.persist.state.as_ref().unwrap().get(&saved_terminals_key(wb.persist.workspace_id.unwrap())).unwrap())
}

/// An agent that has ended is a plain terminal: what is saved of it holds neither the agent nor the CLI and its arguments
/// (the account's settings, the session id), so a restart never starts the CLI again without its account.
#[gpui::test]
fn an_ended_agent_is_saved_without_its_program_or_arguments(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-agent-end-home");
    let dir = crate::qa_workbench_tests::project("termd-agent-end");
    let sock = daemon("agent-end");
    let cli = fake_cli(&home);
    let (wb, cx) = window(cx, &home, &dir, &sock);
    wb.update_in(cx, |wb, window, cx| {
        wb.open_agents(cx);
        wb.launch_test_agent(cli, window, cx);
    });
    wait_ticking(cx, "the agent runs", |cx| wb.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).token().is_some())));
    wb.update(cx, |wb, cx| wb.terminals[0].read(cx).kill());
    wait_ticking(cx, "the agent ended", |cx| wb.read_with(cx, |wb, cx| wb.agent_run_for_test().is_none() && wb.terminals[0].read(cx).has_exited()));
    let json = saved_json(&wb, cx);
    let saved = SavedTerminals::parse(&json, 0).unwrap();
    assert_eq!(saved.terminals.len(), 1, "{json}");
    let t = &saved.terminals[0];
    assert_eq!((t.shell.as_deref(), t.args.as_ref(), t.agent.as_ref()), (None, None, None), "{json}");
    assert!(!json.contains("--settings") && !json.contains("--session-id") && !json.contains("fake-agent"), "{json}");
}

/// A kept agent that cannot be this window's agent again (its project is locked elsewhere) comes back as a plain terminal,
/// but what is saved of it still names the agent, so a later start can still find its conversation.
#[gpui::test]
fn an_agent_taken_back_as_a_plain_terminal_keeps_what_is_saved_of_it(cx: &mut gpui::TestAppContext) {
    use super::claude_store::{Project, Provider};
    let home = crate::qa_workbench_tests::fresh("termd-agent-locked-home");
    let dir = crate::qa_workbench_tests::project("termd-agent-locked");
    let (sock, registry) = daemon_with_registry("agent-locked");
    let cli = fake_cli(&home);
    let agent = {
        let (wb, vcx) = window(cx, &home, &dir, &sock);
        wb.update_in(vcx, |wb, window, cx| {
            wb.open_agents(cx);
            wb.launch_test_agent(cli, window, cx);
        });
        wait_ticking(vcx, "its token is saved", |cx| wb.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).token().is_some())));
        let agent = wb.read_with(vcx, |wb, _| wb.agent_run_for_test()).unwrap().1;
        quit(wb, vcx);
        wait_for_detach(&registry);
        agent
    };
    let held = Project::new(&home, &dir, Provider::Claude).unwrap().lock().expect("the lock is free while the app is away");
    let (wb, cx) = window(cx, &home, &dir, &sock);
    wait_ticking(cx, "the terminal taken back", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 1));
    assert!(wb.read_with(cx, |wb, _| wb.agent_run_for_test().is_none()), "not this window's agent: its project is locked");
    wb.update(cx, |wb, cx| wb.persist_terminals(cx));
    let json = saved_json(&wb, cx);
    assert_eq!(SavedTerminals::parse(&json, 0).unwrap().terminals[0].agent.as_ref(), Some(&agent), "{json}");
    drop(held);
}

/// A window of `dir` that looks for its terminal daemon the way the app does: on the socket of this protocol (`ours`), else on
/// the socket without a version that every release up to 0.14.0 used (`legacy`).
fn versioned_window<'a>(
    cx: &'a mut gpui::TestAppContext,
    home: &std::path::Path,
    dir: &std::path::Path,
    ours: &std::path::Path,
    legacy: &std::path::Path,
) -> (Entity<Workbench>, &'a mut gpui::VisualTestContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, home);
    restore_on(cx);
    let (ours, legacy) = (ours.to_path_buf(), legacy.to_path_buf());
    wb.update(cx, |wb, _| wb.use_terminal_daemons_for_test(ours, legacy));
    crate::qa_workbench_tests::open(&wb, dir, cx);
    wait_ticking(cx, "the window's daemon session", |cx| wb.read_with(cx, |wb, _| wb.persist.term_daemon.is_some()));
    (wb, cx)
}

/// The update users will make next: 0.14.0 kept its terminals on the daemon of the socket without a version, and the new
/// version (the same protocol) takes them back from there; it starts no daemon of its own beside one that holds them.
#[gpui::test]
fn an_update_from_the_unversioned_socket_keeps_its_terminals(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-legacy-home");
    let dir = crate::qa_workbench_tests::project("termd-legacy");
    let (legacy, registry) = daemon_with_registry("legacy");
    assert_eq!(legacy.file_name().unwrap(), agent::daemon::LEGACY_SOCKET);
    let ours = legacy.with_file_name(agent::daemon::socket_name(proto::VERSION));
    let first = {
        let (wb, vcx, pid) = window_with_terminal(cx, &home, &dir, &legacy, "pid-1");
        quit(wb, vcx);
        wait_for_detach(&registry);
        pid
    };

    let (wb, cx) = versioned_window(cx, &home, &dir, &ours, &legacy);
    wait_ticking(cx, "the terminal taken back", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 1));
    wait_notice(&wb, cx, "Reconnected to terminal session");
    assert_eq!(shell_pid(&wb, cx, &dir.join("pid-2")), first, "the same shell process");
    assert!(agent::daemon::connect(&ours).is_err(), "no daemon of its own beside the one that holds the terminals");
    // New terminals of the window run there too, kept like the others.
    wb.update_in(cx, |wb, window, cx| wb.new_terminal_launch(None, crate::terminal::Launch::default(), window, cx));
    wait_ticking(cx, "the new terminal's token", |cx| wb.read_with(cx, |wb, cx| wb.terminals.len() == 2 && wb.terminals[1].read(cx).token().is_some()));
    assert!(alive(&first));
}

/// A socket where something listens and hangs up at once: a daemon that answered and then failed.
fn hanging_up_daemon(sock: &std::path::Path) {
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(sock);
    let listener = std::os::unix::net::UnixListener::bind(sock).unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            drop(stream);
        }
    });
}

/// A saved Claude Code agent with a token restores: started again on its conversation only when the daemons proved its process
/// gone; when they could not be asked (the old daemon answered and failed, another window holds the session), it may still run
/// there, and a second copy on the same conversation must not start: a shell that says so takes its place.
#[gpui::test]
fn an_agent_whose_process_may_still_run_is_never_started_again(cx: &mut gpui::TestAppContext) {
    use super::claude_store::{HistoryMode, Project, Provider};
    let home = crate::qa_workbench_tests::fresh("termd-unproven-home");
    let dir = crate::qa_workbench_tests::project("termd-unproven");
    let id = "9d0c2a3e-1111-4222-8333-944455556666";
    let project = Project::new(&home, &dir, Provider::Claude).unwrap();
    let transcript = project.watch_paths(0, HistoryMode::Private, Some(id))[1].1.clone();
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "").unwrap();
    let agent = crate::terminal_session::AgentRef { provider: "claude".into(), profile: 0, mode: "private".into(), session_id: Some(id.into()) };
    for case in ["proven gone", "old daemon failed", "session held by another window"] {
        let tag = case.split(' ').nth(1).unwrap();
        let out = home.join(format!("args-{tag}"));
        let cli = home.join(format!("cli-{tag}"));
        std::fs::write(&cli, format!("#!/bin/sh\necho started > '{}'\nexec cat\n", out.display())).unwrap();
        std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let sock = daemon(&format!("unp-{tag}"));
        let legacy = sock.with_file_name("l.sock");
        if case == "old daemon failed" {
            hanging_up_daemon(&legacy);
        }
        let (wb, cx) = window(cx, &home, &dir, &sock);
        let session = new_session();
        if case == "session held by another window" {
            assert!(claim(&session));
        }
        let saved = SavedTerminal {
            cwd: Some(ui::local_path(&dir)),
            agent: Some(agent.clone()),
            token: Some(SavedPty { pty: 7, instance: "ab".into(), secret: "cd".into() }),
            ..Default::default()
        };
        let json = SavedTerminals { version: 1, active: 0, terminals: vec![saved], session: Some(session.clone()) }.to_json().unwrap();
        wb.update_in(cx, |wb, window, cx| {
            wb.use_test_cli(cli.clone());
            if case == "old daemon failed" {
                wb.use_terminal_daemons_for_test(sock.clone(), legacy.clone());
            }
            let ws = wb.persist.workspace_id.unwrap();
            wb.persist.state.as_ref().unwrap().set(&saved_terminals_key(ws), &json).unwrap();
            wb.terminals.clear();
            wb.restore_terminals(ws, window, cx);
        });
        wait_ticking(cx, "the terminal restored", |cx| wb.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).pty_handle().is_some())));
        if case == "proven gone" {
            wait_ticking(cx, "the agent started again", |_| out.exists());
            assert!(wb.read_with(cx, |wb, _| wb.agent_run_for_test().is_some()), "{case}");
        } else {
            let said = lost_conversation_notice();
            wait_ticking(cx, "the notice", |cx| wb.read_with(cx, |wb, cx| wb.terminals[0].read(cx).scrollback_text().contains(&said)));
            assert!(wb.read_with(cx, |wb, _| wb.agent_run_for_test().is_none()), "{case}");
            assert!(!out.exists(), "{case}: the CLI was not started");
            release(&session);
        }
        close(wb, cx);
    }
}

/// A daemon on `sock` that speaks another protocol: it answers every hello with a version mismatch, after `first_hello` has run
/// (once).
fn mismatching_daemon(sock: &std::path::Path, first_hello: impl FnOnce() + Send + 'static) {
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(sock);
    let listener = std::os::unix::net::UnixListener::bind(sock).unwrap();
    std::thread::spawn(move || {
        let mut first_hello = Some(first_hello);
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut r = std::io::BufReader::new(stream.try_clone().unwrap());
            let Ok(Some(proto::Frame { id, body: proto::Request::Hello { client_version, .. } })) = proto::read_frame::<proto::Request>(&mut r) else {
                continue;
            };
            if let Some(f) = first_hello.take() {
                f();
            }
            let refused = proto::Response::Error(proto::Error::VersionMismatch { agent: proto::VERSION + 1, client: client_version });
            let _ = proto::write_frame(&mut stream, &proto::Frame { id, body: &refused });
        }
    });
}

/// A socket in front of the daemon on `daemon` that writes down the requests it passes on.
#[cfg(unix)]
fn recorded(daemon: &std::path::Path) -> (std::path::PathBuf, std::sync::Arc<std::sync::Mutex<Vec<proto::Request>>>) {
    use std::os::unix::net::{UnixListener, UnixStream};
    wait_for_file(daemon);
    let front = daemon.with_file_name("recorded.sock");
    let listener = UnixListener::bind(&front).unwrap();
    let requests: std::sync::Arc<std::sync::Mutex<Vec<proto::Request>>> = Default::default();
    let (seen, daemon) = (requests.clone(), daemon.to_path_buf());
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let mut server = UnixStream::connect(&daemon).unwrap();
            let (mut answers, mut back) = (server.try_clone().unwrap(), client.try_clone().unwrap());
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut answers, &mut back);
                let _ = back.shutdown(std::net::Shutdown::Both);
            });
            let seen = seen.clone();
            std::thread::spawn(move || {
                let mut client = std::io::BufReader::new(client);
                while let Ok(Some(frame)) = proto::read_frame::<proto::Request>(&mut client) {
                    if proto::write_frame(&mut server, &frame).is_err() {
                        break;
                    }
                    seen.lock().unwrap().push(frame.body);
                }
                let _ = server.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    (front, requests)
}

/// The daemon may be of an older release, which does not know the requests of an undo: a window whose terminals run on it does
/// its file operations in its own process.
#[cfg(unix)]
#[gpui::test]
fn file_operations_of_a_window_with_a_daemon_never_reach_it(cx: &mut gpui::TestAppContext) {
    use crate::tree::TreeEvent;
    let home = crate::qa_workbench_tests::fresh("termd-files-home");
    let dir = crate::qa_workbench_tests::project("termd-files");
    let (sock, requests) = recorded(&daemon("files"));
    let (wb, cx, _) = window_with_terminal(cx, &home, &dir, &sock, "pid");
    let undo = |wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext| {
        wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("File: Undo File Operation", window, cx));
    };
    cx.update(|_, cx| {
        cx.update_global::<Settings, _>(|s, _| {
            s.enable_trash = true;
            s.confirm_delete = false;
        })
    });
    let new = dir.join("new.txt");
    wb.update_in(cx, |wb, window, cx| {
        let dir = crate::ui::local_path(&dir);
        wb.finish_input(super::super::types::InputPurpose::Create { dir, is_dir: false }, "new.txt".into(), window, cx)
    });
    wait_ticking(cx, "the new file", |_| new.exists());
    cx.run_until_parked();
    wb.update_in(cx, |wb, window, cx| wb.tree_event_for_test(TreeEvent::Delete(crate::ui::local_path(&new), false), window, cx));
    wait_ticking(cx, "the delete", |_| !new.exists());
    cx.run_until_parked();
    undo(&wb, cx);
    wait_ticking(cx, "the file to come back", |_| new.exists());
    cx.run_until_parked();
    undo(&wb, cx);
    wait_ticking(cx, "the new file to be removed again", |_| !new.exists());
    cx.run_until_parked();

    let requests = requests.lock().unwrap();
    assert!(requests.iter().any(|r| matches!(r, proto::Request::PtySpawnEx { .. })), "the terminal runs on the daemon: {requests:?}");
    let known = |r: &proto::Request| {
        use proto::Request as R;
        matches!(
            r,
            R::Hello { .. }
                | R::Bye
                | R::Ping
                | R::KeepFor { .. }
                | R::PtySpawn { .. }
                | R::PtySpawnEx { .. }
                | R::PtyInput { .. }
                | R::PtyResize { .. }
                | R::PtyKill { .. }
                | R::PtyStatus { .. }
                | R::PtyToken { .. }
                | R::PtyAttach { .. }
                | R::PtyList
        )
    };
    let other: Vec<_> = requests.iter().filter(|r| !known(r)).collect();
    assert!(other.is_empty(), "only terminals are the daemon's: {other:?}");
}

/// The daemon on the socket without a version speaks another protocol: the window starts a daemon of its own on its versioned
/// socket, so its terminals are kept from the first launch, and the old daemon is noted as the one to end after the revive.
#[gpui::test]
fn a_mismatch_starts_a_persistent_daemon_of_our_own(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-mismatch-home");
    let dir = crate::qa_workbench_tests::project("termd-mismatch");
    let base = crate::test_tmp::root().join("app-termd-mismatch");
    let _ = std::fs::remove_dir_all(&base);
    let (legacy, ours) = (base.join(agent::daemon::LEGACY_SOCKET), base.join(agent::daemon::socket_name(proto::VERSION)));
    let registry = std::sync::Arc::new(agent::daemon::Registry::default());
    // What `connect_or_start` would start (this executable with `--daemon`, which a test binary is not): our daemon, started
    // once the window has asked the old one, so it is found only by starting.
    let (ours2, shared) = (ours.clone(), registry.clone());
    mismatching_daemon(&legacy, move || {
        let sock = ours2.clone();
        std::thread::spawn(move || agent::daemon::run_with(&sock, shared));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while agent::daemon::connect(&ours2).is_err() {
            assert!(std::time::Instant::now() < deadline, "our daemon did not start");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
    // A second project of the handover that has not come back keeps what is known of the old daemon to be looked at.
    let paths = vec![ui::local_path(&dir), "/not-back-yet".to_string()];
    cx.update(|cx| crate::update_restart::old_daemon::arm(None, paths, cx));

    let (wb, cx) = versioned_window(cx, &home, &dir, &ours, &legacy);
    assert!(registry.any_attached(), "the window's session is on our own daemon");
    wb.update_in(cx, |wb, window, cx| wb.new_terminal_launch(None, crate::terminal::Launch::default(), window, cx));
    wait_ticking(cx, "its token: a kept terminal", |cx| wb.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).token().is_some())));
    // The old daemon is the process behind the old socket: a test's daemons are threads of this process, which is never ended.
    let noted = cx.update(|_, cx| crate::update_restart::old_daemon::pid_for_test(cx));
    assert_eq!(noted, Some(std::process::id()));
}

/// After an update to another protocol, the daemon of the version before (its pid handed over) ends once every project of the
/// handover has revived its terminals elsewhere: its agent has started again on its conversation, so it never runs twice;
/// while a project of the handover has not come back yet, the old daemon is left alone.
#[gpui::test]
fn the_old_daemon_ends_only_after_revive(cx: &mut gpui::TestAppContext) {
    use super::claude_store::{HistoryMode, Project, Provider};
    let home = crate::qa_workbench_tests::fresh("termd-old-home");
    let dir = crate::qa_workbench_tests::project("termd-old");
    let other = crate::qa_workbench_tests::project("termd-old-other");
    let (ours, _) = daemon_with_registry("old-ours");
    // The old version's daemon: a process of its own that refuses our protocol on its socket beside ours. The last run's
    // terminals are kept on a socket of its own elsewhere (this version could not reach them through the refusing one).
    let refusing = ours.with_file_name(agent::daemon::socket_name(proto::VERSION + 1));
    let old_sock = old_daemon_dir("old").join(agent::daemon::socket_name(proto::VERSION));
    let mut old = old_daemon_process(&old_sock, Some(&refusing));
    let running = |old: &mut Ends| old.0.try_wait().unwrap().is_none();
    let cli = home.join("fake-agent");
    let pids = dir.join("agent-pids");
    std::fs::write(&cli, format!("#!/bin/sh\necho $$ >> '{}'\nexec cat\n", pids.display())).unwrap();
    std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let started = || std::fs::read_to_string(&pids).unwrap_or_default().lines().count();

    // The last run: an agent on the daemon of the version before, whose pid that version hands over.
    let agent = {
        let (wb, vcx) = window(cx, &home, &dir, &old_sock);
        wb.update_in(vcx, |wb, window, cx| {
            wb.open_agents(cx);
            wb.launch_test_agent(cli.clone(), window, cx);
        });
        wait_ticking(vcx, "the agent's token is saved", |cx| wb.read_with(cx, |wb, cx| wb.terminals.first().is_some_and(|t| t.read(cx).token().is_some())));
        let agent = wb.read_with(vcx, |wb, _| wb.agent_run_for_test()).expect("the agent runs").1;
        assert_eq!(wb.read_with(vcx, |wb, _| wb.terminal_daemon_pid()), Some(old.0.id()), "the daemon's pid, from its socket");
        quit(wb, vcx);
        agent
    };
    let id = agent.session_id.clone().expect("a Claude Code session has its id");
    let transcript = Project::new(&home, &dir, Provider::Claude).unwrap().watch_paths(0, HistoryMode::Private, Some(&id))[1].1.clone();
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "").unwrap();
    // The agent is a process of the old daemon: its saved token says the session exists, not that its shell has written its pid yet.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while started() == 0 {
        assert!(std::time::Instant::now() < deadline, "the agent never wrote its pid");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(started(), 1);
    let first = std::fs::read_to_string(&pids).unwrap().lines().next().unwrap().to_string();
    assert!(alive(&first), "quitting leaves the agent running on the old daemon");
    cx.update(|cx| crate::update_restart::old_daemon::arm(Some(old.0.id()), vec![ui::local_path(&dir), ui::local_path(&other)], cx));

    {
        let (wb, vcx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(vcx);
        let sock = ours.clone();
        wb.update(vcx, |wb, _| {
            wb.use_terminal_daemon_for_test(sock);
            wb.use_test_cli(cli.clone());
        });
        crate::qa_workbench_tests::open(&wb, &dir, vcx);
        wait_ticking(vcx, "the agent started again on its conversation", |cx| started() == 2 && wb.read_with(cx, |wb, _| wb.agent_run_for_test().is_some()));
        assert_eq!(wb.read_with(vcx, |wb, _| wb.agent_run_for_test()).unwrap().1, agent);
        for _ in 0..20 {
            vcx.executor().advance_clock(std::time::Duration::from_millis(100));
            vcx.run_until_parked();
        }
        // Still waiting for the other project: nothing was sent to the old daemon (asked of the tracker, not of the signal's timing).
        let waiting = vcx.update(|_, cx| crate::update_restart::old_daemon::pid_for_test(cx));
        assert_eq!(waiting, Some(old.0.id()), "another project of the handover has not come back yet");
        assert!(running(&mut old) && alive(&first));
        close(wb, vcx);
    }
    let (_wb, vcx) = window(cx, &home, &other, &ours);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while running(&mut old) {
        vcx.run_until_parked();
        if std::time::Instant::now() > deadline {
            panic!("the old daemon still runs after every project revived its terminals");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // The old daemon's agent ended with it: the conversation runs once, in the new agent.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while alive(&first) {
        assert!(std::time::Instant::now() < deadline, "the old agent {first} outlived its daemon");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(started(), 2, "nothing else started");
}

/// The app's socket carries the protocol version, and the unversioned one beside it is where 0.14.0's daemon is looked for.
#[test]
fn the_unversioned_socket_is_looked_for_beside_ours() {
    let ours = std::path::PathBuf::from("/state/terminals").join(agent::daemon::socket_name(proto::VERSION));
    let s = Sockets::beside(ours.clone());
    assert_eq!((s.ours, s.legacy), (ours, Some(std::path::PathBuf::from("/state/terminals/d.sock"))));
    assert_eq!(Sockets::beside("/x/d.sock".into()).legacy, None, "never itself");
}

/// A test's old daemon process, ended with the test whatever happens (a failed assertion never leaves it running).
struct Ends(std::process::Child);

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn old_daemon_dir(name: &str) -> std::path::PathBuf {
    let dir = crate::test_tmp::root().join(format!("app-termd-olddir-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn wait_listening(sock: &std::path::Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while agent::daemon::connect(sock).is_err() {
        assert!(std::time::Instant::now() < deadline, "nothing listens on {}", sock.display());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// An old version's daemon in a process of its own (this test binary, running `old_daemon_process_main`): a terminal daemon
/// on `sock`, and with `refusing` a socket on which it answers every hello with a version mismatch, as a daemon of another
/// protocol does.
fn old_daemon_process(sock: &std::path::Path, refusing: Option<&std::path::Path>) -> Ends {
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["workbench::term_daemon_glue::tests::old_daemon_process_main", "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env("CODEYARD_TEST_OLD_DAEMON", sock)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(refusing) = refusing {
        cmd.env("CODEYARD_TEST_OLD_DAEMON_REFUSING", refusing);
    }
    let old = Ends(cmd.spawn().unwrap());
    wait_listening(sock);
    if let Some(refusing) = refusing {
        wait_listening(refusing);
    }
    old
}

/// Not a test: the body of [`old_daemon_process`] (does nothing when run without its variables).
#[test]
#[ignore]
fn old_daemon_process_main() {
    let Some(sock) = std::env::var_os("CODEYARD_TEST_OLD_DAEMON") else { return };
    if let Some(refusing) = std::env::var_os("CODEYARD_TEST_OLD_DAEMON_REFUSING") {
        mismatching_daemon(std::path::Path::new(&refusing), || {});
    }
    let _ = agent::daemon::run(std::path::Path::new(&sock));
}

/// A daemon that answers on a socket beside ours with our own protocol is the daemon of a version this one can talk to: its
/// pid in a handover never makes it end, even when every project came back elsewhere.
#[gpui::test]
fn a_daemon_that_speaks_our_protocol_is_never_ended(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-same-home");
    let dir = crate::qa_workbench_tests::project("termd-same");
    let (ours, _) = daemon_with_registry("same-ours");
    let beside = ours.with_file_name(agent::daemon::socket_name(proto::VERSION - 1));
    let mut old = old_daemon_process(&beside, None);
    cx.update(|cx| crate::update_restart::old_daemon::arm(Some(old.0.id()), vec![ui::local_path(&dir)], cx));
    let (_wb, vcx) = window(cx, &home, &dir, &ours);
    wait_ticking(vcx, "the project restored", |cx| cx.update(|_, cx| crate::update_restart::old_daemon::pid_for_test(cx)).is_none());
    for _ in 0..20 {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(old.0.try_wait().unwrap().is_none(), "a daemon of our protocol is left alone");
}

/// The unversioned socket answers but its daemon fails the handshake (it closes, stalls or says something else): the
/// window runs its terminals without a daemon this time instead of starting a second one, so sessions are never split
/// between two daemons.
#[gpui::test]
fn a_legacy_daemon_that_fails_its_handshake_starts_no_second_daemon(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-legacy-fail-home");
    let dir = crate::qa_workbench_tests::project("termd-legacy-fail");
    let base = old_daemon_dir("legacy-fail");
    let (legacy, ours) = (base.join(agent::daemon::LEGACY_SOCKET), base.join(agent::daemon::socket_name(proto::VERSION)));
    std::fs::create_dir_all(&base).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(&legacy).unwrap();
    // What a wrongly started daemon of ours would be, started once the window has reached the legacy one.
    let registry = std::sync::Arc::new(agent::daemon::Registry::default());
    let (ours2, shared) = (ours.clone(), registry.clone());
    std::thread::spawn(move || {
        let mut started = false;
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            if !std::mem::replace(&mut started, true) {
                let (sock, shared) = (ours2.clone(), shared.clone());
                std::thread::spawn(move || agent::daemon::run_with(&sock, shared));
                wait_listening(&ours2);
            }
            drop(stream); // the handshake fails: the connection closes without an answer
        }
    });
    let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
    restore_on(cx);
    wb.update(cx, |wb, _| wb.use_terminal_daemons_for_test(ours.clone(), legacy.clone()));
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    wait_ticking(cx, "the restore is over", |cx| wb.read_with(cx, |wb, _| !wb.persist.term_restoring));
    assert!(wb.read_with(cx, |wb, _| wb.persist.term_daemon.is_none()), "no daemon this time");
    assert!(!registry.any_attached(), "no session on a second daemon of ours");
}

/// Our daemon runs, but the window's saved session (its live shell) is on the unversioned daemon: it is found there instead
/// of a new empty session on ours.
#[gpui::test]
fn a_saved_session_on_the_unversioned_daemon_is_found_while_ours_runs(cx: &mut gpui::TestAppContext) {
    let home = crate::qa_workbench_tests::fresh("termd-both-home");
    let dir = crate::qa_workbench_tests::project("termd-both");
    let (legacy, legacy_registry) = daemon_with_registry("both");
    let ours = legacy.with_file_name(agent::daemon::socket_name(proto::VERSION));
    let registry = std::sync::Arc::new(agent::daemon::Registry::default());
    let (sock, shared) = (ours.clone(), registry.clone());
    std::thread::spawn(move || agent::daemon::run_with(&sock, shared));
    wait_listening(&ours);
    let first = {
        let (wb, vcx, pid) = window_with_terminal(cx, &home, &dir, &legacy, "pid-1");
        quit(wb, vcx);
        wait_for_detach(&legacy_registry);
        pid
    };
    let (wb, cx) = versioned_window(cx, &home, &dir, &ours, &legacy);
    wait_ticking(cx, "the terminal taken back", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 1));
    assert_eq!(shell_pid(&wb, cx, &dir.join("pid-2")), first, "the same shell, from the unversioned daemon");
    assert!(!registry.any_attached(), "the empty session opened on ours is let go");
}

#[path = "workbench_term_reconnect_tests.rs"]
mod reconnect;

#[path = "workbench_term_link_tests.rs"]
mod link;

#[path = "workbench_remote_open_tests.rs"]
mod remote_open;
