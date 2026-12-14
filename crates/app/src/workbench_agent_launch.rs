//! The agents in the terminal: Claude Code, Codex and Antigravity start from the New Terminal menu (on the account chosen for
//! the project) and their sessions come back from *Agents: Resume Session…*; each runs in a terminal of the panel like any
//! other, so there is no separate place to look for it.

use super::*;

/// How long a menu choice waits for the project's sessions to be read before it starts the agent anyway.
const LOAD_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

impl Workbench {
    /// The agent rows of the New Terminal menu: a new session per installed agent, resuming one, and the account.
    pub(in crate::workbench) fn agent_menu_entries(&mut self, cx: &mut Context<Self>) -> (Vec<MenuItem>, Vec<MenuCmd>) {
        if self.remote.host.is_remote() || self.active_root(cx).is_none() {
            return (Vec::new(), Vec::new());
        }
        self.detect_agent_clis(cx);
        // The account shown next to the agent is the project's: read it now if the agents were not used yet in this window.
        let state = &self.chrome.agents;
        if state.running.is_none() && !state.transferring && (state.project.is_none() || state.requested_folder != self.agent_folder(cx)) {
            self.load_agent_project(cx);
        }
        let state = &self.chrome.agents;
        let installed: Vec<Provider> = state.installed.clone().unwrap_or_default();
        let busy = state.running.is_some() || state.transferring;
        let mut items = Vec::new();
        let mut commands = Vec::new();
        for provider in installed {
            let account = (provider == state.provider && provider.uses_local_profiles() && state.project.is_some()).then(|| profile_label(state.profile));
            items.push(MenuItem::new(&tf("New {} Session", &[&provider.label()])).enabled(!busy).shortcut(account));
            commands.push(MenuCmd::AgentNew(provider));
        }
        if items.is_empty() {
            return (items, commands);
        }
        items.push(MenuItem::new(t("Resume Agent Session…")).enabled(!busy));
        commands.push(MenuCmd::AgentResume);
        if state.provider.uses_local_profiles() && state.project.is_some() {
            items.push(MenuItem::new(&tf("Agent Account: {}…", &[&profile_label(state.profile)])));
            commands.push(MenuCmd::AgentAccounts);
        }
        (items, commands)
    }

