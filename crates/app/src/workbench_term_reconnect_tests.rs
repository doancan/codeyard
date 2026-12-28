//! Reload Window / Remote: Reconnect and dropped connections, over a real `sshd` and agent daemon: the terminals come back
//! as they were.

use super::*;
use crate::qa_integration_tests::wait_secs;
use crate::terminal::{Launch, TerminalView};

fn sh() -> Launch {
    Launch { shell: Some("/bin/sh".into()), ..Launch::default() }
}

/// A new terminal in the panel whose token is saved.
fn kept_terminal(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) -> Entity<TerminalView> {
    wb.update_in(cx, |wb, window, cx| wb.new_terminal_launch(None, sh(), window, cx));
    let term = wb.read_with(cx, |wb, _| wb.terminals.last().cloned()).expect("a terminal");
    wait_secs(cx, 30, "its token", |cx| term.read_with(cx, |t, _| t.token().is_some()));
    term
}

fn shown(term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext) -> String {
    term.read_with(cx, |t, _| t.scrollback_text())
}

fn run_line(term: &Entity<TerminalView>, cx: &mut gpui::VisualTestContext, line: &str, want: &str) {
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
fn reload(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) {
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
    (tx, host::TakenBack { pty: host::Pty { id: 7, events }, dropped: 0, from })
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
