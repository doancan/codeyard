//! Workbench: turning automatic pull (`git.autoPull`) on, as VS Code offers it. A one-time question as a notice with three
//! buttons when commits to pull first show up while it is off, the "Pull Automatically" toggle of the Source Control "…" menu
//! and the palette, and the rule that an automatic pull that has to wait says why once, not after every fetch.

use gpui::{Context, Window};

use super::super::notifications_glue::model::{Action, NoticeAction, NoticeSource, Notification, Severity};
use super::super::{GitToggleAutoPull, Workbench};
use crate::git::{AutoPullChoice, Status};
use crate::settings::Settings;

/// The stored answer "Don't Ask Again" (kept in the state database, like other one-time choices).
const OFFER_KEY: &str = "git.autoPull.offer";
const NEVER: &str = "never";
/// The question's notification id: posting it again replaces it instead of adding a second one.
const OFFER_ID: &str = "git-auto-pull-offer";

/// Whether the user said "Don't Ask Again" to the question.
fn auto_pull_never(state: Option<&state::State>) -> bool {
    state.and_then(|s| s.get(OFFER_KEY)).as_deref() == Some(NEVER)
}

/// Whether to ask: automatic pull is off, the branch tracks an upstream that has commits it lacks and has none of its own (an
/// automatic pull only fast-forwards, so a diverged branch would gain nothing from it), and it was not asked yet in this
/// session (whatever the answer was; "Don't Ask Again" is checked after this, so the state is read only when it matters).
fn offer_auto_pull(auto_pull: &str, st: &Status, asked: bool) -> bool {
    auto_pull == "off" && st.upstream.is_some() && st.behind > 0 && st.ahead == 0 && !asked
}

/// The question: an information notice with the three answers, which stays until it is answered or closed.
fn offer_notification() -> Notification {
    Notification::new(
        Severity::Info,
        NoticeSource::Git,
        crate::i18n::t("Pull automatically when others push? Only a branch with no commits or changes of its own is moved."),
    )
    .id(OFFER_ID)
    .sticky()
    .action(NoticeAction::AutoPull(AutoPullChoice::Enable))
    .action(NoticeAction::AutoPull(AutoPullChoice::NotNow))
    .action(NoticeAction::AutoPull(AutoPullChoice::Never))
}

/// Whether a note about an automatic pull that is waiting also shows as a notice: once, when the reason appears or changes,
/// not on every fetch while it stays. `lasting`: a reason the user has to act on (changes in the tree, commits of the branch's
/// own, a failure); a busy repository (a lock, a rebase under way) passes by itself and stays in the sync tooltip only.
pub(super) fn tell_wait(before: Option<&str>, now: Option<&str>, lasting: bool) -> bool {
    lasting && now.is_some() && now != before
}

impl Workbench {
    /// Called whenever the repository's status is read: asks once per session when there is something to pull.
    pub(in crate::workbench) fn consider_auto_pull_offer(&mut self, cx: &mut Context<Self>) {
        let Some(st) = self.vcs.status.clone() else { return };
        let Some(settings) = cx.try_global::<Settings>() else { return };
        if !offer_auto_pull(&settings.git_auto_pull, &st, self.vcs.sync.auto_pull_asked) {
            return;
        }
        self.vcs.sync.auto_pull_asked = true;
        if auto_pull_never(self.persist.state.as_ref()) {
            return;
        }
        self.notify_with(offer_notification());
        cx.notify();
    }

    /// A button of the question. The notice is gone already (pressing a button answers it). "Not Now" is asked again at the next
    /// start, as after closing the notice. Both noes say where to turn it on later.
    pub(in crate::workbench) fn auto_pull_chosen(&mut self, choice: AutoPullChoice, window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            AutoPullChoice::Enable => self.set_auto_pull(true, window, cx),
            AutoPullChoice::NotNow => self.say_where_auto_pull_is(cx),
            AutoPullChoice::Never => {
                self.say_where_auto_pull_is(cx);
                if let Some(Err(e)) = self.persist.state.as_ref().map(|s| s.set(OFFER_KEY, NEVER)) {
                    eprintln!("could not remember {OFFER_KEY}: {e}");
                }
            }
        }
    }

    fn say_where_auto_pull_is(&mut self, cx: &mut Context<Self>) {
        let text = crate::i18n::t("You can turn it on later: Pull Automatically in the … menu of Source Control, or git.autoPull in Settings.");
        // With its button it is a card: the status bar would cut the sentence.
        self.notify_with(
            Notification::new(Severity::Info, NoticeSource::Git, text)
                .action(Action { label: crate::i18n::tr("Open Settings"), command: "Preferences: Open Settings" }),
        );
        cx.notify();
    }

    /// Forget that it was asked, as a new session does, and look again.
    #[cfg(test)]
    pub fn ask_auto_pull_again_for_test(&mut self, cx: &mut Context<Self>) {
        self.vcs.sync.auto_pull_asked = false;
        self.consider_auto_pull_offer(cx);
    }

    /// Turned on some other way (the menu, the palette, the settings): the question has nothing left to ask.
    fn withdraw_auto_pull_offer(&mut self) {
        self.vcs.sync.auto_pull_asked = true;
        self.dismiss_notice_id(OFFER_ID);
    }

    /// *Git: Toggle Auto Pull* and the "Pull Automatically" item of the Source Control "…" menu: `off` ↔ `always`.
    pub(in crate::workbench) fn toggle_auto_pull(&mut self, _: &GitToggleAutoPull, window: &mut Window, cx: &mut Context<Self>) {
        let on = cx.global::<Settings>().git_auto_pull != "off";
        self.set_auto_pull(!on, window, cx);
    }

    /// Writes `git.autoPull` into the user's settings. Turned on, it looks at once instead of a whole fetch period later, so what
    /// others pushed comes in while the user still remembers asking for it.
    fn set_auto_pull(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on {
            self.withdraw_auto_pull_offer();
        }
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

    fn behind(n: u32) -> Status {
        Status { upstream: Some("origin/main".into()), behind: n, ..Default::default() }
    }

    #[test]
    fn asked_once_a_session_while_automatic_pull_is_off_and_there_is_something_to_pull() {
        assert!(offer_auto_pull("off", &behind(2), false));
        assert!(!offer_auto_pull("off", &behind(2), true), "asked already: not on every fetch");
        assert!(!offer_auto_pull("off", &behind(0), false), "nothing to pull: nothing to ask");
        assert!(!offer_auto_pull("off", &Status { ahead: 1, ..behind(2) }, false), "diverged: it could not fast-forward anyway");
        assert!(!offer_auto_pull("always", &behind(2), false), "already on");
        assert!(!offer_auto_pull("open", &behind(2), false), "on, when a folder opens");
        assert!(!offer_auto_pull("off", &Status { upstream: None, behind: 2, ..Default::default() }, false), "no upstream to pull from");
    }

    #[test]
    fn the_question_has_three_answers_and_waits_for_one() {
        let n = offer_notification();
        assert!(n.sticky && n.severity == Severity::Info);
        let answers: Vec<_> = n.action.iter().chain(&n.more).map(NoticeAction::label).collect();
        assert_eq!(answers, ["Pull Automatically", "Not Now", "Don't Ask Again"]);
        assert_eq!(n.id.as_deref(), Some(OFFER_ID), "posted again, it replaces itself");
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
