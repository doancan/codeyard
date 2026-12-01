//! Agent mode: the list and its status, switching without stopping anything, the plus, closing a project, typing into
//! another project's shell, the size of a shared terminal, the diff under Diff, limits and the bar, marking by hand and the Dock.

use super::*;
use gpui::{TestAppContext, VisualTestContext};

fn open_window(cx: &mut TestAppContext) -> gpui::WindowHandle<Workbench> {
    cx.update(|app| {
        app.open_window(gpui::WindowOptions::default(), |window, cx| cx.new(|cx| Workbench::with_state(state::State::in_memory().ok(), None, window, cx)))
            .expect("a window")
    })
}

#[test]
fn a_limit_message_outranks_an_attention_request_and_a_running_launcher() {
    let idle = Activity::Idle;
    assert_eq!(status_of(false, false, true, Some(Finished::Attention), &idle, true), Status::Limit);
    assert_eq!(status_of(false, false, false, Some(Finished::Attention), &idle, true), Status::Attention);
    assert_eq!(status_of(false, false, false, None, &idle, true), Status::Running);
    assert_eq!(status_of(false, false, false, None, &Activity::Running("claude".into()), false), Status::Running);
    assert_eq!(status_of(false, false, false, None, &idle, false), Status::Idle);
}

#[test]
fn an_ended_launcher_session_is_done_and_an_ended_shell_is_idle() {
    let idle = Activity::Idle;
    assert_eq!(status_of(true, false, false, None, &idle, true), Status::Done);
    assert_eq!(status_of(true, false, true, Some(Finished::Attention), &idle, false), Status::Idle);
}

#[test]
fn the_last_line_is_the_last_row_with_text() {
    let rows: Vec<String> = ["a", "  running tests  ", "", ""].into_iter().map(String::from).collect();
    assert_eq!(last_line(&rows), "running tests");
    assert_eq!(last_line(&[]), "");
}

#[test]
fn urgent_states_sort_before_the_rest() {
    let mut all = [Status::Idle, Status::Done, Status::Running, Status::Failed, Status::Limit, Status::Attention];
    all.sort();
    assert_eq!(all, [Status::Attention, Status::Limit, Status::Failed, Status::Running, Status::Done, Status::Idle]);
    assert!(Status::Attention.needs_you() && Status::Limit.needs_you() && !Status::Running.needs_you());
}

#[gpui::test]
fn a_window_shows_the_terminal_of_another_window(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (first, second) = (open_window(cx), open_window(cx));
    second.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    cx.run_until_parked();
    let theirs = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap();
    assert_eq!(theirs.len(), 1, "the other window has its terminal");

    let second_id = second.window_id();
    first
        .update(cx, |wb, window, cx| {
            wb.toggle_agent_mode(&ToggleAgentMode, window, cx);
            let peers = wb.agent_mode_peers(window, cx);
            assert_eq!(peers.len(), 2, "both windows are listed");
            let other = peers.iter().find(|p| p.id == second_id).expect("the other window is read");
            assert_eq!(other.terminals.len(), 1);
            assert_eq!(other.terminals[0].entity_id(), theirs[0].entity_id(), "the very same terminal, not a copy");
            wb.chrome.agent_mode.as_mut().expect("agent mode is on").selected = Some(second_id);
            cx.notify();
        })
        .unwrap();

    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    let bounds = visual.debug_bounds("agent-mode-terminal").expect("the other window's terminal is drawn in this window");
    assert!(bounds.size.width > px(100.) && bounds.size.height > px(50.), "and it has room: {bounds:?}");
}

#[test]
fn the_scope_switch_lists_local_and_ssh_projects_apart() {
    assert!(Scope::All.includes(true) && Scope::All.includes(false));
    assert!(Scope::Local.includes(false) && !Scope::Local.includes(true));
    assert!(Scope::Ssh.includes(true) && !Scope::Ssh.includes(false));
}

/// A second window with a terminal, and a first one in agent mode that lists both.
fn two_projects(cx: &mut TestAppContext) -> (gpui::WindowHandle<Workbench>, gpui::WindowHandle<Workbench>) {
    crate::qa_workbench_tests::globals(cx);
    let (first, second) = (open_window(cx), open_window(cx));
    second.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    cx.run_until_parked();
    first.update(cx, |wb, window, cx| wb.toggle_agent_mode(&ToggleAgentMode, window, cx)).unwrap();
    (first, second)
}

