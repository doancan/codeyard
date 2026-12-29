//! Output on its way to the parser: synchronized updates (`CSI ? 2026 h` to `l`) are held back here until they are whole,
//! and everything is parsed in slices of bounded work, so that a flood leaves the window time to draw. `cut` is the one place
//! that decides where a slice ends: before a character that is not whole, and before more rows move than `terminal_rows.rs`
//! can count.
//!
//! The parser can hold updates back itself, but applies one in a single call: two megabytes of `ESC # 8`, which fills the
//! screen, took it 24 seconds. It is told not to (`HoldsNothing`).

use std::borrow::Cow;
use std::time::{Duration, Instant};

use alacritty_terminal::vte::ansi::Timeout;

use super::*;

/// An update that has not ended is shown after this time; each new begin starts it again.
const UPDATE_TIME: Duration = Duration::from_millis(150);
/// The most that is held of one update. Pictures are part of it, and they are large.
const MOST_HELD: usize = 16 * 1024 * 1024;
/// How an update begins or ends, up to the last byte.
const UPDATE: &[u8] = b"\x1b[?2026";

/// The first slice of a turn. Each one after it is twice as long, up to `MOST_SLICE`, while there is time.
const FIRST_SLICE: usize = 1024;
/// A slice cannot be interrupted, and output that was cheap so far says nothing about what follows.
const MOST_SLICE: usize = 8 * 1024;
/// The most cells that the costly sequences of a slice write (`cut`). Those of a few bytes can write the whole screen.
const MOST_CELLS: usize = 200_000;
/// Writing a cell as text takes this many times as long as filling it.
const TEXT_COST: usize = 4;
/// A longer sequence is not looked at: it has the length to pay for what it does.
const MOST_SEQUENCE: usize = 256;

fn slice_after(slice: usize) -> usize {
    (slice * 2).min(MOST_SLICE)
}

/// The parser holds no synchronized update back.
#[derive(Default)]
pub(super) struct HoldsNothing;

impl Timeout for HoldsNothing {
    fn set_timeout(&mut self, _: Duration) {}
    fn clear_timeout(&mut self) {}
    fn pending_timeout(&self) -> bool {
        false
    }
}

/// The synchronized update that arrives, and the one that is being applied.
#[derive(Default)]
pub(super) struct Updates {
    /// How much of `UPDATE` the output so far ends with.
    matched: usize,
    held: Vec<u8>,
    /// Until when what comes is held back (`None`: no update is open).
    until: Option<Instant>,
    due: Option<Due>,
}

/// An update that has ended, or has run out of time.
struct Due {
    bytes: Vec<u8>,
    done: usize,
    /// The screen is not drawn between its slices before this.
    hidden_until: Instant,
    /// The selection before it: a program that redraws erases the selected lines in one slice and writes them in another.
    kept: Option<selection::Kept>,
}

impl Updates {
    /// The next begin (`true`) or end of an update in `data`: where it is over.
    fn next(&mut self, data: &[u8]) -> Option<(usize, bool)> {
        let mut at = 0;
        while at < data.len() {
            if self.matched == 0 {
                at += memchr::memchr(0x1b, &data[at..])? + 1;
                self.matched = 1;
            } else if let Some(&wanted) = UPDATE.get(self.matched) {
                if data[at] == wanted {
                    (self.matched, at) = (self.matched + 1, at + 1);
                } else {
                    self.matched = 0;
                }
            } else {
                self.matched = 0;
                match data[at] {
                    b'h' => return Some((at + 1, true)),
                    b'l' => return Some((at + 1, false)),
                    _ => {}
                }
            }
        }
        None
    }

    fn next_begin(&mut self, data: &[u8]) -> Option<usize> {
        let mut at = 0;
        loop {
            let (end, begins) = self.next(&data[at..])?;
            at += end;
            if begins {
                return Some(at);
            }
        }
    }

    /// Takes the part of `data` that belongs to the open update; `true` once it is whole.
    fn hold(&mut self, data: &[u8]) -> (usize, bool) {
        let mut at = 0;
        while let Some((end, begins)) = self.next(&data[at..]) {
            at += end;
            if !begins {
                self.held.extend_from_slice(&data[..at]);
                return (at, true);
            }
            self.until = Some(Instant::now() + UPDATE_TIME);
        }
        self.held.extend_from_slice(data);
        (data.len(), self.held.len() >= MOST_HELD)
    }

    /// An update that is over is not all applied yet.
    pub(super) fn is_due(&self) -> bool {
        self.due.is_some()
    }

