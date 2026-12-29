//! Quick fixes in the terminal: a failed command hands the app the end of its output (`terminal_fixes` finds the fixes), and
//! the fixes the app gives back stay with that command's mark, as a light bulb, until the next command starts.

use super::marks::CmdMark;
use super::*;
use crate::terminal_fixes::{Failure, Fix};

/// Most bytes of a failed command's output looked at for quick fixes (its last lines).
pub const MAX_TAIL: usize = 8 * 1024;

impl TerminalView {
    /// The last lines of a finished command's output, at most `MAX_TAIL` bytes, wrapped rows joined.
    fn output_tail(&self, m: &CmdMark) -> Option<String> {
        let (start, _) = m.output.as_ref()?;
        let (end, _) = m.end?;
        let columns = self.term.columns().max(1) as i64;
        // Rows of `columns` cells hold at least that many bytes: enough rows for the tail and no more are read.
        let first = (*start).max(end - 1 - MAX_TAIL as i64 / columns).max(self.marks.shift);
        let last = (end - 1).min(self.history() + self.marks.shift + self.term.screen_lines() as i64 - 1);
        if last < first {
            return Some(String::new());
        }
        let from = GridPoint::new(self.grid_line(first)?, Column(0));
        let to = GridPoint::new(self.grid_line(last)?, self.term.last_column());
        let text = picture_cells::without_pictures(self.term.bounds_to_string(from, to));
        let mut cut = text.len().saturating_sub(MAX_TAIL);
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        Some(text[cut..].trim_end().to_string())
    }

    /// A command failed (its 133;D had a code other than 0): with quick fixes on, the app gets it with the end of its
    /// output. Only a command whose text is known: a fix rewrites it.
    pub(super) fn report_failure(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.marks.failed.take() else { return };
        if !cx.global::<crate::settings::Settings>().terminal_quick_fixes {
            return;
        }
        if let Some(failure) = self.failure_at(prompt) {
            cx.emit(TerminalEvent::CommandFailed { mark: prompt, failure });
        }
    }

    fn failure_at(&self, prompt: i64) -> Option<Failure> {
        let m = self.marks.list.iter().rev().find(|m| m.prompt == prompt)?;
        let (Some(command), Some((_, Some(code)))) = (m.command.clone(), m.end) else { return None };
        Some(Failure { command, code, tail: self.output_tail(m)? })
    }

    /// The newest command, if it is the one that ended at `mark` (no command started since).
    fn newest_is(&self, mark: i64) -> bool {
        self.marks.list.iter().rev().find(|m| m.output.is_some()).is_some_and(|m| m.prompt == mark)
    }

    /// The quick fixes the app found for the command that failed at `mark`; dropped if another command started since.
    pub fn set_quick_fixes(&mut self, mark: i64, fixes: Vec<Fix>, cx: &mut Context<Self>) {
        if self.newest_is(mark) && !fixes.is_empty() {
            self.marks.fixes = Some((mark, fixes));
            cx.notify();
        }
    }

    /// Quick fixes for the newest failed command.
    pub fn quick_fixes(&self) -> Option<&[Fix]> {
        self.marks.fixes.as_ref().filter(|(mark, _)| self.newest_is(*mark)).map(|(_, fixes)| fixes.as_slice())
    }

    /// Screen row of the failed command's mark, when it has quick fixes and is on screen (for the light bulb).
    pub(super) fn quick_fix_row(&self) -> Option<usize> {
        let (mark, _) = self.marks.fixes.as_ref().filter(|(mark, _)| self.newest_is(*mark))?;
        let offset = self.term.grid().display_offset() as i64;
        let row = mark - (self.history() + self.marks.shift - offset);
        (0..self.term.screen_lines() as i64).contains(&row).then_some(row as usize)
    }

    /// The failure the marks would hand the app now (tests).
    #[cfg(test)]
    pub fn take_failure_for_test(&mut self) -> Option<Failure> {
        self.marks.failed.take().and_then(|prompt| self.failure_at(prompt))
    }

    #[cfg(test)]
    pub fn quick_fix_row_for_test(&self) -> Option<usize> {
        self.quick_fix_row()
    }
}
