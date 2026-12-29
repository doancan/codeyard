//! Keeps recorded lines (command marks, messages, where the reader left the end) on their rows when rows move: old rows
//! leave a full history at the top, and a change of width wraps everything again.
//!
//! The parser says neither. So the history may grow a little past its limit while output is read and is cut back here, where
//! the rows that leave are counted. For a new width the recorded rows carry a mark in their first cell while they are
//! wrapped again.

use super::*;

/// Rows the history may have past its limit while output is read.
const SPARE_ROWS: usize = 4096;
/// The most output read at once past the limit. Far below `SPARE_ROWS`: a short sequence can move a whole screen. And no
/// more rows than the parser keeps in reserve (1,000) when the history is cut back: past that it gives them all back and
/// allocates new ones for the next output.
const PIECE: usize = 512;
/// The first of the private-use characters that number the rows during a change of width.
const FIRST_LABEL: u32 = 0xF0000;

/// Rows of history from which wrapping everything again is felt.
const LONG: usize = 5_000;
/// The shortest time between two widths of a long history, and how many times the last one's own time it is at least.
const REWRAP_PAUSE: std::time::Duration = std::time::Duration::from_millis(100);
const REWRAP_REST: u32 = 3;

/// The last change of width.
#[derive(Default)]
pub(super) struct Rewrap {
    /// When it was done, and how long to leave it at that.
    last: Option<(std::time::Instant, std::time::Duration)>,
    /// Draws again once the width may change.
    due: Option<gpui::Task<()>>,
}

pub(super) fn config(scrollback: usize) -> Config {
    Config { scrolling_history: scrollback + SPARE_ROWS, ..Config::default() }
}

