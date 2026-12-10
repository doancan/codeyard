//! A saved agent whose process is gone (the terminal daemon ended, or kept it for less time than Codeyard was away) starts
//! again on its conversation at the next start: the same CLI, account and history, resumed by the Agents panel's own
//! `Start::Resume` (Claude Code by its transcript, Codex and Antigravity by an id they list), in its own place in the panel.
//! A live process is taken back instead (`reattach_agent`); an agent whose conversation is not known becomes a shell.

use super::*;
use crate::terminal_session::SavedTerminal;

/// A restart's agent on its way back: its place in the panel, and what was saved of it (for the shell that takes that place
/// if it cannot start, and to be saved again meanwhile).
#[derive(Clone)]
pub(in crate::workbench) struct Revival {
    pub(super) slot: usize,
    saved: SavedTerminal,
    /// The window's folder and connection it was found in: it starts only in them.
    workspace: Option<i64>,
    host: Arc<dyn Host>,
    /// Which revival it is (a callback finishes only its own).
    id: u64,
}

impl Workbench {
    /// A revival of `saved` in `slot`, in this window's folder and connection.
    pub(super) fn revival(&self, slot: usize, saved: SavedTerminal) -> Revival {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Revival { slot, saved, workspace: self.persist.workspace_id, host: self.remote.host.clone(), id }
    }

    /// Whether `revival` was found in the folder and connection the window has now (it is dropped otherwise: its agent was the
    /// previous folder's, and is left to whatever still runs it).
    pub(super) fn revival_here(&self, revival: &Revival) -> bool {
        Arc::ptr_eq(&revival.host, &self.remote.host) && revival.workspace == self.persist.workspace_id
    }
}

impl Workbench {
    /// The folder, project and history mode a saved agent names, if this window can run it (on this computer, its folder
    /// still there, its CLI and mode known).
    pub(super) fn saved_agent_project(&self, agent: &AgentRef, cwd: Option<&str>) -> Option<(PathBuf, Project, HistoryMode)> {
        let (provider, mode) = (Provider::from_key(&agent.provider)?, HistoryMode::from_key(&agent.mode)?);
        let (folder, data) = (PathBuf::from(cwd?), self.persist.data_dir.clone()?);
        let project = Project::new(&data, &folder, provider).ok()?;
        Some((folder, project, mode))
    }

