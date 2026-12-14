//! Native agent terminals and account preferences in the Agents panel.

use std::collections::HashSet;
use std::fs::File;
use std::path::PathBuf;

#[path = "workbench_agent_launch.rs"]
mod launch;
#[path = "workbench_agent_library.rs"]
mod library;
#[path = "workbench_agent_revive.rs"]
mod revive;
#[path = "workbench_agent_usage.rs"]
mod usage;
pub(super) use launch::AgentPick;

use super::antigravity_accounts::{Accounts, Login};
use super::claude_store::{HistoryMode, Project, Provider, Session, new_session_id};
use super::*;
use crate::{
    i18n::{t, tf},
    menu::MenuItem,
    terminal::Launch,
    terminal_session::AgentRef,
};

const PROFILE_BUTTON: &str = "agent-account-picker";
const HISTORY_BUTTON: &str = "agent-history-mode";
const PROVIDER_BUTTON: &str = "agent-provider";
const MAX_PROFILES: u32 = 64;

#[derive(Default)]
pub(super) struct AgentPanel {
    requested_folder: Option<PathBuf>,
    chosen_folder: Option<PathBuf>,
    /// Workspace root that was active when the project was picked; the pick ends when the window moves to another root.
    chosen_root: Option<String>,
    project: Option<Project>,
    provider: Provider,
    profile: u32,
    profile_count: u32,
    mode: HistoryMode,
    sessions: Vec<Session>,
    recoverable: Vec<Session>,
    selected: Option<String>,
    scan: u64,
    loading: bool,
    rescan_pending: bool,
    installed: Option<Vec<Provider>>,
    checking_cli: bool,
    terminal: Option<Entity<TerminalView>>,
    running: Option<Running>,
    stopping: bool,
    switch_to: Option<u32>,
    message: Option<String>,
    library: library::Library,
    usage: usage::UsageCache,
    transferring: bool,
    handoff: Option<library::Handoff>,
    /// The terminal of the agent that ended last: an agent started again (an account switch, a handoff) takes its place in
    /// the terminal limit while it is still open (`apply_agent_profile` lets go of `terminal`, not of this).
    ended: Option<gpui::WeakEntity<TerminalView>>,
    /// A restart's Codex or Antigravity agent waiting for its CLI's list of sessions before it is resumed (saved meanwhile).
    pending_revival: Option<revive::Revival>,
    /// The sessions listed in place of the CLI's answer (tests).
    #[cfg(test)]
    test_listing: Option<Result<Vec<Session>, String>>,
    /// Started in place of the installed CLI (tests).
    #[cfg(test)]
    test_cli: Option<PathBuf>,
}

/// The account a project's agent session runs on (the project rail reads its limits).
pub(super) struct AgentSummary {
    pub(super) provider: Provider,
    pub(super) profile: u32,
}

struct Running {
    _lock: File,
    _observer: Subscription,
    _history: Option<gpui::Task<()>>,
    conversation: bool,
    known_sessions: NewSession,
    antigravity: Option<AntigravityRun>,
}

/// How a Codex or Antigravity agent's conversation is found (Claude's id is known when it starts).
enum NewSession {
    /// Not looked for: known, or no longer to be told apart.
    Off,
    /// The next list of sessions holds only ones the agent did not start (an agent taken back after a restart).
    Seed,
    /// The sessions there were when the agent started.
    Known(HashSet<String>),
}

enum AntigravityRun {
    Session(Accounts, u32),
    Login(Login),
}

struct AgentLaunch {
    project: Project,
    executable: PathBuf,
    lock: File,
    start: Start,
    antigravity: Option<AntigravityRun>,
    /// A restart's agent: its saved place in the panel, and the shell to open there if it cannot start.
    revival: Option<revive::Revival>,
}

enum Start {
    SignIn,
    AddAccount,
    New,
    Resume(String),
    Recover(String),
}

pub(super) fn profile_label(profile: u32) -> String {
    match profile {
        0 => t("Personal").to_owned(),
        1 => t("Work").to_owned(),
        _ => tf("Account {}", &[&(profile + 1)]),
    }
}

/// An agent terminal's name: the CLI and its account.
fn agent_title(provider: Provider, profile: u32) -> String {
    if provider.uses_local_profiles() { format!("{} · {}", provider.label(), profile_label(profile)) } else { provider.label().to_owned() }
}

fn mode_label(mode: HistoryMode) -> &'static str {
    match mode {
        HistoryMode::Private => t("Private sessions"),
        HistoryMode::Shared => t("Shared sessions"),
    }
}

fn profile_key(project: &Project) -> String {
    if project.provider == Provider::Antigravity { "agents.antigravity.profile".into() } else { format!("{}.profile", project.state_key()) }
}

fn profile_count_key(provider: Provider) -> String {
    format!("agents.{}.accounts", provider.key())
}

/// The conversation a Codex or Antigravity agent started, once the CLI lists it: the one session that appeared since the
/// agent started (`watch`, the sessions then) becomes `selected` and `true` is returned. With more than one new session
/// (another of this account and folder started too) which is the agent's cannot be told: none is taken and the search ends,
/// so a restart never resumes another agent's conversation.
fn started_session(watch: &mut NewSession, selected: &mut Option<String>, sessions: &[Session]) -> bool {
    let after: Vec<String> = sessions.iter().map(|session| session.id.clone()).collect();
    let before = match watch {
        NewSession::Off => return false,
        NewSession::Seed => {
            *watch = NewSession::Known(after.into_iter().collect());
            return false;
        }
        NewSession::Known(before) => before,
    };
    let new = after.iter().filter(|id| !before.contains(*id)).count();
    let before: Vec<String> = before.iter().cloned().collect();
    match crate::terminal_session::agent_ref::new_session_id(&before, &after) {
        Some(id) => {
            *selected = Some(id);
            *watch = NewSession::Off;
            true
        }
        None => {
            if new > 1 {
                *watch = NewSession::Off;
            }
            false
        }
    }
}

