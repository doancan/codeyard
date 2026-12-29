//! Reload Window / Remote: Reconnect and dropped connections, over a real `sshd` and agent daemon: the terminals come back
//! as they were.

use super::*;
use crate::qa_integration_tests::wait_secs;
use crate::terminal::{Launch, TerminalView};
use crate::workbench::Conn;

fn sh() -> Launch {
    Launch { shell: Some("/bin/sh".into()), ..Launch::default() }
}

/// A new terminal in the panel whose token is saved.
pub(super) fn kept_terminal(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) -> Entity<TerminalView> {
    wb.update_in(cx, |wb, window, cx| wb.new_terminal_launch(None, sh(), window, cx));
    let term = wb.read_with(cx, |wb, _| wb.terminals.last().cloned()).expect("a terminal");
    wait_secs(cx, 30, "its token", |cx| term.read_with(cx, |t, _| t.token().is_some()));
    term
}

pub(super) fn shown(term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext) -> String {
    term.read_with(cx, |t, _| t.scrollback_text())
}

pub(super) fn run_line(term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext, line: &str, want: &str) {
    term.update(cx, |t, _| t.send(&format!("{line}\n")));
    wait_secs(cx, 30, want, |cx| shown(term, cx).lines().any(|l| l.trim_end().ends_with(want)));
}

/// Nothing new for a moment: the prompt after the last command is drawn.
fn settled(term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext) -> String {
    let mut last = term.read_with(cx, |t, _| t.state_for_test());
    let mut since = std::time::Instant::now();
    wait_secs(cx, 30, "a quiet terminal", |cx| {
        let now = term.read_with(cx, |t, _| t.state_for_test());
        if now != last {
            (last, since) = (now, std::time::Instant::now());
        }
        since.elapsed() > std::time::Duration::from_millis(400)
    });
    last
}

/// Runs Reload Window and waits until the window is attached to its new connection and its terminals are restored.
pub(super) fn reload(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
    let before = wb.read_with(cx, |wb, _| wb.remote.host.clone());
    wb.update_in(cx, |wb, window, cx| wb.reconnect_host(&ReconnectHost, window, cx));
    wait_secs(cx, 60, "the window attached again", |cx| {
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        wb.read_with(cx, |wb, cx| {
            !Arc::ptr_eq(&wb.remote.host, &before) && wb.root(cx).is_some() && wb.persist.pending_restore.is_none() && !wb.persist.term_restoring
        })
    });
    cx.run_until_parked();
}

/// Reload Window over a live connection: the panel's terminals show the same screen, history, colours, alternate screen and
/// command marks, run the same shells, and output goes on after it.
#[gpui::test]
fn a_reload_brings_every_terminal_back_as_it_was(cx: &mut gpui::TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("term-reload") else { return };
    let home = crate::qa_workbench_tests::fresh("term-reload-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let plain = kept_terminal(&wb, cx);
    let pid = pid_of(&plain, cx, &dir.join("pid-1"));
    run_line(&plain, cx, "i=0; while [ $i -lt 60 ]; do i=$((i+1)); printf '\\033[3%dmline-%d\\033[0m\\n' $((i%7)) $i; done", "line-60");
    // A finished command, as shell integration marks it.
    run_line(&plain, cx, "printf '\\033]133;A\\007$ \\033]133;B\\007marked\\n\\033]133;C\\007out\\n\\033]133;D;3\\007\\n'; echo done-$((1+1))", "done-2");
    let full = kept_terminal(&wb, cx);
    run_line(&full, cx, "echo below-the-program", "below-the-program");
    full.update(cx, |t, _| {
        t.send("printf '\\033[?1049h\\033[2J\\033[H\\033[?2004h\\033[44mfull screen\\033[0m'; read _; printf '\\033[?1049l'; echo left-$((3+4))\n")
    });
    wait_secs(cx, 30, "the full-screen program", |cx| full.read_with(cx, |t, _| t.screen_text().contains("full screen")));
    let before = [settled(&plain, cx), settled(&full, cx)];
    assert!(before[0].contains("line-1") && before[1].contains("ALT_SCREEN"), "the fixture");

    reload(&wb, cx);
    wait_secs(cx, 30, "both terminals", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 2));
    let terms = wb.read_with(cx, |wb, _| wb.terminals.clone());
    let after = [settled(&terms[0], cx), settled(&terms[1], cx)];
    assert_eq!(after[0], before[0], "the plain terminal");
    assert_eq!(after[1], before[1], "the full-screen one");
    // The program is still there, and leaving it shows what was below it.
    run_line(&terms[1], cx, "", "left-7");
    assert!(shown(&terms[1], cx).contains("below-the-program"));
    assert_eq!(pid_of(&terms[0], cx, &dir.join("pid-2")), pid, "the same shell");
    run_line(&terms[0], cx, "echo again-$((2+3))", "again-5");
    assert_eq!(wb.read_with(cx, |wb, _| wb.terminals.len()), 2);
}

