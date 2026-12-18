//! The command as typed: the cells from where the prompt ended (OSC 133;B) to the furthest the cursor went before the command
//! started (OSC 133;C), wrapped rows joined. Only the cursor bounds it, not the end of the row, so a right-hand prompt (zsh's
//! RPROMPT, powerlevel10k) stays out. When the cells can no longer be trusted to hold what was typed, nothing is recorded: a
//! guess would put a wrong command in the person's history, and a pick types it again.
//!
//! Also here: telling the app the commands and folders for its recent lists, and typing a pick at the prompt.

use super::*;
use crate::terminal_history::Entry;

/// Most rows a typed command spans (a longer one is not kept anyway: `terminal_history::keeps_command`).
const MAX_TYPED_ROWS: i64 = 64;

/// Typing at the current prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Typing {
    /// Recorded line and column where the prompt ended. The column may be the width: typing starts on the next row.
    start: (i64, usize),
    /// The furthest place the cursor reached since: where the command ends (exclusive).
    end: (i64, usize),
    /// The prompt's text before `start` on its row, and the width then. If either changed before the command starts (the
    /// screen was cleared and the prompt drawn again elsewhere, a transient prompt replaced it, the terminal was resized),
    /// the cells no longer hold what was typed.
    prefix: String,
    columns: usize,
    /// The prompt ended again somewhere else (zsh's continuation prompt, a redraw): the text cannot be told apart.
    broken: bool,
}

impl TerminalView {
    /// Where the cursor is, as a recorded line and column; a cursor waiting to wrap stands past the last column.
    fn cursor_place(&self) -> (i64, usize) {
        let cursor = &self.term.grid().cursor;
        let col = cursor.point.column.0 + usize::from(cursor.input_needs_wrap);
        (self.history() + cursor.point.line.0 as i64 + self.marks.shift, col)
    }

    /// Grid line of a recorded line, if it is still in the terminal.
    pub(super) fn grid_line(&self, recorded: i64) -> Option<Line> {
        let line = recorded - self.marks.shift - self.history();
        (line >= -self.history() && line < self.term.screen_lines() as i64).then_some(Line(line as i32))
    }

    /// The text of a row before `col`.
    fn row_prefix(&self, recorded: i64, col: usize) -> Option<String> {
        let line = self.grid_line(recorded)?;
        let row = &self.term.grid()[line];
        Some((0..col.min(self.term.columns())).map(|c| &row[Column(c)]).filter(|c| !c.flags.contains(Flags::WIDE_CHAR_SPACER)).map(|c| c.c).collect())
    }

    /// OSC 133;B: typing starts here. Only at a prompt that has no command yet.
    pub(super) fn on_prompt_end(&mut self) {
        if !self.marks.list.back().is_some_and(|m| m.output.is_none()) {
            return;
        }
        let start = self.cursor_place();
        match &mut self.marks.typing {
            Some(typing) if typing.start != start => typing.broken = true,
            Some(_) => {}
            None => {
                let prefix = self.row_prefix(start.0, start.1).unwrap_or_default();
                self.marks.typing = Some(Typing { start, end: start, prefix, columns: self.term.columns(), broken: false });
            }
        }
    }

    /// Feed bytes to the parser. While the person types, the cursor is noted before every control byte (a backspace, a
    /// carriage return, the start of a cursor movement) and at the end: the furthest place it reached is where the command
    /// ends. Its last place is not enough: Enter after a left arrow leaves it inside the command, and the echo of the last
    /// keys can arrive in one read with the Enter.
    pub(super) fn advance_marked(&mut self, data: &[u8]) {
        if self.marks.typing.is_none() {
            return self.parser.advance(&mut self.term, data);
        }
        let mut at = 0;
        for (i, _) in data.iter().enumerate().filter(|(_, b)| **b < 0x20) {
            self.parser.advance(&mut self.term, &data[at..i]);
            self.note_typing_cursor();
            at = i;
        }
        self.parser.advance(&mut self.term, &data[at..]);
        self.note_typing_cursor();
    }