/// How many accounts `provider` has (saved when one is added).
fn stored_profile_count(db: Option<&State>, provider: Provider) -> u32 {
    if !provider.uses_local_profiles() {
        return 1;
    }
    let default = if provider == Provider::Antigravity { 1 } else { 2 };
    db.and_then(|db| db.get(&profile_count_key(provider))).and_then(|n| n.parse().ok()).unwrap_or(default).clamp(default, MAX_PROFILES)
}

impl Workbench {
    /// Check local executable paths without starting any agent processes.
    pub(super) fn detect_agent_clis(&mut self, cx: &mut Context<Self>) {
        if self.chrome.agents.checking_cli {
            return;
        }
        self.chrome.agents.checking_cli = true;
        let scan = cx.background_executor().spawn(async move { Provider::ALL.into_iter().filter(|provider| provider.executable().is_some()).collect() });
        cx.spawn(async move |this, cx| {
            let installed = scan.await;
            this.update(cx, |this, cx| {
                let state = &mut this.chrome.agents;
                state.checking_cli = false;
                if state.installed.as_ref() != Some(&installed) {
                    state.installed = Some(installed);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Get the agents ready for this window's folder (the New Terminal menu and *Agents:* commands start them) and show the
    /// terminals, where an agent runs.
    #[cfg(test)]
    pub(super) fn open_agents(&mut self, cx: &mut Context<Self>) {
        self.chrome.bottom = Bottom::Terminal;
        self.chrome.panel_open = true;
        self.detect_agent_clis(cx);
        if self.chrome.agents.running.is_none() && !self.chrome.agents.transferring {
            self.load_agent_project(cx);
        }
        cx.notify();
    }

    fn agent_folder(&self, cx: &App) -> Option<PathBuf> {
        if self.remote.host.is_remote() {
            return None;
        }
        let state = &self.chrome.agents;
        let stale = state.chosen_root.is_some() && state.chosen_root != self.active_root(cx);
        state.chosen_folder.clone().filter(|_| !stale).or_else(|| self.active_root(cx).map(PathBuf::from))
    }

    pub(super) fn sync_agent_project(&mut self, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if state.chosen_root.is_some() && state.chosen_root != self.active_root(cx) && state.running.is_none() && !state.transferring {
            let state = &mut self.chrome.agents;
            state.chosen_folder = None;
            state.chosen_root = None;
        }
        // Once the agents were used in this window, they follow its folder.
        if self.chrome.agents.project.is_some()
            && self.chrome.agents.running.is_none()
            && !self.chrome.agents.transferring
            && self.chrome.agents.requested_folder != self.agent_folder(cx)
        {
            self.load_agent_project(cx);
        }
    }

    pub(super) fn agent_terminal(&self) -> Option<Entity<TerminalView>> {
        self.chrome.agents.terminal.clone()
    }

    /// The agent session of this window's project, when one has a terminal (the project rail reads its account's limits).
    pub(super) fn agent_summary(&self) -> Option<AgentSummary> {
        let state = &self.chrome.agents;
        state.terminal.as_ref()?;
        state.project.as_ref()?;
        Some(AgentSummary { provider: state.provider, profile: state.profile })
    }

    pub(super) fn select_agent_provider(&mut self, provider: Provider, cx: &mut Context<Self>) {
        if self.chrome.agents.running.is_some() || self.chrome.agents.transferring || self.chrome.agents.provider == provider {
            return;
        }
        self.chrome.agents.provider = provider;
        self.load_agent_project(cx);
    }

    fn load_agent_project(&mut self, cx: &mut Context<Self>) {
        let folder = self.agent_folder(cx);
        self.chrome.agents.requested_folder.clone_from(&folder);
        let Some(data) = self.persist.data_dir.as_deref() else {
            let state = &mut self.chrome.agents;
            state.scan = state.scan.wrapping_add(1);
            state.loading = false;
            state.project = None;
            state.sessions.clear();
            state.recoverable.clear();
            state.message = Some(t("Codeyard local storage is unavailable.").to_owned());
            cx.notify();
            return;
        };
        let provider = self.chrome.agents.provider;
        let project = match folder.as_deref().map(|folder| Project::new(data, folder, provider)).transpose() {
            Ok(project) => project,
            Err(error) => {
                let state = &mut self.chrome.agents;
                state.scan = state.scan.wrapping_add(1);
                state.loading = false;
                state.project = None;
                state.sessions.clear();
                state.recoverable.clear();
                state.message = Some(tf("Could not open the {0} project: {1}", &[&provider.label(), &error]));
                cx.notify();
                return;
            }
        };
        let state = &mut self.chrome.agents;
        if state.project != project {
            state.terminal = None;
            state.selected = None;
            state.sessions.clear();
            state.recoverable.clear();
        }
        state.project = project;
        state.message = None;
        let persistence = self.persist.state.as_ref();
        state.profile_count = stored_profile_count(persistence, provider);
        if let Some(project) = &state.project {
            let key = project.state_key();
            state.mode = if state.provider == Provider::Claude && persistence.and_then(|db| db.get(&format!("{key}.history"))).as_deref() == Some("shared") {
                HistoryMode::Shared
            } else {
                HistoryMode::Private
            };
            state.profile =
                persistence.and_then(|db| db.get(&profile_key(project))).and_then(|p| p.parse().ok()).filter(|p| *p < state.profile_count).unwrap_or(0);
        }
        self.load_agent_pins();
        self.refresh_agent_sessions(cx);
        self.refresh_selected_agent_usage(cx);
    }

    fn refresh_agent_sessions(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.chrome.agents;
        state.scan = state.scan.wrapping_add(1);
        state.rescan_pending = false;
        let scan = state.scan;
        let Some(project) = state.project.clone() else {
            state.loading = false;
            cx.notify();
            return;
        };
        state.loading = true;
        let (profile, mode) = (state.profile, state.mode);
        let load = cx
            .background_executor()
            .spawn(async move { Ok::<_, std::io::Error>((project.sessions(profile, mode)?, project.recoverable_sessions(profile, mode)?)) });
        cx.spawn(async move |this, cx| {
            let result = load.await;
            this.update(cx, |this, cx| {
                let state = &mut this.chrome.agents;
                if state.scan != scan {
                    return;
                }
                state.loading = false;
                match result {
                    Ok((sessions, recoverable)) => {
                        let run = state.running.as_mut();
                        let found = run.is_some_and(|run| started_session(&mut run.known_sessions, &mut state.selected, &sessions));
                        state.sessions = sessions;
                        state.recoverable = recoverable;
                        // Saved with its terminal at once: a restart needs it to find the conversation again.
                        if found {
                            this.persist_terminals(cx);
                            this.persist_moved_terminals(cx);
                        }
                    }
                    Err(error) => state.message = Some(tf("Could not read {0} sessions: {1}", &[&state.provider.label(), &error])),
                }
                if this.chrome.agents.rescan_pending {
                    this.refresh_agent_sessions(cx);
                } else {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn watch_agent_history(project: &Project, profile: u32, mode: HistoryMode, session: Option<&str>, cx: &mut Context<Self>) -> gpui::Task<()> {
        let project = project.clone();
        let session = session.map(str::to_owned);
        cx.spawn(async move |this, cx| {
            let usage_home = (project.provider != Provider::Codex).then(|| project.profile(profile));
            let watcher = Arc::new(agent::watch::Watcher::default());
            let watch = watcher.clone();
            let target = project.clone();
            let current = session.clone();
            cx.background_executor()
                .spawn(async move {
                    watch.set(target.watch_paths(profile, mode, current.as_deref()));
                })
                .await;
            // The CLI can persist a session before the watcher establishes its baseline.
            if this
                .update(cx, |this, cx| {
                    this.refresh_agent_sessions(cx);
                    if let Some(home) = &usage_home {
                        this.load_single_agent_usage(home.clone(), cx);
                    }
                })
                .is_err()
            {
                return;
            }
            loop {
                cx.background_executor().timer(agent::watch::INTERVAL).await;
                let watch = watcher.clone();
                let target = project.clone();
                let (changed, usage_changed) = cx
                    .background_executor()
                    .spawn(async move {
                        let events = watch.poll();
                        let changed = events.iter().any(|(key, _)| key != "usage");
                        if changed && target.provider != Provider::Claude {
                            watch.set(target.watch_paths(profile, mode, None));
                        }
                        (changed, events.iter().any(|(key, _)| key == "usage"))
                    })
                    .await;
                if (changed || usage_changed)
                    && this
                        .update(cx, |this, cx| {
                            if changed {
                                if this.chrome.agents.loading {
                                    this.chrome.agents.rescan_pending = true;
                                } else {
                                    this.refresh_agent_sessions(cx);
                                }
                            }
                            if usage_changed && let Some(home) = &usage_home {
                                this.load_single_agent_usage(home.clone(), cx);
                            }
                        })
                        .is_err()
                {
                    return;
                }
            }
        })
    }

    fn save_agent_value(&mut self, key: &str, value: &str, cx: &mut Context<Self>) -> bool {
        let Some(db) = &self.persist.state else {
            self.agent_problem(t("Codeyard local storage is unavailable.").to_owned(), cx);
            return false;
        };
        if let Err(error) = db.set(key, value) {
            self.agent_problem(tf("Could not save agent settings: {}", &[&error]), cx);
            return false;
        }
        true
    }

    pub(super) fn select_agent_profile(&mut self, profile: u32, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if profile >= state.profile_count || profile == state.profile || state.stopping || state.transferring {
            return;
        }
        if state.running.is_none() {
            self.change_agent_profile(profile, cx);
            return;
        }
        let terminal = state.terminal.as_ref().map(Entity::entity_id);
        let detail = if state.provider == Provider::Antigravity {
            t("The running terminal will stop. Antigravity will use the selected Google account for its next session.")
        } else if state.mode == HistoryMode::Shared {
            t("The running terminal will stop. Shared conversations can continue with the selected account.")
        } else {
            t("The running terminal will stop. This conversation stays with its current account.")
        };
        let answer = crate::question::Question::new(gpui::PromptLevel::Warning, tf("Switch {} account?", &[&state.provider.label()]))
            .detail(detail)
            .button(t("Switch account"))
            .cancel(t("Cancel"))
            .ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Some(0) {
                return;
            }
            this.update_in(cx, |this, _, cx| {
                if this.chrome.agents.terminal.as_ref().map(Entity::entity_id) != terminal {
                    return;
                }
                if this.chrome.agents.running.is_some() {
                    this.chrome.agents.switch_to = Some(profile);
                    this.stop_agent_terminal(cx);
                } else {
                    this.change_agent_profile(profile, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn change_agent_profile(&mut self, profile: u32, cx: &mut Context<Self>) {
        let state = &mut self.chrome.agents;
        let Some(project) = state.project.clone() else { return };
        if project.provider != Provider::Antigravity {
            self.apply_agent_profile(profile, cx);
            return;
        }
        state.transferring = true;
        let count = state.profile_count;
        let selected_project = project.clone();
        let operation = cx.background_executor().spawn(async move {
            let _lock = project.lock()?;
            project.antigravity_accounts().activate(profile, count)
        });
        cx.spawn(async move |this, cx| {
            let result = operation.await;
            this.update(cx, |this, cx| {
                let state = &mut this.chrome.agents;
                if !state.transferring || state.project.as_ref() != Some(&selected_project) {
                    return;
                }
                state.transferring = false;
                match result {
                    Ok(()) => {
                        this.apply_agent_profile(profile, cx);
                    }
                    Err(error) => this.agent_problem(tf("Could not switch the Antigravity account: {}", &[&error]), cx),
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn apply_agent_profile(&mut self, profile: u32, cx: &mut Context<Self>) -> bool {
        let Some(project) = &self.chrome.agents.project else { return false };
        if !self.save_agent_value(&profile_key(project), &profile.to_string(), cx) {
            return false;
        }
        let state = &mut self.chrome.agents;
        state.profile = profile;
        state.recoverable.clear();
        state.terminal = None;
        state.message = None;
        if state.mode == HistoryMode::Private {
            state.selected = None;
            state.sessions.clear();
            state.recoverable.clear();
        }
        self.load_agent_pins();
        self.refresh_agent_sessions(cx);
        self.refresh_selected_agent_usage(cx);
        true
    }

    pub(super) fn select_agent_history(&mut self, mode: HistoryMode, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if state.provider != Provider::Claude || state.running.is_some() || state.transferring || state.mode == mode {
            return;
        }
        let Some(project) = &state.project else { return };
        if let Err(error) = project.prepare(state.profile, mode) {
            self.agent_problem(tf("Could not prepare agent storage: {}", &[&error]), cx);
            return;
        }
        if !self.save_agent_value(&format!("{}.history", project.state_key()), mode.key(), cx) {
            return;
        }
        let state = &mut self.chrome.agents;
        state.mode = mode;
        state.sessions.clear();
        state.recoverable.clear();
        state.selected = None;
        state.terminal = None;
        state.message = None;
        self.load_agent_pins();
        self.refresh_agent_sessions(cx);
    }

    pub(super) fn add_agent_account_from_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chrome.agents.provider == Provider::Antigravity {
            if self.chrome.agents.provider.uses_local_profiles() && self.chrome.agents.profile_count < MAX_PROFILES {
                self.start_agent(Start::AddAccount, window, cx);
            }
        } else {
            self.add_agent_account(cx);
        }
    }

    pub(super) fn add_agent_account(&mut self, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if state.provider == Provider::Antigravity || state.running.is_some() || state.transferring || state.profile_count >= MAX_PROFILES {
            return;
        }
        let profile = state.profile_count;
        if self.save_agent_value(&profile_count_key(state.provider), &(profile + 1).to_string(), cx) {
            self.chrome.agents.profile_count = profile + 1;
            self.apply_agent_profile(profile, cx);
        }
    }

    fn agent_problem(&mut self, message: String, cx: &mut Context<Self>) {
        self.chrome.agents.message = Some(message);
        cx.notify();
    }

    pub(super) fn sign_in_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_agent(Start::SignIn, window, cx);
    }

    fn start_agent(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        self.start_agent_as(start, None, window, cx);
    }

    /// [`start_agent`](Self::start_agent), for a restart's agent when `revival` is given.
    fn start_agent_as(&mut self, start: Start, revival: Option<revive::Revival>, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if state.running.is_some()
            || state.transferring
            || self.remote.host.is_remote()
            || (state.provider != Provider::Claude && state.loading && matches!(start, Start::New))
        {
            return;
        }
        let Some(project) = state.project.clone() else { return };
        // Before an account is switched or a login begun for a terminal that cannot open.
        if !self.replaces_agent_terminal(cx) && self.terminal_cap_reached(cx) {
            return;
        }
        let state = &self.chrome.agents;
        let provider = project.provider;
        #[cfg(test)]
        let found = state.test_cli.clone().or_else(|| provider.executable());
        #[cfg(not(test))]
        let found = provider.executable();
        let Some(executable) = found else {
            self.agent_problem(tf("{} is not installed or could not be found on this computer.", &[&provider.label()]), cx);
            return;
        };
        let profile = state.profile;
        let count = state.profile_count;
        let lock = match project.lock() {
            Ok(lock) => lock,
            Err(error) => {
                self.agent_problem(tf("Could not open the {0} terminal: {1}", &[&provider.label(), &error]), cx);
                return;
            }
        };
        let mut launch = AgentLaunch { project, executable, lock, start, antigravity: None, revival };
        if provider != Provider::Antigravity || !provider.uses_local_profiles() {
            self.launch_agent(launch, window, cx);
            return;
        }

        self.chrome.agents.transferring = true;
        let revival = launch.revival.clone();
        let operation = cx.background_executor().spawn(async move {
            let accounts = launch.project.antigravity_accounts();
            let run = match launch.start {
                Start::SignIn => accounts.begin_login(profile, profile, count).map(AntigravityRun::Login),
                Start::AddAccount => accounts.begin_login(profile, count, count).map(AntigravityRun::Login),
                _ => accounts.activate(profile, count).map(|()| AntigravityRun::Session(accounts, profile)),
            }?;
            launch.antigravity = Some(run);
            Ok::<_, std::io::Error>(launch)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = operation.await;
            this.update_in(cx, |this, window, cx| this.antigravity_ready(result, revival, window, cx)).ok();
        })
        .detach();
        cx.notify();
    }

    /// The Antigravity account is the active one (or could not be made so): the agent starts. A restart's agent that does not
    /// start leaves a shell in its place that says so.
    fn antigravity_ready(&mut self, result: std::io::Result<AgentLaunch>, revival: Option<revive::Revival>, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.chrome.agents;
        let ours = state.transferring && state.provider == Provider::Antigravity;
        if ours {
            state.transferring = false;
        }
        // A restart's agent found in another folder or connection than the window has now leaves nothing here: not the agent,
        // nor a shell in its place.
        if revival.as_ref().is_some_and(|r| !self.revival_here(r)) {
            crate::update_restart::old_daemon::not_revived(cx);
            return cx.notify();
        }
        let state = &mut self.chrome.agents;
        let landed = match result {
            Ok(launch) if ours && state.project.as_ref() == Some(&launch.project) => {
                self.launch_agent(launch, window, cx);
                self.chrome.agents.running.is_some()
            }
            Err(error) if ours => {
                self.agent_problem(tf("Could not open the Antigravity account: {}", &[&error]), cx);
                false
            }
            _ => false,
        };
        let reviving = revival.is_some();
        if !landed && let Some(revival) = revival {
            self.revive_lost_agent(&revival, window, cx);
        }
        if reviving {
            self.report_panel_restored(cx);
        }
        cx.notify();
    }

    fn launch_agent(&mut self, launch: AgentLaunch, window: &mut Window, cx: &mut Context<Self>) {
        let AgentLaunch { project, executable, lock, start, antigravity, revival } = launch;
        let state = &self.chrome.agents;
        let provider = project.provider;
        let (profile, mode) = (state.profile, state.mode);
        let mut env = match project.prepare(profile, mode) {
            Ok(env) => env,
            Err(error) => {
                self.agent_problem(tf("Could not prepare agent storage: {}", &[&error]), cx);
                return;
            }
        };
        // Inherited credentials would take priority over the chosen account.
        env.extend(provider.credentials_env().iter().map(|key| ((*key).to_owned(), String::new())));
        let start = if let Start::Recover(id) = start {
            if let Err(error) = project.recover_session(profile, mode, &id) {
                self.agent_problem(tf("Could not recover the Claude Code session: {}", &[&error]), cx);
                return;
            }
            Start::Resume(id)
        } else {
            start
        };
        let conversation = !matches!(start, Start::SignIn | Start::AddAccount);
        let status_line = conversation.then(|| usage::status_line(&project, profile)).flatten();
        let known_sessions = if provider != Provider::Claude && conversation && !matches!(start, Start::Resume(_)) {
            NewSession::Known(state.sessions.iter().map(|session| session.id.clone()).collect())
        } else {
            NewSession::Off
        };
        let (args, selected) = if provider != Provider::Claude {
            let mut args = Vec::new();
            if provider == Provider::Codex {
                args.push("--no-daemon".to_owned());
            } else if let Some(status_line) = status_line {
                args.extend(["--settings".to_owned(), serde_json::json!({"statusLine":status_line}).to_string()]);
            }
            let selected = match start {
                Start::SignIn | Start::AddAccount => {
                    if provider == Provider::Codex {
                        args.push("login".into());
                    } else {
                        args.extend(["acp".to_owned(), "--login".to_owned()]);
                    }
                    state.selected.clone()
                }
                Start::New => None,
                Start::Resume(id) if state.sessions.iter().any(|session| session.id == id) => {
                    let resume = if provider == Provider::Codex { "resume" } else { "--conversation" };
                    args.extend([resume.to_owned(), id.clone()]);
                    Some(id)
                }
                _ => {
                    self.agent_problem(t("This session is unavailable for the selected account and project.").to_owned(), cx);
                    self.refresh_agent_sessions(cx);
                    return;
                }
            };
            (args, selected)
        } else {
            let mut args = Vec::new();
            let selected = match start {
                Start::SignIn => {
                    args.extend(["auth".to_owned(), "login".to_owned()]);
                    state.selected.clone()
                }
                command => {
                    let mut settings = project.settings(profile, mode);
                    if let Some(status_line) = status_line {
                        settings["statusLine"] = status_line;
                    }
                    args.extend(["--settings".to_owned(), settings.to_string()]);
                    let session = match command {
                        Start::New => match new_session_id() {
                            Ok(id) => {
                                args.extend(["--session-id".to_owned(), id.clone()]);
                                id
                            }
                            Err(_) => {
                                self.agent_problem(t("Could not create a Claude Code session ID.").to_owned(), cx);
                                return;
                            }
                        },
                        Start::Resume(id) => {
                            let Some(path) = project.session_path(profile, mode, &id) else {
                                self.agent_problem(t("This session is unavailable for the selected account and project.").to_owned(), cx);
                                self.refresh_agent_sessions(cx);
                                return;
                            };
                            args.extend(["--resume".to_owned(), ui::local_path(&path)]);
                            id
                        }
                        _ => return,
                    };
                    Some(session)
                }
            };
            (args, selected)
        };
        let launch = Launch { shell: Some(executable.to_string_lossy().into_owned()), args: Some(args), env, color: None };
        let cwd = ui::local_path(&project.folder);
        // A conversation runs on the terminal daemon when the window has a session there, like a shell, so quitting the app
        // leaves it running for the next start. A sign-in does not: what it finishes with (an Antigravity login) lives here.
        let (host, keep) = if conversation { self.terminal_host() } else { (self.remote.host.clone(), false) };
        // An account switch or a handoff starts the agent again while its ended terminal is still listed: that one does not count.
        if !self.replaces_agent_terminal(cx) && self.terminal_cap_reached(cx) {
            return;
        }
        let terminal = self.start_terminal_on(host, keep, Some(cwd), launch, window, cx);
        terminal.update(cx, |t, _| {
            // What it runs is saved as the agent (`agent_ref_for`), never as the CLI with its account's arguments.
            t.forget_program();
            if !conversation {
                t.mark_transient();
            }
        });
        let observer = Self::observe_agent_terminal(&terminal, window, cx);
        let history = conversation.then(|| Self::watch_agent_history(&project, profile, mode, selected.as_deref(), cx));
        let state = &mut self.chrome.agents;
        state.ended = None;
        state.selected = selected;
        state.message = None;
        state.running = Some(Running { _lock: lock, _observer: observer, _history: history, conversation, known_sessions, antigravity });
        state.terminal = Some(terminal.clone());
        // Among the panel's terminal tabs like any other, named after the agent and its account.
        terminal.update(cx, |t, _| t.set_fixed_title(agent_title(provider, profile)));
        // A restart's agent takes its saved place, and leaves the panel, its tab and the focus as they were.
        if let Some(slot) = revival.map(|r| r.slot) {
            let at = slot.min(self.terminals.len());
            if at <= self.active_terminal && !self.terminals.is_empty() {
                self.active_terminal += 1;
            }
            self.terminals.insert(at, terminal);
            self.persist_terminals(cx);
            return cx.notify();
        }
        self.terminals.push(terminal.clone());
        // Saved right away, with the conversation it runs (a Codex or Antigravity id is saved again once it is known).
        self.persist_terminals(cx);
        self.active_terminal = self.terminals.len() - 1;
        self.chrome.panel_open = true;
        self.chrome.bottom = Bottom::Terminal;
        window.focus(&terminal.focus_handle(cx));
        cx.notify();
    }

    /// Whether the last agent's ended terminal is still open (in the panel, an editor group or a window of its own): a new
    /// agent takes its place in the limit.
    fn replaces_agent_terminal(&self, cx: &App) -> bool {
        let open = |t: &Entity<TerminalView>| self.terminals.contains(t) || self.in_editor_area(t) || self.chrome.detached.iter().any(|d| d.term == *t);
        self.chrome.agents.ended.as_ref().and_then(gpui::WeakEntity::upgrade).is_some_and(|t| t.read(cx).has_exited() && open(&t))
    }

    /// `term` was closed: an agent started again no longer takes its place in the terminal limit.
    pub(super) fn agent_terminal_closed(&mut self, term: &Entity<TerminalView>) {
        if self.chrome.agents.ended.as_ref().is_some_and(|e| e == &term.downgrade()) {
            self.chrome.agents.ended = None;
        }
    }

    /// Watch an agent's terminal: its end finishes the agent's run (account switches, handoffs), and a stop ends it.
    fn observe_agent_terminal(terminal: &Entity<TerminalView>, window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.observe_in(terminal, window, |this, terminal, window, cx| {
            let view = terminal.read(cx);
            if view.has_exited() || view.launch_failed() {
                this.agent_terminal_finished(view.exit_code() == Some(0), window, cx);
            } else if this.chrome.agents.stopping && view.pty_handle().is_some() {
                view.kill();
            }
        })
    }

    fn agent_terminal_finished(&mut self, success: bool, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.chrome.agents;
        let Some(running) = state.running.take() else { return };
        // It is a plain terminal from now on: saved without the agent.
        if let Some(terminal) = state.terminal.clone() {
            state.ended = Some(terminal.downgrade());
            terminal.update(cx, |t, _| t.set_saved_agent(None));
        }
        self.persist_terminals(cx);
        self.persist_moved_terminals(cx);
        let state = &mut self.chrome.agents;
        let conversation = running.conversation;
        state.stopping = false;
        if running.antigravity.is_some() {
            self.finish_antigravity(running, success, cx);
            return;
        }
        drop(running);
        if let Some(handoff) = state.handoff.take() {
            self.begin_agent_handoff(handoff, window, cx);
            return;
        }
        let Some(profile) = state.switch_to.take() else {
            if let Some(project) = &state.project
                && project.provider == Provider::Codex
            {
                state.usage.invalidate(&project.profile(state.profile));
            }
            self.refresh_agent_sessions(cx);
            self.refresh_selected_agent_usage(cx);
            return;
        };
        let resume = state.selected.clone().filter(|id| {
            conversation && state.mode == HistoryMode::Shared && state.project.as_ref().is_some_and(|project| project.has_session(profile, state.mode, id))
        });
        if self.apply_agent_profile(profile, cx)
            && let Some(id) = resume
        {
            self.start_agent(Start::Resume(id), window, cx);
        }
    }

    fn finish_antigravity(&mut self, mut running: Running, success: bool, cx: &mut Context<Self>) {
        let Some(account) = running.antigravity.take() else { return };
        let lock = running._lock;
        let state = &mut self.chrome.agents;
        state.transferring = true;
        let project = state.project.clone();
        let switch_to = state.switch_to.take();
        let operation = cx.background_executor().spawn(async move {
            let _lock = lock;
            match account {
                AntigravityRun::Login(login) => login.finish(success),
                AntigravityRun::Session(accounts, profile) => accounts.refresh(profile).map(|()| None),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = operation.await;
            this.update(cx, |this, cx| {
                let state = &mut this.chrome.agents;
                if state.project != project || !state.transferring {
                    return;
                }
                state.transferring = false;
                match result {
                    Ok(Some(profile)) => {
                        if let Some(project) = &state.project {
                            state.usage.invalidate(&project.profile(profile));
                        }
                        if profile == state.profile_count {
                            let count = profile + 1;
                            if !this.save_agent_value(&profile_count_key(Provider::Antigravity), &count.to_string(), cx) {
                                return;
                            }
                            this.chrome.agents.profile_count = count;
                        }
                        this.apply_agent_profile(profile, cx);
                    }
                    Ok(None) => {
                        if let Some(profile) = switch_to {
                            this.change_agent_profile(profile, cx);
                        } else {
                            this.refresh_agent_sessions(cx);
                        }
                    }
                    Err(error) => this.agent_problem(tf("Could not save the Antigravity account: {}", &[&error]), cx),
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn recover_agent_session(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if state.mode == HistoryMode::Private {
            self.start_agent(Start::Recover(id), window, cx);
            return;
        }
        let project = state.project.clone();
        let profile = state.profile;
        let answer = crate::question::Question::new(gpui::PromptLevel::Info, t("Recover this session into shared history?"))
            .detail(t("Other Claude Code accounts will be able to open this conversation for this project."))
            .button(t("Recover session"))
            .cancel(t("Cancel"))
            .ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Some(0) {
                this.update_in(cx, |this, window, cx| {
                    let state = &this.chrome.agents;
                    if state.project == project && state.profile == profile && state.mode == HistoryMode::Shared {
                        this.start_agent(Start::Recover(id), window, cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    fn stop_agent_terminal(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.chrome.agents;
        if state.running.is_some()
            && let Some(terminal) = &state.terminal
        {
            state.stopping = true;
            if terminal.read(cx).pty_handle().is_some() {
                terminal.read(cx).kill();
            }
            cx.notify();
        }
    }

    pub(super) fn close_agent_terminal(&mut self, cx: &mut App) {
        let state = &mut self.chrome.agents;
        if let Some(terminal) = state.terminal.take() {
            terminal.read(cx).kill();
        }
        // A restart's agent still on its way back belonged to this folder: it does not start in the next one.
        if state.pending_revival.take().is_some() {
            crate::update_restart::old_daemon::not_revived(cx);
        }
        state.ended = None;
        state.running = None;
        state.stopping = false;
        state.switch_to = None;
        state.handoff = None;
        state.transferring = false;
    }

    /// What to save of `term` when it runs this window's agent conversation: the CLI, account, history and conversation id.
    pub(super) fn agent_ref_for(&self, term: &Entity<TerminalView>) -> Option<AgentRef> {
        let state = &self.chrome.agents;
        state.running.as_ref().filter(|run| run.conversation)?;
        let project = state.project.as_ref().filter(|_| state.terminal.as_ref() == Some(term))?;
        Some(AgentRef {
            provider: project.provider.key().to_owned(),
            profile: state.profile,
            mode: state.mode.key().to_owned(),
            session_id: state.selected.clone(),
        })
    }

    /// `term`, taken back from the terminal daemon after a restart, runs the agent `agent` started in `cwd`: it is this
    /// window's agent again, as when it was started (its project, account and conversation, the project lock, its end
    /// observed, its history watched). Nothing is started or typed. Left a plain terminal when another agent already runs
    /// here or the project cannot be opened or locked.
    pub(super) fn reattach_agent(&mut self, term: &Entity<TerminalView>, agent: &AgentRef, cwd: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if state.running.is_some() || state.transferring || self.remote.host.is_remote() {
            return;
        }
        let Some((folder, project, mode)) = self.saved_agent_project(agent, cwd) else { return };
        let Ok(lock) = project.lock() else { return };
        let (provider, profile) = (project.provider, agent.profile);
        // Its account was made the active one when it started; only the refresh at its end is left to do.
        let antigravity =
            (provider == Provider::Antigravity && provider.uses_local_profiles()).then(|| AntigravityRun::Session(project.antigravity_accounts(), profile));
        let observer = Self::observe_agent_terminal(term, window, cx);
        let history = Some(Self::watch_agent_history(&project, profile, mode, agent.session_id.as_deref(), cx));
        // Its id not known yet: one that appears after the sessions listed now is its own.
        let known_sessions = if provider != Provider::Claude && agent.session_id.is_none() { NewSession::Seed } else { NewSession::Off };
        self.select_saved_agent(folder, project, profile, mode, cx);
        let state = &mut self.chrome.agents;
        state.selected = agent.session_id.clone();
        state.running = Some(Running { _lock: lock, _observer: observer, _history: history, conversation: true, known_sessions, antigravity });
        state.terminal = Some(term.clone());
        self.refresh_agent_sessions(cx);
    }

    /// Start a conversation the way the New Terminal menu does, with `executable` in place of the CLI (tests).
    #[cfg(test)]
    pub(super) fn launch_test_agent(&mut self, executable: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.chrome.agents.project.clone() else { return };
        let lock = project.lock().expect("the project is not locked");
        self.launch_agent(AgentLaunch { project, executable, lock, start: Start::New, antigravity: None, revival: None }, window, cx);
    }

    /// Start agents again with `executable` in place of the CLI (tests).
    #[cfg(test)]
    pub(super) fn use_test_cli(&mut self, executable: PathBuf) {
        self.chrome.agents.test_cli = Some(executable);
    }

    /// The running agent conversation's terminal and what is saved of it (tests).
    #[cfg(test)]
    pub(super) fn agent_run_for_test(&self) -> Option<(Entity<TerminalView>, AgentRef)> {
        let term = self.chrome.agents.terminal.clone()?;
        let agent = self.agent_ref_for(&term)?;
        Some((term, agent))
    }

    /// When this window's agent conversation was last written, its subagents' included (`Project::last_written`): what says
    /// it works while its screen is still. `None` without a conversation of a CLI whose history is read here, or over SSH.
    pub(super) fn agent_last_written(&self) -> Option<std::time::SystemTime> {
        let state = &self.chrome.agents;
        state.running.as_ref().filter(|run| run.conversation)?;
        if self.remote.host.is_remote() {
            return None;
        }
        state.project.as_ref()?.last_written(state.profile, state.mode, state.selected.as_deref()?)
    }

    /// The running agent conversation's transcript (tests).
    #[cfg(test)]
    pub(super) fn agent_transcript_for_test(&self) -> Option<std::path::PathBuf> {
        let state = &self.chrome.agents;
        let id = state.selected.as_deref()?;
        Some(state.project.as_ref()?.watch_paths(state.profile, state.mode, Some(id))[1].1.clone())
    }

    /// The ids of the sessions the Agents panel lists (tests).
    #[cfg(test)]
    pub(super) fn agent_session_ids_for_test(&self) -> Vec<String> {
        self.chrome.agents.sessions.iter().map(|session| session.id.clone()).collect()
    }

    fn open_agent_menu(&mut self, key: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if state.stopping
            || state.transferring
            || self.remote.host.is_remote()
            || (state.running.is_some() && key != PROFILE_BUTTON)
            || (state.project.is_none() && key != PROVIDER_BUTTON)
        {
            return;
        }
        let (items, commands) = if key == PROVIDER_BUTTON {
            let items = Provider::ALL.map(|provider| {
                let label = if state.installed.as_ref().is_some_and(|installed| !installed.contains(&provider)) {
                    tf("{} is not installed", &[&provider.label()])
                } else {
                    provider.label().to_owned()
                };
                MenuItem::new(&label).checked(provider == state.provider)
            });
            (items.into(), Provider::ALL.map(MenuCmd::AgentProvider).into())
        } else if key == PROFILE_BUTTON {
            let mut items: Vec<_> = (0..state.profile_count)
                .map(|id| {
                    let usage = state
                        .project
                        .as_ref()
                        .and_then(|project| state.usage.label(&project.profile(id), true))
                        .or_else(|| (state.provider != Provider::Codex).then(|| t("Waiting for usage").to_owned()));
                    MenuItem::new(&profile_label(id)).checked(id == state.profile).shortcut(usage)
                })
                .collect();
            let mut commands: Vec<_> = (0..state.profile_count).map(MenuCmd::AgentProfile).collect();
            if !state.provider.uses_local_profiles() {
                return;
            }
            if state.provider == Provider::Codex {
                items.push(MenuItem::new(t("Refresh usage for all accounts")).separator());
                commands.push(MenuCmd::AgentRefreshUsage);
            }
            let can_sign_in = state.running.is_none();
            items.push(MenuItem::new(t("Sign in to this account…")).enabled(can_sign_in).separator());
            commands.push(MenuCmd::AgentSignIn);
            if state.profile_count < MAX_PROFILES {
                items.push(MenuItem::new(t("Add account")).enabled(state.running.is_none()));
                commands.push(MenuCmd::AgentAddAccount);
            }
            (items, commands)
        } else {
            let modes = [HistoryMode::Private, HistoryMode::Shared];
            (modes.map(|mode| MenuItem::new(mode_label(mode)).checked(mode == state.mode)).into(), modes.map(MenuCmd::AgentHistory).into())
        };
        let position = crate::a11y_controls::bounds_of(cx, window, t("Agents"), key).map(|b| b.bottom_right()).unwrap_or_else(|| window.mouse_position());
        self.show_menu(items, commands, Vec::new(), MenuTarget { path: String::new(), is_dir: false, tab: None }, position, window, cx);
        if let Some(menu) = &self.menu {
            menu.menu.update(cx, |menu, _| menu.set_anchor(gpui::Corner::TopRight));
        }
    }
}

#[cfg(test)]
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
#[cfg(test)]
#[test]
fn a_taken_back_agent_finds_a_session_it_starts_later() {
    let rows = |ids: &[&str]| ids.iter().map(|id| Session { id: (*id).into(), title: String::new(), path: None }).collect::<Vec<_>>();
    let (mut watch, mut selected) = (NewSession::Seed, None);
    assert!(!started_session(&mut watch, &mut selected, &rows(&["old", "while-away"])), "the first list only sets what is known");
    assert!(started_session(&mut watch, &mut selected, &rows(&["mine", "old", "while-away"])));
    assert_eq!(selected.as_deref(), Some("mine"));
}

#[cfg(all(test, unix))]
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
#[cfg(all(test, unix))]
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
#[cfg(all(test, unix))]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

#[cfg(test)]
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

impl Workbench {
    pub(in crate::workbench) fn mark_agent_account_limited(&mut self, _: &MarkAgentAccountLimited, _: &mut Window, cx: &mut Context<Self>) {
        self.mark_agent_account(true, cx);
    }

    pub(in crate::workbench) fn mark_agent_account_available(&mut self, _: &MarkAgentAccountAvailable, _: &mut Window, cx: &mut Context<Self>) {
        self.mark_agent_account(false, cx);
    }

    /// "Agents: Mark Account as Limited / Available": the account of this project's agent session, by hand.
    pub(in crate::workbench) fn mark_agent_account(&mut self, limited: bool, cx: &mut Context<Self>) {
        let Some(agent) = self.agent_summary() else {
            self.notify(NoticeSource::App, Notice::Info(t("There is no agent session in this project to mark.").into()));
            return cx.notify();
        };
        let (key, now) = (agent.provider.key(), now_secs());
        if limited {
            cx.default_global::<crate::agent_accounts::Limits>().mark_by_hand(key, agent.profile, now);
        } else {
            cx.default_global::<crate::agent_accounts::Limits>().clear(key, agent.profile, now);
        }
        let account = format!("{} · {}", agent.provider.label(), profile_label(agent.profile));
        let message = if limited { tf("{} is marked as limited.", &[&account]) } else { tf("{} is marked as available.", &[&account]) };
        self.notify(NoticeSource::App, Notice::Info(message.into()));
        cx.notify();
    }
}
