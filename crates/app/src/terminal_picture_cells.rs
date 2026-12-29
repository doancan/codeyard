//! The cells a picture is made of. A program prints U+10EEEE where a picture goes (Kitty's Unicode placeholders): the text
//! colour is the picture's number, the underline colour the placement's, and combining characters say which row and column of
//! the picture the cell shows. Being text they scroll, wrap and disappear with the lines they are on.

use alacritty_terminal::index::Point as GridPoint;
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::vte::ansi::{Color, Rgb};

/// The character a program prints for a cell of a picture.
pub(super) const PLACEHOLDER: char = '\u{10EEEE}';

/// The same for a picture placed at the cursor, whose cells Codeyard writes: the text colour is the number of the placement
/// here (`Pictures::at_cursor`). Another character, so that no program can name one of these by accident.
pub(super) const AT_CURSOR: char = '\u{10EEED}';

/// Most rows and columns of a picture: there are this many combining characters to count with.
pub(super) const MAX_CELLS: u32 = DIACRITICS.len() as u32;

/// Kitty's `rowcolumn-diacritics.txt`: the place in the list is the number. In order, to be searched.
#[rustfmt::skip]
const DIACRITICS: [u32; 297] = [
    0x305, 0x30d, 0x30e, 0x310, 0x312, 0x33d, 0x33e, 0x33f, 0x346, 0x34a, 0x34b, 0x34c,
    0x350, 0x351, 0x352, 0x357, 0x35b, 0x363, 0x364, 0x365, 0x366, 0x367, 0x368, 0x369,
    0x36a, 0x36b, 0x36c, 0x36d, 0x36e, 0x36f, 0x483, 0x484, 0x485, 0x486, 0x487, 0x592,
    0x593, 0x594, 0x595, 0x597, 0x598, 0x599, 0x59c, 0x59d, 0x59e, 0x59f, 0x5a0, 0x5a1,
    0x5a8, 0x5a9, 0x5ab, 0x5ac, 0x5af, 0x5c4, 0x610, 0x611, 0x612, 0x613, 0x614, 0x615,
    0x616, 0x617, 0x657, 0x658, 0x659, 0x65a, 0x65b, 0x65d, 0x65e, 0x6d6, 0x6d7, 0x6d8,
    0x6d9, 0x6da, 0x6db, 0x6dc, 0x6df, 0x6e0, 0x6e1, 0x6e2, 0x6e4, 0x6e7, 0x6e8, 0x6eb,
    0x6ec, 0x730, 0x732, 0x733, 0x735, 0x736, 0x73a, 0x73d, 0x73f, 0x740, 0x741, 0x743,
    0x745, 0x747, 0x749, 0x74a, 0x7eb, 0x7ec, 0x7ed, 0x7ee, 0x7ef, 0x7f0, 0x7f1, 0x7f3,
    0x816, 0x817, 0x818, 0x819, 0x81b, 0x81c, 0x81d, 0x81e, 0x81f, 0x820, 0x821, 0x822,
    0x823, 0x825, 0x826, 0x827, 0x829, 0x82a, 0x82b, 0x82c, 0x82d, 0x951, 0x953, 0x954,
    0xf82, 0xf83, 0xf86, 0xf87, 0x135d, 0x135e, 0x135f, 0x17dd, 0x193a, 0x1a17, 0x1a75, 0x1a76,
    0x1a77, 0x1a78, 0x1a79, 0x1a7a, 0x1a7b, 0x1a7c, 0x1b6b, 0x1b6d, 0x1b6e, 0x1b6f, 0x1b70, 0x1b71,
    0x1b72, 0x1b73, 0x1cd0, 0x1cd1, 0x1cd2, 0x1cda, 0x1cdb, 0x1ce0, 0x1dc0, 0x1dc1, 0x1dc3, 0x1dc4,
    0x1dc5, 0x1dc6, 0x1dc7, 0x1dc8, 0x1dc9, 0x1dcb, 0x1dcc, 0x1dd1, 0x1dd2, 0x1dd3, 0x1dd4, 0x1dd5,
    0x1dd6, 0x1dd7, 0x1dd8, 0x1dd9, 0x1dda, 0x1ddb, 0x1ddc, 0x1ddd, 0x1dde, 0x1ddf, 0x1de0, 0x1de1,
    0x1de2, 0x1de3, 0x1de4, 0x1de5, 0x1de6, 0x1dfe, 0x20d0, 0x20d1, 0x20d4, 0x20d5, 0x20d6, 0x20d7,
    0x20db, 0x20dc, 0x20e1, 0x20e7, 0x20e9, 0x20f0, 0x2cef, 0x2cf0, 0x2cf1, 0x2de0, 0x2de1, 0x2de2,
    0x2de3, 0x2de4, 0x2de5, 0x2de6, 0x2de7, 0x2de8, 0x2de9, 0x2dea, 0x2deb, 0x2dec, 0x2ded, 0x2dee,
    0x2def, 0x2df0, 0x2df1, 0x2df2, 0x2df3, 0x2df4, 0x2df5, 0x2df6, 0x2df7, 0x2df8, 0x2df9, 0x2dfa,
    0x2dfb, 0x2dfc, 0x2dfd, 0x2dfe, 0x2dff, 0xa66f, 0xa67c, 0xa67d, 0xa6f0, 0xa6f1, 0xa8e0, 0xa8e1,
    0xa8e2, 0xa8e3, 0xa8e4, 0xa8e5, 0xa8e6, 0xa8e7, 0xa8e8, 0xa8e9, 0xa8ea, 0xa8eb, 0xa8ec, 0xa8ed,
    0xa8ee, 0xa8ef, 0xa8f0, 0xa8f1, 0xaab0, 0xaab2, 0xaab3, 0xaab7, 0xaab8, 0xaabe, 0xaabf, 0xaac1,
    0xfe20, 0xfe21, 0xfe22, 0xfe23, 0xfe24, 0xfe25, 0xfe26, 0x10a0f, 0x10a38, 0x1d185, 0x1d186, 0x1d187,
    0x1d188, 0x1d189, 0x1d1aa, 0x1d1ab, 0x1d1ac, 0x1d1ad, 0x1d242, 0x1d243, 0x1d244,
];