    fn note_typing_cursor(&mut self) {
        let place = self.cursor_place();
        let Some(typing) = self.marks.typing.as_mut() else { return };
        // Far below the prompt: a program runs without its start being marked (PowerShell without PSReadLine). Typing ends
        // there, and so does the noting.
        if place.0 - typing.start.0 > MAX_TYPED_ROWS {
            self.marks.typing = None;
            return;
        }
        // At the start of a row nothing is typed on it yet: after Enter, the cursor is there below the command (and the row
        // above it may hold a right-hand prompt). A command that fills its row is seen at the margin before it wraps.
        if place.1 > 0 {
            typing.end = typing.end.max(place);
        }
    }

    /// OSC 133;C: the command as typed, if it can be read back for sure (`None` without a 133;B, as from older agents).
    pub(super) fn take_typed(&mut self) -> Option<String> {
        let typing = self.marks.typing.take()?;
        if typing.broken || typing.columns != self.term.columns() || self.row_prefix(typing.start.0, typing.start.1)? != typing.prefix {
            return None;
        }
        let width = typing.columns;
        let start = if typing.start.1 >= width { (typing.start.0 + 1, 0) } else { typing.start };
        // The end is exclusive: the cell before it, or the last cell of the row above.
        let last = match typing.end {
            (line, 0) => (line - 1, width - 1),
            (line, col) => (line, col.min(width) - 1),
        };
        if last < start {
            return None;
        }
        let from = GridPoint::new(self.grid_line(start.0)?, Column(start.1));
        let to = GridPoint::new(self.grid_line(last.0)?, Column(last.1));
        let text = self.term.bounds_to_string(from, to);
        let text = text.trim_end();
        // A line break between the rows is a second line (a continuation prompt), not a wrapped one.
        crate::terminal_history::keeps_command(text).then(|| text.to_string())
    }

    /// OSC 7: a folder the shell changed to is kept for the recent folders.
    pub(super) fn note_cwd(&mut self, path: String) {
        if self.marks.cwd.as_deref() != Some(path.as_str()) {
            self.marks.recorded.push(Entry::Dir(path.clone()));
        }
        self.marks.cwd = Some(path);
    }

    /// Tell the app what the marks found since it was last told: commands and folders for the recent lists, and a failed
    /// command for its quick fixes.
    pub(super) fn report_marks(&mut self, cx: &mut Context<Self>) {
        for entry in std::mem::take(&mut self.marks.recorded) {
            cx.emit(TerminalEvent::Recorded(entry));
        }
        self.report_failure(cx);
    }

    /// Type `text` at the prompt as if pasted (bracketed when the shell asked for it), without pressing Enter: a recent
    /// command or a fix runs only when the person presses Enter. Refused while a program runs (it would read the text) or
    /// when the text has a line break.
    pub fn type_at_prompt(&mut self, text: &str) -> bool {
        if self.command_running() || text.chars().any(char::is_control) {
            return false;
        }
        let bracketed = self.term.mode().contains(TermMode::BRACKETED_PASTE);
        self.paste_confirmed(crate::terminal_paste::prepare(text, bracketed, crate::terminal_paste::Sanitize::Always).data);
        true
    }

    /// A command runs (shell integration said so): text typed now would go to it.
    pub fn command_running(&self) -> bool {
        self.prompt_state() == marks::PromptState::Running
    }

    /// The command recorded for the newest prompt that ran one (tests).
    #[cfg(test)]
    pub fn last_command_for_test(&self) -> Option<String> {
        self.marks.list.iter().rev().find(|m| m.output.is_some()).and_then(|m| m.command.clone())
    }

    /// The commands and folders the marks would tell the app now (tests).
    #[cfg(test)]
    pub fn take_recorded_for_test(&mut self) -> Vec<Entry> {
        std::mem::take(&mut self.marks.recorded)
    }
}
