//! What floats over the terminal's text: the way through commands and messages and back to the end, where a hovered link goes, the hint about
//! selecting text while a program reads the mouse, and the light bulb on a failed command's mark when it has quick fixes.

use gpui::AnyElement;

use super::steps::StepControls;
use super::*;

/// Side of a control that moves through the terminal.
pub(super) const STEP_SIZE: f32 = 26.;
/// Narrower terminals show the number of new lines without a word.
const WORDS_COLUMNS: usize = 45;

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
        out.extend(self.step_controls().map(|controls| self.step_buttons(controls, p, cx)));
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

    /// Up, down and to the end, in the lower right corner. The keyboard has commands for the same.
    fn step_buttons(&self, controls: StepControls, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let surface = crate::i18n::t("Terminal");
        let terminal = cx.entity_id();
        let p = *p;
        let button = |id: &'static str, glyph: &'static str, label: String, enabled: bool| {
            let tip: SharedString = label.clone().into();
            let button = div()
                .id(id)
                .debug_selector(move || id.into())
                .h(px(STEP_SIZE))
                .min_w(px(STEP_SIZE))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .gap(px(theme::SPACE[2]))
                .rounded(px(theme::radius::SM))
                .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(c(p.surface_hover))).active(|d| d.bg(c(p.surface_active))))
                .when(!enabled, |d| d.opacity(0.4))
                .child(crate::ui::icon(glyph, 14., p.text))
                .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into());
            let mut control = crate::a11y_controls::Control::button(surface, format!("{id}-{terminal}"), label, |_, _| {});
            control.disabled = !enabled;
            (button, control)
        };
        let step = |previous: bool, cx: &mut Context<Self>| {
            let (id, glyph, label) = if previous {
                ("terminal-step-up", "chevron-up", crate::i18n::t("Previous Command or Message"))
            } else {
                ("terminal-step-down", "chevron-down", crate::i18n::t("Next Command or Message"))
            };
            let (button, control) = button(id, glyph, label.into(), self.can_step(previous));
            crate::a11y_controls::press_on(button, control, cx, move |this, _, cx| this.step(previous, cx))
        };
        let new = self.new_lines();
        let end = |cx: &mut Context<Self>| {
            let label = if new == 0 {
                crate::i18n::t("To the End").to_string()
            } else {
                crate::i18n::tn("To the End: {} new line", "To the End: {} new lines", new, &[])
            };
            let (button, control) = button("terminal-to-end", "arrow-down", label, true);
            let button = button.when(new > 0, |d| {
                let count = if self.size.cols < WORDS_COLUMNS { new.to_string() } else { crate::i18n::tn("{} new line", "{} new lines", new, &[]) };
                d.px(px(theme::SPACE[3])).child(count)
            });
            crate::a11y_controls::press_on(button, control, cx, |this, _, cx| this.go_to_end(cx))
        };
        // Above the line that says that the program ended.
        let below = if self.exit.is_some() || self.error.is_some() || self.waits_for_its_shell() { self.metrics.1 + theme::SPACE[2] * 2. } else { 0. };
        div()
            .id("terminal-steps")
            .debug_selector(|| "terminal-steps".into())
            .absolute()
            .bottom(px(theme::SPACE[3] + below))
            .right(px(theme::SPACE[5]))
            // The keyboard stays where it is, and neither a selection nor the program gets the click.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .p(px(1.))
            .rounded(px(theme::radius::MD))
            .border_1()
            .border_color(c(p.border_input))
            .bg(c(p.surface_raised))
            .shadow_md()
            .font_family(crate::ui::UI_FONT)
            .text_size(px(crate::ui::text::XS.0))
            .text_color(c(p.text))
            .when(controls != StepControls::ProgramEnd, |d| d.child(step(true, cx)))
            .when(controls == StepControls::Scrolled, |d| d.child(step(false, cx)))
            .when(controls != StepControls::AtEnd, |d| d.child(end(cx)))
            .into_any_element()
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
