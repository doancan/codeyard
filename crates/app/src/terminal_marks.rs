//! Command marks from shell integration (OSC 133) and the shell's folder (OSC 7): where each prompt and command output
//! starts, how the command ended, and what the terminal does with that (gutter dots, jumping between commands, copying
//! the last output, opening a split where the shell is).
//!
//! Marks are kept as absolute lines (history lines plus the screen line). While the history is not full, a line's
//! absolute number never changes. Once it is full, old lines fall off the top and every line moves up; the shift is
//! found again from the newest command's own text, so marks stay on their lines without hooking into the parser.

use std::collections::VecDeque;

use alacritty_terminal::event::Event as TermEvent;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point as GridPoint};
use alacritty_terminal::term::cell::Flags;

use super::TerminalView;
use crate::terminal_osc::OscEvent;

/// Most commands remembered per terminal.
const MAX_MARKS: usize = 1000;
/// How far (lines) the shift is looked for when the history is full.
const SHIFT_SEARCH: i64 = 5000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct CmdMark {
    /// Line of the prompt (OSC 133;A).
    pub prompt: i64,
    /// First line of the command's output (OSC 133;C), and the text of the line above it (the command as typed).
    pub output: Option<(i64, String)>,
    /// Line after the output and the exit code (OSC 133;D).
    pub end: Option<(i64, Option<i32>)>,
    /// The command as typed, read from 133;B to 133;C (terminal_typed.rs); `None` when that is not sure.
    pub command: Option<String>,
    /// Its lines may be other ones by now (`Marks::doubt`).
    pub unsure: bool,
}

impl CmdMark {
    /// How the command ended; `None` for a prompt that ran none.
    pub fn state(&self) -> Option<MarkState> {
        self.output.as_ref()?;
        Some(match self.end {
            None => MarkState::Running,
            Some((_, Some(0) | None)) => MarkState::Succeeded,
            Some(_) => MarkState::Failed,
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct Marks {
    pub list: VecDeque<CmdMark>,
    /// Lines that fell off the top since the history filled (subtracted from recorded lines).
    pub shift: i64,
    /// History size at the last output: it only shrinks when the history was erased (`CSI 3J`, a reset, Clear), which moves
    /// every recorded line.
    pub history_seen: i64,
    /// The command whose text could not be found above the screen: not looked for again before the next command.
    pub shift_missed: Option<i64>,
    /// The keyboard modes when the running command started.
    pub keyboard_before: Option<crate::terminal_keyboard::KeyboardModes>,
    /// Folder from OSC 7.
    pub cwd: Option<String>,
    /// Where the shell is, as OSC 133 last said. Kept apart from `list`, which a clear empties.
    pub prompt: PromptState,
    /// When the running command started (OSC 133;C).
    pub started: Option<std::time::Instant>,
    /// When the program last printed something.
    pub last_output: Option<std::time::Instant>,
    /// A long command finished; cleared once the terminal is looked at.
    pub unseen: Option<Finished>,
    /// A command started or ended since the app was last told.
    pub activity_changed: bool,
    /// A program asked for the user (bell, OSC 9/777) since the app was last told: the message, if it sent one.
    pub attention: Option<Option<String>>,
    /// A completed turn leaves the CLI running. Coalesce repeated signals in one read.
    pub turn_complete: bool,
    /// A command that ran for `NOTIFY_RUN` or longer ended since the app was last told: the line it was typed on, its code.
    pub long_finish: Option<(String, Option<i32>)>,
    /// Typing at the current prompt (from OSC 133;B).
    pub typing: Option<super::typed::Typing>,
    /// Commands and folders for the recent lists, since the app was last told.
    pub recorded: Vec<crate::terminal_history::Entry>,
    /// The prompt line of a command that failed since the app was last told.
    pub failed: Option<i64>,
    /// Quick fixes the app found for the command that failed at this prompt line.
    pub fixes: Option<(i64, Vec<crate::terminal_fixes::Fix>)>,
}

impl Marks {
    /// The recorded lines of every command so far may be wrong from here on: the rows were wrapped again at another width, or
    /// what moved them was not seen.
    pub(super) fn doubt(&mut self) {
        self.list.iter_mut().for_each(|m| m.unsure = true);
    }

    /// The rows from recorded line `line` on were erased: the output that reached them is not whole any more.
    pub(super) fn doubt_output_from(&mut self, line: i64) {
        for m in self.list.iter_mut().filter(|m| m.end.is_none_or(|(end, _)| end > line)) {
            m.unsure = true;
        }
    }
}

/// Where the shell is, as shell integration (OSC 133) says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PromptState {
    /// No prompt seen yet: a shell without integration, an agent run as the terminal's program, a terminal taken back.
    #[default]
    Unknown,
    /// At the prompt (OSC 133;A): the person types.
    AtPrompt,
    /// A command runs (OSC 133;C).
    Running,
}

/// How a command ended, for its gutter dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkState {
    Running,
    Succeeded,
    Failed,
}

impl MarkState {
    pub(super) fn color(self, p: &crate::ui::Palette) -> u32 {
        match self {
            MarkState::Succeeded => p.success,
            MarkState::Failed => p.danger,
            MarkState::Running => p.text_muted,
        }
    }
}

/// Commands that ran at least this long tell the terminal tabs when they finish out of sight.
const NOTABLE_RUN: std::time::Duration = std::time::Duration::from_secs(3);
/// Commands that ran at least this long also say so in a notice and on the taskbar when nobody watched them end.
const NOTIFY_RUN: std::time::Duration = std::time::Duration::from_secs(10);
/// A program that printed nothing for this long has stopped working: the next output starts a new burst, and an agent run as
/// the terminal's program waits for the person, or for nothing.
pub const QUIET_GAP: std::time::Duration = std::time::Duration::from_secs(5);
/// Exit codes of a command the person stopped (Ctrl+C, a kill): neither a failure nor a finish to report.
const INTERRUPTED: [i32; 2] = [130, 143];

/// What a terminal is doing, for its terminal tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Activity {
    /// At the prompt (or without shell integration).
    Idle,
    /// A command runs: the line it was typed on.
    Running(String),
    /// The last command failed with this exit code.
    Failed(i32),
}

/// A long command that finished while nobody looked at its terminal, or a program that asked for the user. Least urgent
/// first: the terminal keeps the most urgent until it is looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Finished {
    Succeeded,
    AgentTurn,
    Failed,
    /// The bell, or a notification (OSC 9/777): Claude Code or Codex waiting for an answer.
    Attention,
}

