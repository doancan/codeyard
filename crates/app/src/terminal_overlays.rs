//! What floats over the terminal's text: the way back to the live screen, where a hovered link goes, and the hint about
//! selecting text while a program reads the mouse.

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
        if self.shift_hint {
            out.push(chip(p).top(px(theme::SPACE[2])).right(px(theme::SPACE[4])).child(crate::i18n::t("Hold Shift or ⌥ to select text")).into_any_element());
        }
        out
    }
}
