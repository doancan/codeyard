//! Workbench: the card that edits the whole message of a squashed commit (#324). The messages of the squashed commits
//! come in order, ready to be edited as one text; ⌘↵ (Ctrl+↵) squashes, Return is a line break, Esc closes the card and
//! nothing happens. The rewrite itself is `workbench_rewrite.rs`.

use gpui::{FocusHandle, Subscription, deferred, relative};

use super::*;
use crate::i18n::t;
use crate::input::{FieldEvent, TextField};
use crate::ui::ca;

/// What the card is editing the message for: the run it squashes (or the one commit it rewords) and the branch tip the run was
/// read at.
pub(in crate::workbench) struct MessageDialog {
    field: Entity<TextField>,
    run: Vec<String>,
    /// *Reword…*: `run` is the one commit whose message is edited.
    reword: bool,
    tip: String,
    repo: Option<crate::scm::Target>,
    /// What had the keyboard when the card opened.
    back: Option<FocusHandle>,
    _sub: Subscription,
}

impl MessageDialog {
    /// Title, hint under the field, the button that does it, and the field's name for a screen reader.
    fn texts(&self) -> (String, &'static str, &'static str, String) {
        if self.reword {
            let short = self.run.first().map_or("", |h| &h[..h.len().min(7)]);
            (
                crate::i18n::tf("Reword commit {}", &[&short]),
                t("↵ for a new line, ⌘↵ to reword, Esc to cancel"),
                t("Reword"),
                crate::i18n::tr("Message of the commit").to_string(),
            )
        } else {
            (
                crate::i18n::tf("Squash {} commits into one", &[&self.run.len()]),
                t("↵ for a new line, ⌘↵ to squash, Esc to cancel"),
                t("Squash"),
                crate::i18n::tr("Message of the squashed commit").to_string(),
            )
        }
    }
}

impl Workbench {
    /// Open the card with `message` in it, to squash `run` (oldest first) of the branch at `tip` in `repo`.
    pub(super) fn show_squash_message(
        &mut self,
        message: &str,
        run: Vec<String>,
        tip: String,
        repo: Option<crate::scm::Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vcs.message_dialog.is_some() {
            return;
        }
        let field = cx.new(|cx| TextField::new(crate::i18n::tr("Message of the squashed commit"), cx).modifier_submits());
        field.update(cx, |f, cx| f.set_text(message, cx));
        let _sub = cx.subscribe_in(&field, window, |this, _, event: &FieldEvent, window, cx| match event {
            FieldEvent::Submit => this.submit_squash_message(window, cx),
            FieldEvent::Escape => this.close_message_dialog(window, cx),
            FieldEvent::Changed | FieldEvent::SubmitAtCursor { .. } => {}
        });
        let back = window.focused(cx);
        window.focus(&field.focus_handle(cx));
        self.vcs.message_dialog = Some(MessageDialog { field, run, reword: false, tip, repo, back, _sub });
        cx.notify();
    }

    /// The card with the message of `hash` in it, to reword it (the branch was at `tip` in `repo`).
    pub(super) fn show_reword_message(
        &mut self,
        message: &str,
        hash: String,
        tip: String,
        repo: Option<crate::scm::Target>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_squash_message(message, vec![hash], tip, repo, window, cx);
        if let Some(d) = self.vcs.message_dialog.as_mut() {
            d.reword = true;
        }
    }

