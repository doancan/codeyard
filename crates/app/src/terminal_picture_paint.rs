//! Drawing pictures: the cells of the view that belong to one become rectangles, and each shows its part of the picture.

use gpui::{ContentMask, Corners, RenderImage};

use super::picture_cells::{Blocks, Reader};
use super::picture_open::Openable;
use super::pictures::Shown;
use super::*;

/// How strongly the selection colours the picture under it.
const TINT: f32 = 0.45;

/// The picture cells of a frame, gathered while the view goes over its cells.
#[derive(Default)]
pub(super) struct Cells {
    reader: Reader,
    blocks: Blocks,
    /// Selected ones: row, first column, end.
    selected: Vec<(usize, usize, usize)>,
}

/// A rectangle of cells with what is drawn in it.
struct Part {
    shown: Shown,
    origin: (i32, i32),
    rows: (usize, usize),
    cols: (usize, usize),
}

/// The pictures of a frame.
#[derive(Default)]
pub(super) struct Drawing {
    parts: Vec<Part>,
    selected: Vec<(usize, usize, usize)>,
}

impl Cells {
    pub fn push(&mut self, row: usize, col: usize, at: GridPoint, cell: &alacritty_terminal::term::cell::Cell, selected: bool) {
        let part = self.reader.read(at, cell);
        self.blocks.push(row, col, part);
        if selected {
            match self.selected.last_mut() {
                Some((r, _, end)) if *r == row && *end == col => *end += 1,
                _ => self.selected.push((row, col, col + 1)),
            }
        }
    }

    pub fn finish(self, pictures: &pictures::Pictures) -> Drawing {
        let parts = self.blocks.finish().into_iter().filter_map(|b| {
            let shown = pictures.shown(&b)?;
            Some(Part { shown, origin: b.origin, rows: b.rows, cols: b.cols })
        });
        Drawing { parts: parts.collect(), selected: self.selected }
    }
}

/// Where the whole of a picture goes so that its `source` part fills `frame` when it is stretched, else as much of it as its
/// shape allows, in the middle; and where that part ends up.
fn fit(frame: Bounds<Pixels>, (width, height): (u32, u32), source: [u32; 4], stretched: bool) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let [x, y, w, h] = source.map(|n| n as f32);
    let (across, down) = (frame.size.width / px(w.max(1.)), frame.size.height / px(h.max(1.)));
    let (across, down) = if stretched { (across, down) } else { (across.min(down), across.min(down)) };
    let part = size(px(w * across), px(h * down));
    let at = point(frame.origin.x + (frame.size.width - part.width) / 2., frame.origin.y + (frame.size.height - part.height) / 2.);
    let whole = Bounds::new(point(at.x - px(x * across), at.y - px(y * down)), size(px(width as f32 * across), px(height as f32 * down)));
    (whole, Bounds::new(at, part))
}

impl Drawing {
    /// The cells on screen that open a picture when they are clicked.
    pub fn openable(&self) -> Vec<Openable> {
        self.parts.iter().filter_map(|p| Some(Openable { picture: p.shown.opens?, rows: p.rows, cols: p.cols })).collect()
    }

    /// Draw them on the grid whose first cell is at `origin`.
    pub fn paint(&self, origin: Point<Pixels>, cell_w: Pixels, line_h: Pixels, p: &Palette, window: &mut Window) {
        let area = |rows: (f32, f32), cols: (f32, f32)| {
            Bounds::new(point(origin.x + cell_w * cols.0, origin.y + line_h * rows.0), size(cell_w * (cols.1 - cols.0), line_h * (rows.1 - rows.0)))
        };
        for part in &self.parts {
            let (row, col) = (part.origin.0 as f32, part.origin.1 as f32);
            let frame = area((row, row + part.shown.rows as f32), (col, col + part.shown.cols as f32));
            let visible = area((part.rows.0 as f32, part.rows.1 as f32), (part.cols.0 as f32, part.cols.1 as f32));
            match &part.shown.image {
                Some(image) => {
                    let (whole, drawn) = fit(frame, part.shown.size, part.shown.source, part.shown.stretched);
                    paint_image(image, whole, visible.intersect(&drawn), window);
                }
                None => window.with_content_mask(Some(ContentMask { bounds: visible }), |window| {
                    window.paint_quad(gpui::quad(frame, Corners::default(), crate::ui::ca(p.text_muted, 0.06), px(1.), c(p.border), gpui::BorderStyle::Solid));
                }),
            }
        }
        for &(row, from, end) in &self.selected {
            window.paint_quad(fill(area((row as f32, row as f32 + 1.), (from as f32, end as f32)), crate::ui::ca(p.selection, TINT)));
        }
    }
}

fn paint_image(image: &Arc<RenderImage>, whole: Bounds<Pixels>, visible: Bounds<Pixels>, window: &mut Window) {
    window.with_content_mask(Some(ContentMask { bounds: visible }), |window| {
        // Fails only when the graphics card has no room for the texture: the cells stay blank.
        let _ = window.paint_image(whole, Corners::default(), image.clone(), 0, false);
    });
}

#[cfg(test)]
#[path = "terminal_picture_tests.rs"]
mod tests;