impl TerminalView {
    pub(super) fn history(&self) -> i64 {
        self.term.grid().history_size() as i64
    }

    /// Absolute line of the cursor.
    fn cursor_abs(&self) -> i64 {
        self.history() + self.term.grid().cursor.point.line.0 as i64
    }

    /// Text of an absolute line (as recorded, before the shift), if it is still in the terminal.
    pub(super) fn line_text(&self, abs: i64) -> Option<String> {
        let line = abs - self.history();
        if line < -self.history() || line >= self.term.screen_lines() as i64 {
            return None;
        }
        let row = &self.term.grid()[Line(line as i32)];
        let text: String = (0..self.term.columns()).map(|c| &row[Column(c)]).filter(|c| !c.flags.contains(Flags::WIDE_CHAR_SPACER)).map(|c| c.c).collect();
        Some(text.trim_end().to_string())
    }

    pub(super) fn on_osc(&mut self, ev: OscEvent) {
        // What this read has printed so far may have pushed lines out of a full history.
        self.update_mark_shift();
        let at = self.cursor_abs() + self.marks.shift;
        match ev {
            OscEvent::CutStart => self.advance_marked(b"\x18"),
            OscEvent::CutEnd => {}
            OscEvent::Keyboard(request) => self.on_keyboard_request(request),
            OscEvent::Reset => {
                self.keyboard = Default::default();
                self.follow_theme(false);
                self.status.clear(None);
                self.marks.activity_changed = true;
            }
            OscEvent::Status(report) => self.on_status(report),
            OscEvent::Ask(query) => self.on_query(query),
            OscEvent::FollowTheme(follow) => self.follow_theme(follow),
            OscEvent::Cwd(path) => self.note_cwd(path),
            OscEvent::Notify { title, body } => {
                // Explicit signals only. A quiet TUI may still be running a tool.
                if matches!((title.as_deref(), body.as_str()), (Some("Codeyard"), "agent-turn-complete") | (None | Some("Codex"), "Agent turn complete")) {
                    self.marks.turn_complete = true;
                    return;
                }
                let text = match title {
                    Some(title) if !body.is_empty() => format!("{title}: {body}"),
                    Some(title) => title,
                    None => body,
                };
                self.ask_attention(Some(text));
            }
            OscEvent::PromptStart => {
                self.judge_bells();
                self.agent_ended();
                self.marks.prompt = PromptState::AtPrompt;
                self.marks.typing = None;
                self.marks.list.push_back(CmdMark { prompt: at, ..CmdMark::default() });
                if self.marks.list.len() > MAX_MARKS {
                    self.marks.list.pop_front();
                }
            }
            OscEvent::PromptEnd => self.on_prompt_end(),
            OscEvent::CommandStart => {
                self.judge_bells();
                self.settle_titles();
                self.marks.keyboard_before = Some(self.keyboard.clone());
                self.command_started();
                if self.marks.prompt != PromptState::Unknown {
                    self.marks.prompt = PromptState::Running;
                }
                let typed = self.line_text(self.cursor_abs() - 1).unwrap_or_default();
                let command = self.take_typed();
                let followed = self.shift_is_followed();
                if let Some(m) = self.marks.list.back_mut().filter(|m| m.output.is_none()) {
                    m.output = Some((at, typed));
                    m.command = command.clone();
                    m.unsure |= !followed;
                    self.marks.shift_missed = None;
                    self.marks.recorded.extend(command.map(crate::terminal_history::Entry::Command));
                    self.marks.fixes = None;
                    self.marks.started = Some(std::time::Instant::now());
                    self.marks.activity_changed = true;
                }
            }
            // Only a command seen starting has an end (bash reports one after every prompt).
            OscEvent::CommandEnd(code) => {
                self.settle_titles();
                // A program that crashed leaves its keyboard mode on, and the shell would get escape codes for keys.
                if let Some(keyboard) = self.marks.keyboard_before.take() {
                    self.keyboard = keyboard;
                }
                self.command_ended();
                if let Some(m) = self.marks.list.back_mut().filter(|m| m.output.is_some() && m.end.is_none()) {
                    m.end = Some((at, code));
                    self.marks.activity_changed = true;
                    let typed = m.output.as_ref().map(|(_, typed)| typed.trim().to_string()).unwrap_or_default();
                    let ran = self.marks.started.take().map(|t| t.elapsed()).unwrap_or_default();
                    let stopped = code.is_some_and(|c| INTERRUPTED.contains(&c));
                    if !stopped && code.is_some_and(|c| c != 0) && m.command.is_some() {
                        self.marks.failed = Some(m.prompt);
                    }
                    if ran >= NOTABLE_RUN && !stopped {
                        let finished = if matches!(code, Some(c) if c != 0) { Finished::Failed } else { Finished::Succeeded };
                        self.marks.unseen = self.marks.unseen.max(Some(finished));
                    }
                    if ran >= NOTIFY_RUN && !stopped {
                        self.marks.long_finish = Some((typed, code));
                    }
                }
            }
        }
    }

