//! Source Control: the one-time question about pulling by itself (`git.autoPull`). Shown above the commit box when the branch
//! has commits to pull and automatic pull is off; non-modal, so nothing waits for it. "Pull Automatically" turns the setting
//! on, "Not Now" hides it until the next start, "Don't Ask Again" for good (the workbench keeps that answer).

use gpui::{Context, div, prelude::*, px};

use super::{ScmEvent, ScmPanel};
use crate::a11y_controls::{Control, click_on, said};
use crate::git::Status;
use crate::i18n::t;
use crate::ui::{self, c, icon, text};

/// The answer to the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoPullChoice {
    /// Set `git.autoPull` to `always`.
    Enable,
    /// Not until the next start.
    NotNow,
    /// Never again.
    Never,
}

/// What the user said to the question so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoPullOffer {
    /// "Not Now" in this session.
    pub declined: bool,
    /// "Don't Ask Again", remembered across starts.
    pub never: bool,
}

/// Whether to ask: automatic pull is off, the branch tracks an upstream that has commits it lacks, and the user has not said no.
pub(crate) fn offer_auto_pull(auto_pull: &str, st: &Status, offer: AutoPullOffer) -> bool {
    auto_pull == "off" && st.upstream.is_some() && st.behind > 0 && !offer.declined && !offer.never
}

impl ScmPanel {
    /// "Don't Ask Again" as the workbench remembers it.
    pub fn set_auto_pull_never(&mut self, never: bool, cx: &mut Context<Self>) {
        if self.auto_pull_offer.never != never {
            self.auto_pull_offer.never = never;
            cx.notify();
        }
    }

    /// A button of the question: "Not Now" and "Don't Ask Again" hide it here at once; the workbench does the rest.
    pub fn answer_auto_pull(&mut self, which: AutoPullChoice, cx: &mut Context<Self>) {
        if which != AutoPullChoice::Enable {
            self.auto_pull_offer.declined = true;
        }
        cx.emit(ScmEvent::AutoPull(which));
        cx.notify();
    }

    #[cfg(test)]
    pub fn auto_pull_offered(&self, cx: &gpui::App) -> bool {
        self.status.as_deref().is_some_and(|st| offer_auto_pull(&cx.global::<crate::settings::Settings>().git_auto_pull, st, self.auto_pull_offer))
    }

    pub(super) fn auto_pull_banner(&self, st: &Status, p: &ui::Palette, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let setting = cx.try_global::<crate::settings::Settings>().map_or("off", |s| s.git_auto_pull.as_str());
        if !offer_auto_pull(setting, st, self.auto_pull_offer) {
            return None;
        }
        let surface = t("Source Control");
        let choice = |id: &'static str, label: &'static str, primary: bool, which: AutoPullChoice| {
            let (bg, fg) = if primary { (p.accent, p.on_accent) } else { (p.surface_hover, p.text) };
            let el = div()
                .id(id)
                .flex_none()
                .whitespace_nowrap()
                .h(px(22.))
                .px(px(theme::SPACE[3]))
                .flex()
                .items_center()
                .rounded(px(theme::radius::SM))
                .bg(c(bg))
                .text_color(c(fg))
                .cursor_pointer()
                .hover(|d| d.opacity(0.9))
                .child(label);
            click_on(el, Control::button(surface, id, label, |_, _| {}), cx, move |this: &mut Self, _, _, cx| this.answer_auto_pull(which, cx))
        };
        let message = t("Pull automatically when others push? Only a branch with no commits or changes of its own is moved.");
        Some(
            div()
                .id("scm-auto-pull")
                .flex()
                .flex_col()
                .gap(px(theme::SPACE[3]))
                .p(px(theme::SPACE[3]))
                .rounded(px(theme::radius::SM))
                .bg(c(p.surface_raised))
                .border_1()
                .border_color(c(p.border))
                .text_size(px(text::XS.0))
                .child(div().flex().items_start().gap(px(theme::SPACE[2])).child(div().flex_none().pt(px(1.)).child(icon("info", 14., p.info))).child(
                    div().flex_1().min_w_0().relative().text_color(c(p.text)).child(message).child(said(
                        surface,
                        "scm-auto-pull",
                        accesskit::Role::Label,
                        message,
                    )),
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(theme::SPACE[2]))
                        .child(choice("scm-auto-pull-enable", t("Pull Automatically"), true, AutoPullChoice::Enable))
                        .child(choice("scm-auto-pull-not-now", t("Not Now"), false, AutoPullChoice::NotNow))
                        .child(choice("scm-auto-pull-never", t("Don't Ask Again"), false, AutoPullChoice::Never)),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn behind(n: u32) -> Status {
        Status { upstream: Some("origin/main".into()), behind: n, ..Default::default() }
    }

    #[test]
    fn asked_only_while_automatic_pull_is_off_and_there_is_something_to_pull() {
        let fresh = AutoPullOffer::default();
        assert!(offer_auto_pull("off", &behind(2), fresh));
        assert!(!offer_auto_pull("off", &behind(0), fresh), "nothing to pull: nothing to ask");
        assert!(!offer_auto_pull("always", &behind(2), fresh), "already on");
        assert!(!offer_auto_pull("open", &behind(2), fresh), "on, when a folder opens");
        let unpublished = Status { upstream: None, behind: 2, ..Default::default() };
        assert!(!offer_auto_pull("off", &unpublished, fresh), "no upstream to pull from");
    }

    #[test]
    fn not_now_and_dont_ask_again_keep_it_away() {
        assert!(!offer_auto_pull("off", &behind(1), AutoPullOffer { declined: true, never: false }));
        assert!(!offer_auto_pull("off", &behind(1), AutoPullOffer { declined: false, never: true }));
    }
}
