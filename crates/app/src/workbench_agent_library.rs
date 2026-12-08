//! Pinned sessions, a session's actions (pin, copy its recent messages, continue it with another agent or account) and the
//! handoffs between accounts.

use std::collections::BTreeSet;

use super::*;

#[derive(Default)]
pub(super) struct Library {
    pub(super) pins: BTreeSet<String>,
}

#[derive(Clone)]
pub(super) struct Handoff {
    project: Project,
    profile: u32,
    target: u32,
    mode: HistoryMode,
    session: Session,
}

fn pins_key(state: &AgentPanel) -> Option<String> {
    let project = state.project.as_ref()?;
    Some(match state.mode {
        HistoryMode::Shared => format!("{}.shared.pins", project.state_key()),
        HistoryMode::Private => format!("{}.{}.pins", project.state_key(), state.profile),
    })
}

impl Workbench {
    pub(super) fn load_agent_pins(&mut self) {
        let key = pins_key(&self.chrome.agents);
        self.chrome.agents.library.pins =
            key.and_then(|key| self.persist.state.as_ref()?.get(&key)).and_then(|value| serde_json::from_str(&value).ok()).unwrap_or_default();
    }

    pub(in crate::workbench) fn toggle_agent_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if !state.sessions.iter().any(|session| session.id == id) {
            return;
        }
        let Some(key) = pins_key(state) else { return };
        let mut pins = state.library.pins.clone();
        if !pins.remove(id) {
            pins.insert(id.to_owned());
        }
        let Ok(value) = serde_json::to_string(&pins) else { return };
        if self.save_agent_value(&key, &value, cx) {
            self.chrome.agents.library.pins = pins;
            cx.notify();
        }
    }

    pub(in crate::workbench) fn open_agent_session_menu(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        let Some(session) = state.sessions.iter().find(|session| session.id == id) else { return };
        let available = state.provider == Provider::Claude || session.path.is_some();
        let mut items = vec![
            MenuItem::new(if state.library.pins.contains(id) { t("Unpin session") } else { t("Pin session") }),
            MenuItem::new(t("Copy recent messages")).enabled(available),
        ];
        let mut commands = vec![MenuCmd::AgentPin, MenuCmd::AgentCopyContext];
        for other in Provider::ALL.into_iter().filter(|provider| *provider != state.provider) {
            let installed = state.installed.as_ref().is_none_or(|installed| installed.contains(&other));
            items.push(MenuItem::new(&tf("Copy context and open {}…", &[&other.label()])).enabled(available && installed && state.running.is_none()));
            commands.push(MenuCmd::AgentContinueIn(other));
        }
        // Shared history is one folder for every account: there is nothing to copy, the account picker already continues it.
        let accounts = if state.mode == HistoryMode::Private { state.profile_count } else { 0 };
        for (index, profile) in (0..accounts).filter(|profile| *profile != state.profile).enumerate() {
            let item = MenuItem::new(&tf("Continue with {}…", &[&profile_label(profile)])).enabled(available);
            items.push(if index == 0 { item.separator() } else { item });
            commands.push(MenuCmd::AgentHandoff(profile));
        }
        let key = format!("agent-session-menu-{id}");
        let position = crate::a11y_controls::bounds_of(cx, window, t("Agents"), &key).map(|b| b.bottom_right()).unwrap_or_else(|| window.mouse_position());
        self.show_menu(items, commands, Vec::new(), MenuTarget { path: id.to_owned(), is_dir: false, tab: None }, position, window, cx);
        if let Some(menu) = &self.menu {
            menu.menu.update(cx, |menu, _| menu.set_anchor(gpui::Corner::TopRight));
        }
    }

    pub(in crate::workbench) fn copy_agent_context(&mut self, id: &str, target: Option<Provider>, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        let Some(project) = state.project.clone() else { return };
        let Some(session) = state.sessions.iter().find(|session| session.id == id).cloned() else { return };
        let (profile, mode) = (state.profile, state.mode);
        let source = project.clone();
        let data = cx.background_executor().spawn(async move {
            let path = source.transcript(profile, mode, &session)?;
            super::super::agent_transfer::context(&path, source.provider, &session.title)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = data.await;
            this.update_in(cx, |this, _, cx| match result {
                Ok(context) => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(context));
                    let state = &this.chrome.agents;
                    if let Some(target) = target
                        && state.running.is_none()
                        && !state.transferring
                        && state.project.as_ref() == Some(&project)
                        && state.profile == profile
                        && state.mode == mode
                    {
                        this.select_agent_provider(target, cx);
                        this.notify(NoticeSource::App, Notice::Info(t("Context copied. Paste it into a new session when ready.").into()));
                    } else {
                        this.notify(NoticeSource::App, Notice::Info(t("Recent messages copied.").into()));
                    }
                }
                Err(error) => this.agent_problem(tf("Could not copy session context: {}", &[&error]), cx),
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::workbench) fn request_agent_handoff(&mut self, id: &str, target: u32, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        if state.stopping
            || state.transferring
            || state.mode != HistoryMode::Private
            || target == state.profile
            || target >= state.profile_count
            || (state.running.is_some() && state.selected.as_deref() != Some(id))
        {
            return;
        }
        let Some(project) = state.project.clone() else { return };
        let Some(session) = state.sessions.iter().find(|session| session.id == id).cloned() else { return };
        let handoff = Handoff { project, profile: state.profile, target, mode: state.mode, session };
        let detail = if state.running.is_some() {
            t("The running terminal will stop. The selected account will open the last saved conversation.")
        } else {
            t("Codeyard will open the last saved conversation on the selected account.")
        };
        let answer = crate::question::Question::new(gpui::PromptLevel::Info, tf("Continue this session with {}?", &[&profile_label(target)]))
            .detail(detail)
            .button(t("Continue session"))
            .cancel(t("Cancel"))
            .ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Some(0) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                let state = &mut this.chrome.agents;
                if !handoff.matches(state) || state.stopping || state.transferring {
                    return;
                }
                if state.running.is_some() {
                    if state.selected.as_deref() != Some(handoff.session.id.as_str()) {
                        return;
                    }
                    state.handoff = Some(handoff);
                    this.stop_agent_terminal(cx);
                } else {
                    this.begin_agent_handoff(handoff, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn begin_agent_handoff(&mut self, handoff: Handoff, window: &mut Window, cx: &mut Context<Self>) {
        self.chrome.agents.transferring = true;
        let request = handoff.clone();
        let transfer =
            cx.background_executor().spawn(async move { request.project.transfer_session(request.profile, request.target, request.mode, &request.session) });
        cx.spawn_in(window, async move |this, cx| {
            let result = transfer.await;
            this.update_in(cx, |this, window, cx| {
                let state = &mut this.chrome.agents;
                if !state.transferring || !handoff.matches(state) {
                    return;
                }
                state.transferring = false;
                match result {
                    Ok(session) => {
                        if this.apply_agent_profile(handoff.target, cx) {
                            let state = &mut this.chrome.agents;
                            let id = session.id.clone();
                            if !state.sessions.iter().any(|row| row.id == id) {
                                state.sessions.insert(0, session);
                            }
                            this.start_agent(Start::Resume(id), window, cx);
                        }
                    }
                    Err(error) => this.agent_problem(tf("Could not continue the session on that account: {}", &[&error]), cx),
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Handoff {
    fn matches(&self, state: &AgentPanel) -> bool {
        state.project.as_ref() == Some(&self.project) && state.profile == self.profile && state.mode == self.mode
    }
}
