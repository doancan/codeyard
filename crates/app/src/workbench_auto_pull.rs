//! Workbench: turning automatic pull (`git.autoPull`) on from Source Control, as VS Code offers it. The answers to the panel's
//! one-time question (scm_auto_pull.rs), the "Pull Automatically" toggle of its "…" menu and the palette, and the rule that an
//! automatic pull that has to wait says why once, not after every fetch.

use gpui::{Context, Window};

use super::super::{GitToggleAutoPull, Workbench};
use crate::scm::AutoPullChoice;
use crate::settings::Settings;

/// The stored answer "Don't Ask Again" (kept in the state database, like other one-time choices).
const OFFER_KEY: &str = "git.autoPull.offer";
const NEVER: &str = "never";

/// Whether the user said "Don't Ask Again" to the question.
pub(in crate::workbench) fn auto_pull_never(state: Option<&state::State>) -> bool {
    state.and_then(|s| s.get(OFFER_KEY)).as_deref() == Some(NEVER)
}

/// Whether a note about an automatic pull that is waiting also shows as a notice: once, when the reason appears or changes,
/// not on every fetch while it stays. `lasting`: a reason the user has to act on (changes in the tree, commits of the branch's
/// own, a failure); a busy repository (a lock, a rebase under way) passes by itself and stays in the sync tooltip only.
pub(super) fn tell_wait(before: Option<&str>, now: Option<&str>, lasting: bool) -> bool {
    lasting && now.is_some() && now != before
}

impl Workbench {
    /// A button of the question in Source Control.
    pub(in crate::workbench) fn auto_pull_chosen(&mut self, choice: AutoPullChoice, window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            AutoPullChoice::Enable => self.set_auto_pull(true, window, cx),
            // The panel hides the question itself until the next start.
            AutoPullChoice::NotNow => {}
            AutoPullChoice::Never => {
                if let Some(Err(e)) = self.persist.state.as_ref().map(|s| s.set(OFFER_KEY, NEVER)) {
                    eprintln!("could not remember {OFFER_KEY}: {e}");
                }
                self.scm.update(cx, |s, cx| s.set_auto_pull_never(true, cx));
            }
        }
    }

    /// *Git: Toggle Auto Pull* and the "Pull Automatically" item of the Source Control "…" menu: `off` ↔ `always`.
    pub(in crate::workbench) fn toggle_auto_pull(&mut self, _: &GitToggleAutoPull, window: &mut Window, cx: &mut Context<Self>) {
        let on = cx.global::<Settings>().git_auto_pull != "off";
        self.set_auto_pull(!on, window, cx);
    }

    /// Writes `git.autoPull` into the user's settings. Turned on, it looks at once instead of a whole fetch period later, so what
    /// others pushed comes in while the user still remembers asking for it.
    fn set_auto_pull(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.write_setting("git.autoPull", serde_json::json!(if on { "always" } else { "off" }), window, cx);
        if on && cx.global::<Settings>().git_auto_pull != "off" {
            self.autofetch_now(window.is_window_active() || cfg!(test), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_automatic_pull_says_why_once() {
        let dirty = Some("Automatic pull is waiting: tracked files have changes");
        let diverged = Some("Automatic pull is waiting: this branch has commits the upstream does not");
        assert!(tell_wait(None, dirty, true), "the first time");
        assert!(!tell_wait(dirty, dirty, true), "not again on the next fetch");
        assert!(tell_wait(dirty, diverged, true), "a new reason is news");
        assert!(!tell_wait(dirty, None, true), "nothing to tell once it pulled");
        assert!(
            !tell_wait(None, Some("Automatic pull is waiting: a merge, rebase, cherry-pick or another git command is running"), false),
            "busy passes by itself"
        );
    }

    #[test]
    fn dont_ask_again_is_read_back_from_the_state() {
        let state = state::State::in_memory().expect("state");
        assert!(!auto_pull_never(Some(&state)));
        assert!(!auto_pull_never(None));
        state.set(OFFER_KEY, NEVER).unwrap();
        assert!(auto_pull_never(Some(&state)));
    }
}