/// The same for a terminal in the editor area and one in a window of its own: the same views in the same places. A view goes
/// only to the shell whose token it holds.
#[gpui::test]
fn a_reload_brings_terminals_outside_the_panel_back_as_they_were(cx: &mut gpui::TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("term-reload-moved") else { return };
    let home = crate::qa_workbench_tests::fresh("term-reload-moved-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let terms = ["editor", "window", "panel"].map(|name| {
        let term = kept_terminal(&wb, cx);
        run_line(&term, cx, &format!("printf '\\033[32mIn the {name}\\033[0m\\n'"), &format!("In the {name}"));
        term
    });
    let pids = [0, 1, 2].map(|i| pid_of(&terms[i], cx, &dir.join(format!("pid-{i}"))));
    let before = [0, 1, 2].map(|i| settled(&terms[i], cx));
    wb.update_in(cx, |wb, window, cx| {
        wb.active_terminal = 0;
        wb.move_terminal_into_editor(window, cx);
        wb.active_terminal = 0;
        wb.detach_terminal(window, cx);
        assert_eq!((wb.editor_terminal_count(), wb.chrome.detached.len(), wb.terminals.len()), (1, 1, 1));
    });

    reload(&wb, cx);
    wait_secs(cx, 30, "every terminal in its place", |cx| {
        wb.read_with(cx, |wb, _| (wb.editor_terminal_count(), wb.chrome.detached.len(), wb.terminals.len())) == (1, 1, 1)
    });
    let after = wb.read_with(cx, |wb, _| [wb.editor_terminals_for_test()[0].clone(), wb.chrome.detached[0].term.clone(), wb.terminals[0].clone()]);
    for i in 0..3 {
        // The window's own size is not the panel's: the text, not every cell, is compared.
        let name = ["editor", "window", "panel"][i];
        assert!(before[i].contains(name) && shown(&after[i], cx).contains(&format!("In the {name}")), "{name}: {}", shown(&after[i], cx));
        assert!(!shown(&after[i], cx).contains("Reconnected to terminal session"), "{name}: nothing is added");
        assert_eq!(pid_of(&after[i], cx, &dir.join(format!("again-{i}"))), pids[i], "{name}: the same shell");
    }
    assert!(wb.read_with(cx, |wb, _| wb.persist.parked.is_none()), "nothing waits any more");
}

fn output(events: &std::sync::mpsc::Sender<host::PtyEvent>, text: &str) {
    events.send(host::PtyEvent::Output(text.as_bytes().to_vec())).unwrap();
}

fn taken(from: u64) -> (std::sync::mpsc::Sender<host::PtyEvent>, host::TakenBack) {
    let (tx, events) = std::sync::mpsc::channel();
    (tx, host::TakenBack { pty: host::Pty { id: 7, events }, dropped: 0, from, replayed: 0 })
}

fn view(host: &Arc<dyn Host>, back: host::TakenBack, cx: &mut gpui::VisualTestContext) -> Entity<TerminalView> {
    cx.update(|_, cx| cx.new(|cx| TerminalView::reattached(host.clone(), back, &SavedTerminal::default(), cx)))
}

fn screen_has(term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext, want: &str) {
    wait_secs(cx, 10, want, |cx| {
        cx.executor().advance_clock(std::time::Duration::from_millis(50));
        term.read_with(cx, |t, _| t.screen_text()).contains(want)
    });
}

