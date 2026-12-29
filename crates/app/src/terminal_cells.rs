//! What a cell says and the lines drawn with its text: underlines in their styles and colours, and the line through it.

use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::vte::ansi::Color;
use gpui::UnderlineStyle;

use super::*;

/// A cell's character with the marks that combine with it (decomposed letters: `s` and a cedilla). A part of a picture is a
/// blank; its marks only number it.
pub(super) fn push_text(text: &mut String, cell: &Cell) {
    text.push(picture_cells::text_char(cell.c));
    text.extend(marks_of(cell));
}

/// The marks that combine with the text in a cell.
pub(super) fn marks_of(cell: &Cell) -> &[char] {
    if picture_cells::is_picture(cell.c) { &[] } else { cell.zerowidth().unwrap_or_default() }
}

/// The text of a row before the column `end`, without the second halves of wide characters.
pub(super) fn row_text(row: &alacritty_terminal::grid::Row<Cell>, end: usize) -> String {
    let mut text = String::with_capacity(end);
    row[..Column(end)].iter().filter(|cell| !cell.flags.contains(Flags::WIDE_CHAR_SPACER)).for_each(|cell| push_text(&mut text, cell));
    text
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Style {
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
    Through,
}

/// A line along the cells `start..end` of a row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct TextLine {
    pub(super) row: usize,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) style: Style,
    pub(super) color: u32,
}

/// Add the lines of the cell at `row`, `col` (`width` columns wide). They go on under blanks, and go on from the cell before.
pub(super) fn add_lines(lines: &mut Vec<TextLine>, (row, col, width): (usize, usize, usize), cell: &Cell, fg: u32, resolve: impl Fn(Color) -> u32) {
    if !cell.flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT) || cell.flags.contains(Flags::HIDDEN) {
        return;
    }
    let under = [
        (Flags::DOUBLE_UNDERLINE, Style::Double),
        (Flags::UNDERCURL, Style::Curly),
        (Flags::DOTTED_UNDERLINE, Style::Dotted),
        (Flags::DASHED_UNDERLINE, Style::Dashed),
        (Flags::UNDERLINE, Style::Single),
    ];
    let under = under.into_iter().find(|(flag, _)| cell.flags.contains(*flag)).map(|(_, style)| (style, cell.underline_color().map_or(fg, resolve)));
    let through = cell.flags.contains(Flags::STRIKEOUT).then_some((Style::Through, fg));
    for (style, color) in under.into_iter().chain(through) {
        // The cell before added two at most.
        match lines.iter_mut().rev().take(2).find(|l| (l.row, l.end, l.style, l.color) == (row, col, style, color)) {
            Some(line) => line.end += width,
            None => lines.push(TextLine { row, start: col, end: col + width, style, color }),
        }
    }
}

/// Whether the characters of a text of `cells` cells come out at other places than their cells.
pub(super) fn leaves_the_grid(cells: usize, width: Pixels, cell_w: Pixels) -> bool {
    cells > 1 && (width - cell_w * cells as f32).abs() > px(0.5)
}

/// Where the lines of a row are, from its top.
#[derive(Clone, Copy)]
pub(super) struct LinePlaces {
    under: Pixels,
    through: Pixels,
    thickness: Pixels,
}

impl LinePlaces {
    /// `ascent` and `descent` of the font at `font_size`, in a row of `line_h`: under the baseline, and through the middle
    /// of the small letters.
    pub(super) fn new(font_size: Pixels, ascent: Pixels, descent: Pixels, line_h: Pixels) -> Self {
        let baseline = (line_h - ascent - descent) / 2. + ascent;
        let thickness = px((f32::from(font_size) / 14.).round().max(1.));
        // The curly and the double one are three lines high.
        let under = (baseline + thickness).min(line_h - thickness * 3.);
        LinePlaces { under: under.round(), through: (baseline - font_size * 0.27).round(), thickness }
    }
}

/// Draw one line; `at` is the upper left corner of its first cell.
pub(super) fn paint_line(line: &TextLine, at: gpui::Point<Pixels>, cell_w: Pixels, places: LinePlaces, window: &mut Window) {
    let (width, thickness, color) = (cell_w * (line.end - line.start) as f32, places.thickness, c(line.color));
    let under = point(at.x, at.y + places.under);
    let quad = |from: gpui::Point<Pixels>, width: Pixels| fill(Bounds::new(from, size(width, thickness)), color);
    // `count` pieces in each cell, as wide as `share` of their room.
    let pieces = |count: usize, share: f32, window: &mut Window| {
        let room = cell_w / count as f32;
        for piece in 0..(line.end - line.start) * count {
            window.paint_quad(quad(point(under.x + room * piece as f32, under.y), room * share));
        }
    };
    match line.style {
        Style::Single => window.paint_quad(quad(under, width)),
        Style::Double => {
            window.paint_quad(quad(under, width));
            window.paint_quad(quad(point(under.x, under.y + thickness * 2.), width));
        }
        Style::Curly => window.paint_underline(under, width, &UnderlineStyle { color: Some(color.into()), thickness, wavy: true }),
        Style::Dotted => pieces(2, 0.5, window),
        Style::Dashed => pieces(1, 0.6, window),
        Style::Through => window.paint_quad(quad(point(at.x, at.y + places.through), width)),
    }
}
