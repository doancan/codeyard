//! What the terminal tells the program about itself: answers to the questions the parser leaves open (name and version,
//! sizes in pixels, light or dark) and the changes a program asked to hear of (focus, theme). Answers join the parser's own in
//! the event queue, so they are sent in the order of the questions.

use alacritty_terminal::event::WindowSize;

use super::*;
use crate::terminal_osc::Query;

/// What a program was told, and what it wants to hear.
#[derive(Default)]
pub(super) struct Told {
    /// The keyboard is in this terminal, in the window in front.
    focused: bool,
    dark: bool,
    /// The program wants to hear when that changes (mode 2031).
    pub(super) follows_theme: bool,
    /// When the running command started: whether the theme was followed and the focus told.
    before_command: Option<(bool, bool)>,
    /// The window whose focus is watched.
    watched: Option<(gpui::AnyWindowHandle, [gpui::Subscription; 3])>,
}

impl Told {
    pub(super) fn new(cx: &App) -> Self {
        Told { dark: is_dark(cx), ..Told::default() }
    }
}

impl TerminalView {
    /// Everything before a question or request counts before it does: also what waits for the end of a synchronized update.
    pub(super) fn settle_output(&mut self) {
        if self.parser.sync_timeout().sync_timeout().is_some() {
            self.parser.stop_sync(&mut self.term);
            self.count_rows();
        }
    }

    pub(super) fn on_query(&mut self, query: Query) {
        self.settle_output();
        let answer = match query {
            Query::Version => format!("\x1bP>|Codeyard {}\x1b\\", env!("CARGO_PKG_VERSION")),
            Query::CellSize => {
                let size = self.pixel_size();
                format!("\x1b[6;{};{}t", size.cell_height, size.cell_width)
            }
            Query::Theme => theme_report(self.told.dark),
            Query::FollowsTheme => format!("\x1b[?2031;{}$y", if self.told.follows_theme { 1 } else { 2 }),
        };
        self.events.send_event(TermEvent::PtyWrite(answer));
    }

    /// The grid and its cells in whole pixels.
    pub(super) fn pixel_size(&self) -> WindowSize {
        WindowSize {
            num_lines: self.size.rows as u16,
            num_cols: self.size.cols as u16,
            cell_width: (self.grid.1 / px(1.)).round().max(1.) as u16,
            cell_height: self.metrics.1.round().max(1.) as u16,
        }
    }

    pub(super) fn follow_theme(&mut self, follow: bool) {
        self.told.follows_theme = follow;
    }

    pub(super) fn command_started(&mut self) {
        self.told.before_command = Some((self.told.follows_theme, self.term.mode().contains(TermMode::FOCUS_IN_OUT)));
    }

    /// A program that was killed leaves its wishes behind, and the shell would show the reports as typed.
    pub(super) fn command_ended(&mut self) {
        let Some((theme, focus)) = self.told.before_command.take() else { return };
        self.told.follows_theme &= theme;
        if !focus && self.term.mode().contains(TermMode::FOCUS_IN_OUT) {
            self.advance_marked(b"\x1b[?1004l");
        }
    }

    /// The colours changed: said to a program that follows them when they turned from light to dark or back.
    pub(super) fn theme_changed(&mut self, cx: &mut Context<Self>) {
        let dark = is_dark(cx);
        if std::mem::replace(&mut self.told.dark, dark) != dark && self.told.follows_theme {
            self.write(theme_report(dark).into_bytes());
        }
    }

    /// Watch whether the keyboard is here, in the window that draws the terminal (it can move to another).
    pub(super) fn watch_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = window.window_handle();
        if self.told.watched.as_ref().is_some_and(|(watched, _)| *watched == handle) {
            return;
        }
        let here = self.focus_handle.clone();
        let watches = [
            cx.on_focus(&here, window, Self::focus_changed),
            cx.on_blur(&here, window, Self::focus_changed),
            cx.observe_window_activation(window, Self::focus_changed),
        ];
        self.told.watched = Some((handle, watches));
        self.focus_changed(window, cx);
    }

    /// Tells a program that asked (mode 1004) that the terminal got or lost the keyboard: vim reads changed files, an agent
    /// knows whether it is looked at.
    fn focus_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            self.leave_composing(window, cx);
        }
        let focused = window.is_window_active() && self.focus_handle.is_focused(window);
        if std::mem::replace(&mut self.told.focused, focused) != focused && self.term.mode().contains(TermMode::FOCUS_IN_OUT) {
            self.write(if focused { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() });
        }
    }
}

/// Whether the terminal's colours are dark.
pub(super) fn is_dark(cx: &App) -> bool {
    let contrast = theme::themes::contrast;
    cx.try_global::<crate::ui::ActiveTheme>().is_none_or(|theme| contrast(theme.0.bg, 0x000000) < contrast(theme.0.bg, 0xffffff))
}

fn theme_report(dark: bool) -> String {
    format!("\x1b[?997;{}n", if dark { 1 } else { 2 })
}

#[cfg(test)]
#[path = "terminal_answers_tests.rs"]
mod tests;