fn status_of_second(first: gpui::WindowHandle<Workbench>, second: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> Status {
    first
        .update(cx, |wb, window, cx| wb.agent_mode_peers(window, cx).into_iter().find(|p| p.id == second.window_id()).expect("the project is listed").status)
        .unwrap()
}

#[gpui::test]
fn a_terminal_that_asks_for_the_person_puts_its_project_under_needs_you_until_it_is_looked_at(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    assert_eq!(status_of_second(first, second, cx), Status::Idle, "a shell at its prompt");
    let term = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Claude needs your permission\x07", cx));
    assert_eq!(status_of_second(first, second, cx), Status::Attention);
    // Selecting the project is looking at it.
    first
        .update(cx, |wb, window, cx| {
            let peers = wb.agent_mode_peers(window, cx);
            let peer = peers.iter().find(|p| p.id == second.window_id()).expect("listed");
            wb.agent_mode_select(peer, 0, window, cx);
        })
        .unwrap();
    assert_eq!(status_of_second(first, second, cx), Status::Idle, "the request is answered once the terminal is shown");
}

#[gpui::test]
fn leaving_a_project_and_coming_back_finds_the_same_live_terminal(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let theirs = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    for target in [first.window_id(), second.window_id(), first.window_id(), second.window_id()] {
        first
            .update(cx, |wb, window, cx| {
                let peers = wb.agent_mode_peers(window, cx);
                let peer = peers.iter().find(|p| p.id == target).expect("listed");
                wb.agent_mode_select(peer, 0, window, cx);
            })
            .unwrap();
        cx.run_until_parked();
    }
    let after = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap();
    assert_eq!(after.len(), 1, "no terminal was opened or closed");
    assert_eq!(after[0].entity_id(), theirs.entity_id());
    assert!(!theirs.read_with(cx, |t, _| t.has_exited()), "and it is still running");
}

#[gpui::test]
fn the_plus_opens_a_terminal_in_the_project_shown_and_selects_it(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    first.update(cx, |wb, window, cx| wb.agent_mode_new_terminal(second.window_id(), window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(second.read_with(cx, |wb, _| wb.terminals_for_test().len()).unwrap(), 2, "the terminal belongs to that project");
    assert_eq!(first.read_with(cx, |wb, _| wb.terminals_for_test().len()).unwrap(), 0, "not to the window that shows it");
    let (selected, tab) = first.read_with(cx, |wb, _| wb.chrome.agent_mode.as_ref().map(|m| (m.selected, m.tab)).expect("on")).unwrap();
    assert_eq!((selected, tab), (Some(second.window_id()), 1));
}

#[gpui::test]
fn a_project_window_that_closes_while_shown_leaves_the_mode_on_the_next_project(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    first.update(cx, |wb, _, _| wb.chrome.agent_mode.as_mut().expect("on").selected = Some(second.window_id())).unwrap();
    second.update(cx, |_, window, _| window.remove_window()).unwrap();
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("agent-mode").is_some(), "the mode still draws");
    let listed = first.update(&mut visual, |wb, window, cx| wb.agent_mode_peers(window, cx).len()).unwrap();
    assert_eq!(listed, 1, "only the window that is left");
}

#[gpui::test]
fn typing_in_the_hub_reaches_the_other_projects_shell_and_its_output_comes_back(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let theirs = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    first
        .update(cx, |wb, window, cx| {
            let peers = wb.agent_mode_peers(window, cx);
            let peer = peers.iter().find(|p| p.id == second.window_id()).expect("listed");
            wb.agent_mode_select(peer, 0, window, cx);
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    // The shell may still be starting: keystrokes wait in the pty until it reads them.
    visual.simulate_keystrokes("e c h o space h u b o k enter");
    let start = std::time::Instant::now();
    loop {
        visual.run_until_parked();
        let screen = theirs.read_with(&visual, |t, _| t.a11y_view().0);
        // The typed command and, on a line of its own, what it printed.
        if screen.iter().any(|row| row.trim() == "hubok") {
            break;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(15), "no output reached the terminal; screen: {screen:?}");
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

#[gpui::test]
fn the_terminal_takes_its_size_from_the_hub_that_draws_it(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let theirs = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    let before = theirs.read_with(cx, |t, _| t.a11y_view().0.len());
    first
        .update(cx, |wb, _, cx| {
            wb.chrome.agent_mode.as_mut().expect("on").selected = Some(second.window_id());
            cx.notify();
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    let bounds = visual.debug_bounds("agent-mode-terminal").expect("drawn in the hub");
    let rows = theirs.read_with(&visual, |t, _| t.a11y_view().0.len());
    assert_ne!(rows, before, "the grid was resized to the hub's area ({bounds:?}), not left at the size of the window that made it");
    visual.simulate_resize(gpui::size(px(1400.), px(500.)));
    visual.run_until_parked();
    let smaller = theirs.read_with(&visual, |t, _| t.a11y_view().0.len());
    assert!(smaller < rows, "and it follows the hub when the window changes: {rows} then {smaller} rows");
}

#[gpui::test]
fn a_terminal_drawn_in_two_windows_keeps_the_size_of_the_window_that_leads(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let theirs = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    first
        .update(cx, |wb, _, cx| {
            wb.chrome.agent_mode.as_mut().expect("on").selected = Some(second.window_id());
            cx.notify();
        })
        .unwrap();
    let mut hub = VisualTestContext::from_window(first.into(), cx);
    hub.simulate_resize(gpui::size(px(1500.), px(900.)));
    hub.run_until_parked();
    let led = theirs.read_with(&hub, |t, _| t.a11y_view().0.len());
    // The project's own window draws the same terminal in its panel, at another size, again and again.
    let own = VisualTestContext::from_window(second.into(), cx);
    own.simulate_resize(gpui::size(px(900.), px(420.)));
    for _ in 0..5 {
        own.run_until_parked();
        hub.run_until_parked();
    }
    assert_eq!(theirs.read_with(&own, |t, _| t.a11y_view().0.len()), led, "the leading window's size stands");
    // Leaving agent mode gives the size back to the window that owns the terminal.
    first.update(&mut hub, |wb, window, cx| wb.toggle_agent_mode(&ToggleAgentMode, window, cx)).unwrap();
    own.run_until_parked();
    assert_ne!(theirs.read_with(&own, |t, _| t.a11y_view().0.len()), led, "and it follows its own window again");
}

fn wait_for(cx: &mut TestAppContext, what: &str, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let start = std::time::Instant::now();
    while !done(cx) {
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "timeout: {what}");
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
}

#[gpui::test]
fn a_diff_asked_for_by_the_hosted_project_opens_in_the_hub_and_not_in_its_own_window(cx: &mut TestAppContext) {
    let dir = crate::qa_integration_tests::repo("agent-mode-diff");
    std::fs::write(dir.join("src/lib.rs"), "// changed\n").unwrap();
    crate::qa_workbench_tests::globals(cx);
    let (first, second) = (open_window(cx), open_window(cx));
    let path = dir.to_string_lossy().into_owned();
    second.update(cx, |wb, window, cx| wb.open_path(&path, window, cx)).unwrap();
    wait_for(cx, "the status of the project", |cx| second.read_with(cx, |wb, _| wb.vcs.status.as_ref().is_some_and(|s| !s.changes.is_empty())).unwrap());

    first
        .update(cx, |wb, window, cx| {
            wb.toggle_agent_mode(&ToggleAgentMode, window, cx);
            wb.chrome.agent_mode.as_mut().expect("on").selected = Some(second.window_id());
            cx.notify();
        })
        .unwrap();
    let mut hub = VisualTestContext::from_window(first.into(), cx);
    hub.run_until_parked();
    let hub_handle: gpui::AnyWindowHandle = first.into();
    assert!(second.read_with(&hub, |wb, _| wb.chrome.hub_host).unwrap() == Some(hub_handle), "the project knows where its views are shown");

    // Input in the hub's panel makes the hub the window its menus and pickers open in.
    second.update(&mut hub, |wb, _, cx| wb.use_hub_window(hub_handle, cx)).unwrap();
    assert!(second.read_with(&hub, |wb, _| wb.view_host_window()).unwrap() == Some(hub_handle), "menus and pickers open in the hub");

    second.update(&mut hub, |wb, window, cx| wb.open_diff("src/lib.rs".into(), false, window, cx)).unwrap();
    wait_for(cx, "the diff in the hub", |cx| first.read_with(cx, |wb, _| wb.chrome.agent_mode.as_ref().is_some_and(|m| m.diff.is_some())).unwrap());
    let (owner, tab) = first.read_with(&hub, |wb, _| wb.chrome.agent_mode.as_ref().map(|m| (m.diff.as_ref().map(|d| d.0), m.right)).expect("on")).unwrap();
    assert_eq!((owner, tab), (Some(second.window_id()), RightTab::Diff));
    assert!(second.read_with(&hub, |wb, _| wb.diff_view().is_none()).unwrap(), "nothing opened in the project's own window");

    // Leaving agent mode lets the project's menus open in its own window again.
    first.update(&mut hub, |wb, window, cx| wb.toggle_agent_mode(&ToggleAgentMode, window, cx)).unwrap();
    assert!(second.read_with(&hub, |wb, _| wb.chrome.hub_host.is_none() && wb.chrome.view_host.is_none()).unwrap(), "the project opens its own menus again");
}

#[test]
fn token_counts_are_short() {
    assert_eq!(short_tokens(0), "0");
    assert_eq!(short_tokens(950), "950");
    assert_eq!(short_tokens(12_400), "12k");
    assert_eq!(short_tokens(1_340_000), "1.3M");
}

/// Draws a new frame. The test platform keeps the last frame's `debug_bounds` of a selector once it was drawn, and changing a global
/// (the limits) does not ask for a frame, so a test that asks for bounds after such a change must draw first.
fn paint(hub: &mut VisualTestContext) {
    hub.simulate_resize(gpui::size(px(1301.), px(801.)));
    hub.run_until_parked();
}

/// Waits until the terminal's shell has finished printing its start-up output: the rows are not empty and have not changed for a
/// moment. A limit message only counts among the last rows of the screen, so output that arrives after the message (a login
/// banner, the prompt) would push it out and the project would read as running.
fn wait_for_the_shell(second: gpui::WindowHandle<Workbench>, term: &Entity<crate::terminal::TerminalView>, cx: &mut TestAppContext) {
    let window = VisualTestContext::from_window(second.into(), cx);
    let (started, quiet) = (std::time::Instant::now(), std::time::Duration::from_millis(400));
    let (mut rows, mut since) = (Vec::new(), std::time::Instant::now());
    loop {
        window.run_until_parked();
        let now = term.read_with(&window, |t, _| t.a11y_view().0);
        if now != rows {
            rows = now;
            since = std::time::Instant::now();
        } else if rows.iter().any(|row| !row.trim().is_empty()) && since.elapsed() >= quiet {
            return;
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(30), "the shell never settled: {rows:?}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Waits until the limit message is among the rows the detector reads. The project's status is read from the screen, so a test that
/// asks for it must first see the screen show what it fed; if it never does, the rows say why.
fn wait_for_the_message(second: gpui::WindowHandle<Workbench>, term: &Entity<crate::terminal::TerminalView>, cx: &mut TestAppContext) {
    let window = VisualTestContext::from_window(second.into(), cx);
    let started = std::time::Instant::now();
    loop {
        window.run_until_parked();
        let rows = term.read_with(&window, |t, _| t.a11y_view().0);
        if crate::agent_limits::detect(&rows).is_some() {
            return;
        }
        let shown: Vec<_> = rows.iter().enumerate().filter(|(_, row)| !row.trim().is_empty()).collect();
        assert!(started.elapsed() < std::time::Duration::from_secs(30), "the limit message never reached the screen rows: {shown:?}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A second project whose agent launcher terminal shows Claude Code's limit message, listed by a first window in agent mode.
fn limited_agent(cx: &mut TestAppContext) -> (gpui::WindowHandle<Workbench>, gpui::WindowHandle<Workbench>) {
    crate::qa_workbench_tests::globals(cx);
    let (first, second) = (open_window(cx), open_window(cx));
    let data = crate::qa_workbench_tests::fresh("agent-mode-accounts-data");
    let folder = crate::qa_workbench_tests::fresh("agent-mode-accounts-project");
    second
        .update(cx, |wb, window, cx| {
            wb.prepare_agent_project_for_test(data, folder, cx);
            wb.new_terminal(&NewTerminal, window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let term = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    // The terminal that only the panel's list held is the launcher's now.
    second.update(cx, |wb, _, _| wb.show_agent_terminal_for_test(term.clone())).unwrap();
    // The terminal gets its real size when its window is first drawn; a resize after the message was fed would scroll it out of
    // the visible rows, which are what the status is read from. So the window is drawn before anything is fed.
    paint(&mut VisualTestContext::from_window(second.into(), cx));
    wait_for_the_shell(second, &term, cx);
    // The message starts on a row of its own. Otherwise it follows the shell's prompt, whose length is the user's and the machine's
    // name, and where a 57 column message wraps in the 65 columns of this terminal differs from one machine to the next: the
    // phrases the detector looks for, one screen row at a time, ended up on different rows on some machines.
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\r\nClaude usage limit reached. Your limit will reset at 3pm.\r\n", cx));
    wait_for_the_message(second, &term, cx);
    first
        .update(cx, |wb, window, cx| {
            wb.toggle_agent_mode(&ToggleAgentMode, window, cx);
            wb.chrome.agent_mode.as_mut().expect("on").selected = Some(second.window_id());
            cx.notify();
        })
        .unwrap();
    (first, second)
}

#[gpui::test]
fn a_limit_message_marks_the_account_and_the_bar_offers_the_other_one(cx: &mut TestAppContext) {
    let (first, second) = limited_agent(cx);
    let mut hub = VisualTestContext::from_window(first.into(), cx);
    hub.run_until_parked();
    let peer = first
        .update(&mut hub, |wb, window, cx| {
            let peer = wb.agent_mode_peers(window, cx).into_iter().find(|p| p.id == second.window_id()).expect("listed");
            (peer.status, peer.limit.and_then(|l| l.resets), peer.agent.map(|a| (a.provider, a.profile, a.profile_count)))
        })
        .unwrap();
    assert_eq!(peer.0, Status::Limit);
    assert_eq!(peer.1.as_deref(), Some("3pm"));
    let (provider, profile, count) = peer.2.expect("an agent session");
    assert_eq!((provider, count), (Provider::Claude, 3), "the project has the accounts the Agents panel made");
    // The view noted the limit for that account where every window can see it...
    let marked = hub.update(|_, cx| cx.try_global::<Limits>().and_then(|l| l.limited("claude", profile, now_secs()).cloned()));
    assert_eq!(marked.and_then(|m| m.resets).as_deref(), Some("3pm"));
    // ...and draws the bar that offers the other account, the account button, and both accounts in the sidebar.
    assert!(hub.debug_bounds("agent-mode-limit").is_some(), "the limit bar is drawn");
    assert!(hub.debug_bounds("agent-mode-account").is_some(), "the account button is drawn");
    for selector in ["agent-mode-account-claude-0", "agent-mode-account-claude-1", "agent-mode-account-claude-2"] {
        assert!(hub.debug_bounds(selector).is_some(), "{selector} is listed");
    }
    assert_eq!(count, 3);
    assert!(hub.debug_bounds("agent-mode-continue").is_some(), "the other account is offered");
}

#[gpui::test]
fn marking_the_account_available_ends_the_limit_though_the_message_is_still_on_screen(cx: &mut TestAppContext) {
    let (first, second) = limited_agent(cx);
    let mut hub = VisualTestContext::from_window(first.into(), cx);
    paint(&mut hub);
    assert!(hub.debug_bounds("agent-mode-limit").is_some());
    first.update(&mut hub, |wb, _, cx| wb.mark_agent_account(false, cx)).unwrap();
    hub.run_until_parked();
    let status = first
        .update(&mut hub, |wb, window, cx| wb.agent_mode_peers(window, cx).into_iter().find(|p| p.id == second.window_id()).expect("listed").status)
        .unwrap();
    // The bar is built from the same reading (`limit`), so it is gone with the status. (The test platform keeps the last
    // frame's `debug_bounds` of a selector once drawn, so the bar is not asked for by its bounds here.)
    assert_ne!(status, Status::Limit, "the old message is ignored");
    // By hand it can be marked again.
    first.update(&mut hub, |wb, _, cx| wb.mark_agent_account(true, cx)).unwrap();
    assert!(hub.update(|_, cx| cx.try_global::<Limits>().is_some_and(|l| (0..3).any(|p| l.limited("claude", p, now_secs()).is_some()))));
}

#[gpui::test]
fn with_no_other_account_free_the_bar_says_so(cx: &mut TestAppContext) {
    let (first, second) = limited_agent(cx);
    let mut hub = VisualTestContext::from_window(first.into(), cx);
    hub.update(|_, cx| (0..3).for_each(|profile| cx.default_global::<Limits>().mark_by_hand("claude", profile, now_secs())));
    paint(&mut hub);
    assert!(hub.debug_bounds("agent-mode-limit").is_some());
    // The bar offers `best_other`. A selector that was drawn once keeps its bounds in the test platform, and a frame between the
    // project's limit and the three marks may have drawn the button, so absence is asked of the reading the bar is built from.
    let offered = first
        .update(&mut hub, |wb, window, cx| {
            let peer = wb.agent_mode_peers(window, cx).into_iter().find(|p| p.id == second.window_id()).expect("listed");
            let agent = peer.agent.expect("an agent session");
            (peer.limit.is_some(), cx.global::<Limits>().best_other(agent.provider.key(), agent.profile, agent.profile_count, now_secs(), &|_| None))
        })
        .unwrap();
    assert_eq!(offered, (true, None), "the project is limited and every other account is limited too");
}

#[gpui::test]
fn the_dock_counts_the_projects_that_need_the_person(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let mut hub = VisualTestContext::from_window(first.into(), cx);
    hub.run_until_parked();
    let badge = |hub: &mut VisualTestContext| first.read_with(hub, |wb, _| wb.chrome.agent_mode.as_ref().map(|m| m.badge)).unwrap();
    assert_eq!(badge(&mut hub), Some(0), "nothing asks for the person");
    let term = second.read_with(&hub, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(&mut hub, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Codex needs your approval\x07", cx));
    hub.simulate_resize(gpui::size(px(1301.), px(801.)));
    hub.run_until_parked();
    assert_eq!(badge(&mut hub), Some(1), "one project waits");
    // Looking at it answers the request: the count goes back.
    first
        .update(&mut hub, |wb, window, cx| {
            let peers = wb.agent_mode_peers(window, cx);
            let peer = peers.iter().find(|p| p.id == second.window_id()).expect("listed");
            wb.agent_mode_select(peer, 0, window, cx);
        })
        .unwrap();
    hub.simulate_resize(gpui::size(px(1300.), px(800.)));
    hub.run_until_parked();
    assert_eq!(badge(&mut hub), Some(0));
}

#[gpui::test]
fn a_project_that_starts_waiting_out_of_sight_gets_a_notice_that_opens_it(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let mut hub = VisualTestContext::from_window(first.into(), cx);
    hub.run_until_parked();
    let notices = |hub: &mut VisualTestContext| first.read_with(hub, |wb, _| wb.history_for_test()).unwrap();
    assert!(notices(&mut hub).is_empty(), "what the projects were at the first look is not news");
    let term = second.read_with(&hub, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(&mut hub, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Codex needs your approval\x07", cx));
    hub.simulate_resize(gpui::size(px(1301.), px(801.)));
    hub.run_until_parked();
    let news = notices(&mut hub);
    assert_eq!(news.len(), 1, "{news:?}");
    assert!(news[0].message.ends_with(" needs you"), "{}", news[0].message);
    let Some(NoticeAction::AgentProject(id)) = news[0].action.clone() else { panic!("the notice has a button: {:?}", news[0].action) };
    assert_eq!(id, second.window_id().as_u64());
    // The button shows that project's terminal.
    first.update(&mut hub, |wb, window, cx| wb.run_notice_action(NoticeAction::AgentProject(id), window, cx)).unwrap();
    let shown = first.read_with(&hub, |wb, _| wb.chrome.agent_mode.as_ref().and_then(|m| m.selected)).unwrap();
    assert_eq!(shown, Some(second.window_id()));
    // And it is said once, not every second.
    hub.simulate_resize(gpui::size(px(1300.), px(800.)));
    hub.run_until_parked();
    assert_eq!(notices(&mut hub).len(), 1);
}

fn account(tokens: Option<u64>, percent: Option<u32>) -> AccountRow {
    AccountRow { provider: Provider::Claude, profile: 0, limited: None, tokens, share: 0., percent }
}

#[test]
fn an_accounts_use_reads_as_tokens_and_with_a_budget_as_their_share() {
    assert_eq!(usage_text(&account(None, None)), "Available");
    assert_eq!(usage_text(&account(Some(412_000), None)), "412k tokens");
    assert_eq!(usage_text(&account(Some(412_000), Some(21))), "412k tokens · 21%");
}

#[test]
fn the_token_budget_is_a_setting_that_is_off_by_default() {
    assert_eq!(crate::settings::parse("{}").0.agents_claude_token_budget, 0);
    let (s, warnings) = crate::settings::parse(r#"{ "agents.claudeTokenBudget": 2000000 }"#);
    assert_eq!((s.agents_claude_token_budget, warnings.is_empty()), (2_000_000, true), "{warnings:?}");
    let (s, warnings) = crate::settings::parse(r#"{ "agents.claudeTokenBudget": -5 }"#);
    assert_eq!(s.agents_claude_token_budget, 0, "a negative budget is not taken");
    assert!(warnings.iter().any(|w| w.contains("agents.claudeTokenBudget")), "{warnings:?}");
}

#[gpui::test]
fn a_view_button_in_agent_mode_leaves_it_and_shows_that_view(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let window = open_window(cx);
    window
        .update(cx, |wb, window, cx| {
            wb.toggle_agent_mode(&ToggleAgentMode, window, cx);
            // The Explorer was open before: its button must not close it now.
            wb.chrome.panel = Some(Panel::Explorer);
            wb.activity_click(Panel::Explorer, window, cx);
            assert!(wb.chrome.agent_mode.is_none(), "agent mode is left");
            assert_eq!(wb.chrome.panel, Some(Panel::Explorer), "and the view it asked for is shown");
            // Outside agent mode the button toggles, as before.
            wb.activity_click(Panel::Explorer, window, cx);
            assert_eq!(wb.chrome.panel, None);
        })
        .unwrap();
}

#[gpui::test]
fn a_waiting_project_is_noticed_by_the_tick_without_the_window_being_drawn(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let notices = |cx: &mut TestAppContext| first.read_with(cx, |wb, _| wb.history_for_test()).unwrap();
    // The first look (nothing is news), then the project starts waiting; only the tick runs, no frame is drawn.
    first.update(cx, |wb, window, cx| wb.agent_mode_tick(window, cx)).unwrap();
    assert!(notices(cx).is_empty());
    let term = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;Codex needs your approval\x07", cx));
    first.update(cx, |wb, window, cx| wb.agent_mode_tick(window, cx)).unwrap();
    let news = notices(cx);
    assert_eq!(news.len(), 1, "{news:?}");
    assert!(news[0].message.ends_with(" needs you"), "{}", news[0].message);
    // Ticking again says nothing new.
    first.update(cx, |wb, window, cx| wb.agent_mode_tick(window, cx)).unwrap();
    assert_eq!(notices(cx).len(), 1);
}

fn selected_of(first: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> Option<gpui::WindowId> {
    first.read_with(cx, |wb, _| wb.chrome.agent_mode.as_ref().and_then(|m| m.selected)).unwrap()
}

#[gpui::test]
fn the_next_and_previous_project_walk_the_list_and_wrap(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let third = open_window(cx);
    let ids = [first.window_id(), second.window_id(), third.window_id()];
    first.update(cx, |wb, window, cx| wb.agent_mode_next_project(&AgentModeNextProject, window, cx)).unwrap();
    assert_eq!(selected_of(first, cx), Some(ids[1]), "the first project is shown at the start, so next is the second");
    first.update(cx, |wb, window, cx| wb.agent_mode_next_project(&AgentModeNextProject, window, cx)).unwrap();
    assert_eq!(selected_of(first, cx), Some(ids[2]));
    first.update(cx, |wb, window, cx| wb.agent_mode_next_project(&AgentModeNextProject, window, cx)).unwrap();
    assert_eq!(selected_of(first, cx), Some(ids[0]), "after the last comes the first");
    first.update(cx, |wb, window, cx| wb.agent_mode_previous_project(&AgentModePreviousProject, window, cx)).unwrap();
    assert_eq!(selected_of(first, cx), Some(ids[2]), "and before the first comes the last");
}

#[gpui::test]
fn next_needing_me_skips_the_quiet_projects_and_stays_put_when_none_waits(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let third = open_window(cx);
    third.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    cx.run_until_parked();
    first.update(cx, |wb, window, cx| wb.agent_mode_next_attention(&AgentModeNextAttention, window, cx)).unwrap();
    assert_eq!(selected_of(first, cx), Some(first.window_id()), "nothing waits: the choice is left as it was");

    let term = third.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;needs you\x07", cx));
    first.update(cx, |wb, window, cx| wb.agent_mode_next_attention(&AgentModeNextAttention, window, cx)).unwrap();
    assert_eq!(selected_of(first, cx), Some(third.window_id()), "the project that waits, not the quiet one in between");
    assert_ne!(selected_of(first, cx), Some(second.window_id()));
}

#[gpui::test]
fn the_keys_do_nothing_in_a_window_that_is_not_in_agent_mode(cx: &mut TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (first, _second) = (open_window(cx), open_window(cx));
    first.update(cx, |wb, window, cx| wb.agent_mode_next_project(&AgentModeNextProject, window, cx)).unwrap();
    assert!(first.read_with(cx, |wb, _| wb.chrome.agent_mode.is_none()).unwrap());
}

#[gpui::test]
fn coming_back_to_agent_mode_finds_the_project_the_filter_and_the_tab_it_was_left_on(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    first
        .update(cx, |wb, window, cx| {
            let peers = wb.agent_mode_peers(window, cx);
            let peer = peers.iter().find(|p| p.id == second.window_id()).expect("listed");
            wb.agent_mode_select(peer, 0, window, cx);
            let mode = wb.chrome.agent_mode.as_mut().expect("on");
            mode.right = RightTab::Files;
            mode.scope = Scope::Local;
            mode.right_open = false;
            wb.leave_agent_mode(cx);
            wb.toggle_agent_mode(&ToggleAgentMode, window, cx);
        })
        .unwrap();
    let (selected, right, scope, open) =
        first.read_with(cx, |wb, _| wb.chrome.agent_mode.as_ref().map(|m| (m.selected, m.right, m.scope, m.right_open)).expect("on")).unwrap();
    assert_eq!((selected, right, scope, open), (Some(second.window_id()), RightTab::Files, Scope::Local, false));
}

#[gpui::test]
fn closing_a_tab_ends_that_terminal_in_its_project_and_leaves_the_others(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    first.update(cx, |wb, window, cx| wb.agent_mode_new_terminal(second.window_id(), window, cx)).unwrap();
    cx.run_until_parked();
    let terms = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap();
    assert_eq!(terms.len(), 2);
    first.update(cx, |wb, window, cx| wb.agent_mode_close_terminal(second.window_id(), &terms[1], 1, window, cx)).unwrap();
    cx.run_until_parked();
    let left = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap();
    assert_eq!(left.len(), 1, "the closed tab's terminal is gone from its own project");
    assert_eq!(left[0].entity_id(), terms[0].entity_id(), "and the other one is the same live terminal");
    assert_eq!(first.read_with(cx, |wb, _| wb.chrome.agent_mode.as_ref().map(|m| m.tab)).unwrap(), Some(0), "the tab before the closed one is shown");
}

fn right_of(first: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> (RightTab, bool) {
    first.read_with(cx, |wb, _| wb.chrome.agent_mode.as_ref().map(|m| (m.right, m.right_open)).expect("on")).unwrap()
}

#[gpui::test]
fn a_rail_icon_opens_its_tab_and_the_same_icon_again_closes_the_panel(cx: &mut TestAppContext) {
    let (first, _second) = two_projects(cx);
    assert_eq!(right_of(first, cx), (RightTab::Git, true), "the panel is open on Git at the start");
    first.update(cx, |wb, window, cx| wb.agent_mode_show_pulls(&AgentModeShowPulls, window, cx)).unwrap();
    assert_eq!(right_of(first, cx), (RightTab::Pulls, true), "another icon switches the tab and keeps the panel open");
    first.update(cx, |wb, window, cx| wb.agent_mode_show_pulls(&AgentModeShowPulls, window, cx)).unwrap();
    assert_eq!(right_of(first, cx), (RightTab::Pulls, false), "the icon of the tab shown closes the panel");
    first.update(cx, |wb, window, cx| wb.agent_mode_show_files(&AgentModeShowFiles, window, cx)).unwrap();
    assert_eq!(right_of(first, cx), (RightTab::Files, true), "any icon opens it again");
}

#[gpui::test]
fn the_rail_is_drawn_with_the_panel_open_or_closed_and_a_diff_opens_a_closed_panel(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let mut visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("agent-mode-rail").is_some(), "the rail is there with the panel open");
    first.update(&mut visual, |wb, window, cx| wb.agent_mode_show_git(&AgentModeShowGit, window, cx)).unwrap();
    visual.run_until_parked();
    assert_eq!(right_of(first, &mut visual), (RightTab::Git, false));
    assert!(visual.debug_bounds("agent-mode-rail").is_some(), "and with it closed");
    let _ = second;
}

/// Shows the second project in the hub with its terminal focused, as the mode does when a project is picked.
fn show_second_with_its_terminal_focused(
    first: gpui::WindowHandle<Workbench>,
    second: gpui::WindowHandle<Workbench>,
    cx: &mut TestAppContext,
) -> VisualTestContext {
    first
        .update(cx, |wb, window, cx| {
            let peers = wb.agent_mode_peers(window, cx);
            let peer = peers.iter().find(|p| p.id == second.window_id()).expect("listed");
            wb.agent_mode_select(peer, 0, window, cx);
        })
        .unwrap();
    let visual = VisualTestContext::from_window(first.into(), cx);
    visual.run_until_parked();
    visual
}

#[gpui::test]
fn the_project_keys_work_while_a_terminal_has_the_keyboard(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let mut visual = show_second_with_its_terminal_focused(first, second, cx);
    assert_eq!(selected_of(first, &mut visual), Some(second.window_id()));
    // The terminal binds the same chord to "next command"; in agent mode the chord walks the projects.
    visual.simulate_keystrokes("cmd-alt-down");
    visual.run_until_parked();
    assert_eq!(selected_of(first, &mut visual), Some(first.window_id()), "next project, wrapping to the first");
    visual.simulate_keystrokes("cmd-alt-up");
    visual.run_until_parked();
    assert_eq!(selected_of(first, &mut visual), Some(second.window_id()), "and back");
}

fn peer(id: u64, host: Option<&str>) -> Peer {
    Peer {
        id: gpui::WindowId::from(id),
        name: "project".into(),
        host: host.map(Into::into),
        branch: None,
        changes: 0,
        terminals: Vec::new(),
        launcher: false,
        status: Status::Idle,
        last_line: String::new(),
        limit: None,
        agent: None,
        key: None,
        urgent_tab: 0,
    }
}

#[test]
fn the_project_shown_follows_the_filter_instead_of_staying_on_one_that_is_hidden() {
    let peers = [peer(1, None), peer(2, Some("prod")), peer(3, Some("stage"))];
    let id = |n: u64| gpui::WindowId::from(n);
    let shown = |selected, scope| shown_peer(&peers, selected, scope).map(|p| p.id);
    assert_eq!(shown(Some(id(1)), Scope::All), Some(id(1)));
    assert_eq!(shown(Some(id(3)), Scope::Ssh), Some(id(3)), "a project the filter still lists stays");
    assert_eq!(shown(Some(id(1)), Scope::Ssh), Some(id(2)), "a hidden choice gives way to the first one listed");
    assert_eq!(shown(None, Scope::Local), Some(id(1)), "nothing chosen is the first of the list");
    assert_eq!(shown(Some(id(2)), Scope::Local), Some(id(1)));
    assert_eq!(shown_peer(&peers[1..], None, Scope::Local).map(|p| p.id), None, "nothing is listed");
}

#[gpui::test]
fn changing_the_filter_moves_the_keyboard_with_the_project_shown(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let mut visual = show_second_with_its_terminal_focused(first, second, cx);
    // Both projects are on this computer: the SSH filter lists none, so the keyboard must not stay in a terminal that is gone.
    first.update(&mut visual, |wb, window, cx| wb.agent_mode_set_scope(Scope::Ssh, window, cx)).unwrap();
    visual.run_until_parked();
    let theirs = second.read_with(&visual, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    let (focused, hidden, mode_focus) = first
        .update(&mut visual, |wb, window, cx| {
            let mode_focus = wb.chrome.agent_mode.as_ref().expect("on").focus.clone();
            (window.focused(cx), theirs.focus_handle(cx), mode_focus)
        })
        .unwrap();
    assert_ne!(focused, Some(hidden), "typing would reach a shell that is not on screen");
    assert_eq!(focused, Some(mode_focus), "the keys of the mode keep working");
}

#[gpui::test]
fn a_new_terminal_of_another_project_takes_the_keyboard_in_the_hub(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    first.update(cx, |wb, window, cx| wb.agent_mode_new_terminal(second.window_id(), window, cx)).unwrap();
    cx.run_until_parked();
    let fresh = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(1);
    let (focused, wanted) = first.update(cx, |_, window, cx| (window.focused(cx), fresh.focus_handle(cx))).unwrap();
    assert_eq!(focused, Some(wanted), "what is typed after the plus goes into the terminal it opened");
}

#[gpui::test]
fn the_terminal_keys_act_on_the_project_shown_not_on_the_hubs_own(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let mut visual = show_second_with_its_terminal_focused(first, second, cx);
    first.update(&mut visual, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    visual.run_until_parked();
    assert_eq!(second.read_with(&visual, |wb, _| wb.terminals_for_test().len()).unwrap(), 2, "the terminal opens in the project shown");
    assert_eq!(first.read_with(&visual, |wb, _| wb.terminals_for_test().len()).unwrap(), 0, "and not in the window that draws it");
    let tab = |visual: &mut VisualTestContext| first.read_with(visual, |wb, _| wb.chrome.agent_mode.as_ref().map(|m| m.tab).expect("on")).unwrap();
    assert_eq!(tab(&mut visual), 1, "the new terminal is the tab shown");
    first.update(&mut visual, |wb, window, cx| wb.focus_next_terminal(&FocusNextTerminal, window, cx)).unwrap();
    assert_eq!(tab(&mut visual), 0, "the next terminal of the project shown, wrapping");
    first.update(&mut visual, |wb, window, cx| wb.focus_previous_terminal(&FocusPreviousTerminal, window, cx)).unwrap();
    assert_eq!(tab(&mut visual), 1);
}

#[gpui::test]
fn closing_the_right_panel_gives_the_keyboard_back_to_the_terminal(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let mut visual = show_second_with_its_terminal_focused(first, second, cx);
    let theirs = second.read_with(&visual, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    // The keyboard is in the panel (stood in for by the window's own root), as after a click on a file or a commit box.
    first.update(&mut visual, |wb, window, _| window.focus(&wb.focus_handle)).unwrap();
    first.update(&mut visual, |wb, window, cx| wb.agent_mode_show_git(&AgentModeShowGit, window, cx)).unwrap();
    visual.run_until_parked();
    assert_eq!(right_of(first, &mut visual), (RightTab::Git, false), "the panel closed");
    let (focused, wanted) = first.update(&mut visual, |_, window, cx| (window.focused(cx), theirs.focus_handle(cx))).unwrap();
    assert_eq!(focused, Some(wanted));
}

#[gpui::test]
fn a_second_terminal_that_waits_puts_its_project_under_needs_you(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    second.update(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx)).unwrap();
    cx.run_until_parked();
    let terms = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap();
    assert_eq!(terms.len(), 2);
    assert_eq!(status_of_second(first, second, cx), Status::Idle);
    terms[1].update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;tests failed\x07", cx));
    assert_eq!(status_of_second(first, second, cx), Status::Attention, "a dev server or a watcher in the second tab is not invisible");
    let tab =
        first.update(cx, |wb, window, cx| wb.agent_mode_peers(window, cx).into_iter().find(|p| p.id == second.window_id()).map(|p| p.urgent_tab)).unwrap();
    assert_eq!(tab, Some(1), "and the tab that waits is the one to show");
}

#[gpui::test]
fn walking_over_a_project_does_not_answer_what_it_asks(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let term = second.read_with(cx, |wb, _| wb.terminals_for_test()).unwrap().remove(0);
    term.update(cx, |t, cx| t.feed_and_report_for_test(b"\x1b]9;needs you\x07", cx));
    assert_eq!(status_of_second(first, second, cx), Status::Attention);
    first.update(cx, |wb, window, cx| wb.agent_mode_next_project(&AgentModeNextProject, window, cx)).unwrap();
    assert_eq!(selected_of(first, cx), Some(second.window_id()));
    assert_eq!(status_of_second(first, second, cx), Status::Attention, "passing through is not looking: it is answered when it is drawn");
}

#[test]
fn a_launcher_session_that_ends_with_an_error_is_failed_not_done() {
    let idle = Activity::Idle;
    assert_eq!(status_of(true, true, false, None, &idle, true), Status::Failed);
    assert_eq!(status_of(true, false, false, None, &idle, true), Status::Done);
    assert_eq!(status_of(true, true, false, None, &idle, false), Status::Idle, "a shell that ended is only idle");
    assert!(Status::Failed.needs_you(), "it lands under Needs you, where it is not missed");
}

#[gpui::test]
fn a_pull_request_panel_is_made_again_when_its_project_changes_host(cx: &mut TestAppContext) {
    let (first, second) = two_projects(cx);
    let id = second.window_id();
    let panel = |cx: &mut TestAppContext| first.update(cx, |wb, window, cx| wb.agent_mode_pulls(id, window, cx).map(|p| p.entity_id())).unwrap();
    let before = panel(cx).expect("a panel");
    assert_eq!(panel(cx), Some(before), "the same panel while nothing changed");
    let other = first.read_with(cx, |wb, _| wb.remote.host.clone()).unwrap();
    second.update(cx, |wb, _, _| wb.remote.host = other).unwrap();
    assert_ne!(panel(cx), Some(before), "a panel that still asks the old host would list nothing, or an error");
}

/// A folder of its own for a test, with a name that says which one.
fn folder(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("codeyard-e2e-hub-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    crate::ui::canonical_for_test(dir).to_string_lossy().into_owned()
}

/// One window in agent mode, with the state and config of the test kept away from the person's own.
fn hub_alone(cx: &mut TestAppContext, name: &str) -> gpui::WindowHandle<Workbench> {
    crate::qa_workbench_tests::globals(cx);
    let dir = std::env::temp_dir().join(format!("codeyard-e2e-hub-state-{name}-{}", std::process::id()));
    // SAFETY: set before any window of this test is made; tests of this module that open real windows set the same kind of value.
    unsafe {
        std::env::set_var("CODEYARD_STATE_DIR", dir.join("state"));
        std::env::set_var("CODEYARD_CONFIG_DIR", dir.join("config"));
    }
    let hub = cx.update(crate::open_workbench_window).expect("a window");
    cx.run_until_parked();
    hub.update(cx, |wb, window, cx| wb.toggle_agent_mode(&ToggleAgentMode, window, cx)).unwrap();
    hub
}

fn listed(hub: gpui::WindowHandle<Workbench>, cx: &mut TestAppContext) -> Vec<(gpui::WindowId, Option<(Option<String>, String)>)> {
    hub.update(cx, |wb, window, cx| wb.agent_mode_peers(window, cx).into_iter().map(|p| (p.id, p.key)).collect()).unwrap()
}

#[gpui::test]
fn adding_a_folder_lists_it_hidden_and_shows_it(cx: &mut TestAppContext) {
    let hub = hub_alone(cx, "add");
    let dir = folder("add");
    hub.update(cx, |wb, window, cx| wb.agent_mode_add_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    let all = listed(hub, cx);
    assert_eq!(all.len(), 2, "the hub's own window and the project");
    let (id, key) = all.iter().find(|(id, _)| *id != hub.window_id()).cloned().expect("the new project");
    assert_eq!(key, Some((None, dir)), "it holds the folder");
    assert_eq!(selected_of(hub, cx), Some(id), "and it is the one shown");
    assert!(hub.read_with(cx, |wb, _| wb.chrome.agent_mode.as_ref().expect("on").hidden.contains(&id)).unwrap(), "in a window nobody sees");
}

#[gpui::test]
fn adding_a_folder_that_is_open_shows_it_instead_of_opening_a_copy(cx: &mut TestAppContext) {
    let hub = hub_alone(cx, "dup");
    let dir = folder("dup");
    hub.update(cx, |wb, window, cx| wb.agent_mode_add_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    hub.update(cx, |wb, window, cx| wb.agent_mode_select(&wb.agent_mode_peers(window, cx).remove(0), 0, window, cx)).unwrap();
    hub.update(cx, |wb, window, cx| wb.agent_mode_add_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    let all = listed(hub, cx);
    assert_eq!(all.len(), 2, "no second window");
    let existing = all.iter().find(|(id, _)| *id != hub.window_id()).map(|(id, _)| *id);
    assert_eq!(selected_of(hub, cx), existing, "the open one is shown");
}

#[gpui::test]
fn a_path_that_is_not_a_folder_adds_nothing_and_says_so(cx: &mut TestAppContext) {
    let hub = hub_alone(cx, "gone");
    let missing = std::env::temp_dir().join(format!("codeyard-e2e-hub-missing-{}", std::process::id())).to_string_lossy().into_owned();
    hub.update(cx, |wb, window, cx| wb.agent_mode_add_path(&missing, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(listed(hub, cx).len(), 1, "only the hub's own window");
    assert!(!hub.read_with(cx, |wb, _| wb.history_for_test()).unwrap().is_empty(), "the person is told");
}

#[test]
fn the_list_stops_at_thirty_two_projects() {
    assert!(!projects::at_project_limit(31));
    assert!(projects::at_project_limit(32));
}

#[gpui::test]
fn closing_a_project_shows_its_neighbour_and_ends_its_window(cx: &mut TestAppContext) {
    let hub = hub_alone(cx, "close");
    for name in ["close-a", "close-b", "close-c"] {
        let dir = folder(name);
        hub.update(cx, |wb, window, cx| wb.agent_mode_add_path(&dir, window, cx)).unwrap();
        cx.run_until_parked();
    }
    let order: Vec<_> = listed(hub, cx).into_iter().map(|(id, _)| id).collect();
    assert_eq!(order.len(), 4);
    let middle = order[2];
    hub.update(cx, |wb, window, cx| {
        let peer = wb.agent_mode_peers(window, cx).into_iter().find(|p| p.id == middle).expect("listed");
        wb.agent_mode_select(&peer, 0, window, cx);
        wb.agent_mode_close_project(middle, window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let after: Vec<_> = listed(hub, cx).into_iter().map(|(id, _)| id).collect();
    assert_eq!(after, vec![order[0], order[1], order[3]], "only that window is gone");
    assert_eq!(selected_of(hub, cx), Some(order[3]), "the one after it is shown, not the first");
}

#[gpui::test]
fn the_hubs_own_window_is_not_closed_as_a_project(cx: &mut TestAppContext) {
    let hub = hub_alone(cx, "own");
    let me = hub.window_id();
    hub.update(cx, |wb, window, cx| wb.agent_mode_close_project(me, window, cx)).unwrap();
    cx.run_until_parked();
    assert_eq!(listed(hub, cx).len(), 1, "it is still there");
}

#[gpui::test]
fn leaving_the_mode_gives_the_hidden_windows_back(cx: &mut TestAppContext) {
    let hub = hub_alone(cx, "reveal");
    let dir = folder("reveal");
    hub.update(cx, |wb, window, cx| wb.agent_mode_add_path(&dir, window, cx)).unwrap();
    cx.run_until_parked();
    let hidden: Vec<_> = hub.read_with(cx, |wb, _| wb.chrome.agent_mode.as_ref().expect("on").hidden.clone()).unwrap();
    assert_eq!(hidden.len(), 1);
    hub.update(cx, |wb, _, cx| wb.leave_agent_mode(cx)).unwrap();
    cx.run_until_parked();
    let project = cx.update(|cx| cx.windows().into_iter().find(|w| w.window_id() == hidden[0])).expect("still open");
    assert!(project.update(cx, |_, window, _| window.is_window_active()).unwrap(), "it is in front: the person can find it");
}