fn number(c: char) -> Option<u32> {
    DIACRITICS.binary_search(&(c as u32)).ok().map(|i| i as u32)
}

pub(super) fn is_picture(c: char) -> bool {
    matches!(c, PLACEHOLDER | AT_CURSOR)
}

/// A cell's character as text: a blank for a part of a picture.
pub(super) fn text_char(c: char) -> char {
    if is_picture(c) { ' ' } else { c }
}

/// Whether a picture's character in `text` has a row or column with it, as programs print them.
pub(super) fn has_numbered_cells(text: &str) -> bool {
    text.chars().zip(text.chars().skip(1)).any(|(c, next)| is_picture(c) && number(next).is_some())
}

/// `text` as the terminal gives it (a selection, a command's output) without its picture cells. Lines that held only a
/// picture are left out.
pub(super) fn without_pictures(text: String) -> String {
    if !text.contains(is_picture) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if !line.contains(is_picture) {
            out.push_str(line);
            continue;
        }
        let start = out.len();
        let mut of_cell = false;
        out.extend(line.chars().filter(|&c| {
            of_cell = is_picture(c) || (of_cell && number(c).is_some());
            !of_cell
        }));
        if out[start..].trim().is_empty() {
            out.truncate(start);
        }
    }
    // The line before a picture at the end keeps no line break of its own.
    if !text.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    out
}

/// What a picture cell shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Part {
    /// The picture; the placement's own number for a cell of a picture at the cursor.
    pub image: u32,
    pub at_cursor: bool,
    /// 0: any placement of the picture.
    pub placement: u32,
    pub row: u32,
    pub col: u32,
}

/// The number a colour stands for.
fn color_number(color: Color) -> u32 {
    match color {
        Color::Spec(rgb) => (rgb.r as u32) << 16 | (rgb.g as u32) << 8 | rgb.b as u32,
        Color::Indexed(n) => n as u32,
        // `CSI 31 m` is colour 1; the default colour is no number.
        Color::Named(name) => Some(name as u32).filter(|n| *n < 16).unwrap_or(0),
    }
}

/// The cell of a picture at the cursor: `serial` of its placement (24 bits), and its row and column of the picture.
pub(super) fn at_cursor(serial: u32, row: u32, col: u32) -> Cell {
    let [_, r, g, b] = serial.to_be_bytes();
    let mut cell = Cell { c: AT_CURSOR, fg: Color::Spec(Rgb { r, g, b }), ..Cell::default() };
    for n in [row, col] {
        cell.push_zerowidth(char::from_u32(DIACRITICS[n.min(MAX_CELLS - 1) as usize]).unwrap_or('\u{305}'));
    }
    cell
}