    /// Whether the screen can be drawn at `now`: not in the middle of an update, unless that takes longer than it may.
    pub(super) fn can_show(&self, now: Instant) -> bool {
        self.due.as_ref().is_none_or(|due| now >= due.hidden_until)
    }

    /// How long the open update is still waited for.
    pub(super) fn left(&self, now: Instant) -> Option<Duration> {
        self.until.map(|until| until.saturating_duration_since(now))
    }
}

/// How much of `data` one slice of about `most` bytes takes, and those bytes with repeat counts that are of use: a
/// character is repeated for a screen of `cols` by `rows` at most, and tabs for a row. Not in the middle of a character, as
/// far as `data` goes.
fn cut(data: &[u8], most: usize, cols: usize, rows: usize) -> (usize, Cow<'_, [u8]>) {
    let screen = cols * rows;
    let mut end = data.len().min(most);
    if end < data.len() {
        // A character has four bytes at most, so some of it is left.
        end -= clear::partial_character_at_end(&data[..end]);
    }
    let mut limited: Option<Vec<u8>> = None;
    let (mut copied, mut at, mut cells, mut moved) = (0, 0, 0, 0);
    loop {
        let escape = memchr::memchr(0x1b, &data[at..end]).map(|found| at + found);
        let text = at..escape.unwrap_or(end);
        for feed in memchr::memchr3_iter(b'\n', 0x0b, 0x0c, &data[text.clone()]) {
            moved += 1;
            if moved >= rows::ROWS_AT_ONCE {
                end = text.start + feed + 1;
                break;
            }
        }
        let Some(escape) = escape.filter(|&escape| escape < end) else { break };
        at = escape + 1;
        let cost = match data.get(at) {
            Some(b'#' | b'c') => {
                // With the byte that says what to fill, unless that begins another sequence.
                let more = data[at] == b'#' && data.get(at + 1).is_some_and(|&byte| byte != 0x1b);
                at += 1 + usize::from(more);
                screen
            }
            Some(b'D' | b'E') => {
                at += 1;
                moved += 1;
                0
            }
            Some(b'[') => {
                let Some(sequence) = Sequence::read(&data[escape..]) else { continue };
                at = escape + sequence.len;
                let most = match sequence.last {
                    b'b' => screen,
                    b'I' | b'Z' => cols,
                    _ => usize::MAX,
                };
                if sequence.is_cancelled() || (sequence.count > most && !sequence.private) {
                    let out = limited.get_or_insert_default();
                    out.extend_from_slice(&data[copied..escape]);
                    sequence.write(most, &mut *out);
                    copied = at;
                }
                moved += sequence.rows(cols, rows);
                sequence.cells(cols, screen)
            }
            // Cancelled by the next, like a control sequence.
            Some(0x1b) => {
                limited.get_or_insert_default().extend_from_slice(&data[copied..escape]);
                copied = at;
                0
            }
            // The parser goes on with the sequence after a control character. No program sends that: one is enough for a slice.
            Some(0..0x20 | 0x7f) => MOST_CELLS,
            _ => 0,
        };
        cells += cost;
        end = end.max(at);
        if cells >= MOST_CELLS || moved >= rows::ROWS_AT_ONCE {
            end = at;
            break;
        }
    }
    match limited {
        Some(mut out) => {
            out.extend_from_slice(&data[copied..end]);
            (end, out.into())
        }
        None => (end, data[..end].into()),
    }
}

/// A control sequence. One that an escape cancels is left out of the slice: the graphics command that may begin there is taken
/// out later, and what follows it would be read as the rest of the sequence.
#[derive(Default)]
struct Sequence {
    len: usize,
    /// It begins with `?`.
    private: bool,
    /// The first parameter.
    count: usize,
    /// The parameters after the first, and the control characters between, which the parser carries out at once.
    rest: Vec<u8>,
    controls: Vec<u8>,
    /// What it does; an escape when it was cancelled.
    last: u8,
}

impl Sequence {
    /// The one `data` begins with, unless it is another kind, is not whole or is very long.
    fn read(data: &[u8]) -> Option<Self> {
        let mut sequence = Self { len: 2, ..Self::default() };
        for &byte in data.iter().take(MOST_SEQUENCE).skip(2) {
            if byte == 0x1b {
                sequence.last = byte;
                return Some(sequence);
            }
            sequence.len += 1;
            match byte {
                b'0'..=b'9' if sequence.rest.is_empty() => sequence.count = sequence.count.saturating_mul(10).saturating_add((byte - b'0') as usize),
                b'0'..=b';' => sequence.rest.push(byte),
                b'@'..=b'~' => {
                    sequence.last = byte;
                    return Some(sequence);
                }
                b'?' if sequence.len == 3 + sequence.controls.len() => sequence.private = true,
                0x18 | 0x1a | b' '..=b'/' | b'<'..=b'?' => return None,
                0..0x20 => sequence.controls.push(byte),
                // The parser passes over the others.
                _ => {}
            }
        }
        None
    }

