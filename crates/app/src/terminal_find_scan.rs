//! Reading a long history in short turns, so that a search never holds up drawing and typing: counting the matches, and
//! walking to the next one. Output may arrive between two turns; the places follow their rows.

use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions as _;
use alacritty_terminal::index::{Column, Direction, Line, Point as GridPoint};
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};

use super::MAX_COUNT;

/// Rows read before looking at the time again.
pub(super) const COUNT_ROWS_PER_TURN: usize = 64;

/// Rows that a match of `query` can reach into past the row it starts in.
pub(super) fn overlap(query: &str, columns: usize) -> usize {
    query.chars().count().saturating_mul(2).div_ceil(columns).max(1)
}

pub(super) struct CountScan {
    pub regex: RegexSearch,
    pub next: GridPoint,
    pub bottom: Line,
    pub overlap: usize,
    pub total: usize,
}

impl CountScan {
    pub fn new<T>(term: &Term<T>, regex: RegexSearch, query: &str) -> Self {
        CountScan {
            regex,
            next: GridPoint::new(term.topmost_line(), Column(0)),
            bottom: term.bottommost_line(),
            overlap: overlap(query, term.columns()),
            total: 0,
        }
    }

    /// The rows moved up by `rows` since the last turn; those that came below are not counted.
    pub fn follow<T>(&mut self, term: &Term<T>, rows: i32) {
        self.bottom = (self.bottom - rows).max(term.topmost_line()).min(term.bottommost_line());
        self.next = GridPoint::new(self.next.line - rows, self.next.column).max(GridPoint::new(term.topmost_line(), Column(0)));
    }

    /// Reads the next rows; `true` at the end.
    pub fn advance<T>(&mut self, term: &Term<T>) -> bool {
        if self.next.line > self.bottom {
            return true;
        }
        let last = Line(self.next.line.0 + COUNT_ROWS_PER_TURN as i32 - 1).min(self.bottom);
        // A literal match can straddle a wrapped row at the boundary. Look ahead far
        // enough for that query, counting it only in the batch where it starts.
        let end = (last + self.overlap).min(self.bottom);
        let end = GridPoint::new(end, term.last_column());
        for found in
            RegexIter::new(self.next, end, Direction::Right, term, &mut self.regex).take_while(|m| m.start().line <= last).take(MAX_COUNT + 1 - self.total)
        {
            self.total += 1;
            // Continue after the last consumed match, even if it crossed the batch
            // boundary. Restarting at Column(0) would count overlapping matches twice.
            let end = *found.end();
            self.next = if end.column < term.last_column() { GridPoint::new(end.line, end.column + 1) } else { GridPoint::new(end.line + 1, Column(0)) };
        }
        self.next = self.next.max(GridPoint::new(last + 1, Column(0)));
        self.total > MAX_COUNT || self.next.line > self.bottom
    }
}

/// The way to the next match in one direction, around the end of the text and back to where it began.
pub(super) struct Walk {
    regex: RegexSearch,
    direction: Direction,
    next: GridPoint,
    /// The row it began in.
    from: Line,
    around: bool,
    overlap: usize,
}

impl Walk {
    pub fn new<T>(term: &Term<T>, regex: RegexSearch, query: &str, direction: Direction, from: GridPoint) -> Self {
        Walk { regex, direction, next: from, from: from.line, around: false, overlap: overlap(query, term.columns()) }
    }

    /// The rows moved up by `rows` since the last turn.
    pub fn follow<T>(&mut self, term: &Term<T>, rows: i32) {
        let top = term.topmost_line();
        self.from = (self.from - rows).max(top);
        self.next = GridPoint::new(self.next.line - rows, self.next.column).max(GridPoint::new(top, Column(0)));
    }

    /// Reads the next rows. `Some` at the end: the match, or that there is none.
    pub fn advance<T>(&mut self, term: &Term<T>) -> Option<Option<Match>> {
        let (top, bottom, rows) = (term.topmost_line(), term.bottommost_line(), COUNT_ROWS_PER_TURN as i32 - 1);
        let (found, edge, past) = match self.direction {
            Direction::Right => {
                let last = (self.next.line + rows).min(bottom);
                let end = GridPoint::new((last + self.overlap).min(bottom), term.last_column());
                let found = term.regex_search_right(&mut self.regex, self.next, end).filter(|m| m.start().line <= last);
                self.next = if last == bottom { GridPoint::new(top, Column(0)) } else { GridPoint::new(last + 1, Column(0)) };
                (found, last == bottom, last >= self.from)
            }
            Direction::Left => {
                let first = (self.next.line - rows).max(top);
                let end = GridPoint::new((first - self.overlap).max(top), Column(0));
                let found = term.regex_search_left(&mut self.regex, self.next, end).filter(|m| m.end().line >= first);
                self.next = GridPoint::new(if first == top { bottom } else { first - 1 }, term.last_column());
                (found, first == top, first <= self.from)
            }
        };
        if found.is_some() {
            return Some(found);
        }
        if self.around && (edge || past) {
            return Some(None);
        }
        self.around |= edge;
        None
    }
}
