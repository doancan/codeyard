//! Agent mode's accounts: what the terminals say about limits, the usage of each account, the list at the foot of the sidebar, the bar that
//! offers another account and marking an account by hand (docs/agent-mode.md, "Accounts").

use super::*;

impl Workbench {
    /// What the windows' terminals say about accounts, noted where everything can see it: a limit message marks its account, the
    /// five-hour usage of the Claude Code accounts is read again every minute, and the Dock says how many projects need the person.
    pub(super) fn agent_mode_account_state(&mut self, peers: &[Peer], window: &Window, cx: &mut Context<Self>) {
        let now = now_secs();
        for peer in peers {
            if let (Some(limit), Some(agent)) = (&peer.limit, &peer.agent) {
                cx.default_global::<Limits>().mark(agent.provider.key(), agent.profile, limit.resets.clone(), now);
            }
        }
        let needs = peers.iter().filter(|peer| peer.status.needs_you()).count();
        let active = window.is_window_active();
        self.agent_mode_say_changes(peers, active);
        let claude_dirs =
            peers.iter().filter_map(|peer| peer.agent.as_ref()).find(|agent| agent.provider == Provider::Claude).map(|agent| agent.profile_dirs.clone());
        let Some(mode) = self.chrome.agent_mode.as_mut() else { return };
        if needs != mode.badge {
            if needs > mode.badge && !active {
                crate::dock_attention::bounce();
            }
            crate::dock_attention::set_badge(needs);
            mode.badge = needs;
        }
        let due = mode.usage_task.is_none() && mode.usage_at.is_none_or(|at| at.elapsed() > Duration::from_secs(60));
        if let (true, Some(dirs)) = (due, claude_dirs) {
            let read = cx.background_executor().spawn(async move {
                let now = now_secs();
                dirs.iter()
                    .enumerate()
                    .map(|(profile, dir)| (profile as u32, agent_usage::claude_tokens(dir, now)))
                    .collect::<std::collections::HashMap<_, _>>()
            });
            mode.usage_task = Some(cx.spawn(async move |this, cx| {
                let usage = read.await;
                this.update(cx, |this, cx| {
                    if let Some(mode) = this.chrome.agent_mode.as_mut() {
                        mode.usage = usage;
                        mode.usage_at = Some(std::time::Instant::now());
                        mode.usage_task = None;
                    }
                    cx.notify();
                })
                .ok();
            }));
        }
    }

    /// The accounts of every tool that has a session in some project, with their state.
    pub(super) fn agent_mode_accounts(&self, peers: &[Peer], cx: &App) -> Vec<AccountRow> {
        let now = now_secs();
        let limits = cx.try_global::<Limits>();
        let usage = self.chrome.agent_mode.as_ref().map(|mode| &mode.usage);
        let mut rows = Vec::new();
        for provider in Provider::ALL {
            let Some(count) = peers.iter().filter_map(|peer| peer.agent.as_ref()).find(|agent| agent.provider == provider).map(|agent| agent.profile_count)
            else {
                continue;
            };
            let tokens = |profile: u32| (provider == Provider::Claude).then(|| usage.and_then(|usage| usage.get(&profile).copied())).flatten();
            let busiest = (0..count).filter_map(tokens).max().unwrap_or(0).max(1);
            // With a budget the bar is a share of it; without one, of the busiest account's use.
            let budget = (provider == Provider::Claude).then(|| cx.global::<crate::settings::Settings>().agents_claude_token_budget).filter(|b| *b > 0);
            rows.extend((0..count).map(|profile| AccountRow {
                provider,
                profile,
                limited: limits.and_then(|limits| limits.limited(provider.key(), profile, now)).cloned(),
                tokens: tokens(profile),
                share: tokens(profile).map_or(0., |tokens| tokens as f32 / budget.unwrap_or(busiest) as f32),
                percent: budget.and_then(|budget| tokens(profile).map(|tokens| (tokens as f64 / budget as f64 * 100.).round() as u32)),
            }));
        }
        rows
    }

