//! Tests for the Agents panel: telling which new session an agent started, restoring agents, and the history and
//! account preferences.

use super::*;

#[test]
fn two_codex_sessions_started_at_once_take_neither_id() {
    let rows = |ids: &[&str]| ids.iter().map(|id| Session { id: (*id).into(), title: String::new(), path: None }).collect::<Vec<_>>();
    let start = || NewSession::Known(HashSet::from(["old".to_owned()]));
    // Each of two agents (two windows, the same account and folder) sees both new sessions: neither takes one.
    let (mut watch, mut selected) = (start(), None);
    assert!(!started_session(&mut watch, &mut selected, &rows(&["old"])), "nothing new yet");
    assert!(matches!(watch, NewSession::Known(_)), "still looking");
    assert!(!started_session(&mut watch, &mut selected, &rows(&["mine", "theirs", "old"])));
    assert!(matches!(watch, NewSession::Off) && selected.is_none(), "the search ends without an id");
    // Alone, the new session is the agent's.
    let (mut watch, mut selected) = (start(), None);
    assert!(started_session(&mut watch, &mut selected, &rows(&["mine", "old"])));
    assert!(matches!(watch, NewSession::Off) && selected.as_deref() == Some("mine"));
}

/// An agent taken back after a restart before its id was known: the sessions listed first are the ones it did not start
/// (those made while the app was away stay unknown), and the one that appears after them is its own.
#[test]
fn a_taken_back_agent_finds_a_session_it_starts_later() {
    let rows = |ids: &[&str]| ids.iter().map(|id| Session { id: (*id).into(), title: String::new(), path: None }).collect::<Vec<_>>();
    let (mut watch, mut selected) = (NewSession::Seed, None);
    assert!(!started_session(&mut watch, &mut selected, &rows(&["old", "while-away"])), "the first list only sets what is known");
    assert!(started_session(&mut watch, &mut selected, &rows(&["mine", "old", "while-away"])));
    assert_eq!(selected.as_deref(), Some("mine"));
}

#[cfg(unix)]
#[gpui::test]
fn a_codex_agent_taken_back_without_an_id_looks_for_it(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-seed-data");
    let dir = crate::qa_workbench_tests::project("agent-seed");
    wb.update(cx, |wb, _| wb.set_data_dir(data));
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    wb.update_in(cx, |wb, window, cx| {
        wb.new_terminal_launch(None, Launch::default(), window, cx);
        let term = wb.terminals[0].clone();
        let agent = AgentRef { provider: "codex".into(), profile: 0, mode: "private".into(), session_id: None };
        wb.reattach_agent(&term, &agent, Some(&ui::local_path(&dir)), window, cx);
        let run = wb.chrome.agents.running.as_ref().expect("the window's agent again");
        assert!(matches!(run.known_sessions, NewSession::Seed));
    });
}

/// At the terminal limit, switching the running agent's account (shared history) starts it again on the other account, in
/// place of its ended terminal, as before there was a limit.
#[cfg(unix)]
#[gpui::test]
fn an_account_switch_at_the_terminal_limit_starts_the_agent_again(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-switch-limit-data");
    let dir = crate::qa_workbench_tests::project("agent-switch-limit");
    let cli = data.join("fake-agent");
    std::fs::write(&cli, "#!/bin/sh\nexec cat\n").unwrap();
    std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    wb.update(cx, |wb, _| wb.set_data_dir(data));
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    wb.update_in(cx, |wb, window, cx| {
        // Output-only terminals fill the limit without starting processes.
        for _ in 1..crate::terminal_session::MAX_TERMINALS {
            let host = wb.remote.host.clone();
            let term = cx.new(|cx| TerminalView::output_only(host, "output".into(), cx));
            wb.terminals.push(term);
        }
        wb.open_agents(cx);
        wb.select_agent_history(HistoryMode::Shared, cx);
        wb.chrome.agents.test_cli = Some(cli.clone());
        wb.launch_test_agent(cli.clone(), window, cx);
        assert_eq!(wb.terminals.len(), crate::terminal_session::MAX_TERMINALS);
    });
    crate::qa_integration_tests::wait_ticking(cx, "the agent runs", |cx| {
        wb.read_with(cx, |wb, cx| wb.agent_terminal().is_some_and(|t| t.read(cx).pty_handle().is_some()))
    });
    // The conversation is in the shared history, so the other account can continue it.
    wb.update(cx, |wb, _| {
        let state = &wb.chrome.agents;
        let id = state.selected.clone().unwrap();
        let transcript = state.project.as_ref().unwrap().watch_paths(0, HistoryMode::Shared, Some(&id))[1].1.clone();
        std::fs::write(transcript, "").unwrap();
    });
    // What the confirmed "Switch account" question does.
    wb.update(cx, |wb, cx| {
        wb.chrome.agents.switch_to = Some(1);
        wb.stop_agent_terminal(cx);
    });
    crate::qa_integration_tests::wait_secs_describing(
        cx,
        10,
        "the agent runs again on the other account",
        |cx| {
            wb.read_with(cx, |wb, cx| {
                let s = &wb.chrome.agents;
                format!(
                    "running {} profile {} mode {:?} selected {:?} switch {:?} stopping {} message {:?} terminals {} exited {:?} ended {}",
                    s.running.is_some(),
                    s.profile,
                    s.mode,
                    s.selected,
                    s.switch_to,
                    s.stopping,
                    s.message,
                    wb.terminals.len(),
                    s.terminal.as_ref().map(|t| t.read(cx).has_exited()),
                    s.ended.is_some()
                )
            })
        },
        |cx| {
            cx.executor().advance_clock(std::time::Duration::from_millis(300));
            wb.read_with(cx, |wb, _| wb.chrome.agents.running.is_some() && wb.chrome.agents.profile == 1)
        },
    );
}

