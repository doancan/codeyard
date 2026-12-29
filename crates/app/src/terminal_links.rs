//! Link hit testing for terminal clicks, hover and the context menu.
use super::*;

impl TerminalView {
    /// The address of a link the program marked (OSC 8) under the position, whether or not it opens.
    pub(super) fn marked_link_uri(&self, pos: Point<Pixels>) -> Option<String> {
        self.uri_at(self.grid_point(pos).0)
    }

    pub(super) fn uri_at(&self, at: GridPoint) -> Option<String> {
        let uri = self.term.grid()[at.line][at.column].hyperlink()?.uri().to_string();
        Some(uri.chars().filter(|c| !c.is_control()).take(300).collect())
    }

    /// Link at the position: (screen row, columns, link). The row is read cell by cell.
    pub(super) fn link_under(&self, pos: Point<Pixels>) -> Option<(usize, std::ops::Range<usize>, crate::links::Link)> {
        self.hit_link(pos, None)
    }

    /// Preserve the original URI for Copy Link, including escapes and position suffixes.
    pub(crate) fn link_text_under(&self, pos: Point<Pixels>) -> Option<String> {
        let mut raw = String::new();
        self.hit_link(pos, Some(&mut raw))?;
        Some(raw)
    }

    fn hit_link(&self, pos: Point<Pixels>, raw: Option<&mut String>) -> Option<(usize, std::ops::Range<usize>, crate::links::Link)> {
        let (at, _) = self.grid_point(pos);
        // `iter_from` skips the starting cell; read the row directly.
        let row = &self.term.grid()[at.line];
        let screen_row = (at.line.0 + self.term.grid().display_offset() as i32).max(0) as usize;
        // A link the program marked (OSC 8): its target, over the cells that carry it.
        if let Some(h) = row[at.column].hyperlink()
            && let Some(link) = crate::links::marked_link(h.uri())
        {
            let same = |c: usize| row[Column(c)].hyperlink().is_some_and(|x| x == h);
            let start = (0..=at.column.0).rev().take_while(|&c| same(c)).last().unwrap_or(at.column.0);
            let end = (at.column.0..self.size.cols).take_while(|&c| same(c)).last().unwrap_or(at.column.0) + 1;
            if let Some(raw) = raw {
                raw.push_str(h.uri());
            }
            return Some((screen_row, start..end, link));
        }
        // Treat soft wraps as one line, even across the scrollback boundary. Bound the
        // work on mouse move when a program prints an uninterrupted stream.
        let grid = self.term.grid();
        let width = grid.columns();
        let wraps = |line| grid[Line(line)][Column(width - 1)].flags.contains(Flags::WRAPLINE);
        let mut first = at.line.0;
        let mut last = first;
        let limit = (8192 / width).max(1) as i32;
        while first > grid.topmost_line().0 && wraps(first - 1) && last - first < limit {
            first -= 1;
        }
        while last < grid.bottommost_line().0 && wraps(last) && last - first < limit {
            last += 1;
        }
        let mut cells = Vec::with_capacity((last - first + 1) as usize * width);
        for line in first..=last {
            let row = &grid[Line(line)];
            cells.extend((0..width).map(|c| {
                let cell = &row[Column(c)];
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) { '\0' } else { text_char(cell.c) }
            }));
        }
        let offset = (at.line.0 - first) as usize * width;
        let (cols, link) = crate::links::link_at(&cells, offset + at.column.0)?;
        if (cols.start == 0 && first > grid.topmost_line().0 && wraps(first - 1)) || (cols.end == cells.len() && wraps(last)) {
            return None;
        }
        if let Some(raw) = raw {
            raw.extend(&cells[cols.clone()]);
        }
        let visible = cols.start.saturating_sub(offset)..(cols.end - offset).min(width);
        Some((screen_row, visible, link))
    }
}