/// The seam between two connections: what the old one still brings comes first, a sequence cut in two goes on, and bytes that
/// never arrived are reported without the rest of a broken sequence showing as text.
#[gpui::test]
fn output_goes_on_across_connections(cx: &mut gpui::TestAppContext) {
    let (_, cx) = crate::qa_workbench_tests::setup(cx);
    let host: Arc<dyn Host> = crate::container_monitor::tests::FixtureHost::new();
    let (first, back) = taken(0);
    let term = view(&host, back, cx);
    let [one, red, title] = ["one \x1b[3", "1mred\x1b[0m", "\x1b]0;half a ti"];
    output(&first, one);
    screen_has(&term, cx, "one");
    term.update(cx, |t, _| t.park());
    // The second connection has the rest of the sequence before the first has said its last.
    let (second, back) = taken(one.len() as u64);
    output(&second, red);
    term.update(cx, |t, cx| t.resume(host.clone(), back, cx));
    cx.run_until_parked();
    assert!(!term.read_with(cx, |t, _| t.screen_text()).contains("red"), "the first connection is not over");
    first.send(host::PtyEvent::Exit(None)).unwrap();
    screen_has(&term, cx, "one red");
    assert!(!term.read_with(cx, |t, _| t.has_exited()), "the end of the replaced connection is not the shell's");
    assert!(!term.read_with(cx, |t, _| t.screen_text()).contains("lost"));
    // Cut in the middle of a title; the next connection starts 30 bytes later.
    output(&second, title);
    cx.run_until_parked();
    std::thread::sleep(std::time::Duration::from_millis(100));
    cx.run_until_parked();
    term.update(cx, |t, _| t.park());
    drop(second);
    let (third, back) = taken((one.len() + red.len() + title.len() + 30) as u64);
    output(&third, "and on");
    term.update(cx, |t, cx| t.resume(host.clone(), back, cx));
    screen_has(&term, cx, "and on");
    let text = term.read_with(cx, |t, _| t.screen_text());
    assert!(text.contains("30 bytes of output were lost"), "{text}");
    assert!(!text.contains("half a ti"), "{text}");
}

/// A connection that was given up on ends the terminal's events; when the shell is taken back later the program's modes are on
/// again (they are off meanwhile, so the text can be selected), and keys reach it.
#[gpui::test]
fn a_lost_terminal_taken_back_has_its_programs_modes_again(cx: &mut gpui::TestAppContext) {
    let (_, cx) = crate::qa_workbench_tests::setup(cx);
    let host: Arc<dyn Host> = crate::container_monitor::tests::FixtureHost::new();
    let (first, back) = taken(0);
    let term = view(&host, back, cx);
    let program = "\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[?1h\x1b=vim";
    output(&first, program);
    screen_has(&term, cx, "vim");
    let modes = term.read_with(cx, |t, _| t.modes_for_test());
    first.send(host::PtyEvent::Exit(None)).unwrap();
    wait_secs(cx, 10, "the loss", |cx| {
        cx.run_until_parked();
        term.read_with(cx, |t, _| t.has_exited())
    });
    assert!(!term.read_with(cx, |t, _| t.modes_for_test()).contains("MOUSE_DRAG"));
    term.update(cx, |t, _| t.park());
    let (_second, back) = taken(program.len() as u64);
    term.update(cx, |t, cx| t.resume(host.clone(), back, cx));
    cx.run_until_parked();
    assert_eq!(term.read_with(cx, |t, _| t.modes_for_test()), modes);
    assert!(!term.read_with(cx, |t, _| t.has_exited()));
}

