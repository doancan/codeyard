//! A saved agent whose process is gone (the terminal daemon ended, or kept it for less time than Codeyard was away) starts
//! again on its conversation at the next start: the same CLI, account and history, resumed by the Agents panel's own
//! `Start::Resume` (Claude Code by its transcript, Codex and Antigravity by an id they list), in its own place in the panel.
//! A live process is taken back instead (`reattach_agent`); an agent whose conversation is not known becomes a shell.

use super::*;
use crate::terminal_session::SavedTerminals;

impl Workbench {
    /// The folder, project and history mode a saved agent names, if this window can run it (on this computer, its folder
    /// still there, its CLI and mode known).
    pub(super) fn saved_agent_project(&self, agent: &AgentRef, cwd: Option<&str>) -> Option<(PathBuf, Project, HistoryMode)> {
        let (provider, mode) = (Provider::from_key(&agent.provider)?, HistoryMode::from_key(&agent.mode)?);
        let (folder, data) = (PathBuf::from(cwd?), self.persist.data_dir.clone()?);
        let project = Project::new(&data, &folder, provider).ok()?;
        Some((folder, project, mode))
    }

    /// The Agents panel shows `project` with `profile` and `mode`, as when the agent being brought back was started.
    pub(super) fn select_saved_agent(&mut self, folder: PathBuf, project: Project, profile: u32, mode: HistoryMode, cx: &mut Context<Self>) {
        let root = self.active_root(cx);
        let count = stored_profile_count(self.persist.state.as_ref(), project.provider).max(profile + 1);
        let state = &mut self.chrome.agents;
        state.requested_folder = Some(folder.clone());
        state.chosen_folder = Some(folder);
        state.chosen_root = root;
        state.provider = project.provider;
        state.project = Some(project);
        state.profile = profile;
        state.profile_count = count;
        state.mode = mode;
        state.selected = None;
        state.sessions.clear();
        state.recoverable.clear();
        state.message = None;
        self.load_agent_pins();
    }

    /// For a restore: the panel index of the saved agent that may have to be resumed, and the lookup of the sessions its CLI
    /// lists, to run off the UI thread only if its process did not come back (Codex starts a process to answer). `None`
    /// for Claude Code (its transcript is looked up as it starts) and for an agent without a conversation id.
    pub(in crate::workbench) fn saved_agent_listing(&self, saved: &SavedTerminals) -> Option<(usize, impl FnOnce() -> Vec<Session> + Send + 'static)> {
        let (ix, t) = saved.terminals.iter().enumerate().find(|(_, t)| t.agent.as_ref().is_some_and(|a| a.session_id.is_some() && a.provider != "claude"))?;
        let agent = t.agent.as_ref()?;
        let (_, project, mode) = self.saved_agent_project(agent, t.cwd.as_deref())?;
        let profile = agent.profile;
        Some((ix, move || project.sessions(profile, mode).unwrap_or_default()))
    }

    /// `agent`, whose process is gone, started again on its conversation as the window's agent, in the panel at the place
    /// the next terminal would take. `false`: it cannot be (its conversation is not found, another agent runs here, its CLI
    /// is missing, the terminal limit is reached), nothing was opened, and the caller starts a shell instead.
    pub(in crate::workbench) fn resume_saved_agent(
        &mut self,
        agent: &AgentRef,
        cwd: Option<&str>,
        listed: &[Session],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(id) = agent.session_id.clone() else { return false };
        let state = &self.chrome.agents;
        if state.running.is_some() || state.transferring || self.remote.host.is_remote() {
            return false;
        }
        let Some((folder, project, mode)) = self.saved_agent_project(agent, cwd) else { return false };
        let profile = agent.profile;
        let found = match project.provider {
            Provider::Claude => project.session_path(profile, mode, &id).is_some(),
            _ => listed.iter().any(|session| session.id == id),
        };
        if !found {
            return false;
        }
        self.select_saved_agent(folder, project, profile, mode, cx);
        self.chrome.agents.sessions = listed.to_vec();
        let before = self.terminals.len();
        self.chrome.agents.revive_slot = Some(before);
        self.start_agent(Start::Resume(id), window, cx);
        let state = &mut self.chrome.agents;
        // An Antigravity account is made the active one first: its terminal comes once that is done, into the same place.
        if state.transferring && state.revive_slot.is_some() {
            return true;
        }
        state.revive_slot = None;
        state.running.is_some() && self.terminals.len() > before
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::qa_integration_tests::wait_ticking;
    use crate::terminal_session::SavedTerminal;
    use crate::workbench::term_daemon_glue::saved_terminals_key;

    /// A script in place of the CLI: it writes the arguments it got and its account folder, then waits.
    fn recording_cli(data: &std::path::Path, out: &std::path::Path) -> PathBuf {
        let cli = data.join("fake-agent");
        let script = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}'\necho \"$CLAUDE_CONFIG_DIR\" > '{0}.env'\nexec cat\n", out.display());
        std::fs::write(&cli, script).unwrap();
        std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        cli
    }

