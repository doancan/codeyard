//! Moving through what the person sent: from message to message in a coding agent, from command to command in a shell, and
//! back to the end.
//!
//! A command is known from shell integration (terminal_marks.rs). A message is known when the person pressed Enter and the
//! program then says that it works (OSC 7501, terminal_agent.rs); it is where typing it began. The text on the screen is never
//! looked at. A message sent while the program still works changes nothing in what it says, so it is no stop.

use super::*;

/// Most messages remembered per terminal.
const MAX_MESSAGES: usize = 1000;
/// Rows shown above a message: the program draws it again a row or two above where it was typed, and its own command is pinned
/// over the first row (terminal_sticky.rs).
const MESSAGE_LEAD: i64 = 3;
/// Ctrl+End, which Claude Code's documentation gives as the way to the end of its full-screen view.
const PROGRAM_END: &str = "ctrl-end";
/// How Claude Code names itself in its reports.
const CLAUDE_CODE: &str = "claude-code";

/// What the person types to a program at the bottom of the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Draft {
    /// Recorded line where typing began.
    line: i64,
    /// Enter was the last key.
    sent: bool,
}

/// Messages of the person and where the reader is.
#[derive(Debug, Default)]
pub(super) struct Steps {
    messages: std::collections::VecDeque<i64>,
    draft: Option<Draft>,
    /// The first line of the live screen when it was left by scrolling up.
    left_end: Option<i64>,
    /// The person scrolled up in a full-screen program that has a key for its end.
    program_scrolled: bool,
    /// The pointer moved over the terminal since the last key.
    pub pointer: bool,
}

impl Steps {
    pub fn each_line(&mut self, mut visit: impl FnMut(&mut i64)) {
        self.messages.iter_mut().for_each(&mut visit);
        self.draft.iter_mut().for_each(|draft| visit(&mut draft.line));
        self.left_end.iter_mut().for_each(visit);
    }

    /// Forgets the lines that `gone` is true for.
    pub fn forget(&mut self, gone: impl Fn(i64) -> bool) {
        self.messages.retain(|line| !gone(*line));
        self.draft = self.draft.filter(|draft| !gone(draft.line));
        self.left_end = self.left_end.filter(|line| !gone(*line));
    }

    /// The rows from `line` on were erased: what was typed there is drawn again somewhere else, or not at all.
    pub fn forget_from(&mut self, line: i64) {
        self.messages.retain(|message| *message < line);
        self.draft = self.draft.filter(|draft| draft.line < line);
    }
}

impl TerminalView {
    /// Recorded line of the first row of the live screen.
    fn live_top(&self) -> i64 {
        self.history() + self.marks.shift
    }

    fn view_top(&self) -> i64 {
        self.live_top() - self.term.grid().display_offset() as i64
    }

    fn in_full_screen(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// A key or text for the program; `enter`: a plain Enter.
    pub(super) fn note_typed(&mut self, enter: bool) {
        self.marks.steps.pointer = false;
        if enter {
            self.marks.steps.program_scrolled = false;
        }
        if self.in_full_screen() {
            return;
        }
        let line = self.live_top() + self.term.grid().cursor.point.line.0 as i64;
        let draft = self.marks.steps.draft.get_or_insert(Draft { line, sent: false });
        draft.sent = enter;
    }

    /// The program began to work: on what was sent, if it was at rest before.
    pub(super) fn note_message(&mut self) {
        let Some(draft) = self.marks.steps.draft.take() else { return };
        if draft.sent && !self.in_full_screen() {
            self.marks.steps.messages.push_back(draft.line);
            if self.marks.steps.messages.len() > MAX_MESSAGES {
                self.marks.steps.messages.pop_front();
            }
        }
    }

    /// The program stopped working: it has drawn its input somewhere else by now.
    pub(super) fn drop_draft(&mut self) {
        self.marks.steps.draft = None;
    }

    /// The lines to stop at, each with where the view then starts.
    fn stops(&self) -> impl Iterator<Item = i64> + '_ {
        let commands = self.marks.list.iter().filter(|m| m.output.is_some()).map(|m| m.prompt);
        // Below the command they were sent in, which is a stop of its own; one right below it shares that stop: the command would
        // be pinned over it.
        let first = |line: i64| self.marks.list.iter().rev().find(|m| m.prompt < line).map_or(self.marks.shift, |m| (m.prompt + 1).min(line - 1));
        let messages = self.marks.steps.messages.iter().map(move |line| (line - MESSAGE_LEAD).max(first(*line)));
        commands.chain(messages)
    }

