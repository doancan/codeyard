//! The floating debug toolbar over the editor groups.

use gpui::{AnyElement, Context, div, prelude::*, px};

use super::DebugStatus;
use crate::ui::{self, Palette, c, icon, layout, text};
use crate::workbench::Workbench;

impl Workbench {
    /// The floating toolbar while a session is live: continue or pause, step over, into and out, restart and stop. It
    /// follows the focused session and floats at the top of one group (`under_tabs`: below that group's tab strip), so
    /// it covers no divider between groups.
    pub(in crate::workbench) fn debug_toolbar(&self, under_tabs: bool, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dbg.cur().filter(|d| !matches!(d.status, DebugStatus::Ended(_)))?;
        let stopped = matches!(d.status, DebugStatus::Stopped(_));
        let running = d.status == DebugStatus::Running;
        let dim = |on: bool| if on { 1.0 } else { 0.35 };
        let bar = div()
            .id("debug-toolbar")
            .debug_selector(|| "debug-toolbar".into())
            .max_w_full()
            .flex()
            // In a group narrower than the toolbar the buttons go on a second row instead of being cut off.
            .flex_wrap()
            .justify_center()
            .items_center()
            .gap(px(theme::SPACE[1]))
            .p(px(theme::SPACE[1]))
            .rounded(px(theme::radius::MD))
            .border_1()
            .border_color(c(p.border))
            .bg(c(p.surface_raised))
            .shadow_md()
            .child(icon("bug-play", layout::ICON - 2., p.text_muted))
            .child(div().opacity(dim(stopped || running)).child(if running {
                ui::icon_button("dbg-pause", "pause", crate::i18n::t("Pause (F6)"), p).on_click(cx.listener(|this, _, _, cx| this.debug_control("pause", cx)))
            } else {
                ui::icon_button("dbg-continue", "play", crate::i18n::t("Continue (F5)"), p)
                    .on_click(cx.listener(|this, _, _, cx| this.debug_control("continue", cx)))
            }))
            .child(
                div().opacity(dim(stopped)).child(
                    ui::icon_button("dbg-over", "step-over", crate::i18n::t("Step Over (F10)"), p)
                        .on_click(cx.listener(|this, _, _, cx| this.debug_control("next", cx))),
                ),
            )
            .child(
                div().opacity(dim(stopped)).child(
                    ui::icon_button("dbg-into", "step-into", crate::i18n::t("Step Into (F11)"), p)
                        .on_click(cx.listener(|this, _, _, cx| this.debug_control("stepIn", cx))),
                ),
            )
            .child(
                div().opacity(dim(stopped)).child(
                    ui::icon_button("dbg-out", "step-out", crate::i18n::t("Step Out (⇧F11)"), p)
                        .on_click(cx.listener(|this, _, _, cx| this.debug_control("stepOut", cx))),
                ),
            )
            .child(
                ui::icon_button("dbg-restart", "rotate-ccw", crate::i18n::t("Restart (⇧⌘F5)"), p)
                    .on_click(cx.listener(|this, _, w, cx| this.restart_debugging(&crate::workbench::RestartDebugging, w, cx))),
            )
            .child(
                ui::icon_button("dbg-stop", "square", crate::i18n::t("Stop (⇧F5)"), p)
                    .on_click(cx.listener(|this, _, w, cx| this.stop_debugging(&crate::workbench::StopDebugging, w, cx))),
            )
            // Which session the buttons act on, when there are several.
            .when(self.dbg.sessions.len() > 1, |b| {
                b.child(div().px(px(theme::SPACE[2])).text_size(px(text::XS.0)).text_color(c(p.text_muted)).whitespace_nowrap().child(d.config.name.clone()))
            });
        Some(
            div()
                .absolute()
                .top(px((if under_tabs { layout::TABBAR_H } else { 0. }) + theme::SPACE[2]))
                .left_0()
                .right_0()
                .px(px(theme::SPACE[2]))
                .flex()
                .justify_center()
                .child(bar.on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()))
                .into_any_element(),
        )
    }
}