/// At the terminal limit, an agent started again (an account switch, a handoff) takes the place of its own ended terminal.
#[cfg(unix)]
#[gpui::test]
fn an_agent_started_again_at_the_limit_takes_its_ended_terminals_place(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-limit-data");
    let dir = crate::qa_workbench_tests::project("agent-limit");
    let cli = data.join("fake-agent");
    std::fs::write(&cli, "#!/bin/sh\nexec cat\n").unwrap();
    std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    wb.update(cx, |wb, _| wb.set_data_dir(data));
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    wb.update_in(cx, |wb, window, cx| {
        // Output-only terminals fill the limit without starting processes.
        for _ in 1..crate::terminal_session::MAX_TERMINALS {
            let host = wb.remote.host.clone();
            let term = cx.new(|cx| TerminalView::output_only(host, "output".into(), cx));
            wb.terminals.push(term);
        }
        wb.open_agents(cx);
        wb.launch_test_agent(cli.clone(), window, cx);
        assert_eq!(wb.terminals.len(), crate::terminal_session::MAX_TERMINALS);
    });
    crate::qa_integration_tests::wait_ticking(cx, "the agent runs", |cx| {
        wb.read_with(cx, |wb, cx| wb.agent_terminal().is_some_and(|t| t.read(cx).pty_handle().is_some()))
    });
    wb.update(cx, |wb, cx| wb.agent_terminal().unwrap().read(cx).kill());
    crate::qa_integration_tests::wait_ticking(cx, "the agent ended", |cx| wb.read_with(cx, |wb, _| wb.chrome.agents.running.is_none()));
    wb.update_in(cx, |wb, window, cx| {
        wb.launch_test_agent(cli.clone(), window, cx);
        assert!(wb.chrome.agents.running.is_some(), "the agent starts again");
        // A plain terminal still cannot open.
        assert!(wb.spawn_terminal(None, Launch::default(), window, cx).is_none());
    });
}

#[gpui::test]
fn agent_history_preferences_follow_the_selected_project(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-panel-data");
    let first = crate::qa_workbench_tests::fresh("agent-project-first");
    let second = crate::qa_workbench_tests::fresh("agent-project-second");
    wb.update(cx, |wb, cx| {
        wb.set_data_dir(data);
        wb.chrome.agents.chosen_folder = Some(first.clone());
        wb.open_agents(cx);
    });
    cx.run_until_parked();
    wb.update_in(cx, |wb, window, cx| wb.open_agent_menu(HISTORY_BUTTON, window, cx));
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)), Some(vec!["Private sessions".into(), "Shared sessions".into()]));
    cx.simulate_keystrokes("escape");
    #[cfg(unix)]
    wb.update(cx, |wb, cx| {
        assert_eq!(wb.chrome.agents.mode, HistoryMode::Private);
        wb.select_agent_history(HistoryMode::Shared, cx);
        wb.add_agent_account(cx);
        assert_eq!(wb.chrome.agents.profile, 2);
        wb.chrome.agents.chosen_folder = Some(second);
        wb.open_agents(cx);
        assert_eq!(wb.chrome.agents.mode, HistoryMode::Private);
        assert_eq!(wb.chrome.agents.profile, 0);
        wb.chrome.agents.chosen_folder = Some(first);
        wb.open_agents(cx);
        assert_eq!(wb.chrome.agents.mode, HistoryMode::Shared);
        assert_eq!(wb.chrome.agents.profile, 2);
    });
    #[cfg(not(unix))]
    let _ = second;
}

#[gpui::test]
fn agent_history_updates_while_the_conversation_is_open(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-live-history-data");
    let folder = crate::qa_workbench_tests::fresh("agent-live-history-project");
    let project = Project::new(&data, &folder, Provider::Claude).expect("test project");
    let id = new_session_id().expect("session ID");
    project.prepare(0, HistoryMode::Private).expect("history directory");
    let paths = project.watch_paths(0, HistoryMode::Private, Some(&id));
    let _watch = wb.update(cx, |wb, cx| {
        wb.set_data_dir(data);
        wb.chrome.agents.chosen_folder = Some(folder);
        wb.open_agents(cx);
        Workbench::watch_agent_history(&project, 0, HistoryMode::Private, Some(&id), cx)
    });
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, _| wb.chrome.agents.sessions.is_empty()));

    let transcript = &paths[1].1;
    std::fs::write(transcript, "").expect("Claude creates a transcript");
    cx.executor().advance_clock(agent::watch::INTERVAL);
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.chrome.agents.sessions.len()), 1);

    std::fs::write(transcript, "{\"type\":\"user\",\"message\":{\"content\":\"Live session title\"}}\n").expect("Claude saves the first turn");
    cx.executor().advance_clock(agent::watch::INTERVAL);
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.chrome.agents.sessions.first().map(|session| session.title.clone())).as_deref(), Some("Live session title"),);
}