/// The placement a cell of a picture at the cursor belongs to.
pub(super) fn serial(cell: &Cell) -> Option<u32> {
    (cell.c == AT_CURSOR).then(|| color_number(cell.fg))
}

/// Reads picture cells in grid order. A cell may leave out what follows from the one before it.
#[derive(Default)]
pub(super) struct Reader {
    last: Option<(GridPoint, Part)>,
}

impl Reader {
    pub fn read(&mut self, at: GridPoint, cell: &Cell) -> Part {
        let at_cursor = cell.c == AT_CURSOR;
        let low = color_number(cell.fg);
        let placement = cell.underline_color().map_or(0, color_number);
        let mut numbers = cell.zerowidth().unwrap_or_default().iter().map_while(|&c| number(c));
        let (row, col, high) = (numbers.next(), numbers.next(), numbers.next());
        // The cell to the left, when it is of the same picture (and of the same row of it).
        let left = self.last.filter(|(p, part)| {
            p.line == at.line
                && p.column + 1 == at.column
                && part.at_cursor == at_cursor
                && part.image & 0xff_ffff == low
                && part.placement == placement
                && row.is_none_or(|r| r == part.row)
        });
        let left = left.map(|(_, part)| part).filter(|part| col.is_none_or(|c| c == part.col + 1));
        let part = Part {
            image: low | high.filter(|h| *h < 256).map_or(left.map_or(0, |l| l.image & 0xff00_0000), |h| h << 24),
            at_cursor,
            placement,
            row: row.or(left.map(|l| l.row)).unwrap_or(0),
            col: col.or(left.map(|l| l.col + 1)).unwrap_or(0),
        };
        self.last = Some((at, part));
        part
    }
}

/// A rectangle of neighbouring cells that show one placement: the whole of it is drawn at `origin`, clipped to the rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Block {
    pub image: u32,
    pub at_cursor: bool,
    pub placement: u32,
    /// Where the picture's first cell would be on screen (row, column); negative when that is above or left of the view.
    pub origin: (i32, i32),
    /// On screen: rows and columns, ends excluded.
    pub rows: (usize, usize),
    pub cols: (usize, usize),
}

/// Gathers cells in grid order into as few blocks as possible: a whole picture is one.
#[derive(Default)]
pub(super) struct Blocks {
    done: Vec<Block>,
    /// The blocks whose last row is `open_row`, by what the next row has to match.
    open: std::collections::HashMap<(u32, bool, u32, (i32, i32), (usize, usize)), usize>,
    open_row: usize,
    current: Option<Block>,
}

impl Blocks {
    pub fn push(&mut self, row: usize, col: usize, part: Part) {
        let origin = (row as i32 - part.row as i32, col as i32 - part.col as i32);
        if let Some(b) = &mut self.current {
            if b.rows.0 == row && b.cols.1 == col && b.origin == origin && (b.image, b.at_cursor, b.placement) == (part.image, part.at_cursor, part.placement) {
                b.cols.1 += 1;
                return;
            }
            self.close();
        }
        self.current =
            Some(Block { image: part.image, at_cursor: part.at_cursor, placement: part.placement, origin, rows: (row, row + 1), cols: (col, col + 1) });
    }

    /// The current strip is complete: it makes a block above it taller, or starts one.
    fn close(&mut self) {
        let Some(strip) = self.current.take() else { return };
        if strip.rows.0 != self.open_row {
            let done = &self.done;
            self.open.retain(|_, i| done[*i].rows.1 == strip.rows.0);
            self.open_row = strip.rows.0;
        }
        let key = (strip.image, strip.at_cursor, strip.placement, strip.origin, strip.cols);
        match self.open.get(&key) {
            Some(&i) => self.done[i].rows.1 = strip.rows.1,
            None => {
                self.open.insert(key, self.done.len());
                self.done.push(strip);
            }
        }
    }

    pub fn finish(mut self) -> Vec<Block> {
        self.close();
        self.done
    }
}

#[cfg(test)]
#[path = "terminal_picture_cells_tests.rs"]
mod tests;
