//! What the program in the terminal reports about its own work (OSC 7501) and whom it tells: the tab, the project and, when
//! nobody looks, a notice.

use super::*;
use crate::terminal_status::{AgentState, Need, SUPPORTED, StatusReport};

/// A program can change its state as often as it likes, but causes a notice at most this often. The last
/// state is always told: one that comes sooner waits.
const NOTICE_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

impl TerminalView {
    /// What the program last reported; `None`: it reports nothing.
    pub fn agent_state(&self) -> Option<AgentState> {
        self.status.state()
    }

    pub(super) fn on_status(&mut self, report: StatusReport) {
        let before = self.agent_state();
        let mut message = None;
        match report {
            StatusReport::Query => {
                self.settle_output();
                return self.events.send_event(TermEvent::PtyWrite(SUPPORTED.into()));
            }
            StatusReport::Clear { id } => self.status.clear(id.as_deref()),
            StatusReport::State { id, state, message: said, app } => {
                self.status.set(id, state, app);
                message = said;
            }
        }
        self.state_changed(before, message);
    }

    /// The command ended or a prompt came: a killed program no longer says so itself.
    pub(super) fn agent_ended(&mut self) {
        let before = self.agent_state();
        self.status.program_ended();
        self.state_changed(before, None);
    }

    /// The person typed: a result was read.
    pub(super) fn agent_answered(&mut self, cx: &mut Context<Self>) {
        if self.status.answered() {
            cx.emit(TerminalEvent::ActivityChanged);
        }
    }

    fn state_changed(&mut self, before: Option<AgentState>, message: Option<String>) {
        let now = self.agent_state();
        if now == before {
            return;
        }
        self.marks.activity_changed = true;
        match (before, now) {
            // It goes on after an answer: that was no new message.
            (Some(AgentState::Waiting(_)), Some(AgentState::Working)) => {}
            (_, Some(AgentState::Working)) => self.note_message(),
            _ => self.drop_draft(),
        }
        let waits = |state: Option<AgentState>| matches!(state, Some(AgentState::Waiting(_)));
        // It goes on: the call was answered, the result read.
        let over = match self.marks.unseen {
            Some(Finished::Attention) => waits(before) && !waits(now),
            Some(Finished::AgentTurn) => now == Some(AgentState::Working),
            _ => false,
        };
        if over {
            self.marks.unseen = None;
        }
        // What was still to be said is said of this state, or no longer true.
        let untold = self.notice_waiting.take().is_some();
        // Reported before a reconnect: known then.
        if self.replaying {
            return;
        }
        let known = self.marks.unseen;
        let (flag, text) = match now {
            Some(AgentState::Waiting(need)) => (Finished::Attention, need_text(need)),
            Some(AgentState::Done) => (Finished::AgentTurn, ""),
            Some(AgentState::Failed) => (Finished::Failed, crate::i18n::t("Failed")),
            _ => return,
        };
        self.marks.unseen = known.max(Some(flag));
        // Its bell, notification or hook may have come first and said it; a failure before this one is another.
        let said = known == Some(flag) || known == Some(Finished::Attention);
        if !said || untold || flag == Finished::Failed {
            self.notice_waiting = Some(message.unwrap_or_else(|| text.into()));
        }
    }

    /// Says what the program's state asks for: at once, or when `NOTICE_EVERY` has passed since the last notice.
    pub(super) fn tell_state(&mut self, cx: &mut Context<Self>) {
        if self.notice_waiting.is_none() {
            return;
        }
        let since = self.status_told.map_or(NOTICE_EVERY, |told| told.elapsed());
        if since >= NOTICE_EVERY {
            return self.tell_now(cx);
        }
        if std::mem::replace(&mut self.notice_timer, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_EVERY - since).await;
            this.update(cx, |t, cx| {
                t.notice_timer = false;
                t.tell_now(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Nothing when the terminal was looked at meanwhile.
    fn tell_now(&mut self, cx: &mut Context<Self>) {
        let Some(message) = self.notice_waiting.take().filter(|_| self.marks.unseen.is_some()) else { return };
        self.status_told = Some(std::time::Instant::now());
        if self.agent_state() != Some(AgentState::Done) {
            cx.emit(TerminalEvent::Attention(Some(message)));
        } else if cx.global::<crate::settings::Settings>().terminal_notifications {
            cx.emit(TerminalEvent::AgentTurnComplete);
        }
    }
}

/// What a waiting program needs, in words.
fn need_text(need: Need) -> &'static str {
    match need {
        Need::Permission => crate::i18n::t("Waiting for your permission"),
        Need::Question => crate::i18n::t("Has a question for you"),
        Need::SignIn => crate::i18n::t("Waiting for you to sign in"),
        Need::Unsaid => crate::i18n::t("Waiting for you"),
    }
}

/// A state in words.
pub fn state_text(state: AgentState) -> &'static str {
    match state {
        AgentState::Idle => crate::i18n::t("Idle"),
        AgentState::Working => crate::i18n::t("Working"),
        AgentState::Done => crate::i18n::t("Done"),
        AgentState::Failed => crate::i18n::t("Failed"),
        AgentState::Waiting(need) => need_text(need),
    }
}

#[cfg(test)]
#[path = "terminal_agent_tests.rs"]
mod tests;
