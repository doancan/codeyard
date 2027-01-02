//! Closing terminals, the window or the app: asking first when that ends a program or a coding agent at work
//! (`terminal.confirmOnClose`).

use gpui::{App, Context, Entity, Window};

use super::Workbench;
use super::update_glue::QuitMode;
use crate::settings::Settings;
use crate::terminal::TerminalView;

/// What is being left, once the person agreed.
#[derive(Clone)]
pub(super) enum Leaving {
    Window,
    App(QuitMode),
}

impl Workbench {
    /// Whether a coding agent works in `term`.
    pub(super) fn agent_at_work(&self, term: &Entity<TerminalView>, cx: &App) -> bool {
        let view = term.read(cx);
        // An agent that reports its work is asked about only while it has some.
        let works = || view.agent_state().map_or(view.runs_agent_program() || self.agent_terminal().as_ref() == Some(term), |state| state.is_busy());
        !view.has_exited() && works()
    }

    /// Close terminals, asking first as `terminal.confirmOnClose` says: when a coding agent works in one, when any program other
    /// than the shell runs, always or never.
    pub(super) fn request_close(&mut self, terms: Vec<Entity<TerminalView>>, window: &mut Window, cx: &mut Context<Self>) {
        let mode = cx.global::<Settings>().terminal_confirm_close.clone();
        let agents_only = mode == "agent";
        let agents = terms.iter().filter(|term| agents_only && self.agent_at_work(term, cx)).count();
        // Without shell integration only the terminal's host knows the program.
        let asks_host = mode != "never" && agents == 0;
        let unknown = |t: &TerminalView| !t.has_exited() && !(agents_only && t.agent_state().is_some());
        let handles: Vec<_> = terms.iter().filter(|t| asks_host && unknown(t.read(cx))).filter_map(|t| t.read(cx).pty_handle()).collect();
        let check = cx.background_executor().spawn(async move {
            let running = handles.into_iter().map(|(host, id)| host.pty_status(id)).filter(|status| status.busy == Some(true));
            running
                .filter(|status| !agents_only || status.name.as_deref().is_some_and(crate::terminal::is_agent))
                .map(|status| status.name.unwrap_or_else(|| crate::i18n::t("a program").into()))
                .collect::<Vec<String>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let busy = check.await;
            this.update_in(cx, |this, window, cx| {
                let close = move |this: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
                    for t in &terms {
                        if let Some(ix) = this.terminals.iter().position(|x| x == t) {
                            this.close_terminal(ix, window, cx);
                        }
                    }
                };
                let agents = if agents_only { agents + busy.len() } else { 0 };
                let question = match (agents, busy.is_empty() && mode != "always") {
                    (0, true) => return close(this, window, cx),
                    (0, false) => crate::questions::close_terminals(&busy),
                    (agents, _) => crate::questions::close_agents(agents),
                };
                let answer = question.ask(window, cx);
                cx.spawn_in(window, async move |this, cx| {
                    if answer.await == Some(0) {
                        this.update_in(cx, |this, window, cx| close(this, window, cx)).ok();
                    }
                })
                .detach();
            })
            .ok();
        })
        .detach();
    }

    /// Coding agents at work in this window's terminals, and whether all of them outlive the app.
    fn agents_at_work(&self, cx: &App) -> (usize, bool) {
        let working: Vec<_> = self.all_terminals().into_iter().filter(|term| self.agent_at_work(term, cx)).collect();
        (working.len(), working.iter().all(|term| term.read(cx).token().is_some()))
    }

    /// Asks before `leaving` ends a coding agent; `false`: there is nothing to ask. After a yes it goes on by itself.
    pub(super) fn ask_before_ending_agents(&mut self, leaving: Leaving, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let settings = cx.global::<Settings>();
        if settings.terminal_confirm_close == "never" {
            return false;
        }
        let minutes = if settings.restore_session { settings.terminal_persistent_session_timeout } else { 0 };
        let (mut agents, mut kept) = self.agents_at_work(cx);
        if matches!(leaving, Leaving::App(_)) {
            let me = window.window_handle();
            for other in cx.windows().into_iter().filter(|w| *w != me).filter_map(|w| w.downcast::<Workbench>()) {
                let (more, all_kept) = other.read(cx).map(|wb| wb.agents_at_work(cx)).unwrap_or((0, true));
                agents += more;
                kept &= all_kept;
            }
        }
        if agents == 0 {
            return false;
        }
        let question = match leaving {
            Leaving::Window => crate::questions::close_window_with_agents(agents),
            Leaving::App(_) => crate::questions::quit_with_agents(agents, Some(minutes).filter(|minutes| kept && *minutes > 0)),
        };
        let answer = question.ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Some(0) {
                this.update_in(cx, |this, window, cx| match leaving {
                    Leaving::Window => this.close_window(window, cx),
                    Leaving::App(mode) => this.quit_asking_about_changes(mode, window, cx),
                })
                .ok();
            }
        })
        .detach();
        true
    }

    /// The window's close button. `true`: nothing holds it, and the window may go.
    pub(crate) fn may_close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Not in the middle of swapping a new version in: the last window would end the app, another one would lose the result.
        if self.hold_close_for_install(window, cx) || self.ask_before_ending_agents(Leaving::Window, window, cx) {
            return false;
        }
        // Hot exit: back up and close. If it's off and the buffer is dirty, ask.
        if !self.prepare_quit(cx) {
            self.confirm_close(Self::leave_window, window, cx);
            return false;
        }
        // The next project in the rail takes this window's place (else the screen would empty).
        self.rail_hand_over(window, cx);
        true
    }

    /// The next project in the rail takes this window's place, and this window goes.
    fn leave_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.rail_hand_over(window, cx);
        window.remove_window();
    }

    /// Closes the window, or asks about its unsaved changes first.
    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prepare_quit(cx) {
            self.leave_window(window, cx);
        } else {
            self.confirm_close(Self::leave_window, window, cx);
        }
    }
}

#[cfg(test)]
#[path = "workbench_closing_tests.rs"]
mod tests;