    /// Whether lines that leave the history are noticed: it is not full, or the newest command's own line is still found.
    fn shift_is_followed(&self) -> bool {
        let anchor = self.marks.list.iter().rev().find_map(|m| m.output.as_ref());
        !self.history_is_full() || self.marks.shift_missed.is_none() && anchor.is_some_and(|(_, typed)| !typed.is_empty())
    }

    fn history_is_full(&self) -> bool {
        self.scrollback > 0 && self.history() as usize >= self.scrollback
    }

    /// Re-finds the shift once the history is full: the newest command's line is looked for where it should be and
    /// above it. Marks that scrolled out are dropped.
    pub(super) fn update_mark_shift(&mut self) {
        // The other screen has no history; the marks are of the one that comes back.
        if self.term.mode().contains(alacritty_terminal::term::TermMode::ALT_SCREEN) {
            return;
        }
        let history = self.history();
        if history < std::mem::replace(&mut self.marks.history_seen, history) {
            self.forget_marks();
        }
        if !self.history_is_full() || self.marks.list.is_empty() {
            return;
        }
        let Some((out, typed)) = self.marks.list.iter().rev().find_map(|m| m.output.clone()) else { return };
        if typed.is_empty() {
            return;
        }
        let expected = out - 1 - self.marks.shift;
        if self.line_text(expected).as_deref() != Some(typed.as_str()) && self.marks.shift_missed != Some(out) {
            // A full-screen program can redraw the line away: the search then fails on every chunk of output, and each
            // try reads up to SHIFT_SEARCH rows, so a miss is remembered until the next command.
            match (1..=SHIFT_SEARCH).find(|k| self.line_text(expected - k).as_deref() == Some(typed.as_str())) {
                Some(k) => self.marks.shift += k,
                None => {
                    self.marks.shift_missed = Some(out);
                    self.marks.doubt();
                }
            }
        }
        let top = self.marks.shift;
        while self.marks.list.front().is_some_and(|m| m.prompt < top) {
            self.marks.list.pop_front();
        }
    }