#[gpui::test]
fn agent_session_pins_follow_the_account(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-library-data");
    let folder = crate::qa_workbench_tests::fresh("agent-library-project");
    wb.update(cx, |wb, cx| {
        wb.set_data_dir(data);
        wb.chrome.agents.chosen_folder = Some(folder);
        wb.open_agents(cx);
    });
    cx.run_until_parked();
    wb.update(cx, |wb, cx| {
        let auth = Session { id: "a".into(), title: "Fix authentication".into(), path: None };
        let readme = Session { id: "b".into(), title: "Update the README".into(), path: None };
        wb.chrome.agents.sessions = vec![auth, readme];
        wb.toggle_agent_pin("a", cx);
        assert!(wb.chrome.agents.library.pins.contains("a"));
        assert!(wb.apply_agent_profile(1, cx));
        assert!(wb.chrome.agents.library.pins.is_empty());
        assert!(wb.apply_agent_profile(0, cx));
        assert!(wb.chrome.agents.library.pins.contains("a"));
    });
}

#[gpui::test]
fn agent_provider_switch_keeps_separate_profiles(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-provider-data");
    let folder = crate::qa_workbench_tests::fresh("agent-provider-project");
    wb.update(cx, |wb, cx| {
        wb.set_data_dir(data);
        wb.chrome.agents.chosen_folder = Some(folder);
        wb.open_agents(cx);
        wb.add_agent_account(cx);
    });
    cx.run_until_parked();
    wb.update(cx, |wb, _| wb.chrome.agents.installed = Some(vec![Provider::Claude, Provider::Codex]));
    wb.update_in(cx, |wb, window, cx| wb.open_agent_menu(PROVIDER_BUTTON, window, cx));
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_labels(cx)), Some(vec!["Claude Code".into(), "Codex".into(), "Antigravity CLI is not installed".into()]));
    cx.simulate_keystrokes("down down enter");
    wb.update(cx, |wb, cx| {
        assert_eq!(wb.chrome.agents.provider, Provider::Codex);
        assert_eq!(wb.chrome.agents.profile, 0);
        assert_eq!(wb.chrome.agents.mode, HistoryMode::Private);
        assert_eq!(wb.chrome.agents.profile_count, 2);
        wb.select_agent_provider(Provider::Claude, cx);
        assert_eq!(wb.chrome.agents.profile, 2);
        assert_eq!(wb.chrome.agents.profile_count, 3);
    });
}

#[gpui::test]
fn a_picked_project_ends_when_the_window_moves_to_another_workspace(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-follow-data");
    let picked = crate::qa_workbench_tests::fresh("agent-follow-picked");
    wb.update(cx, |wb, cx| {
        wb.set_data_dir(data);
        wb.chrome.agents.chosen_folder = Some(picked);
        wb.chrome.agents.chosen_root = Some("/a/workspace/that/is/no/longer/open".into());
        wb.sync_agent_project(cx);
        assert!(wb.chrome.agents.chosen_folder.is_none() && wb.chrome.agents.chosen_root.is_none());
    });
}

#[gpui::test]
fn session_menu_offers_only_actions_that_do_something(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-menu-data");
    let folder = crate::qa_workbench_tests::fresh("agent-menu-project");
    wb.update(cx, |wb, cx| {
        wb.set_data_dir(data);
        wb.chrome.agents.chosen_folder = Some(folder);
        wb.open_agents(cx);
    });
    cx.run_until_parked();
    let session = Session { id: "a".into(), title: "Fix".into(), path: None };
    let labels = |wb: &mut Workbench, mode, window: &mut Window, cx: &mut Context<Workbench>| {
        wb.chrome.agents.installed = Some(vec![Provider::Claude, Provider::Codex]);
        wb.chrome.agents.mode = mode;
        wb.chrome.agents.profile_count = 2;
        wb.chrome.agents.sessions = vec![session.clone()];
        wb.open_agent_session_menu("a", window, cx);
        wb.menu_labels(cx).unwrap_or_default()
    };
    let private = wb.update_in(cx, |wb, window, cx| labels(wb, HistoryMode::Private, window, cx));
    assert!(private.iter().any(|label| label == "Continue with Work…"), "{private:?}");
    assert!(private.iter().any(|label| label == "Copy context and open Codex…"), "{private:?}");
    cx.simulate_keystrokes("escape");
    let shared = wb.update_in(cx, |wb, window, cx| labels(wb, HistoryMode::Shared, window, cx));
    assert!(!shared.iter().any(|label| label.starts_with("Continue with")), "{shared:?}");
}