/// Every SSH window tells its server how long the terminals wait for a dropped connection, also with `window.restoreSession`
/// off and in a window without a terminal, and tells it again when the setting changes.
#[gpui::test]
fn the_server_is_told_how_long_terminals_wait_for_a_dropped_connection(cx: &mut gpui::TestAppContext) {
    let config = crate::qa_workbench_tests::fresh("disconnected-timeout-config");
    let write = |minutes: &str| {
        std::fs::write(config.join("settings.jsonc"), format!(r#"{{ "window.restoreSession": false, "terminal.disconnectedSessionTimeout": {minutes} }}"#))
            .unwrap()
    };
    let (wb, cx) = crate::qa_integration_tests::setup_with(cx, Settings { restore_session: false, ..Settings::default() });
    let host = crate::container_monitor::tests::FixtureHost::with_session(&host::random_token());
    let folder = ui::local_path(&crate::qa_workbench_tests::fresh("disconnected-timeout"));
    wb.update_in(cx, |wb, window, cx| {
        wb.remote.pending_path = Some(folder);
        wb.attach_host(host.clone(), "mess-d".into(), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(*host.kept.lock().unwrap(), [3 * 60 * 60], "three hours unless the user says otherwise");
    wb.update(cx, |wb, _| wb.cfg.dir = Some(config.clone()));
    for (minutes, secs) in [("10", 600), ("0", 0)] {
        write(minutes);
        wb.update_in(cx, |wb, window, cx| wb.reload_config_for_test(window, cx));
        assert_eq!(host.kept.lock().unwrap().last(), Some(&secs));
    }
}

/// What the user had before the session ended on the server: a shell in a folder of its own, one that had exited by itself, a
/// full-screen program, and a shell in the editor area.
struct Lost {
    shell: Entity<TerminalView>,
    exited: Entity<TerminalView>,
    full: Entity<TerminalView>,
    editor: Entity<TerminalView>,
    folder: String,
    pid: String,
}

fn terminals_to_lose(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, dir: &std::path::Path) -> Lost {
    let folder = dir.join("deeper");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = folder.to_string_lossy().into_owned();
    let editor = kept_terminal(wb, cx);
    run_line(&editor, cx, "echo in-the-editor", "in-the-editor");
    wb.update_in(cx, |wb, window, cx| wb.move_terminal_into_editor(window, cx));
    let shell = kept_terminal(wb, cx);
    let pid = pid_of(&shell, cx, &dir.join("pid-lost"));
    run_line(&shell, cx, &format!("cd '{folder}'; printf '\\033]7;file://%s\\007\\033[31mmarker-%d\\033[0m\\n' \"$PWD\" $((40+2))"), "marker-42");
    let exited = kept_terminal(wb, cx);
    run_line(&exited, cx, "echo last-words", "last-words");
    exited.update(cx, |t, _| t.send("exit 3\n"));
    wait_secs(cx, 30, "its exit", |cx| exited.read_with(cx, |t, _| t.exit_code()) == Some(3));
    let full = kept_terminal(wb, cx);
    run_line(&full, cx, "echo below-the-program", "below-the-program");
    full.update(cx, |t, _| t.send("printf '\\033[?1049h\\033[?1002h\\033[2J\\033[Hfull screen'; read _\n"));
    wait_secs(cx, 30, "the full-screen program", |cx| full.read_with(cx, |t, _| t.screen_text().contains("full screen")));
    Lost { shell, exited, full, editor, folder, pid }
}

const NEW_SHELL: &str = "The session on the server had ended: this is a new shell";

/// The same views show their text, then one line, then a new shell in the last known folder. Nothing that ran runs again.
fn assert_new_shells(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, dir: &std::path::Path, lost: &Lost) {
    for term in [&lost.shell, &lost.full, &lost.editor] {
        wait_secs(cx, 30, "a new shell", |cx| shown(term, cx).contains(NEW_SHELL) && term.read_with(cx, |t, _| t.token().is_some()));
        assert_eq!(shown(term, cx).matches(NEW_SHELL).count(), 1);
    }
    assert!(shown(&lost.shell, cx).contains("marker-42") && shown(&lost.editor, cx).contains("in-the-editor"));
    let full = lost.full.read_with(cx, |t, _| (t.scrollback_text(), t.modes_for_test()));
    assert!(full.0.contains("below-the-program") && !full.1.contains("ALT_SCREEN") && !full.1.contains("MOUSE_DRAG"), "{full:?}");
    assert_ne!(pid_of(&lost.shell, cx, &dir.join("pid-new")), lost.pid);
    run_line(&lost.shell, cx, "pwd", &lost.folder);
    assert_eq!(lost.exited.read_with(cx, |t, _| t.exit_code()), Some(3), "it had ended by itself");
    assert!(shown(&lost.exited, cx).contains("last-words") && !shown(&lost.exited, cx).contains(NEW_SHELL));
    wb.read_with(cx, |wb, _| {
        assert_eq!(wb.terminals, [lost.shell.clone(), lost.exited.clone(), lost.full.clone()], "in their places");
        assert_eq!(wb.editor_terminals_for_test(), std::slice::from_ref(&lost.editor));
    });
}

/// The server ends terminals with the connection from now on.
fn keep_nothing_through_a_drop(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
    keep_through_a_drop(wb, cx, 0);
}

pub(super) fn keep_through_a_drop(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, minutes: u64) {
    wb.update(cx, |wb, cx| {
        cx.global_mut::<Settings>().terminal_disconnected_session_timeout = minutes;
        wb.keep_terminals_through_drops(cx);
        wb.remote.host.stat("/").unwrap();
    });
}

/// The connection comes back by itself and the session is gone.
#[gpui::test]
fn terminals_of_an_ended_session_go_on_with_new_shells(cx: &mut gpui::TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("term-ended") else { return };
    let home = crate::qa_workbench_tests::fresh("term-ended-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let lost = terminals_to_lose(&wb, cx, &dir);
    keep_nothing_through_a_drop(&wb, cx);
    crate::ssh_error_tests::drop_the_bridge_and_wait_for_the_reconnect(&wb, cx, &sshd);
    assert_new_shells(&wb, cx, &dir, &lost);
}

/// The same when reconnecting was given up and the user pressed Reconnect: the views come back from the reload.
#[gpui::test]
fn terminals_of_an_ended_session_go_on_after_reconnect_too(cx: &mut gpui::TestAppContext) {
    let Some(mut sshd) = crate::test_sshd::start("term-ended-button") else { return };
    let _window = crate::ssh_error_tests::ShortReconnectWindow::new();
    let home = crate::qa_workbench_tests::fresh("term-ended-button-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let lost = terminals_to_lose(&wb, cx, &dir);
    keep_nothing_through_a_drop(&wb, cx);
    sshd.stop_server();
    wait_secs(cx, 60, "giving up", |cx| wb.read_with(cx, |wb, _| matches!(wb.remote.conn, Conn::Failed { .. })));
    sshd.restart_server();
    reload(&wb, cx);
    wait_secs(cx, 30, "every terminal in its place", |cx| wb.read_with(cx, |wb, _| (wb.editor_terminal_count(), wb.terminals.len())) == (1, 3));
    assert_new_shells(&wb, cx, &dir, &lost);
}

/// The command pinned over a long output is still the right one after a drop, and a click still finds its prompt.
#[gpui::test]
fn the_pinned_command_survives_a_drop(cx: &mut gpui::TestAppContext) {
    let Some(mut sshd) = crate::test_sshd::start("term-sticky-drop") else { return };
    let home = crate::qa_workbench_tests::fresh("term-sticky-drop-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let term = kept_terminal(&wb, cx);
    // The marks a shell with integration prints, without depending on the user's shell and its startup files.
    let command = "seq 1 300";
    let script = "printf '\\033]133;A\\007$ \\033]133;B\\007seq 1 300\\n\\033]133;C\\007'; seq 1 300; echo done-42\n";
    std::fs::write(dir.join("marked.sh"), script).unwrap();
    run_line(&term, cx, &format!("sh {}", dir.join("marked.sh").display()), "done-42");
    let pinned = |cx: &mut gpui::VisualTestContext| term.read_with(cx, |t, _| t.sticky_for_test());
    assert!(pinned(cx).is_some_and(|row| row.ends_with(command)), "{:?}", pinned(cx));
    // Not longer: the window outlives the server at the end of this test, and goes on trying for as long as this.
    keep_through_a_drop(&wb, cx, 5);
    // Held back while the server is away: each refused attempt is a redraw, and on the tests' clock there are thousands.
    let host = wb.read_with(cx, |wb, _| wb.remote.host.clone());
    let hold = host.hold_reconnect();
    sshd.stop_server();
    wait_secs(cx, 60, "the drop", |_| matches!(host.stat("/"), Err(host::HostError::Disconnected(_))));
    sshd.restart_server();
    drop(hold);
    wait_secs(cx, 90, "the connection", |_| host.stat("/").is_ok());
    run_line(&term, cx, "echo back-$((6*7))", "back-42");
    assert!(pinned(cx).is_some_and(|row| row.ends_with(command)), "{:?}", pinned(cx));
    let bounds = cx.update(|window, cx| crate::terminal::sticky_bounds_for_test(&term, window, cx)).expect("it is drawn");
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    let top = term.read_with(cx, |t, _| t.screen_text());
    assert!(top.lines().next().is_some_and(|row| row.ends_with(command)) && top.lines().nth(1) == Some("1"), "{top}");
    assert_eq!(pinned(cx), None);
}

/// The network is away for more than five minutes (of the reconnecting clock): the same shells go on in the same views, with what
/// they printed meanwhile.
#[gpui::test]
fn terminals_survive_a_drop_longer_than_five_minutes(cx: &mut gpui::TestAppContext) {
    /// After 1, 2, 4 and 8 seconds an attempt every 15: the 30th is after more than six minutes.
    const LATE_ATTEMPT: u32 = 30;
    let Some(mut sshd) = crate::test_sshd::start("term-long-drop") else { return };
    let home = crate::qa_workbench_tests::fresh("term-long-drop-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let term = kept_terminal(&wb, cx);
    let pid = pid_of(&term, cx, &dir.join("pid-1"));
    run_line(&term, cx, "printf '\\033[32mmarker-%d\\033[0m\\n' $((40+2))", "marker-42");
    let (release, printed) = (dir.join("release"), dir.join("printed"));
    let line = format!("while [ ! -e {} ]; do sleep 0.05; done; echo while-away-$((6*7)); touch {}", release.display(), printed.display());
    term.update(cx, |t, _| t.send(&format!("{line}\n")));
    // Refused attempts take milliseconds here: a whole day of them outlasts a slow start of the server.
    keep_through_a_drop(&wb, cx, crate::terminal_session::MAX_SESSION_MINUTES);
    let status = wb.read_with(cx, |wb, _| wb.remote.host.status_events());
    sshd.stop_server();
    // Not through the window: it would never come to rest among so many attempts.
    loop {
        match status.recv_timeout(std::time::Duration::from_secs(60)).expect("attempts") {
            host::ConnStatus::Reconnecting { attempt, .. } if attempt >= LATE_ATTEMPT => break,
            host::ConnStatus::Reconnecting { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    std::fs::write(&release, "").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !printed.exists() {
        assert!(std::time::Instant::now() < deadline, "the shell runs on while nobody is connected");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    sshd.restart_server();
    wait_secs(cx, 90, "the connection", |cx| wb.read_with(cx, |wb, _| matches!(wb.remote.conn, Conn::Connected { .. })));
    wait_secs(cx, 30, "what it printed", |cx| shown(&term, cx).contains("while-away-42"));
    assert!(shown(&term, cx).contains("marker-42") && !shown(&term, cx).contains(NEW_SHELL));
    assert_eq!(pid_of(&term, cx, &dir.join("pid-2")), pid, "the same shell");
    // And a reload after it.
    let before = settled(&term, cx);
    reload(&wb, cx);
    wait_secs(cx, 30, "the terminal", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 1));
    assert_eq!(wb.read_with(cx, |wb, _| wb.terminals[0].clone()), term, "the same view");
    assert_eq!(settled(&term, cx), before);
    assert_eq!(pid_of(&term, cx, &dir.join("pid-3")), pid);
    // The window goes before the server: it would keep the test waiting with a day of attempts.
    drop(term);
    quit_over_ssh(wb, cx);
}

fn until_ended(pid: &str, limit: std::time::Duration) -> Option<std::time::Duration> {
    let started = std::time::Instant::now();
    while alive(pid) {
        if started.elapsed() > limit {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Some(started.elapsed())
}

/// Quits with one shell running over SSH and `terminal.persistentSessionTimeout` at `minutes`, on a server that
/// keeps it `disconnected` minutes when it is told nothing; its pid.
fn quit_with_a_shell(cx: &mut gpui::TestAppContext, name: &str, minutes: u64, disconnected: u64) -> Option<(crate::test_sshd::Sshd, String)> {
    let sshd = crate::test_sshd::start(name)?;
    let home = crate::qa_workbench_tests::fresh(&format!("{name}-home"));
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let term = kept_terminal(&wb, cx);
    let pid = pid_of(&term, cx, &dir.join("pid"));
    drop(term);
    keep_through_a_drop(&wb, cx, disconnected);
    cx.update(|_, cx| cx.global_mut::<Settings>().terminal_persistent_session_timeout = minutes);
    quit_over_ssh(wb, cx);
    Some((sshd, pid))
}

/// `terminal.persistentSessionTimeout` 0: the shells on the server end with the app, not hours later as after a dropped
/// connection.
#[gpui::test]
fn quitting_ends_the_shells_on_the_server_when_they_are_not_to_be_kept(cx: &mut gpui::TestAppContext) {
    let Some((_sshd, pid)) = quit_with_a_shell(cx, "term-quit-0", 0, 180) else { return };
    assert!(until_ended(&pid, std::time::Duration::from_secs(15)).is_some(), "the shell runs on");
}

/// One minute: they wait for the next start, though a dropped connection would have ended them.
#[gpui::test]
fn quitting_keeps_the_shells_on_the_server_when_they_are_to_be_kept(cx: &mut gpui::TestAppContext) {
    let Some((_sshd, pid)) = quit_with_a_shell(cx, "term-quit-1", 1, 0) else { return };
    assert_eq!(until_ended(&pid, std::time::Duration::from_secs(2)), None, "ended with the connection");
    // SAFETY: the shell this test started.
    unsafe { libc::kill(pid.parse().unwrap(), libc::SIGKILL) };
}

/// Closing the last window ends the app: its shells end too, though the ssh connection is closed right after the window.
#[gpui::test]
fn closing_the_last_window_ends_its_shells_on_the_server(cx: &mut gpui::TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("term-close-last") else { return };
    let home = crate::qa_workbench_tests::fresh("term-close-last-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let term = kept_terminal(&wb, cx);
    let pid = pid_of(&term, cx, &dir.join("pid"));
    drop(term);
    close(wb, cx);
    cx.cx.update(leave_servers);
    assert!(until_ended(&pid, std::time::Duration::from_secs(15)).is_some(), "the shell runs on");
}

/// A shell that ended by itself while nobody was connected stays ended after Reconnect, with its last output and its code.
#[gpui::test]
fn a_shell_that_exited_while_disconnected_stays_exited(cx: &mut gpui::TestAppContext) {
    let Some(mut sshd) = crate::test_sshd::start("term-exit-away") else { return };
    let _window = crate::ssh_error_tests::ShortReconnectWindow::new();
    let home = crate::qa_workbench_tests::fresh("term-exit-away-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let term = kept_terminal(&wb, cx);
    let pid = pid_of(&term, cx, &dir.join("pid"));
    let release = dir.join("release");
    run_line(&term, cx, "echo before-$((1+1))", "before-2");
    term.update(cx, |t, _| t.send(&format!("while [ ! -e {} ]; do sleep 0.05; done; echo last-$((40+2)); exit 5\n", release.display())));
    keep_through_a_drop(&wb, cx, 60);
    sshd.stop_server();
    wait_secs(cx, 60, "giving up", |cx| wb.read_with(cx, |wb, _| matches!(wb.remote.conn, Conn::Failed { .. })));
    std::fs::write(&release, "").unwrap();
    until_ended(&pid, std::time::Duration::from_secs(10)).expect("it exits");
    sshd.restart_server();
    for _ in 0..2 {
        reload(&wb, cx);
        wait_secs(cx, 30, "its exit", |cx| term.read_with(cx, |t, _| t.exit_code()) == Some(5));
        assert_eq!(wb.read_with(cx, |wb, _| wb.terminals.clone()), std::slice::from_ref(&term));
        let text = shown(&term, cx);
        assert!(text.contains("before-2") && text.contains("last-42") && !text.contains(NEW_SHELL), "{text}");
    }
}

/// The network is gone and the app has not noticed when a shell ends. After the reconnect the terminal does not look alive.
#[gpui::test]
fn a_shell_that_exits_before_the_drop_is_noticed_is_shown_as_ended(cx: &mut gpui::TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("term-exit-dead") else { return };
    let home = crate::qa_workbench_tests::fresh("term-exit-dead-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let (ended, alive) = (kept_terminal(&wb, cx), kept_terminal(&wb, cx));
    let pid = pid_of(&ended, cx, &dir.join("pid"));
    let release = dir.join("release");
    ended.update(cx, |t, _| t.send(&format!("while [ ! -e {} ]; do sleep 0.05; done; exit 5\n", release.display())));
    keep_through_a_drop(&wb, cx, 60);
    // The server's end of the connection carries nothing any more, and takes what it is given.
    for bridge in crate::ssh_error_tests::bridge_pids(&sshd) {
        assert!(std::process::Command::new("kill").args(["-STOP", &bridge]).status().unwrap().success());
    }
    std::fs::write(&release, "").unwrap();
    until_ended(&pid, std::time::Duration::from_secs(10)).expect("it exits");
    std::thread::sleep(std::time::Duration::from_millis(500));
    crate::ssh_error_tests::kill_the_bridge_and_wait_for_the_reconnect(&wb, cx, &sshd, "-KILL");
    wait_secs(cx, 30, "its end", |cx| ended.read_with(cx, |t, _| t.has_exited()));
    let text = shown(&ended, cx);
    assert!(text.contains("its exit code is not known") && !text.contains(NEW_SHELL), "{text}");
    run_line(&alive, cx, "echo alive-$((1+1))", "alive-2");
    drop((ended, alive));
    quit_over_ssh(wb, cx);
}

/// A shell ended, then the session did, and the shells that replace the others get the numbers of before. Closing the ended
/// terminal ends none of them.
#[gpui::test]
fn closing_an_ended_terminal_leaves_the_shells_of_the_next_session_alone(cx: &mut gpui::TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("term-stale") else { return };
    let home = crate::qa_workbench_tests::fresh("term-stale-home");
    let dir = sshd.dir.join("project");
    std::fs::create_dir_all(&dir).unwrap();
    let (wb, cx) = ssh_window(cx, &home, &dir.to_string_lossy());
    let ended = kept_terminal(&wb, cx);
    let others = [kept_terminal(&wb, cx), kept_terminal(&wb, cx), kept_terminal(&wb, cx)];
    ended.update(cx, |t, _| t.send("exit 5\n"));
    wait_secs(cx, 30, "its end", |cx| ended.read_with(cx, |t, _| t.exit_code() == Some(5)));
    keep_nothing_through_a_drop(&wb, cx);
    crate::ssh_error_tests::drop_the_bridge_and_wait_for_the_reconnect(&wb, cx, &sshd);
    for term in &others {
        wait_secs(cx, 30, "a new shell", |cx| shown(term, cx).contains(NEW_SHELL) && term.read_with(cx, |t, _| t.pty_handle().is_some()));
    }
    wb.update_in(cx, |wb, window, cx| {
        let at = wb.terminals.iter().position(|t| *t == ended).unwrap();
        wb.close_terminal(at, window, cx);
        wb.remote.host.stat("/").unwrap();
    });
    for (n, term) in others.iter().enumerate() {
        run_line(term, cx, &format!("echo alive-{n}-$((1+1))"), &format!("alive-{n}-2"));
        assert!(!term.read_with(cx, |t, _| t.has_exited()));
    }
    drop((ended, others));
    quit_over_ssh(wb, cx);
}

/// A new window takes a shell back in the middle of a picture. Nothing is lost, but the picture's start went to the window
/// before, and its rest must not show as text.
#[gpui::test]
fn the_rest_of_a_picture_is_not_text_in_a_new_window(cx: &mut gpui::TestAppContext) {
    let (_, cx) = crate::qa_workbench_tests::setup(cx);
    let host: Arc<dyn Host> = crate::container_monitor::tests::FixtureHost::new();
    let (events, back) = taken(5000);
    let term = view(&host, back, cx);
    output(&events, &format!("{}\x1b\\and on", "QUJD".repeat(1200)));
    screen_has(&term, cx, "and on");
    assert!(!term.read_with(cx, |t, _| t.screen_text()).contains("QUJD"));
}
