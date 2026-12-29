//! What the program in the terminal reports about its own work (OSC 7501) and whom it tells: the tab, the project and, when
//! nobody looks, a notice.

use super::*;
use crate::terminal_status::{AgentState, Need, SUPPORTED, StatusReport};

/// A program can change its state as often as it likes, but causes a notice at most this often.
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
        // Reported before a reconnect: known then.
        if self.replaying {
            return;
        }
        let may_tell = self.status_told.is_none_or(|told| told.elapsed() >= NOTICE_EVERY);
        match now {
            Some(AgentState::Waiting(need)) => {
                // Its bell or notification may have come first.
                let told = self.marks.unseen.replace(Finished::Attention) == Some(Finished::Attention);
                if may_tell && !told {
                    self.marks.attention = Some(Some(message.unwrap_or_else(|| need_text(need).into())));
                }
            }
            Some(AgentState::Done) if may_tell => self.marks.turn_complete = true,
            Some(AgentState::Failed) => {
                self.marks.unseen = self.marks.unseen.max(Some(Finished::Failed));
                if may_tell {
                    self.marks.attention = Some(Some(message.unwrap_or_else(|| crate::i18n::t("Failed").into())));
                }
            }
            _ => return,
        }
        if may_tell {
            self.status_told = Some(std::time::Instant::now());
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
