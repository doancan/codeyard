use alacritty_terminal::event::VoidListener;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::{Config, Term, test::TermSize};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

use super::*;

/// The combining character for `n`.
fn mark(n: usize) -> char {
    char::from_u32(DIACRITICS[n]).unwrap()
}

fn screen(output: &str) -> Term<VoidListener> {
    let mut term = Term::new(Config::default(), &TermSize::new(20, 4), VoidListener);
    Processor::<StdSyncHandler>::new().advance(&mut term, output.as_bytes());
    term
}

/// The picture cells of row `line`, as read.
fn parts(term: &Term<VoidListener>, line: i32) -> Vec<Part> {
    let mut reader = Reader::default();
    (0..20).map(|c| GridPoint::new(Line(line), Column(c))).filter(|&at| is_picture(term.grid()[at].c)).map(|at| reader.read(at, &term.grid()[at])).collect()
}

fn part(image: u32, placement: u32, row: u32, col: u32) -> Part {
    Part { image, at_cursor: false, placement, row, col }
}

/// What everything here rests on: the emulator keeps a placeholder in one cell and its marks with it.
#[test]
fn every_mark_stays_on_a_cell_of_its_own() {
    assert_eq!(MAX_CELLS, 297);
    for n in 0..297 {
        let term = screen(&format!("\x1b[38;5;9m{PLACEHOLDER}{}{}x", mark(n), mark(296 - n)));
        assert_eq!(parts(&term, 0), [part(9, 0, n as u32, 296 - n as u32)], "mark {n}");
        assert_eq!(term.grid()[Line(0)][Column(1)].c, 'x', "mark {n} takes no cell");
    }
}

#[test]
fn a_cell_says_which_picture_it_belongs_to() {
    let one = |colour: &str, marks: &[usize]| {
        let marks: String = marks.iter().map(|&n| mark(n)).collect();
        parts(&screen(&format!("{colour}{PLACEHOLDER}{marks}")), 0)[0]
    };
    assert_eq!(one("\x1b[38;5;200m", &[1, 2]), part(200, 0, 1, 2));
    assert_eq!(one("\x1b[31m", &[0, 0]), part(1, 0, 0, 0));
    assert_eq!(one("\x1b[38;2;1;2;3m", &[0, 0]), part(0x01_0203, 0, 0, 0));
    assert_eq!(one("\x1b[38;2;1;2;3m", &[0, 0, 42]), part(0x2a01_0203, 0, 0, 0));
    assert_eq!(one("\x1b[38;5;7m\x1b[58;5;5m", &[3, 0]), part(7, 5, 3, 0));
    assert_eq!(one("\x1b[38;5;7m\x1b[7m", &[0, 0]), part(7, 0, 0, 0), "reverse video does not change the number");
    assert_eq!(one("", &[]), part(0, 0, 0, 0));
}

#[test]
fn a_cell_goes_on_from_the_one_to_its_left() {
    let p = PLACEHOLDER;
    let row = |text: String| parts(&screen(&text), 0);
    assert_eq!(row(format!("\x1b[38;5;7m{p}{}{p}{p}", mark(2))), [part(7, 0, 2, 0), part(7, 0, 2, 1), part(7, 0, 2, 2)]);
    assert_eq!(row(format!("\x1b[38;5;7m{p}{}{}{}{p}", mark(2), mark(5), mark(1))), [part(0x100_0007, 0, 2, 5), part(0x100_0007, 0, 2, 6)]);
    assert_eq!(row(format!("\x1b[38;5;7m{p}{}{p}{}", mark(2), mark(3)))[1], part(7, 0, 3, 0), "another row starts at its first column");
    assert_eq!(row(format!("\x1b[38;5;7m{p}{p}\x1b[38;5;8m{p}"))[2], part(8, 0, 0, 0), "another picture");
    assert_eq!(row(format!("\x1b[38;5;7m{p}{p} {p}"))[2], part(7, 0, 0, 0), "text between them");
}

#[test]
fn neighbouring_cells_become_one_rectangle() {
    let mut blocks = Blocks::default();
    for row in 0..3 {
        for col in 0..4 {
            blocks.push(5 + row, 10 + col, part(1, 0, 2 + row as u32, col as u32));
        }
    }
    // Under it the lower half of another one, and a cell that does not fit in.
    blocks.push(8, 10, part(2, 0, 0, 0));
    blocks.push(8, 11, part(2, 0, 0, 5));
    assert_eq!(
        blocks.finish(),
        [
            Block { image: 1, at_cursor: false, placement: 0, origin: (3, 10), rows: (5, 8), cols: (10, 14) },
            Block { image: 2, at_cursor: false, placement: 0, origin: (8, 10), rows: (8, 9), cols: (10, 11) },
            Block { image: 2, at_cursor: false, placement: 0, origin: (8, 6), rows: (8, 9), cols: (11, 12) },
        ]
    );
}

#[test]
fn rows_that_are_not_next_to_each_other_stay_apart() {
    let mut blocks = Blocks::default();
    blocks.push(0, 0, part(1, 0, 0, 0));
    blocks.push(2, 0, part(1, 0, 2, 0));
    blocks.push(3, 0, part(1, 0, 3, 0));
    let rows: Vec<_> = blocks.finish().iter().map(|b| b.rows).collect();
    assert_eq!(rows, [(0, 1), (2, 4)]);
    assert!(Blocks::default().finish().is_empty());
}

#[test]
fn text_is_taken_without_its_pictures() {
    let cell = format!("{PLACEHOLDER}{}{}", mark(1), mark(2));
    let clean = |text: String| without_pictures(text);
    assert_eq!(clean("e\u{305}\n\nplain".into()), "e\u{305}\n\nplain", "marks on letters stay");
    assert_eq!(clean(format!("before\n{cell}{cell}\n  {cell}\nafter\n")), "before\nafter\n");
    assert_eq!(clean(format!("a{cell}b{cell}")), "ab");
    assert_eq!(clean(format!("before\n{cell}")), "before");
    assert_eq!(clean(cell), "");
}