    /// The recorded lines no longer exist (the history was erased): marks, shift and what hangs on them start again.
    pub(super) fn forget_marks(&mut self) {
        self.marks.list.clear();
        self.marks.shift = 0;
        self.marks.shift_missed = None;
        self.marks.history_seen = self.history();
        self.marks.typing = None;
        self.marks.failed = None;
        self.marks.fixes = None;
    }

    /// Prompts on screen: (screen row, state) for the gutter.
    pub(super) fn visible_marks(&self, rows: usize) -> Vec<(usize, MarkState)> {
        let offset = self.term.grid().display_offset() as i64;
        let base = self.history() + self.marks.shift - offset;
        self.marks
            .list
            .iter()
            .filter_map(|m| {
                let row = m.prompt - base;
                let state = m.state()?;
                (0..rows as i64).contains(&row).then_some((row as usize, state))
            })
            .collect()
    }

    /// Scroll so the previous (or next) command's prompt is at the top. Returns whether there was one.
    pub(super) fn jump_to_command(&mut self, previous: bool) -> bool {
        let offset = self.term.grid().display_offset() as i64;
        let top = self.history() - offset + self.marks.shift;
        let prompts = self.marks.list.iter().filter(|m| m.output.is_some()).map(|m| m.prompt);
        let target = if previous { prompts.filter(|p| *p < top).max() } else { prompts.filter(|p| *p > top).min() };
        let Some(target) = target else { return false };
        self.scroll_to_recorded(target);
        true
    }

    /// Scroll so recorded line `line` is at the top, as far as the history and the screen allow.
    pub(super) fn scroll_to_recorded(&mut self, line: i64) {
        let offset = self.term.grid().display_offset() as i64;
        let want = (self.history() + self.marks.shift - line).clamp(0, self.history());
        self.term.scroll_display(alacritty_terminal::grid::Scroll::Delta((want - offset) as i32));
    }

    /// Output of the last command that finished.
    pub(super) fn last_output(&self) -> Option<String> {
        let m = self.marks.list.iter().rev().find(|m| m.end.is_some() && m.output.is_some())?;
        let (start, _) = m.output.as_ref()?;
        let (end, _) = m.end?;
        let (first, last) = (start - self.marks.shift - self.history(), end - 1 - self.marks.shift - self.history());
        // A program can clear the history or reset the terminal after the command ran, so the recorded lines may no longer
        // exist: only what is still inside the grid is read.
        let last = last.min(self.term.screen_lines() as i64 - 1);
        if last < first || first < -self.history() {
            return Some(String::new());
        }
        let from = GridPoint::new(Line(first as i32), Column(0));
        let to = GridPoint::new(Line(last as i32), self.term.last_column());
        Some(self.term.bounds_to_string(from, to).trim_end().to_string())
    }

    /// What the terminal is doing now: the newest command decides (a prompt with nothing typed yet keeps the one before).
    pub fn activity(&self) -> Activity {
        let Some(m) = self.marks.list.iter().rev().find(|m| m.output.is_some()) else { return Activity::Idle };
        match (&m.output, m.end) {
            (Some((_, typed)), None) => Activity::Running(typed.trim().to_string()),
            // A command the person stopped did not fail.
            (_, Some((_, Some(code)))) if code != 0 && !INTERRUPTED.contains(&code) => Activity::Failed(code),
            _ => Activity::Idle,
        }
    }

    /// The command running now, as typed (shell integration); `None` when none runs or its text is not sure.
    pub(super) fn running_command(&self) -> Option<&str> {
        self.marks.list.iter().rev().find(|m| m.output.is_some()).filter(|m| m.end.is_none())?.command.as_deref()
    }

    /// The bell. At the prompt it is the shell's own beep (a completion with no match), not a program asking for the user.
    pub(super) fn on_bell(&mut self) {
        if self.prompt_state() != PromptState::AtPrompt {
            self.ask_attention(None);
        }
    }