    fn restore_on(cx: &mut gpui::VisualTestContext) {
        cx.update(|_, cx| {
            let mut s = cx.global::<Settings>().clone();
            s.restore_session = true;
            s.terminal_persistent_scrollback = 0;
            cx.set_global(s);
        });
    }

    /// Saved terminals for the folder open in `wb` (no token: their processes are gone), restored as at the next start.
    fn restore(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext, terminals: Vec<SavedTerminal>) {
        let json = SavedTerminals { version: 1, active: 0, terminals, session: None }.to_json().unwrap();
        wb.update_in(cx, |wb, window, cx| {
            let ws = wb.persist.workspace_id.expect("the folder is recorded");
            wb.persist.state.as_ref().unwrap().set(&saved_terminals_key(ws), &json).unwrap();
            wb.restore_terminals(ws, window, cx);
        });
    }

    fn shell(cwd: &str, title: &str) -> SavedTerminal {
        SavedTerminal { cwd: Some(cwd.into()), title: Some(title.into()), ..Default::default() }
    }

    /// The daemon ended while Codeyard was away: the Claude Code agent of the last run is started again on its conversation (its
    /// transcript), with its account, as the window's agent, in its place between the two shells; nothing else opens.
    #[gpui::test]
    fn a_saved_agent_with_an_id_is_resumed(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-home");
        let dir = crate::qa_workbench_tests::project("agent-revive");
        let out = home.join("agent-args");
        let cli = recording_cli(&home, &out);
        let id = "5b0c2a3e-1111-4222-8333-944455556666";
        let project = Project::new(&home, &dir, Provider::Claude).unwrap();
        let transcript = project.watch_paths(1, HistoryMode::Shared, Some(id))[1].1.clone();
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "").unwrap();
        let agent = AgentRef { provider: "claude".into(), profile: 1, mode: "shared".into(), session_id: Some(id.into()) };
        let cwd = ui::local_path(&dir);
        let saved_agent = SavedTerminal { cwd: Some(cwd.clone()), agent: Some(agent.clone()), ..Default::default() };

        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        wb.update(cx, |wb, _| wb.chrome.agents.test_cli = Some(cli));
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        restore(&wb, cx, vec![shell(&cwd, "one"), saved_agent, shell(&cwd, "two")]);
        wait_ticking(cx, "the terminals restored", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 3));
        wait_ticking(cx, "the agent started", |_| std::fs::read_to_string(format!("{}.env", out.display())).is_ok_and(|s| s.ends_with('\n')));
        let (term, back) = wb.read_with(cx, |wb, _| wb.agent_run_for_test()).expect("the window's agent again");
        assert_eq!(back, agent, "same CLI, account, history and conversation");
        wb.read_with(cx, |wb, cx| {
            assert_eq!(wb.terminals[1], term, "in its own place");
            let titles: Vec<_> = [0, 2].iter().map(|ix| wb.terminals[*ix].read(cx).title.to_string()).collect();
            assert_eq!(titles, ["one", "two"]);
            assert!(!wb.chrome.panel_open, "restoring does not open the panel");
        });
        let args = std::fs::read_to_string(&out).unwrap();
        let lines: Vec<_> = args.lines().collect();
        let at = lines.iter().position(|l| *l == "--resume").expect(&args);
        assert_eq!(lines[at + 1], ui::local_path(&transcript.canonicalize().unwrap()), "{args}");
        assert!(!args.contains("--session-id"), "not a new conversation: {args}");
        let env = std::fs::read_to_string(format!("{}.env", out.display())).unwrap();
        assert_eq!(env.trim(), project.profile(1).canonicalize().unwrap().to_string_lossy(), "the saved account's folder");
        // What is saved again is the agent, not its CLI and arguments.
        let json = wb.read_with(cx, |wb, _| wb.persist.state.as_ref().unwrap().get(&saved_terminals_key(wb.persist.workspace_id.unwrap())).unwrap());
        let again = SavedTerminals::parse(&json, 0).unwrap();
        assert_eq!(again.terminals.len(), 3, "{json}");
        assert_eq!(again.terminals[1].agent.as_ref(), Some(&agent), "{json}");
        assert!(!json.contains("--resume") && !json.contains("fake-agent"), "{json}");
    }

    /// An agent whose conversation is not known (or whose transcript is gone) becomes a shell in its folder that says so,
    /// and is saved as a plain terminal from then on: nothing is guessed, and nothing starts the CLI.
    #[gpui::test]
    fn a_saved_agent_without_an_id_becomes_a_shell(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-none-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-none");
        let out = home.join("agent-args");
        let cli = recording_cli(&home, &out);
        let cwd = ui::local_path(&dir);
        let agent = |id: Option<&str>| AgentRef { provider: "claude".into(), profile: 0, mode: "private".into(), session_id: id.map(str::to_owned) };
        let unknown = SavedTerminal { cwd: Some(cwd.clone()), agent: Some(agent(None)), ..Default::default() };
        let no_transcript = SavedTerminal { cwd: Some(cwd.clone()), agent: Some(agent(Some("0f3c-aa"))), ..Default::default() };

        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        wb.update(cx, |wb, _| wb.chrome.agents.test_cli = Some(cli));
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        restore(&wb, cx, vec![unknown, no_transcript, shell(&cwd, "after")]);
        wait_ticking(cx, "the terminals restored", |cx| {
            wb.read_with(cx, |wb, cx| wb.terminals.len() == 3 && wb.terminals.iter().all(|t| t.read(cx).pty_handle().is_some()))
        });
        let said =
            crate::i18n::tf("Terminal session could not be restored: {}", &[&crate::i18n::t("the conversation could not be resumed; started a new shell")]);
        for ix in 0..2 {
            let shown = wb.read_with(cx, |wb, cx| wb.terminals[ix].read(cx).scrollback_text());
            assert!(shown.contains(&said), "terminal {ix}: {shown}");
            assert_eq!(wb.read_with(cx, |wb, cx| wb.terminals[ix].read(cx).start_dir()), Some(cwd.clone()));
        }
        assert!(wb.read_with(cx, |wb, cx| !wb.terminals[2].read(cx).scrollback_text().contains(&said)), "a plain shell needs no notice");
        assert!(wb.read_with(cx, |wb, _| wb.agent_run_for_test().is_none()));
        assert!(!out.exists(), "the CLI was not started");
        let json = wb.read_with(cx, |wb, _| wb.persist.state.as_ref().unwrap().get(&saved_terminals_key(wb.persist.workspace_id.unwrap())).unwrap());
        assert!(SavedTerminals::parse(&json, 0).unwrap().terminals.iter().all(|t| t.agent.is_none()), "{json}");
    }

    /// An agent that was in an editor group comes back there on its conversation, not in the panel.
    #[gpui::test]
    fn a_saved_agent_outside_the_panel_is_resumed_in_its_place(cx: &mut gpui::TestAppContext) {
        use crate::workbench::term_tabs_glue::restore::SavedTerminals as Moved;
        let home = crate::qa_workbench_tests::fresh("agent-revive-moved-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-moved");
        let out = home.join("agent-args");
        let cli = recording_cli(&home, &out);
        let id = "7d0c2a3e-1111-4222-8333-944455556666";
        let project = Project::new(&home, &dir, Provider::Claude).unwrap();
        let transcript = project.watch_paths(0, HistoryMode::Private, Some(id))[1].1.clone();
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "").unwrap();
        let agent = AgentRef { provider: "claude".into(), profile: 0, mode: "private".into(), session_id: Some(id.into()) };
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        wb.update(cx, |wb, _| wb.chrome.agents.test_cli = Some(cli));
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        let group = wb.read_with(cx, |wb, _| wb.tabs.layout.focused());
        let json = serde_json::json!({"version": 1, "terminals": [{"place": {"group": group}, "cwd": ui::local_path(&dir), "agent": agent}]});
        let moved = Moved::parse(&json.to_string()).expect("a valid arrangement");
        wb.update_in(cx, |wb, window, cx| wb.place_moved_terminals(moved, Vec::new(), window, cx));
        wait_ticking(cx, "the agent started", |_| std::fs::read_to_string(&out).is_ok_and(|s| s.contains("--resume")));
        let (term, back) = wb.read_with(cx, |wb, _| wb.agent_run_for_test()).expect("the window's agent again");
        assert_eq!(back, agent);
        wb.read_with(cx, |wb, _| {
            assert!(wb.terminals.is_empty(), "not in the panel");
            assert_eq!(wb.tabs.group(group).unwrap().terminals, [term], "in its editor group");
        });
    }
}
