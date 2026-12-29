//! What floats over the terminal's text: the way back to the live screen, where a hovered link goes, the hint about
//! selecting text while a program reads the mouse, and the light bulb on a failed command's mark when it has quick fixes.

use gpui::AnyElement;

use super::*;

/// A small raised label over the text.
fn chip(p: &Palette) -> gpui::Div {
    div()
        .absolute()
        .px(px(theme::SPACE[3]))
        .py(px(theme::SPACE[1]))
        .rounded(px(theme::radius::SM))
        .bg(c(p.surface_raised))
        .text_color(c(p.text))
        .text_size(px(crate::ui::text::XS.0))
}

impl TerminalView {
    pub(super) fn floating(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        // Scrolled back into the history: a button to get back to the live screen.
        if self.term.grid().display_offset() > 0 && !self.term.mode().contains(TermMode::ALT_SCREEN) {
            out.push(
                chip(p)
                    .id("terminal-to-bottom")
                    .bottom(px(theme::SPACE[3]))
                    .right(px(theme::SPACE[5]))
                    .cursor(gpui::CursorStyle::PointingHand)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.scroll_by(Scroll::Bottom, cx);
                        }),
                    )
                    .child(crate::i18n::t("Jump to Bottom"))
                    .into_any_element(),
            );
        }
        if let Some(uri) = self.hover_uri.clone() {
            out.push(
                chip(p)
                    .bottom(px(theme::SPACE[3]))
                    .left(px(theme::SPACE[5]))
                    .max_w_full()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(uri)
                    .into_any_element(),
            );
        }
        if let Some(row) = self.quick_fix_row() {
            out.push(self.quick_fix_bulb(row, p, cx));
        }
        let upload = self.upload_bar(p, cx);
        let uploading = upload.is_some();
        out.extend(upload);
        if self.shift_hint && !uploading {
            out.push(chip(p).top(px(theme::SPACE[2])).right(px(theme::SPACE[4])).child(crate::i18n::t("Hold Shift or ⌥ to select text")).into_any_element());
        }
        out
    }

    /// The light bulb over the failed command's mark, in the left margin: a click lists the quick fixes (also *Terminal:
    /// Show Quick Fixes*, for the keyboard).
    fn quick_fix_bulb(&self, row: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let line_h = self.metrics.1;
        let size = (PAD_X - 2.).min(line_h);
        div()
            .id("terminal-quick-fixes")
            .debug_selector(|| "terminal-quick-fixes".into())
            .absolute()
            .left_0()
            .top(px(PAD_Y + line_h * row as f32))
            .w(px(PAD_X))
            .h(px(line_h))
            .flex()
            .items_center()
            .justify_center()
            .bg(c(p.bg))
            .cursor(gpui::CursorStyle::PointingHand)
            .tooltip(|_, cx| cx.new(|_| crate::workbench::Tooltip(crate::i18n::t("Show Quick Fixes").into())).into())
            // The terminal under it would start a selection.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(TerminalEvent::ShowQuickFixes)))
            .child(crate::ui::icon("lightbulb", size, p.warning))
            .into_any_element()
    }
}