impl TerminalView {
    fn on_main_screen(&self) -> bool {
        !self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Output for the parser; the rows that leave a full history are counted on the way.
    pub(super) fn advance_counted(&mut self, data: &[u8]) {
        let mut rest = data;
        while !rest.is_empty() {
            let room = self.scrollback.saturating_sub(self.history() as usize);
            let mut piece = rest.len().min(room.max(PIECE));
            if piece < rest.len() {
                piece -= clear::partial_character_at_end(&rest[..piece]);
            }
            self.parser.advance(&mut self.term, &rest[..piece]);
            self.count_rows();
            rest = &rest[piece..];
        }
    }

    /// Notes how far the rows moved. Recorded lines are forgotten when the history was erased, or when more rows left than can
    /// be told.
    pub(super) fn count_rows(&mut self) {
        // The other screen has no history; the marks are of the one that comes back.
        if !self.on_main_screen() {
            return;
        }
        let history = self.history();
        if history < self.marks.history_seen || history as usize >= self.scrollback + SPARE_ROWS {
            self.forget_marks();
        }
        self.cut_history();
    }

    /// Cuts the history of the main screen back to its limit.
    fn cut_history(&mut self) {
        let over = (self.history() as usize).saturating_sub(self.scrollback);
        if over > 0 {
            let grid = self.term.grid_mut();
            grid.update_history(self.scrollback);
            grid.update_history(self.scrollback + SPARE_ROWS);
            self.marks.shift += over as i64;
            self.marks.drop_before_top();
        }
        self.marks.history_seen = self.history();
    }

    /// `terminal.scrollback` changed.
    pub(super) fn set_scrollback(&mut self, scrollback: usize) {
        self.scrollback = scrollback;
        self.term.set_options(config(scrollback));
        self.count_rows();
    }

    /// The panel has room for this size now. While its edge is dragged a long history takes only some of the widths, and the
    /// last one: wrapping it again at each would hold up the window.
    pub(super) fn fit(&mut self, cols: usize, rows: usize, cx: &mut Context<Self>) {
        // Below a full-screen program the history is out of sight, but it is wrapped again too.
        let long = self.term.columns() != cols.max(2) && self.marks.history_seen as usize >= LONG;
        if !long {
            return self.set_size(cols, rows);
        }
        let wait = self.rewrap.last.and_then(|(at, rest)| rest.checked_sub(at.elapsed())).filter(|wait| !wait.is_zero());
        if let Some(wait) = wait {
            self.rewrap.due = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            }));
            return self.set_size(self.term.columns(), rows);
        }
        let started = std::time::Instant::now();
        self.set_size(cols, rows);
        self.rewrap = Rewrap { last: Some((std::time::Instant::now(), REWRAP_PAUSE.max(started.elapsed() * REWRAP_REST))), due: None };
    }

    /// Gives the terminal another size; the recorded lines stay with their rows.
    pub(super) fn resize_rows(&mut self, size: TermSize) {
        // The rows below a full-screen program change too, and the parser shows only one of the screens: the program's is
        // taken out for as long.
        let mut aside = None;
        if !self.on_main_screen() {
            let blank = alacritty_terminal::grid::Grid::new(self.term.screen_lines(), self.term.columns(), 0);
            aside = Some(std::mem::replace(self.term.grid_mut(), blank));
            self.term.swap_alt();
        }
        if size.cols == self.term.columns() {
            self.term.resize(size);
        } else {
            self.rewrap(size);
        }
        self.cut_history();
        if let Some(mut screen) = aside {
            self.term.swap_alt();
            screen.resize(false, size.rows, size.cols);
            *self.term.grid_mut() = screen;
        }
    }

    /// Wraps all rows again. Each recorded row is labelled in its first cell for as long.
    fn rewrap(&mut self, size: TermSize) {
        let mut lines: Vec<i64> = Vec::new();
        self.marks.each_line(|line| lines.push(*line));
        lines.sort_unstable();
        lines.dedup();
        // The line, and what its cell held besides the character.
        let mut labelled = Vec::with_capacity(lines.len());
        for line in lines {
            let Some(place) = self.grid_line(line) else { continue };
            let Some(label) = char::from_u32(FIRST_LABEL + labelled.len() as u32) else { break };
            let cell = &mut self.term.grid_mut()[place][Column(0)];
            labelled.push((line, cell.extra.clone()));
            cell.push_zerowidth(label);
        }
        self.term.resize(size);
        let grid = self.term.grid();
        let label = |line: i32, column: usize| {
            let last = *grid[Line(line)][Column(column)].zerowidth()?.last()?;
            (last as u32).checked_sub(FIRST_LABEL).map(|at| at as usize)
        };
        let places = labelled_places(labelled.len(), grid.topmost_line().0..=grid.bottommost_line().0, grid.columns(), label);
        let base = self.history() + self.marks.shift;
        let mut moved = std::collections::HashMap::new();
        for ((line, extra), place) in labelled.into_iter().zip(places) {
            let Some(place) = place else { continue };
            self.term.grid_mut()[place.line][place.column].extra = extra;
            moved.insert(line, base + i64::from(place.line.0));
        }
        self.marks.move_lines(|line| moved.get(&line).copied());
    }
}

/// Where the `count` labels are that `label` reads from a line and a column; they are still in their order. `None`: the row
/// left at the top. Reads no row more than a few times, however many labels are missing.
fn labelled_places(
    count: usize,
    lines: std::ops::RangeInclusive<i32>,
    columns: usize,
    mut label: impl FnMut(i32, usize) -> Option<usize>,
) -> Vec<Option<GridPoint>> {
    let mut places = vec![None; count];
    let mut note = |places: &mut Vec<Option<GridPoint>>, line: i32, column: usize| {
        if let Some(place) = label(line, column).and_then(|at| places.get_mut(at)) {
            *place = Some(GridPoint::new(Line(line), Column(column)));
        }
    };
    if count == 0 {
        return places;
    }
    // Nearly all are still the first of their row.
    lines.clone().for_each(|line| note(&mut places, line, 0));
    // One whose row went on the one above it can now be in the middle of a row: between its neighbours.
    let mut at = 0;
    let mut from = *lines.start();
    while at < count {
        if let Some(place) = places[at] {
            from = place.line.0;
            at += 1;
            continue;
        }
        let next = (at..count).find(|next| places[*next].is_some());
        let to = next.and_then(|next| places[next]).map_or(*lines.end(), |place| place.line.0);
        for line in from..=to {
            (1..columns).for_each(|column| note(&mut places, line, column));
        }
        at = next.unwrap_or(count);
    }
    places
}

#[cfg(test)]
#[path = "terminal_rows_tests.rs"]
mod tests;
