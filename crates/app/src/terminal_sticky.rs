//! Sticky scroll: while the output of a command is on the screen and its prompt is above it, the command's row stays pinned
//! over the first row (`terminal.stickyScroll.enabled`). A click scrolls to the prompt, as *Go to Previous Command or Message* does.
//!
//! The row is found when the view is drawn, from the command marks alone, so output costs nothing more. It is shown only when
//! the mark is known to be right: a wrong command over someone's output is worse than none.

use gpui::{AnyElement, ClickEvent, EntityId};

use super::marks::MarkState;
use super::*;

/// A view with fewer rows keeps all of them for the output.
const MIN_ROWS: usize = 4;

/// Split terminals are drawn side by side, each with a row of its own.
fn control_key(terminal: EntityId) -> String {
    format!("sticky-command-{terminal}")
}

/// The command pinned over the output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Sticky {
    /// Recorded line of its prompt.
    prompt: i64,
    /// Its row as it stands in the terminal, prompt included.
    row: String,
    command: String,
    state: MarkState,
}

impl TerminalView {
    /// The command whose output fills the top of the view while its own row is above it.
    pub(super) fn sticky_command(&self) -> Option<Sticky> {
        // A full-screen program, or one that reads the mouse, draws its first row for itself and may want the click.
        if self.term.mode().intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE) || self.term.screen_lines() < MIN_ROWS {
            return None;
        }
        let top = self.history() - self.term.grid().display_offset() as i64 + self.marks.shift;
        let list = &self.marks.list;
        let at = list.iter().rposition(|m| m.output.is_some() && m.prompt < top)?;
        let mark = &list[at];
        let (output, row) = mark.output.as_ref()?;
        // A prompt that follows ends the output too, when the shell drew it again higher up (Ctrl+L) or a new shell came.
        let next = list.iter().skip(at + 1).map(|next| next.prompt);
        let end = next.chain(mark.end.map(|(end, _)| end)).min();
        // The last row of the output alone is not covered.
        if mark.unsure || *output > top || end.is_some_and(|end| end <= top + 1) {
            return None;
        }
        // A command of several rows or lines has only a part of itself on its last row.
        let command = mark.command.clone().filter(|command| row.contains(command.as_str()))?;
        if self.line_text(output - 1 - self.marks.shift).as_ref() != Some(row) {
            return None;
        }
        Some(Sticky { prompt: mark.prompt, row: row.clone(), command, state: mark.state()? })
    }

    /// The command that is pinned now.
    pub(super) fn pinned_command(&self, cx: &App) -> Option<Sticky> {
        // The find bar is over the same row, and so could be the match it shows.
        if self.find.is_some() || !cx.global::<crate::settings::Settings>().terminal_sticky_scroll {
            return None;
        }
        self.sticky_command()
    }

    pub(super) fn sticky_row(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Sticky { prompt, row, command, state } = self.pinned_command(cx)?;
        let line_h = self.metrics.1;
        let dot = 5.;
        let label = crate::i18n::tf("Scroll to command: {}", &[&command]);
        Some(
            div()
                .id("terminal-sticky")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                // Exactly over the first row of the grid: what is under it is one whole row.
                .h(px(PAD_Y + line_h))
                .pt(px(PAD_Y))
                .px(px(PAD_X))
                .bg(c(p.bg))
                .border_b_1()
                .border_color(c(p.border))
                .cursor_pointer()
                .hover(|d| d.bg(c(p.surface_hover)))
                .active(|d| d.bg(c(p.surface_active)))
                .child(crate::a11y_controls::control(
                    crate::a11y_controls::Control::new(crate::i18n::t("Terminal"), control_key(cx.entity_id()), accesskit::Role::Link, label)
                        .on_entity(cx.entity().downgrade(), move |t: &mut Self, _, cx| t.scroll_to_prompt(prompt, cx)),
                ))
                .child(div().absolute().left(px((PAD_X - dot) / 2.)).top(px(PAD_Y + (line_h - dot) / 2.)).size(px(dot)).rounded_full().bg(c(state.color(p))))
                .child(div().w_full().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(c(p.text)).child(row))
                // The link that is opened is one under the pointer, not one under this row.
                .on_mouse_down(MouseButton::Left, |ev, _, cx| {
                    if ev.modifiers.secondary() {
                        cx.stop_propagation();
                    }
                })
                // The press goes on to the terminal, which starts its selection with it: only a click that selected nothing scrolls.
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    let selected = this.term.selection.as_ref().is_some_and(|s| !s.is_empty());
                    if !selected && !ev.modifiers().modified() {
                        this.scroll_to_prompt(prompt, cx);
                    }
                }))
                .into_any_element(),
        )
    }

    fn scroll_to_prompt(&mut self, prompt: i64, cx: &mut Context<Self>) {
        self.scroll_to_recorded(prompt);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn sticky_for_test(&self) -> Option<String> {
        self.sticky_command().map(|s| s.row)
    }
}

/// Where the row of `terminal` was drawn last.
#[cfg(test)]
pub(crate) fn sticky_bounds_for_test(terminal: &gpui::Entity<TerminalView>, window: &Window, cx: &App) -> Option<Bounds<Pixels>> {
    crate::a11y_controls::bounds_of(cx, window, "Terminal", &control_key(terminal.entity_id()))
}

#[cfg(test)]
#[path = "terminal_sticky_tests.rs"]
mod tests;
