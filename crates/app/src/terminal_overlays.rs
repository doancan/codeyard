//! What floats over the terminal's text: the way through commands and messages and back to the end, where a hovered link goes, the hint about
//! selecting text while a program reads the mouse, and the light bulb on a failed command's mark when it has quick fixes.

use gpui::AnyElement;

use super::steps::StepControls;
use super::*;

/// Side of a control that moves through the terminal.
pub(super) const STEP_SIZE: f32 = 26.;
/// Narrower terminals show the number of new lines without a word.
const WORDS_COLUMNS: usize = 45;
/// Text area with room for all three step buttons and a long count; a narrower one keeps only the way to the bottom.
const STEPS_MIN_W: f32 = 150.;

/// Room for the find bar with its margin.
const FIND_BAR_H: f32 = 48.;

/// A small raised label over the text, cut with an ellipsis where the terminal is narrow.
fn chip(p: &Palette, label: impl IntoElement) -> gpui::Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .px(px(theme::SPACE[3]))
        .py(px(theme::SPACE[1]))
        .rounded(px(theme::radius::SM))
        .border_1()
        .border_color(c(p.border))
        .bg(c(p.surface_raised))
        .font_family(crate::ui::UI_FONT)
        .text_color(c(p.text))
        .text_size(px(crate::ui::text::XS.0))
        .child(label)
}

/// What a control does and the shortcut of the command that does the same.
pub(super) fn tip(label: &str, action: &dyn gpui::Action, cx: &App) -> SharedString {
    let command = crate::commands::Command { label: String::new(), run: crate::commands::Run::Action(action.boxed_clone()) };
    command.shortcut(cx).map_or_else(|| label.to_string(), |keys| format!("{label} ({keys})")).into()
}

/// The tooltip of a step button, over the group: at the pointer it would cover the buttons beside it.
struct StepTip {
    tip: Entity<crate::workbench::Tooltip>,
    /// The upper right corner of the button; `None`: at the pointer.
    over: Option<Point<Pixels>>,
}

impl Render for StepTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let place = gpui::anchored().snap_to_window().child(self.tip.clone());
        match self.over {
            Some(corner) => place.anchor(gpui::Corner::BottomRight).position(corner - gpui::point(px(0.), px(theme::SPACE[3]))),
            None => place,
        }
    }
}

impl TerminalView {
    pub(super) fn floating(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        out.extend(self.bottom_row(p, cx));
        if let Some(row) = self.quick_fix_row() {
            out.push(self.quick_fix_bulb(row, p, cx));
        }
        let hint =
            if cfg!(target_os = "macos") { crate::i18n::t("Hold Shift or ⌥ to select text") } else { crate::i18n::t("Hold Shift or Alt to select text") };
        let hint = || chip(p, hint).debug_selector(|| "terminal-shift-hint".into()).into_any_element();
        let notice = self.upload_bar(p, cx).or_else(|| self.shift_hint.then(hint));
        out.extend(notice.map(|notice| self.top_corner(notice, cx)));
        out
    }

    /// `notice` in the upper right corner, below what is there already: the find bar or the pinned command.
    fn top_corner(&self, notice: AnyElement, cx: &App) -> AnyElement {
        let taken = if self.find.is_some() {
            FIND_BAR_H
        } else if self.pinned_command(cx).is_some() {
            PAD_Y + self.metrics.1
        } else {
            0.
        };
        let side = px(theme::SPACE[2]);
        div().absolute().top(px(taken + theme::SPACE[2])).left(side).right(side).flex().justify_end().child(notice).into_any_element()
    }

    /// Where a hovered link goes, and the buttons beside it: a long address gives way to them.
    fn bottom_row(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let link = self.hover_uri.clone().map(|uri| chip(p, uri).debug_selector(|| "terminal-link".into()));
        let steps = self.step_controls().map(|controls| self.step_buttons(controls, p, cx));
        if link.is_none() && steps.is_none() {
            return None;
        }
        // Above the line that says that the program ended.
        let below = if self.exit.is_some() || self.error.is_some() || self.waits_for_its_shell() { self.metrics.1 + theme::SPACE[2] * 2. } else { 0. };
        let row = div()
            .absolute()
            .bottom(px(theme::SPACE[3] + below))
            .left(px(theme::SPACE[5]))
            .right(px(theme::SPACE[5]))
            .flex()
            .items_end()
            .gap(px(theme::SPACE[3]))
            .child(div().flex_1().min_w_0().flex().children(link))
            .children(steps);
        Some(row.into_any_element())
    }

    /// One step up, one down and to the bottom, in the lower right corner. The keyboard has commands for the same.
    fn step_buttons(&self, controls: StepControls, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let surface = crate::i18n::t("Terminal");
        let terminal = cx.entity_id();
        let p = *p;
        let button = |id: &'static str, glyph: &'static str, label: String, enabled: bool, action: &dyn gpui::Action, cx: &App| {
            let (tip, key) = (tip(&label, action, cx), format!("{id}-{terminal}"));
            let shown_key = key.clone();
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
                .tooltip(move |window, cx| {
                    let over = crate::a11y_controls::bounds_of(cx, window, "Terminal", &shown_key).map(|button| button.top_right());
                    let tip = cx.new(|_| crate::workbench::Tooltip(tip.clone()));
                    cx.new(|_| StepTip { tip, over }).into()
                });
            let mut control = crate::a11y_controls::Control::button(surface, key, label, |_, _| {});
            control.disabled = !enabled;
            (button, control)
        };
        let step = |previous: bool, cx: &mut Context<Self>| {
            let (id, glyph, label, action): (_, _, _, &dyn gpui::Action) = if previous {
                ("terminal-step-up", "chevron-up", crate::i18n::t("Go to Previous Command or Message"), &TermPrevCommand)
            } else {
                ("terminal-step-down", "chevron-down", crate::i18n::t("Go to Next Command or Message"), &TermNextCommand)
            };
            let (button, control) = button(id, glyph, label.into(), self.can_step(previous), action, cx);
            crate::a11y_controls::press_on(button, control, cx, move |this, _, cx| this.step(previous, cx))
        };
        let new = self.new_lines();
        let wide = self.size.cols as f32 * (self.grid.1 / px(1.)) >= STEPS_MIN_W;
        let end = |cx: &mut Context<Self>| {
            let label = if new == 0 {
                crate::i18n::t("Scroll to Bottom").to_string()
            } else {
                crate::i18n::tn("Scroll to Bottom: {} new line", "Scroll to Bottom: {} new lines", new, &[])
            };
            let (button, control) = button("terminal-to-end", "arrow-down", label, true, &TermScrollToBottom, cx);
            let button = button.when(new > 0, |d| {
                let count = if self.size.cols < WORDS_COLUMNS { new.to_string() } else { crate::i18n::tn("{} new line", "{} new lines", new, &[]) };
                d.px(px(theme::SPACE[3])).child(count)
            });
            crate::a11y_controls::press_on(button, control, cx, |this, _, cx| this.go_to_end(cx))
        };
        div()
            .id("terminal-steps")
            .debug_selector(|| "terminal-steps".into())
            .flex_none()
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
            .when(controls == StepControls::AtEnd || (controls == StepControls::Scrolled && wide), |d| d.child(step(true, cx)))
            .when(controls == StepControls::Scrolled && wide, |d| d.child(step(false, cx)))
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