    /// Where the view starts one step up or down; `None`: there is no step. Down from the last one is the end.
    fn step_from(&self, top: i64, previous: bool) -> Option<i64> {
        if self.in_full_screen() {
            return None;
        }
        let live = self.live_top();
        if previous {
            self.stops().filter(|stop| *stop < top).max()
        } else {
            (top < live).then(|| self.stops().filter(|stop| *stop > top).min().map_or(live, |stop| stop.min(live)))
        }
    }

    pub(super) fn can_step(&self, previous: bool) -> bool {
        self.step_from(self.view_top(), previous).is_some()
    }

    /// Scrolls to the previous or next command or message.
    pub(super) fn step(&mut self, previous: bool, cx: &mut Context<Self>) {
        if let Some(line) = self.step_from(self.view_top(), previous) {
            self.scroll_to_recorded(line);
            self.note_place();
            cx.notify();
        }
    }

    /// Scrolls to the end; in a full-screen program that has a key for it, presses that key.
    pub(super) fn go_to_end(&mut self, cx: &mut Context<Self>) {
        if self.in_full_screen() {
            self.marks.steps.program_scrolled = false;
            if self.program_has_end_key()
                && let Some(bytes) = gpui::Keystroke::parse(PROGRAM_END).ok().and_then(|key| self.key_bytes(&key, keys::KeyAction::Press))
            {
                self.write(bytes);
            }
        } else {
            self.term.scroll_display(Scroll::Bottom);
            self.note_place();
        }
        cx.notify();
    }

    fn program_has_end_key(&self) -> bool {
        self.status.app() == Some(CLAUDE_CODE) || self.agent_program() == Some("Claude Code")
    }

    /// The program was sent a scroll upward (the wheel, Page Up): it may show something older than its end now.
    pub(super) fn note_program_scroll(&mut self) {
        self.marks.steps.program_scrolled |= self.in_full_screen() && self.program_has_end_key();
    }

    /// Notes when the end is left and forgets it when it is reached again.
    pub(super) fn note_place(&mut self) {
        if self.in_full_screen() {
            return;
        }
        let live = self.live_top();
        self.marks.steps.left_end = (self.term.grid().display_offset() > 0).then(|| self.marks.steps.left_end.unwrap_or(live));
    }

    /// Lines that came since the end was left.
    pub(super) fn new_lines(&self) -> usize {
        self.marks.steps.left_end.map_or(0, |left| (self.live_top() - left).max(0) as usize)
    }

    /// Which controls the view has now.
    pub(super) fn step_controls(&self) -> Option<StepControls> {
        let steps = &self.marks.steps;
        if self.in_full_screen() {
            return steps.program_scrolled.then_some(StepControls::ProgramEnd);
        }
        if self.term.grid().display_offset() > 0 {
            return Some(StepControls::Scrolled);
        }
        // At the end only on the way there with the pointer, and never over text or in the way of a program's mouse.
        let wanted = steps.pointer && !self.term.mode().intersects(TermMode::MOUSE_MODE) && self.can_step(true);
        (wanted && self.corner_is_blank()).then_some(StepControls::AtEnd)
    }

    /// Nothing is written where the one control at the end goes.
    fn corner_is_blank(&self) -> bool {
        let (_, cell_w) = self.grid;
        let grid = self.term.grid();
        let columns = ((overlays::STEP_SIZE + theme::SPACE[5]) / (cell_w / px(1.)).max(1.)).ceil() as usize;
        let rows = ((overlays::STEP_SIZE + theme::SPACE[3]) / self.metrics.1).ceil() as usize;
        let rows = grid.screen_lines().saturating_sub(rows)..grid.screen_lines();
        let written = |line: usize| {
            let row = &grid[Line(line as i32)];
            (grid.columns().saturating_sub(columns)..grid.columns()).any(|column| !matches!(row[Column(column)].c, ' ' | '\0'))
        };
        !rows.into_iter().any(written)
    }
}

/// The controls for moving through the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StepControls {
    /// At the end, with something to go back to: one step up.
    AtEnd,
    /// Scrolled up: up, down and the end.
    Scrolled,
    /// A full-screen program that shows something older: its end.
    ProgramEnd,
}

#[cfg(test)]
#[path = "terminal_steps_tests.rs"]
mod tests;