    /// Bells wait in the event queue until the output is reported, but the prompt state changes as the output is read: the
    /// ones read before a prompt or a command starts are judged now, against the state they rang in.
    fn judge_bells(&mut self) {
        let rang = {
            let mut queue = self.events.0.borrow_mut();
            let before = queue.len();
            queue.retain(|ev| !matches!(ev, TermEvent::Bell));
            queue.len() < before
        };
        if rang {
            self.on_bell();
        }
    }

    /// The program printed something.
    pub(super) fn note_output(&mut self) {
        self.note_output_at(std::time::Instant::now());
    }

    fn note_output_at(&mut self, now: std::time::Instant) {
        self.marks.last_output = Some(now);
    }

    /// When the program last printed something.
    pub fn last_output_at(&self) -> Option<std::time::Instant> {
        self.marks.last_output
    }

    /// A program asked for the user: its terminal tab flags it until it is looked at. A later finish does not hide it.
    pub(super) fn ask_attention(&mut self, message: Option<String>) {
        let known = self.marks.unseen.replace(Finished::Attention) == Some(Finished::Attention);
        // The program already said that it waits, and that was told.
        if known && matches!(self.agent_state(), Some(crate::terminal_status::AgentState::Waiting(_))) {
            return;
        }
        // A bell after a notification keeps the notification's message.
        match &mut self.marks.attention {
            Some(Some(_)) if message.is_none() => {}
            pending => *pending = Some(message),
        }
    }

    /// Where the shell is (`Unknown` until the first prompt says).
    pub fn prompt_state(&self) -> PromptState {
        self.marks.prompt
    }

    /// A long command finished while the terminal was out of sight.
    pub fn unseen_finish(&self) -> Option<Finished> {
        self.marks.unseen
    }

    /// The terminal was looked at: forget the unseen finish.
    pub fn mark_seen(&mut self) -> bool {
        self.marks.unseen.take().is_some()
    }

    /// The shell's folder as it last said (OSC 7).
    pub fn live_cwd(&self) -> Option<String> {
        self.marks.cwd.clone()
    }

    /// Commands seen so far (prompts with a command), for tests.
    #[cfg(test)]
    pub fn command_count_for_test(&self) -> usize {
        self.marks.list.iter().filter(|m| m.output.is_some()).count()
    }

    /// The exit code the newest finished command reported (`Some(None)`: it finished without one).
    #[cfg(test)]
    pub fn last_exit_for_test(&self) -> Option<Option<i32>> {
        self.marks.list.iter().rev().find_map(|m| m.end.map(|(_, code)| code))
    }

    #[cfg(test)]
    pub fn last_output_for_test(&self) -> Option<String> {
        self.last_output()
    }

    #[cfg(test)]
    pub fn scroll_for_test(&mut self, lines: i32) {
        self.term.scroll_display(alacritty_terminal::grid::Scroll::Delta(lines));
    }

    #[cfg(test)]
    pub fn jump_for_test(&mut self, previous: bool) {
        self.jump_to_command(previous);
    }

    #[cfg(test)]
    pub fn visible_marks_for_test(&self) -> Vec<(usize, MarkState)> {
        self.visible_marks(self.term.screen_lines())
    }

    /// Pretend the running command started `secs` seconds earlier.
    #[cfg(test)]
    pub fn backdate_command_for_test(&mut self, secs: u64) {
        self.marks.started = self.marks.started.map(|t| t - std::time::Duration::from_secs(secs));
    }

    #[cfg(test)]
    pub fn feed_for_test(&mut self, data: &[u8]) {
        self.feed(data);
    }

    /// The program last printed `quiet` ago (tests).
    #[cfg(test)]
    pub fn set_quiet_for_test(&mut self, quiet: std::time::Duration) {
        self.marks.last_output = self.marks.last_output.map(|at| at - quiet);
    }

    /// Like `feed_for_test`, and the program counts as having printed it now (as the output pump notes).
    #[cfg(test)]
    pub fn print_for_test(&mut self, data: &[u8]) {
        self.feed(data);
        self.note_output();
    }

    /// Like `feed_for_test`, then tells the app what the output asked for (bell, notifications), as the output pump does.
    #[cfg(test)]
    pub fn feed_and_report_for_test(&mut self, data: &[u8], cx: &mut gpui::Context<Self>) {
        self.feed(data);
        self.drain_events(cx);
    }
}