    fn is_cancelled(&self) -> bool {
        self.last == 0x1b
    }

    /// About how many cells it writes or looks at, once its count is limited (`cut`).
    fn cells(&self, cols: usize, screen: usize) -> usize {
        match self.last {
            // The column mode, and those that change to the other screen or back; the others of a list are not looked at.
            b'h' | b'l' if self.private && (matches!(self.count, 3 | 47 | 1047 | 1049) || !self.rest.is_empty()) => screen,
            _ if self.private => 0,
            b'b' => self.count.min(screen) * TEXT_COST,
            // Without tab stops each looks at the whole row.
            b'I' | b'Z' => self.count.min(cols) * cols,
            b'J' | b'L' | b'M' | b'S' | b'T' => screen,
            _ => 0,
        }
    }

    /// How many rows it moves into the history at most, with those of the control characters in it.
    fn rows(&self, cols: usize, rows: usize) -> usize {
        let own = match self.last {
            b'S' | b'M' => self.count.clamp(1, rows),
            b'J' if self.count == 2 => rows,
            b'b' => (self.count / cols).min(rows),
            _ => 0,
        };
        own + self.controls.len()
    }

    /// The sequence with its count limited to `most`; of a cancelled one only what was carried out before.
    fn write(&self, most: usize, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.controls);
        if !self.is_cancelled() {
            out.extend_from_slice(format!("\x1b[{}", self.count.min(most)).as_bytes());
            out.extend_from_slice(&self.rest);
            out.push(self.last);
        }
    }
}

impl TerminalView {
    /// Bytes from the program, all of them now.
    pub(super) fn feed(&mut self, data: &[u8]) {
        self.feed_for(data, Duration::MAX);
    }

    /// Feeds `output` until it is used up or `time` is over, and says how much it was. Of an update that is over some can be
    /// left then too (`Updates::is_due`); it goes first the next time.
    pub(super) fn feed_for(&mut self, output: &[u8], time: Duration) -> usize {
        let started = Instant::now();
        let (mut done, mut slice) = (0, FIRST_SLICE);
        let (cols, rows) = (self.term.columns(), self.term.screen_lines());
        loop {
            if let Some(mut due) = self.updates.due.take() {
                let (end, bytes) = cut(&due.bytes[due.done..], slice, cols, rows);
                self.feed_slice(&bytes);
                due.done += end;
                if due.done < due.bytes.len() {
                    self.updates.due = Some(due);
                } else {
                    self.restore_selection(due.kept, selection::scroll_bound(&due.bytes, rows));
                }
            } else if done == output.len() {
                break;
            } else if self.updates.until.is_some() {
                let (end, whole) = self.updates.hold(&output[done..]);
                done += end;
                if whole {
                    self.end_update();
                }
            } else {
                let (mut end, mut bytes) = cut(&output[done..], slice, cols, rows);
                if let Some(begun) = self.updates.next_begin(&output[done..done + end]) {
                    (end, bytes) = cut(&output[done..done + begun], begun, cols, rows);
                    self.updates.until = Some(Instant::now() + UPDATE_TIME);
                }
                self.feed_slice(&bytes);
                done += end;
            }
            if started.elapsed() >= time {
                break;
            }
            slice = slice_after(slice);
        }
        done
    }

    /// What is held back is applied next, whether its end came or not.
    pub(super) fn end_update(&mut self) {
        let Some(hidden_until) = self.updates.until.take() else { return };
        self.updates.matched = 0;
        let bytes = std::mem::take(&mut self.updates.held);
        self.updates.due = Some(Due { bytes, done: 0, hidden_until, kept: self.keep_selection() });
    }

    /// A program that began an update and never ended it must not freeze the screen: at `now` its time may be up.
    pub(super) fn end_late_update(&mut self, now: Instant) {
        if self.updates.until.is_some_and(|until| now >= until) {
            self.end_update();
        }
    }
}

#[cfg(test)]
#[path = "terminal_output_tests.rs"]
mod tests;