    /// The agent's project, account and sessions for `provider`, then `then` once its sessions are read (or after a while).
    fn with_agent_ready(
        &mut self,
        provider: Provider,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let state = &self.chrome.agents;
        if state.running.is_some() || state.transferring {
            return self.show_running_agent(window, cx);
        }
        if state.provider != provider {
            self.select_agent_provider(provider, cx);
        } else if state.project.is_none() || state.requested_folder != self.agent_folder(cx) {
            self.load_agent_project(cx);
        }
        let started = std::time::Instant::now();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let loading = this.update(cx, |this, _| this.chrome.agents.loading).unwrap_or(false);
                if !loading || started.elapsed() > LOAD_WAIT {
                    break;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(40)).await;
            }
            this.update_in(cx, |this, window, cx| then(this, window, cx)).ok();
        })
        .detach();
    }

    /// The running agent's terminal, in front, and why another one does not start.
    fn show_running_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.agent_terminal().and_then(|term| self.terminals.iter().position(|t| *t == term)) {
            self.chrome.panel_open = true;
            self.chrome.bottom = Bottom::Terminal;
            self.select_terminal(ix, window, cx);
        }
        let provider = self.chrome.agents.provider.label();
        self.notify(NoticeSource::Terminal, Notice::Info(tf("{} already runs in this project; it is among the terminal tabs.", &[&provider]).into()));
        cx.notify();
    }

    /// "New Claude Code Session" (and the others) of the New Terminal menu.
    pub(in crate::workbench) fn new_agent_session(&mut self, provider: Provider, window: &mut Window, cx: &mut Context<Self>) {
        self.with_agent_ready(provider, window, cx, |this, window, cx| {
            if this.chrome.agents.project.is_none() {
                let why = this.chrome.agents.message.clone().unwrap_or_else(|| t("Open a folder of this computer first.").to_owned());
                this.notify(NoticeSource::Terminal, Notice::Info(why.into()));
                return cx.notify();
            }
            this.start_agent(Start::New, window, cx);
        });
    }

    /// "Agents: New Session": the agent last used in this project (Claude Code at first).
    pub(in crate::workbench) fn new_agent_session_action(&mut self, _: &NewAgentSession, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.chrome.agents.provider;
        self.new_agent_session(provider, window, cx);
    }

    /// "Agents: Resume Session…": the sessions of this project on its account, pinned ones first, to continue in a terminal.
    pub(in crate::workbench) fn resume_agent_session(&mut self, _: &ResumeAgentSession, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.chrome.agents.provider;
        self.with_agent_ready(provider, window, cx, |this, window, cx| {
            let state = &this.chrome.agents;
            let pins = &state.library.pins;
            let mut sessions: Vec<(String, String, bool)> = state.sessions.iter().map(|s| (s.id.clone(), s.title.clone(), pins.contains(&s.id))).collect();
            // Pinned first; otherwise the order the store gives (newest first).
            sessions.sort_by_key(|(_, _, pinned)| !pinned);
            let recoverable: Vec<(String, String)> = state.recoverable.iter().map(|s| (s.id.clone(), s.title.clone())).collect();
            if sessions.is_empty() && recoverable.is_empty() {
                let why = state.message.clone().unwrap_or_else(|| tf("No {} session in this project yet.", &[&state.provider.label()]));
                this.notify(NoticeSource::Terminal, Notice::Info(why.into()));
                return cx.notify();
            }
            let scope = if state.provider.uses_local_profiles() { profile_label(state.profile) } else { t("System account").to_owned() };
            let mut items: Vec<PickItem> = Vec::new();
            let mut starts: Vec<AgentPick> = Vec::new();
            for (id, title, pinned) in sessions {
                let detail = if pinned { format!("{} · {scope}", t("Pinned")) } else { scope.clone() };
                items.push(PickItem { label: title.into(), detail: Some(detail.into()), keys: None });
                starts.push(AgentPick::Resume(id));
            }
            for (id, title) in recoverable {
                items.push(PickItem { label: title.into(), detail: Some(t("Recoverable session").into()), keys: None });
                starts.push(AgentPick::Recover(id));
            }
            if this.overlay.is_some() {
                this.close_overlay(window, cx);
            }
            let heading = tf("Resume a {} session", &[&this.chrome.agents.provider.label()]);
            let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], &heading, "", None, cx));
            this.show_overlay(picker, OverlayKind::AgentSession(starts), window, cx);
        });
    }

    /// A row of *Resume Session…* was chosen.
    pub(in crate::workbench) fn start_picked_agent_session(&mut self, pick: AgentPick, window: &mut Window, cx: &mut Context<Self>) {
        let start = match pick {
            AgentPick::Resume(id) => Start::Resume(id),
            // Into shared history it asks first: other accounts will see the conversation.
            AgentPick::Recover(id) => return self.recover_agent_session(id, window, cx),
        };
        self.start_agent(start, window, cx);
    }

    /// "Agents: Session Actions…": a session, then what to do with it (pin it, copy its recent messages, continue it with another
    /// agent or account).
    pub(in crate::workbench) fn agent_session_actions(&mut self, _: &AgentSessionActions, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.chrome.agents.provider;
        self.with_agent_ready(provider, window, cx, |this, window, cx| {
            let state = &this.chrome.agents;
            if state.sessions.is_empty() {
                let why = tf("No {} session in this project yet.", &[&state.provider.label()]);
                this.notify(NoticeSource::Terminal, Notice::Info(why.into()));
                return cx.notify();
            }
            let pins = &state.library.pins;
            let items: Vec<PickItem> = state
                .sessions
                .iter()
                .map(|s| PickItem { label: s.title.clone().into(), detail: pins.contains(&s.id).then(|| t("Pinned").into()), keys: None })
                .collect();
            let ids = state.sessions.iter().map(|s| s.id.clone()).collect();
            if this.overlay.is_some() {
                this.close_overlay(window, cx);
            }
            let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], t("Choose a session"), "", None, cx));
            this.show_overlay(picker, OverlayKind::AgentSessionMenu(ids), window, cx);
        });
    }

    /// "Agents: Choose Session History…": each account's own sessions, or one history shared by the accounts (Claude Code).
    pub(in crate::workbench) fn choose_agent_history(&mut self, _: &ChooseAgentHistory, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.chrome.agents.provider;
        self.with_agent_ready(provider, window, cx, |this, window, cx| this.open_agent_menu(HISTORY_BUTTON, window, cx));
    }

    /// "Agent Account: …" of the New Terminal menu: the accounts, with sign-in and adding one.
    pub(in crate::workbench) fn open_agent_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_agent_menu(PROFILE_BUTTON, window, cx);
    }
}

/// What a row of *Agents: Resume Session…* starts.
#[derive(Clone, Debug)]
pub(in crate::workbench) enum AgentPick {
    Resume(String),
    Recover(String),
}