    fn submit_squash_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.vcs.message_dialog.take() else { return };
        let message = d.field.read(cx).text().to_string();
        if message.trim().is_empty() {
            // Kept open: what was typed is not lost to an empty message.
            let empty = if d.reword { t("The message of the commit cannot be empty.") } else { t("The message of the squashed commit cannot be empty.") };
            self.vcs.message_dialog = Some(d);
            self.notify_rewrite_failed(empty.to_string(), cx);
            return;
        }
        self.restore_focus_after_message(d.back.clone(), window);
        if d.reword {
            if let Some(hash) = d.run.into_iter().next() {
                self.finish_reword(hash, d.tip, d.repo, message, cx);
            }
        } else {
            self.finish_squash(d.run, d.tip, d.repo, message, cx);
        }
    }

    pub(super) fn close_message_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.vcs.message_dialog.take() {
            self.restore_focus_after_message(d.back, window);
            cx.notify();
        }
    }

    fn restore_focus_after_message(&self, back: Option<FocusHandle>, window: &mut Window) {
        window.focus(&back.unwrap_or_else(|| self.focus_handle.clone()));
    }

    /// The modal card with a scrim behind it, or `None` while no message is being edited.
    pub(in crate::workbench) fn message_dialog(&self, p: &Palette, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let d = self.vcs.message_dialog.as_ref()?;
        let muted = c(p.text_muted);
        let (title, hint, action, _) = d.texts();
        let submit = cx.listener(|this, _, window, cx| this.submit_squash_message(window, cx));
        let cancel = cx.listener(|this, _, window, cx| this.close_message_dialog(window, cx));
        let buttons = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(theme::SPACE[4]))
            .child(div().flex_1().min_w_0().text_size(px(text::XS.0)).text_color(muted).child(hint))
            .child(crate::editor::button("squash-message-cancel", t("Cancel"), false, p, move |e, window, cx| cancel(e, window, cx)))
            .child(crate::editor::button("squash-message-submit", action, true, p, move |e, window, cx| submit(e, window, cx)));
        let card = div()
            .id("squash-message-dialog")
            .debug_selector(|| "squash-message-dialog".into())
            .w(px(560.))
            .max_w(relative(0.92))
            .max_h(relative(0.92))
            .flex()
            .flex_col()
            .gap(px(theme::SPACE[5]))
            .p(px(theme::SPACE[7]))
            .bg(c(p.surface_raised))
            .border_1()
            .border_color(c(p.border))
            .rounded(px(theme::radius::LG))
            .shadow_lg()
            .text_size(px(text::BASE.0))
            .text_color(c(p.text))
            .occlude()
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
            .child(
                div()
                    .id("squash-message-field")
                    .min_h(px(140.))
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .px(px(theme::SPACE[4]))
                    .py(px(theme::SPACE[3]))
                    .rounded(px(theme::radius::MD))
                    .bg(c(p.bg))
                    .border_1()
                    .border_color(c(p.border))
                    .child(d.field.clone()),
            )
            .child(buttons);
        Some(deferred(
            div()
                .id("squash-message-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(ca(0x000000, 0.45))
                .occlude()
                .child(card),
        ))
    }

    /// What a screen reader gets while the card is open: a modal dialog with the message field and its two buttons.
    pub(in crate::workbench) fn message_dialog_snap(&self, window: &Window, cx: &App) -> Option<super::a11y::DialogSnap> {
        let d = self.vcs.message_dialog.as_ref()?;
        let (title, hint, action, label) = d.texts();
        Some(super::a11y::DialogSnap {
            title,
            description: hint.to_string(),
            progress: None,
            buttons: vec![t("Cancel").to_string(), action.to_string()],
            focused: None,
            field: Some(super::a11y::DialogField { label, text: d.field.read(cx).text().to_string(), focused: d.field.focus_handle(cx).is_focused(window) }),
        })
    }

    /// A screen reader moves to the message field.
    pub(in crate::workbench) fn focus_message_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = &self.vcs.message_dialog {
            window.focus(&d.field.focus_handle(cx));
        }
    }

    /// A screen reader presses a button of the card. The tree may be old: it acts only when that button still has that name.
    pub(in crate::workbench) fn press_message_button(&mut self, label: Option<&str>, press: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !press {
            return;
        }
        let action = self.vcs.message_dialog.as_ref().map(|d| d.texts().2);
        match label {
            Some(l) if Some(l) == action => self.submit_squash_message(window, cx),
            Some(l) if l == t("Cancel") => self.close_message_dialog(window, cx),
            _ => {}
        }
    }

    #[cfg(test)]
    pub fn message_dialog_text_for_test(&self, cx: &App) -> Option<String> {
        self.vcs.message_dialog.as_ref().map(|d| d.field.read(cx).text().to_string())
    }

    #[cfg(test)]
    pub fn message_dialog_field_for_test(&self) -> Option<Entity<TextField>> {
        self.vcs.message_dialog.as_ref().map(|d| d.field.clone())
    }
}