    /// The accounts at the foot of the sidebar: whether each can be used, and how much the Claude Code ones were used lately.
    pub(super) fn agent_mode_account_list(&self, accounts: &[AccountRow], p: &Palette) -> gpui::Stateful<Div> {
        let mut list = div()
            .id("agent-mode-accounts")
            .flex_none()
            .max_h(px(220.))
            .overflow_y_scroll()
            .border_t_1()
            .border_color(c(p.border))
            .px(px(theme::SPACE[4]))
            .py(px(6.))
            .flex()
            .flex_col()
            .gap(px(4.));
        let mut last = None;
        for row in accounts {
            if last != Some(row.provider) {
                list = list.child(
                    div().mt(px(2.)).text_size(px(text::XS.0)).text_color(c(p.text_muted)).font_weight(gpui::FontWeight::SEMIBOLD).child(row.provider.label()),
                );
                last = Some(row.provider);
            }
            let (state, color): (SharedString, u32) = match &row.limited {
                Some(mark) => (mark.resets.clone().map_or_else(|| t("Limit reached").into(), |resets| tf("Limit reached · {}", &[&resets]).into()), p.danger),
                None => (usage_text(row), p.text_muted),
            };
            list = list.child(
                div()
                    .debug_selector({
                        let key = format!("agent-mode-account-{}-{}", row.provider.key(), row.profile);
                        move || key.clone()
                    })
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().flex_1().truncate().child(profile_label(row.profile)))
                            .child(div().text_size(px(text::XS.0)).text_color(c(color)).child(state)),
                    )
                    .children(row.tokens.map(|_| {
                        let fill = if row.limited.is_some() { p.danger } else { p.accent };
                        div()
                            .h(px(3.))
                            .w_full()
                            .rounded_full()
                            .bg(c(p.border))
                            .child(div().h_full().w(gpui::relative(row.share.clamp(0., 1.))).rounded_full().bg(c(fill)))
                    })),
            );
        }
        if accounts.is_empty() {
            list = list.hidden();
        }
        list
    }

    /// Shown when the project's agent hit a limit: continue on the account that is free and least used.
    pub(super) fn agent_mode_limit_banner(&mut self, peer: &Peer, accounts: &[AccountRow], p: &Palette, cx: &mut Context<Self>) -> Option<gpui::Stateful<Div>> {
        let (agent, limit) = (peer.agent.as_ref()?, peer.limit.as_ref()?);
        let now = now_secs();
        let used = |profile: u32| accounts.iter().find(|row| row.provider == agent.provider && row.profile == profile).and_then(|row| row.tokens);
        let best = cx
            .try_global::<Limits>()
            .and_then(|limits| limits.best_other(agent.provider.key(), agent.profile, agent.profile_count, now, &used))
            .or_else(|| {
                // Nothing is known about the others yet: every other account is a candidate.
                (0..agent.profile_count).find(|profile| *profile != agent.profile).filter(|_| cx.try_global::<Limits>().is_none())
            });
        let current = profile_label(agent.profile);
        let reset = limit.resets.clone();
        let message = match (&reset, best) {
            (Some(resets), _) => tf("{} reached its limit; it resets {}.", &[&current, resets]),
            (None, _) => tf("{} reached its limit.", &[&current]),
        };
        let id = peer.id;
        let mut banner = div()
            .id("agent-mode-limit")
            .debug_selector(|| "agent-mode-limit".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(theme::SPACE[5]))
            .py(px(6.))
            .border_t_1()
            .border_color(c(p.danger))
            .bg(crate::ui::ca(p.danger, 0.12))
            .child(div().flex_1().child(message));
        banner = match best {
            Some(profile) => banner.child({
                let label = tf("Continue with {}", &[&profile_label(profile)]);
                let button = div()
                    .id("agent-mode-continue")
                    .debug_selector(|| "agent-mode-continue".into())
                    .px(px(10.))
                    .py(px(3.))
                    .rounded(px(theme::radius::MD))
                    .border_1()
                    .border_color(c(p.border))
                    .cursor_pointer()
                    .hover(|d| d.bg(c(p.surface_hover)))
                    .child(label.clone());
                self.agent_mode_button(button, "continue", label, None, cx, move |this, window, cx| this.agent_mode_continue_on(id, profile, window, cx))
            }),
            None => banner.child(div().text_color(c(p.text_muted)).child(t("No other account is free."))),
        };
        Some(banner)
    }

    /// Runs `f` on the workbench of project `id` with this window, so that dialogs and menus it opens belong to what the person sees.
    pub(super) fn agent_mode_on_owner(
        &mut self,
        id: gpui::WindowId,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>),
    ) {
        if id == window.window_handle().window_id() {
            return f(self, window, cx);
        }
        if let Some(handle) = self.agent_mode_handle(id, cx)
            && let Ok(owner) = handle.entity(cx)
        {
            owner.update(cx, |wb, cx| f(wb, window, cx));
        }
    }

    /// The account button's choice: the agent session of the project moves to that account (asked first, as in the Agents panel).
    pub(super) fn agent_mode_switch_account(&mut self, id: gpui::WindowId, profile: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_mode_on_owner(id, window, cx, move |wb, window, cx| wb.select_agent_profile(profile, window, cx));
    }

    /// The limit bar's choice: the conversation goes on, where it stopped, on the other account.
    pub(super) fn agent_mode_continue_on(&mut self, id: gpui::WindowId, profile: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_mode_on_owner(id, window, cx, move |wb, window, cx| match wb.agent_summary() {
            Some(AgentSummary { private_history: true, session: Some(session), .. }) => wb.request_agent_handoff(&session, profile, window, cx),
            _ => wb.select_agent_profile(profile, window, cx),
        });
    }

    pub(in crate::workbench) fn mark_agent_account_limited(&mut self, _: &MarkAgentAccountLimited, _: &mut Window, cx: &mut Context<Self>) {
        self.mark_agent_account(true, cx);
    }

    pub(in crate::workbench) fn mark_agent_account_available(&mut self, _: &MarkAgentAccountAvailable, _: &mut Window, cx: &mut Context<Self>) {
        self.mark_agent_account(false, cx);
    }

    /// "Agents: Mark Account as Limited / Available": the account of the project shown (or of this window's own) by hand.
    pub(in crate::workbench) fn mark_agent_account(&mut self, limited: bool, cx: &mut Context<Self>) {
        let hosted = self.chrome.agent_mode.as_ref().and_then(|mode| mode.hosting);
        let summary = match hosted.and_then(|id| self.agent_mode_handle(id, cx)) {
            Some(handle) => handle.read_with(cx, |wb, _| wb.agent_summary()).ok().flatten(),
            None => self.agent_summary(),
        };
        let Some(agent) = summary else {
            self.notify(NoticeSource::App, Notice::Info(t("There is no agent session in this project to mark.").into()));
            return cx.notify();
        };
        let (key, now) = (agent.provider.key(), now_secs());
        if limited {
            cx.default_global::<Limits>().mark_by_hand(key, agent.profile, now);
        } else {
            cx.default_global::<Limits>().clear(key, agent.profile, now);
        }
        let account = format!("{} · {}", agent.provider.label(), profile_label(agent.profile));
        let message = if limited { tf("{} is marked as limited.", &[&account]) } else { tf("{} is marked as available.", &[&account]) };
        self.notify(NoticeSource::App, Notice::Info(message.into()));
        cx.notify();
    }
}