    /// A saved agent of 0.14.0 whose arguments did not name its account or history mode: those the Agents panel had chosen for
    /// its project, which 0.14.0 started it with (the same keys, read the same way as `open_agents` does).
    pub(in crate::workbench) fn settle_legacy_agent(&self, t: &mut SavedTerminal) {
        let crate::terminal_session::Legacy::Unsettled { profile, mode } = t.legacy else { return };
        t.legacy = crate::terminal_session::Legacy::No;
        let Some(agent) = t.agent.as_mut() else { return };
        let Some((_, project, _)) = self.saved_agent_project(agent, t.cwd.as_deref()) else { return };
        let db = self.persist.state.as_ref();
        if profile {
            let count = stored_profile_count(db, project.provider);
            agent.profile = db.and_then(|db| db.get(&profile_key(&project))).and_then(|p| p.parse().ok()).filter(|p| *p < count).unwrap_or(0);
        }
        if mode && project.provider == Provider::Claude && db.and_then(|db| db.get(&format!("{}.history", project.state_key()))).as_deref() == Some("shared") {
            agent.mode = HistoryMode::Shared.key().to_owned();
        }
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

    /// The agent waiting for its sessions to be listed, and its place, so the panel's terminals are saved with it meanwhile.
    /// An agent is on its way back (its CLI listing its sessions, or its Antigravity account being made the active one): it
    /// may still end as a shell.
    pub(in crate::workbench) fn agent_revival_in_flight(&self) -> bool {
        self.chrome.agents.pending_revival.is_some() || self.chrome.agents.transferring
    }

    pub(in crate::workbench) fn pending_agent_revival(&self) -> Option<(usize, SavedTerminal)> {
        self.chrome.agents.pending_revival.as_ref().map(|r| (r.slot, SavedTerminal { token: None, ..r.saved.clone() }))
    }

    /// `saved`'s agent, whose process is gone, started again on its conversation as the window's agent, at the panel's place
    /// `slot`. Claude Code starts now; Codex and Antigravity once their CLI has listed its sessions (the other terminals do not
    /// wait for that), and if the listing fails they resume the saved id anyway (a wrong one fails in their own terminal).
    /// `false`: it cannot be (no conversation, another agent here, its CLI missing, the terminal limit), nothing was opened,
    /// and the caller starts a shell instead.
    pub(in crate::workbench) fn resume_saved_agent(&mut self, saved: &SavedTerminal, slot: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(agent) = saved.agent.clone().filter(|a| a.session_id.is_some()) else { return false };
        let state = &self.chrome.agents;
        if state.running.is_some() || state.transferring || state.pending_revival.is_some() || self.remote.host.is_remote() {
            return false;
        }
        let Some((_, project, mode)) = self.saved_agent_project(&agent, saved.cwd.as_deref()) else { return false };
        let revival = self.revival(slot, saved.clone());
        if project.provider == Provider::Claude {
            return self.resume_revival(&agent, revival, &[], window, cx);
        }
        #[cfg(test)]
        let canned = self.chrome.agents.test_listing.clone();
        #[cfg(not(test))]
        let canned: Option<Result<Vec<Session>, String>> = None;
        let profile = agent.profile;
        let listing =
            cx.background_executor().spawn(async move { canned.map(|r| r.map_err(std::io::Error::other)).unwrap_or_else(|| project.sessions(profile, mode)) });
        let id = revival.id;
        self.chrome.agents.pending_revival = Some(revival);
        cx.spawn_in(window, async move |this, cx| {
            let listed = listing.await;
            this.update_in(cx, |this, window, cx| {
                // Let go of meanwhile (the folder's terminals closed), or another's.
                let Some(revival) = this.chrome.agents.pending_revival.take_if(|r| r.id == id) else { return };
                if !this.revival_here(&revival) {
                    crate::update_restart::old_daemon::not_revived(cx);
                    return;
                }
                let id = agent.session_id.clone().unwrap_or_default();
                let listed = listed.unwrap_or_else(|_| vec![Session { id, title: String::new(), path: None }]);
                if !this.resume_revival(&agent, revival.clone(), &listed, window, cx) {
                    this.revive_lost_agent(&revival, window, cx);
                }
                this.report_panel_restored(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        true
    }

    /// Start `agent` on its conversation now (`listed`: the sessions its CLI lists, for Codex and Antigravity). `true`: it runs
    /// in its place, or its Antigravity account is being made the active one (which ends with the agent or a shell there).
    fn resume_revival(&mut self, agent: &AgentRef, revival: Revival, listed: &[Session], window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = agent.session_id.clone() else { return false };
        let state = &self.chrome.agents;
        if state.running.is_some() || state.transferring || self.remote.host.is_remote() {
            return false;
        }
        let Some((folder, project, mode)) = self.saved_agent_project(agent, revival.saved.cwd.as_deref()) else { return false };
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
        self.start_agent_as(Start::Resume(id), Some(revival), window, cx);
        let state = &self.chrome.agents;
        state.transferring || (state.running.is_some() && self.terminals.len() > before)
    }

    /// A restart's agent that could not start after all: a shell in its place, saying so, saved as a plain terminal.
    pub(super) fn revive_lost_agent(&mut self, revival: &Revival, window: &mut Window, cx: &mut Context<Self>) {
        let Some(term) = self.start_shell_for(&revival.saved, true, None, window, cx) else { return };
        if let Some(from) = self.terminals.iter().position(|t| *t == term) {
            let term = self.terminals.remove(from);
            let at = revival.slot.min(self.terminals.len());
            if at <= self.active_terminal && self.active_terminal < from {
                self.active_terminal += 1;
            }
            self.terminals.insert(at, term);
        }
        self.persist_terminals(cx);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::qa_integration_tests::wait_ticking;
    use crate::terminal_session::SavedTerminals;
    use crate::workbench::term_daemon_glue::saved_terminals_key;

    /// A script in place of the CLI: it writes the arguments it got and its account folder, then waits.
    fn recording_cli(data: &std::path::Path, out: &std::path::Path) -> PathBuf {
        let cli = data.join("fake-agent");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}'\necho \"$CODEX_HOME\" > '{0}.codex'\necho \"$CLAUDE_CONFIG_DIR\" > '{0}.env'\nexec cat\n",
            out.display()
        );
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
        wb.update_in(cx, |wb, window, cx| wb.place_moved_terminals(moved, Default::default(), window, cx));
        wait_ticking(cx, "the agent started", |_| std::fs::read_to_string(&out).is_ok_and(|s| s.contains("--resume")));
        let (term, back) = wb.read_with(cx, |wb, _| wb.agent_run_for_test()).expect("the window's agent again");
        assert_eq!(back, agent);
        wb.read_with(cx, |wb, _| {
            assert!(wb.terminals.is_empty(), "not in the panel");
            assert_eq!(wb.tabs.group(group).unwrap().terminals, [term], "in its editor group");
        });
    }

    /// A Codex agent whose session list cannot be had (a cold `codex app-server` timing out while every project restores)
    /// is resumed by its saved id all the same, in its place, and stays saved as the agent.
    #[gpui::test]
    fn a_codex_agent_is_resumed_when_its_sessions_cannot_be_listed(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-codex-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-codex");
        let out = home.join("agent-args");
        let cli = recording_cli(&home, &out);
        let agent = AgentRef { provider: "codex".into(), profile: 0, mode: "private".into(), session_id: Some("019a-77aa".into()) };
        let cwd = ui::local_path(&dir);
        let saved_agent = SavedTerminal { cwd: Some(cwd.clone()), agent: Some(agent.clone()), ..Default::default() };
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        wb.update(cx, |wb, _| {
            wb.chrome.agents.test_cli = Some(cli);
            wb.chrome.agents.test_listing = Some(Err("Codex did not answer in time".into()));
        });
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        restore(&wb, cx, vec![shell(&cwd, "one"), saved_agent, shell(&cwd, "two")]);
        wait_ticking(cx, "the agent started", |_| std::fs::read_to_string(&out).is_ok_and(|s| s.lines().any(|l| l == "019a-77aa")));
        let args = std::fs::read_to_string(&out).unwrap();
        let lines: Vec<_> = args.lines().collect();
        let at = lines.iter().position(|l| *l == "resume").expect(&args);
        assert_eq!(lines[at + 1], "019a-77aa", "{args}");
        let (term, back) = wb.read_with(cx, |wb, _| wb.agent_run_for_test()).expect("the window's agent again");
        assert_eq!(back, agent);
        assert_eq!(wb.read_with(cx, |wb, _| wb.terminals.len()), 3);
        assert_eq!(wb.read_with(cx, |wb, _| wb.terminals[1].clone()), term, "in its own place");
        let json = wb.read_with(cx, |wb, _| wb.persist.state.as_ref().unwrap().get(&saved_terminals_key(wb.persist.workspace_id.unwrap())).unwrap());
        assert_eq!(SavedTerminals::parse(&json, 0).unwrap().terminals[1].agent.as_ref(), Some(&agent), "{json}");
    }

    /// While the sessions are being listed, the shells are back and the agent is saved in its place.
    #[gpui::test]
    fn the_other_terminals_do_not_wait_for_an_agents_session_list(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-wait-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-wait");
        let agent = AgentRef { provider: "codex".into(), profile: 0, mode: "private".into(), session_id: Some("019a-88bb".into()) };
        let cwd = ui::local_path(&dir);
        let saved_agent = SavedTerminal { cwd: Some(cwd.clone()), agent: Some(agent.clone()), ..Default::default() };
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        wb.update(cx, |wb, _| wb.chrome.agents.test_listing = Some(Ok(Vec::new())));
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        // Taken over by hand: the listing is still out when the shells are already there.
        wb.update_in(cx, |wb, window, cx| {
            let t = &saved_agent;
            assert!(wb.resume_saved_agent(t, 1, window, cx), "on its way");
            wb.start_shell_for(&shell(&cwd, "one"), true, None, window, cx);
            wb.persist_terminals(cx);
        });
        let json = wb.read_with(cx, |wb, _| wb.persist.state.as_ref().unwrap().get(&saved_terminals_key(wb.persist.workspace_id.unwrap())).unwrap());
        let saved = SavedTerminals::parse(&json, 0).unwrap();
        assert_eq!(saved.terminals.len(), 2, "{json}");
        assert_eq!(saved.terminals[1].agent.as_ref(), Some(&agent), "saved meanwhile: {json}");
        // Not listed: a shell in its place, saying so.
        wait_ticking(cx, "the shell in its place", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 2));
        let shown = wb.read_with(cx, |wb, cx| wb.terminals[1].read(cx).scrollback_text());
        assert!(shown.contains("could not be resumed"), "{shown}");
    }

    /// An Antigravity account that cannot be made the active one leaves a shell in the agent's place that says so, and the
    /// next agent started by hand opens as usual (last, in front), not in that old place.
    #[gpui::test]
    fn a_failed_account_switch_leaves_a_shell_in_the_agents_place(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-agy-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-agy");
        let cli = recording_cli(&home, &home.join("agent-args"));
        let cwd = ui::local_path(&dir);
        let agent = AgentRef { provider: "antigravity".into(), profile: 1, mode: "private".into(), session_id: Some("c0ffee".into()) };
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        wb.update_in(cx, |wb, window, cx| {
            for title in ["one", "two"] {
                wb.start_shell_for(&shell(&cwd, title), true, None, window, cx);
            }
            wb.chrome.agents.provider = Provider::Antigravity;
            wb.chrome.agents.transferring = true;
            let revival = wb.revival(1, SavedTerminal { cwd: Some(cwd.clone()), agent: Some(agent.clone()), ..Default::default() });
            wb.antigravity_ready(Err(std::io::Error::other("The selected Antigravity account is missing from Keychain")), Some(revival), window, cx);
            assert!(!wb.chrome.agents.transferring);
        });
        wait_ticking(cx, "the shell in its place", |cx| {
            wb.read_with(cx, |wb, cx| wb.terminals.len() == 3 && wb.terminals[1].read(cx).scrollback_text().contains("could not be resumed"))
        });
        let json = wb.read_with(cx, |wb, _| wb.persist.state.as_ref().unwrap().get(&saved_terminals_key(wb.persist.workspace_id.unwrap())).unwrap());
        assert!(SavedTerminals::parse(&json, 0).unwrap().terminals.iter().all(|t| t.agent.is_none()), "{json}");
        wb.update_in(cx, |wb, window, cx| {
            wb.chrome.agents.provider = Provider::Claude;
            wb.chrome.agents.project = Some(Project::new(&home, &dir, Provider::Claude).unwrap());
            wb.launch_test_agent(cli, window, cx);
            let term = wb.agent_terminal().expect("it runs");
            assert_eq!(wb.terminals.last(), Some(&term), "last, not in the old place");
            assert_eq!(wb.active_terminal, 3);
            assert!(wb.chrome.panel_open);
        });
    }

    /// The Agents panel's terminal as 0.14.0 saved it: the CLI as its program, the account's settings and the conversation
    /// among its arguments, no `agent` (`v0.14.0:crates/app/src/workbench_agent_panel.rs`, `launch_agent`).
    fn saved_0_14(cwd: &str, cli: &str, args: Vec<String>) -> SavedTerminal {
        SavedTerminal { cwd: Some(cwd.into()), shell: Some(format!("/opt/homebrew/bin/{cli}")), args: Some(args), ..Default::default() }
    }

    fn saved_json(wb: &Entity<Workbench>, cx: &mut gpui::VisualTestContext) -> String {
        wb.read_with(cx, |wb, _| wb.persist.state.as_ref().unwrap().get(&saved_terminals_key(wb.persist.workspace_id.unwrap())).unwrap())
    }

    /// After the update from 0.14.0, its Claude Code tab (private history of the second account) resumes its conversation on that
    /// account, as the window's agent, and is saved as the agent from then on, never as the CLI with its arguments.
    #[gpui::test]
    fn a_claude_tab_saved_by_0_14_resumes_on_its_account(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-014-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-014");
        let out = home.join("agent-args");
        let cli = recording_cli(&home, &out);
        let id = "6b0c2a3e-1111-4222-8333-944455556666";
        let project = Project::new(&home, &dir, Provider::Claude).unwrap();
        let transcript = project.watch_paths(1, HistoryMode::Private, Some(id))[1].1.clone();
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "").unwrap();
        let cwd = ui::local_path(&dir);
        let args = vec!["--settings".into(), project.settings(1, HistoryMode::Private).to_string(), "--session-id".into(), id.into()];
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        wb.update(cx, |wb, _| wb.chrome.agents.test_cli = Some(cli));
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        restore(&wb, cx, vec![shell(&cwd, "one"), saved_0_14(&cwd, "claude", args)]);
        wait_ticking(cx, "the agent started", |_| std::fs::read_to_string(format!("{}.env", out.display())).is_ok_and(|s| s.ends_with('\n')));
        let (term, back) = wb.read_with(cx, |wb, _| wb.agent_run_for_test()).expect("the window's agent");
        assert_eq!(back, AgentRef { provider: "claude".into(), profile: 1, mode: "private".into(), session_id: Some(id.into()) });
        assert_eq!(wb.read_with(cx, |wb, _| wb.terminals[1].clone()), term, "in its own place");
        let env = std::fs::read_to_string(format!("{}.env", out.display())).unwrap();
        assert_eq!(env.trim(), project.profile(1).canonicalize().unwrap().to_string_lossy(), "the second account's folder");
        let args = std::fs::read_to_string(&out).unwrap();
        assert!(args.lines().any(|l| l == "--resume"), "its conversation: {args}");
        let json = saved_json(&wb, cx);
        assert!(!json.contains("--settings") && !json.contains("--session-id") && !json.contains("homebrew"), "{json}");
        assert_eq!(SavedTerminals::parse(&json, 0).unwrap().terminals[1].agent, Some(back), "{json}");
    }

    /// A Codex tab of 0.14.0 that resumed a conversation (`resume <id>`) resumes it again, on the account the panel had chosen
    /// for the project (0.14.0 kept Codex's account only in its environment).
    #[gpui::test]
    fn a_codex_tab_saved_by_0_14_resumes_its_conversation(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-014-codex-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-014-codex");
        let out = home.join("agent-args");
        let cli = recording_cli(&home, &out);
        let project = Project::new(&home, &dir, Provider::Codex).unwrap();
        let cwd = ui::local_path(&dir);
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        wb.update(cx, |wb, _| {
            let db = wb.persist.state.as_ref().unwrap();
            db.set(&profile_count_key(Provider::Codex), "3").unwrap();
            db.set(&profile_key(&project), "2").unwrap();
            wb.chrome.agents.test_cli = Some(cli);
            wb.chrome.agents.test_listing = Some(Ok(vec![Session { id: "019a-77aa".into(), title: String::new(), path: None }]));
        });
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        let args = vec!["--no-daemon".into(), "resume".into(), "019a-77aa".into()];
        restore(&wb, cx, vec![saved_0_14(&cwd, "codex", args), shell(&cwd, "two")]);
        wait_ticking(cx, "the agent started", |_| std::fs::read_to_string(&out).is_ok_and(|s| s.lines().any(|l| l == "019a-77aa")));
        let (_, back) = wb.read_with(cx, |wb, _| wb.agent_run_for_test()).expect("the window's agent");
        assert_eq!(back, AgentRef { provider: "codex".into(), profile: 2, mode: "private".into(), session_id: Some("019a-77aa".into()) });
        wait_ticking(cx, "its environment written", |_| std::fs::read_to_string(format!("{}.codex", out.display())).is_ok_and(|s| s.ends_with('\n')));
        let home_env = std::fs::read_to_string(format!("{}.codex", out.display())).unwrap();
        assert_eq!(home_env.trim(), ui::local_path(&project.profile(2).canonicalize().unwrap()), "CODEX_HOME is the third account's");
        let json = saved_json(&wb, cx);
        assert!(!json.contains("--no-daemon") && !json.contains("homebrew"), "{json}");
    }

    /// A 0.14.0 agent tab whose conversation cannot be told (a Codex agent that started a new one, a sign-in) becomes a shell in its
    /// folder that says so; the CLI is not started, and the shell is saved as a plain one.
    #[gpui::test]
    fn an_agent_tab_saved_by_0_14_without_a_conversation_becomes_a_shell(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-014-lost-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-014-lost");
        let out = home.join("agent-args");
        let cli = recording_cli(&home, &out);
        let cwd = ui::local_path(&dir);
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        wb.update(cx, |wb, _| wb.chrome.agents.test_cli = Some(cli));
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        let lost = [saved_0_14(&cwd, "codex", vec!["--no-daemon".into()]), saved_0_14(&cwd, "claude", vec!["auth".into(), "login".into()])];
        restore(&wb, cx, lost.into_iter().chain([shell(&cwd, "after")]).collect());
        wait_ticking(cx, "the terminals restored", |cx| {
            wb.read_with(cx, |wb, cx| wb.terminals.len() == 3 && wb.terminals.iter().all(|t| t.read(cx).pty_handle().is_some()))
        });
        let said = super::super::term_daemon_glue::lost_conversation_notice();
        for ix in 0..2 {
            let shown = wb.read_with(cx, |wb, cx| wb.terminals[ix].read(cx).scrollback_text());
            assert!(shown.contains(&said), "terminal {ix}: {shown}");
        }
        assert!(wb.read_with(cx, |wb, cx| !wb.terminals[2].read(cx).scrollback_text().contains(&said)));
        assert!(wb.read_with(cx, |wb, _| wb.agent_run_for_test().is_none()));
        assert!(!out.exists(), "the CLI was not started");
        let json = saved_json(&wb, cx);
        assert!(!json.contains("--no-daemon") && !json.contains("login") && !json.contains("homebrew"), "{json}");
        assert!(SavedTerminals::parse(&json, 0).unwrap().terminals.iter().all(|t| t.agent.is_none() && t.shell.is_none()), "{json}");
    }

    /// A terminal profile of the user's own that runs a CLI (no Agents panel arguments) comes back as that program, with no
    /// notice, and is saved as it was.
    #[gpui::test]
    fn a_profile_terminal_that_runs_a_cli_comes_back_as_it_was(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-profile-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-profile");
        let cwd = ui::local_path(&dir);
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        restore_on(cx);
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        restore(&wb, cx, vec![saved_0_14(&cwd, "claude", Vec::new())]);
        wait_ticking(cx, "the terminal restored", |cx| wb.read_with(cx, |wb, _| wb.terminals.len() == 1));
        let said = super::super::term_daemon_glue::lost_conversation_notice();
        assert!(wb.read_with(cx, |wb, cx| !wb.terminals[0].read(cx).scrollback_text().contains(&said)), "no notice");
        wb.update(cx, |wb, cx| wb.persist_terminals(cx));
        let saved = SavedTerminals::parse(&saved_json(&wb, cx), 0).unwrap();
        assert_eq!(saved.terminals[0].shell.as_deref(), Some("/opt/homebrew/bin/claude"), "saved as it was");
        assert_eq!(saved.terminals[0].agent, None);
    }

    /// A Codex agent waits for its session list; meanwhile the window leaves the folder (another folder, another connection). When
    /// the list arrives the agent is not started, nor a shell in its place: they were the previous folder's.
    #[gpui::test]
    fn a_pending_revival_does_not_follow_the_window_to_another_folder(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-leave-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-leave");
        let out = home.join("agent-args");
        let cli = recording_cli(&home, &out);
        let agent = AgentRef { provider: "codex".into(), profile: 0, mode: "private".into(), session_id: Some("019a-99cc".into()) };
        let cwd = ui::local_path(&dir);
        let saved_agent = SavedTerminal { cwd: Some(cwd.clone()), agent: Some(agent), ..Default::default() };
        let listed = Ok(vec![Session { id: "019a-99cc".into(), title: String::new(), path: None }]);
        for leave in ["close all terminals", "another workspace"] {
            let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
            restore_on(cx);
            wb.update(cx, |wb, _| {
                wb.chrome.agents.test_cli = Some(cli.clone());
                wb.chrome.agents.test_listing = Some(listed.clone());
            });
            crate::qa_workbench_tests::open(&wb, &dir, cx);
            wb.update_in(cx, |wb, window, cx| {
                assert!(wb.resume_saved_agent(&saved_agent, 0, window, cx), "on its way");
                if leave == "close all terminals" {
                    wb.close_all_terminals(cx);
                    assert!(wb.pending_agent_revival().is_none(), "let go with the folder's terminals");
                } else {
                    wb.persist.workspace_id = wb.persist.workspace_id.map(|ws| ws + 1000);
                }
            });
            for _ in 0..10 {
                cx.run_until_parked();
                cx.executor().advance_clock(std::time::Duration::from_millis(300));
            }
            wb.read_with(cx, |wb, _| {
                assert!(wb.agent_run_for_test().is_none(), "{leave}: the agent did not start here");
                assert!(wb.terminals.is_empty(), "{leave}: nor a shell in its place");
                assert!(wb.pending_agent_revival().is_none(), "{leave}");
            });
            assert!(!out.exists(), "{leave}: the CLI was not started");
        }
    }

    /// An Antigravity account made the active one for a restart's agent after the window left that folder: neither the agent nor
    /// a shell in its place opens here.
    #[gpui::test]
    fn an_antigravity_revival_does_not_follow_the_window_to_another_folder(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-revive-agy-leave-home");
        let dir = crate::qa_workbench_tests::project("agent-revive-agy-leave");
        let out = home.join("agent-args");
        let cli = recording_cli(&home, &out);
        let agent = AgentRef { provider: "antigravity".into(), profile: 0, mode: "private".into(), session_id: Some("c0ffee".into()) };
        let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
        crate::qa_workbench_tests::open(&wb, &dir, cx);
        wb.update_in(cx, |wb, window, cx| {
            let project = Project::new(&home, &dir, Provider::Antigravity).unwrap();
            let revival = wb.revival(0, SavedTerminal { cwd: Some(ui::local_path(&dir)), agent: Some(agent), ..Default::default() });
            wb.chrome.agents.provider = Provider::Antigravity;
            wb.chrome.agents.project = Some(project.clone());
            wb.chrome.agents.transferring = true;
            wb.persist.workspace_id = wb.persist.workspace_id.map(|ws| ws + 1000);
            let lock = project.lock().unwrap();
            let launch = AgentLaunch { project, executable: cli, lock, start: Start::New, antigravity: None, revival: Some(revival.clone()) };
            for result in [Ok(launch), Err(std::io::Error::other("no account"))] {
                wb.chrome.agents.transferring = true;
                wb.antigravity_ready(result, Some(revival.clone()), window, cx);
                assert!(wb.chrome.agents.running.is_none(), "the agent did not start here");
                assert!(wb.terminals.is_empty(), "nor a shell in its place");
            }
        });
        cx.run_until_parked();
        assert!(!out.exists(), "the CLI was not started");
    }

    /// An agent's ended terminal lets the agent start again at the terminal limit only while it is open: once closed (before or
    /// after the agent ended), a new agent counts like any terminal.
    #[gpui::test]
    fn a_closed_agent_terminal_does_not_let_the_limit_be_passed(cx: &mut gpui::TestAppContext) {
        let home = crate::qa_workbench_tests::fresh("agent-limit-closed-home");
        let dir = crate::qa_workbench_tests::project("agent-limit-closed");
        let cli = home.join("fake-agent");
        std::fs::write(&cli, "#!/bin/sh\nexec cat\n").unwrap();
        std::fs::set_permissions(&cli, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        for closed_while_running in [false, true] {
            let (wb, cx) = crate::qa_workbench_tests::setup_persistent(cx, &home);
            crate::qa_workbench_tests::open(&wb, &dir, cx);
            wb.update_in(cx, |wb, window, cx| {
                wb.open_agents(cx);
                wb.launch_test_agent(cli.clone(), window, cx);
            });
            wait_ticking(cx, "the agent runs", |cx| wb.read_with(cx, |wb, cx| wb.agent_terminal().is_some_and(|t| t.read(cx).pty_handle().is_some())));
            let at = wb.read_with(cx, |wb, _| wb.terminals.iter().position(|t| Some(t) == wb.agent_terminal().as_ref()).unwrap());
            if closed_while_running {
                wb.update_in(cx, |wb, window, cx| wb.close_terminal(at, window, cx));
            } else {
                wb.update(cx, |wb, cx| wb.agent_terminal().unwrap().read(cx).kill());
            }
            wait_ticking(cx, "the agent ended", |cx| wb.read_with(cx, |wb, _| wb.chrome.agents.running.is_none()));
            if !closed_while_running {
                wb.update_in(cx, |wb, window, cx| wb.close_terminal(at, window, cx));
            }
            wb.update_in(cx, |wb, window, cx| {
                // Output-only terminals fill the limit without starting processes.
                while wb.terminals.len() < crate::terminal_session::MAX_TERMINALS {
                    let host = wb.remote.host.clone();
                    let term = cx.new(|cx| crate::terminal::TerminalView::output_only(host, "output".into(), cx));
                    wb.terminals.push(term);
                }
                wb.launch_test_agent(cli.clone(), window, cx);
                assert!(wb.chrome.agents.running.is_none(), "closed while running: {closed_while_running}");
                assert_eq!(wb.terminals.len(), crate::terminal_session::MAX_TERMINALS);
            });
        }
    }
}
