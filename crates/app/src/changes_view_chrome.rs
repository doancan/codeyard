//! What surrounds the page's list: its header (title, totals, the last operation's result, the change counter with its
//! buttons, Reload) and the message shown while it reads or when nothing changed.

use gpui::{Context, SharedString, Stateful, Window, div, prelude::*, px};

use super::{ChangesEvent, ChangesView, SURFACE};
use crate::a11y_controls::{self, Control};
use crate::i18n::{t, tf, tn};
use crate::ui::{self, c, icon, text};

fn tooltip(text: String) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| crate::workbench::Tooltip(text.clone())).into()
}

fn separator(p: ui::Palette) -> gpui::Div {
    div().w(px(1.)).h(px(14.)).flex_none().bg(c(p.border))
}

impl ChangesView {
    /// Digits of the largest line number on the page (at least three).
    pub(super) fn digits(&self) -> usize {
        let lines = self.files.iter().filter_map(|f| f.text()).map(|t| t.model.left.len().max(t.model.right.len())).max().unwrap_or(0);
        lines.to_string().len().max(3)
    }

    /// A small icon button of the header; `enabled` false dims it and ignores clicks.
    #[allow(clippy::too_many_arguments)]
    fn tool_button(
        &self,
        id: &'static str,
        glyph: &'static str,
        label: &str,
        tip: String,
        enabled: bool,
        p: ui::Palette,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<gpui::Div> {
        let el = div().id(id);
        // A disabled button is not a Tab stop.
        let el = if enabled { crate::sections::tabbable(el, &p, crate::ui::keyboard_focus(cx)) } else { el };
        let el = el
            .size(px(22.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(theme::radius::SM))
            .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(c(p.surface_hover))))
            .when(!enabled, |d| d.opacity(0.4))
            .child(icon(glyph, 14., p.text_muted))
            .tooltip(tooltip(tip));
        let mut control = Control::button(SURFACE, id, label, |_, _| {});
        control.disabled = !enabled;
        a11y_controls::press_on(el, control, cx, move |this, w, cx| {
            if enabled {
                f(this, w, cx)
            }
        })
    }

    /// What was done last, or what is being done.
    fn status(&self, p: ui::Palette) -> Option<gpui::Div> {
        let row = div().flex().items_center().gap(px(theme::SPACE[3])).min_w_0();
        if self.busy {
            return Some(row.child(ui::spinner("changes-busy", 12., p.text_muted)).child(div().text_color(c(p.text_muted)).child(t("Working…"))));
        }
        let (message, failed) = self.outcome.as_ref()?;
        Some(
            row.child(icon(if *failed { "alert" } else { "circle-check" }, 13., if *failed { p.danger } else { p.success }))
                .child(div().truncate().text_color(c(if *failed { p.danger } else { p.text })).child(message.clone()))
                .child(a11y_controls::said(SURFACE, "outcome", accesskit::Role::Status, message.to_string())),
        )
    }

    pub(super) fn header(&self, p: ui::Palette, cx: &mut Context<Self>) -> gpui::Div {
        let loaded = self.files.iter().filter_map(|f| f.text());
        let (added, removed) = loaded.fold((0, 0), |(a, r), t| (a + t.model.stats.0, r + t.model.stats.1));
        // A file with changes in both sections is one file.
        let files = self.files.iter().map(|f| f.path.as_str()).collect::<std::collections::BTreeSet<_>>().len();
        let changes = self.flat.targets.len();
        let at = self.current.min(changes.saturating_sub(1));
        let counter = if changes == 0 { String::new() } else { tf("{} of {}", &[&(at + 1), &changes]) };
        let has_changes = changes > 0;
        let prev_keys = if cfg!(target_os = "macos") { "⇧F7" } else { "Shift+F7" };
        let summary = tn("{} file", "{} files", files, &[]);
        div()
            .h(px(super::HEADER_H))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .px(px(theme::SPACE[6]))
            .border_b_1()
            .border_color(c(p.border))
            .font_family(ui::UI_FONT)
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .relative()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[3]))
                    .child(icon("git-compare", 14., p.text_muted))
                    .child(div().flex_none().text_color(c(p.text)).child(self.title()))
                    .when(!self.loading, |d| d.child(div().flex_none().child(summary.clone())))
                    .children(self.status(p).map(|s| div().min_w_0().overflow_hidden().child(s))),
            )
            .child(a11y_controls::said(SURFACE, "summary", accesskit::Role::Heading, format!("{} · {summary}", self.title())))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[3]))
                    .child(self.tool_button(
                        "changes-prev",
                        "chevron-up",
                        t("Previous change"),
                        tf("{} ({})", &[&t("Previous change"), &prev_keys]),
                        has_changes,
                        p,
                        cx,
                        |this, w, cx| this.jump(false, w, cx),
                    ))
                    .child(div().flex_none().min_w(px(40.)).flex().justify_center().text_color(c(p.text)).child(counter))
                    .child(self.tool_button(
                        "changes-next",
                        "chevron-down",
                        t("Next change"),
                        tf("{} ({})", &[&t("Next change"), &"F7"]),
                        has_changes,
                        p,
                        cx,
                        |this, w, cx| this.jump(true, w, cx),
                    ))
                    .when(has_changes, |d| {
                        d.child(a11y_controls::said(SURFACE, "counter", accesskit::Role::Status, tf("Change {} of {}", &[&(at + 1), &changes])))
                    })
                    .child(separator(p))
                    .child(div().flex_none().text_color(c(p.success)).child(format!("+{added}")))
                    .child(div().flex_none().text_color(c(p.danger)).child(format!("−{removed}")))
                    .child(separator(p))
                    .child(self.tool_button(
                        "changes-reload",
                        "refresh-cw",
                        t("Reload"),
                        t("Read the changes again").to_string(),
                        !self.loading && !self.busy,
                        p,
                        cx,
                        |_, _, cx| cx.emit(ChangesEvent::Reload),
                    )),
            )
    }

    /// The message in place of the list: reading, or nothing to show.
    pub(super) fn state_message(&self, glyph: Option<&'static str>, message: &'static str, p: ui::Palette) -> gpui::Div {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(theme::SPACE[4]))
            .font_family(ui::UI_FONT)
            .text_size(px(text::SM.0))
            .text_color(c(p.text_muted))
            .child(match glyph {
                Some(glyph) => icon(glyph, 28., p.success).into_any_element(),
                None => ui::spinner("changes-loading", 20., p.text_muted),
            })
            .child(div().relative().child(message).child(a11y_controls::said(SURFACE, "state", accesskit::Role::Status, message)))
    }
}
