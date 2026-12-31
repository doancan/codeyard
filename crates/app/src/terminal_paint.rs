//! Drawing the terminal: the grid's cells become runs of text, backgrounds, marks and the cursor.

use super::*;

pub(super) struct Run {
    col: usize,
    /// The column after the text's last character.
    end: usize,
    text: String,
    fg: u32,
    bold: bool,
    italic: bool,
}

pub(super) struct Frame {
    rows: Vec<Vec<Run>>,
    /// Underlines and lines through the text.
    lines: Vec<cells::TextLine>,
    line_places: cells::LinePlaces,
    backgrounds: Vec<(usize, usize, usize, u32)>, // (row, start column, end, color)
    cursor: Option<(usize, usize, CursorShape)>,
    /// Link to underline: (row, start column, end).
    link: Option<(usize, usize, usize)>,
    /// Command marks on screen: (row, how it ended).
    marks: Vec<(usize, marks::MarkState)>,
    pictures: picture_paint::Drawing,
    cell_w: Pixels,
    line_h: Pixels,
}

/// Font size and row height for a terminal font size: the row keeps the design scale's size-to-line ratio
/// (whole pixels, so rows don't drift apart while painting).
/// Default row height as a multiple of the font size. Tighter than the editor's 1.5: terminal output (tables, box drawing,
/// progress bars) reads as one block.
pub(crate) const LINE_HEIGHT: f32 = 1.2;

/// Font size and whole-pixel row height for `terminal.fontSize` and `terminal.lineHeight`.
pub(crate) fn metrics(font_size: f32, line_height: f32) -> (f32, f32) {
    let size = font_size.clamp(6., 48.);
    let factor = if line_height.is_finite() { line_height.clamp(1., 2.) } else { LINE_HEIGHT };
    (size, (size * factor).round().max(size.ceil()))
}

pub(super) struct TerminalElement {
    pub(super) view: Entity<TerminalView>,
    pub(super) palette: Palette,
    pub(super) focused: bool,
}

impl IntoElement for TerminalElement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

/// Space between the panel's edges and the text grid. The left one also holds the command marks.
pub(super) const PAD_X: f32 = 14.;
pub(super) const PAD_Y: f32 = 8.;

fn grid_origin(bounds: Bounds<Pixels>) -> gpui::Point<Pixels> {
    point(bounds.left() + px(PAD_X), bounds.top() + px(PAD_Y))
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Option<Frame>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Frame> {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let probe = TextRun { len: 1, font: style.font(), color: c(self.palette.text).into(), background_color: None, underline: None, strikethrough: None };
        let zero = window.text_system().shape_line("0".into(), font_size, &[probe], None);
        let cell_w = zero.width;
        let line_h = self.view.read(cx).line_h();
        let line_places = cells::LinePlaces::new(font_size, zero.ascent, zero.descent, line_h);
        let cols = ((bounds.size.width - px(PAD_X * 2.)) / cell_w).floor().max(2.) as usize;
        let rows = ((bounds.size.height - px(PAD_Y * 2.)) / line_h).floor().max(1.) as usize;
        let origin = grid_origin(bounds);
        let me = window.window_handle().window_id();
        let may_resize = self.view.read(cx).may_set_size(me, cx);
        self.view.update(cx, |v, cx| {
            if may_resize {
                v.fit(cols, rows, cx);
            }
            v.grid = (origin, cell_w);
            let scale = window.scale_factor();
            v.pictures.cell = (cell_w / px(1.) * scale, line_h / px(1.) * scale);
            v.refresh_find_soon(cx);
        });

        let p = self.palette;
        let view = self.view.read(cx);
        let content = view.term.renderable_content();
        let colors = content.colors;
        let offset = content.display_offset as i32;
        let selection = content.selection;
        // Find bar open: every match on screen gets a tint (the current one is the selection).
        let mut found = view
            .find
            .as_ref()
            .and_then(|f| f.regex())
            .map(|mut regex| find::visible_matches(&view.term, &mut regex, offset, rows))
            .unwrap_or_default()
            .into_iter()
            .peekable();
        let current = view.find.as_ref().and_then(|f| f.current());
        let (found_bg, current_bg) = (mix(p.bg, p.warning, 0.22), mix(p.bg, p.warning, 0.45));
        let mut frame = Frame {
            rows: (0..rows).map(|_| Vec::new()).collect(),
            lines: Vec::new(),
            line_places,
            backgrounds: Vec::new(),
            cursor: None,
            link: view.hover_link.clone().map(|(r, c)| (r, c.start, c.end)),
            marks: view.visible_marks(rows),
            pictures: Default::default(),
            cell_w,
            line_h,
        };
        // A run starts with room for a typical stretch of text (never more than the rest of its row), not for a whole row:
        // a full-screen program's frame has dozens of short runs per row.
        const RUN_ROOM: usize = 48;
        let cols_hint = cols;
        // A screen normally contains only a handful of colour pairs. Resolve their contrast once
        // per frame, rather than doing luminance calculations for every terminal cell.
        let mut foregrounds = std::collections::HashMap::new();
        let mut parts = picture_paint::Cells::default();
        for cell in content.display_iter {
            let row = (cell.point.line.0 + offset) as usize;
            let col = cell.point.column.0;
            if row >= rows || cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let (mut fg, mut bg) = (resolve(&p, cell.fg, colors), resolve(&p, cell.bg, colors));
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            // Both iterators are in grid order: advance once, instead of scanning
            // every visible match for every cell (including selected cells).
            while found.peek().is_some_and(|m| m.end() < &cell.point) {
                found.next();
            }
            let search_match = found.peek().is_some_and(|m| m.contains(&cell.point));
            if current.as_ref().is_some_and(|m| m.contains(&cell.point)) {
                bg = current_bg;
            } else if selection.is_some_and(|s| s.contains(cell.point)) {
                bg = p.selection;
            } else if search_match {
                bg = found_bg;
            }
            if cell.flags.contains(Flags::HIDDEN) {
                fg = bg;
            } else {
                let key = (fg, bg, cell.flags.contains(Flags::DIM));
                fg = *foregrounds.entry(key).or_insert_with(|| colors::readable(key.0, key.1, key.2));
            }
            if bg != p.bg {
                let end = if cell.flags.contains(Flags::WIDE_CHAR) { col + 2 } else { col + 1 };
                match frame.backgrounds.last_mut() {
                    Some((r, _, e, color)) if *r == row && *e == col && *color == bg => *e = end,
                    _ => frame.backgrounds.push((row, col, end, bg)),
                }
            }
            if picture_cells::is_picture(cell.c) {
                parts.push(row, col, cell.point, &cell, selection.is_some_and(|s| s.contains(cell.point)));
                continue;
            }
            let ch = if cell.c == '\0' || cell.c == '\t' { ' ' } else { cell.c };
            let (bold, italic) = (cell.flags.contains(Flags::BOLD), cell.flags.contains(Flags::ITALIC));
            let width = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            cells::add_lines(&mut frame.lines, (row, col, width), &cell, fg, |color| resolve(&p, color, colors));
            // The marks of a decomposed letter are drawn with it.
            let marks = cells::marks_of(&cell);
            let alone = width == 2 || !marks.is_empty();
            let runs = &mut frame.rows[row];
            // A wide or composed character gets its own run: grid alignment must not break.
            let extend = runs.last_mut().filter(|r| !alone && r.fg == fg && r.bold == bold && r.italic == italic && r.end == col);
            match extend {
                Some(r) => {
                    r.text.push(ch);
                    r.end += 1;
                }
                None => {
                    let mut text = String::with_capacity(cols_hint.saturating_sub(col).min(RUN_ROOM));
                    text.push(ch);
                    text.extend(marks);
                    runs.push(Run { col, end: col + 1, text, fg, bold, italic });
                }
            }
            if alone {
                runs.push(Run { col: col + width, end: col + width, text: String::new(), fg, bold, italic });
            }
        }
        frame.pictures = parts.finish(&view.pictures);
        let cur = content.cursor;
        let cur_row = cur.point.line.0 + offset;
        if cur.shape != CursorShape::Hidden && cur_row >= 0 && (cur_row as usize) < rows && view.exit.is_none() {
            frame.cursor = Some((cur_row as usize, cur.point.column.0, cur.shape));
        }
        self.view.update(cx, |v, _| v.set_openable(&frame.pictures));
        Some(frame)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        frame: &mut Option<Frame>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(mut frame) = frame.take() else { return };
        let p = self.palette;
        let line_h = frame.line_h;
        let origin = grid_origin(bounds);
        let cell = |row: usize, col: usize| point(origin.x + frame.cell_w * col as f32, origin.y + line_h * row as f32);
        for (row, a, b, color) in &frame.backgrounds {
            window.paint_quad(fill(Bounds::new(cell(*row, *a), size(frame.cell_w * (b - a) as f32, line_h)), c(*color)));
        }
        frame.pictures.paint(origin, frame.cell_w, line_h, &p, window);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        for (row, runs) in std::mem::take(&mut frame.rows).into_iter().enumerate() {
            for run in runs.into_iter().filter(|r| !r.text.trim().is_empty()) {
                let mut font = style.font();
                if run.bold {
                    font.weight = FontWeight::BOLD;
                }
                if run.italic {
                    font.style = FontStyle::Italic;
                }
                let shape = |text: SharedString, window: &Window| {
                    let tr =
                        TextRun { len: text.len(), font: font.clone(), color: c(run.fg).into(), background_color: None, underline: None, strikethrough: None };
                    window.text_system().shape_line(text, font_size, &[tr], None)
                };
                let text = SharedString::from(run.text);
                let shaped = shape(text.clone(), window);
                // A symbol from another font has another width: then each character goes to its own cell.
                if cells::leaves_the_grid(run.end - run.col, shaped.width, frame.cell_w) {
                    for (i, (at, ch)) in text.char_indices().enumerate().filter(|(_, (_, ch))| *ch != ' ') {
                        let _ = shape(SharedString::from(text[at..at + ch.len_utf8()].to_string()), window).paint(cell(row, run.col + i), line_h, window, cx);
                    }
                    continue;
                }
                let _ = shaped.paint(cell(row, run.col), line_h, window, cx);
            }
        }
        for line in &frame.lines {
            cells::paint_line(line, cell(line.row, line.start), frame.cell_w, frame.line_places, window);
        }
        // Command marks in the left margin: green when it succeeded, red when it failed, grey while it runs.
        for (row, state) in &frame.marks {
            let color = state.color(&p);
            let d = px(5.);
            let at = point(bounds.left() + px((PAD_X - 5.) / 2.), origin.y + line_h * *row as f32 + (line_h - d) / 2.);
            window.paint_quad(fill(Bounds::new(at, size(d, d)), c(color)).corner_radii(d / 2.));
        }
        if let Some((row, a, b)) = frame.link {
            let at = cell(row, a);
            window.paint_quad(fill(Bounds::new(point(at.x, at.y + line_h - px(2.)), size(frame.cell_w * (b - a) as f32, px(1.))), c(p.accent)));
        }
        let composing = self.paint_composing(bounds, window, cx);
        if let Some((row, col, shape)) = frame.cursor.filter(|_| !composing) {
            let at = cell(row, col);
            let color = c(p.accent);
            let quad = match (shape, self.focused) {
                (_, false) | (CursorShape::HollowBlock, _) => gpui::outline(Bounds::new(at, size(frame.cell_w, line_h)), color, gpui::BorderStyle::Solid),
                (CursorShape::Beam, true) => fill(Bounds::new(at, size(px(2.), line_h)), color),
                (CursorShape::Underline, true) => fill(Bounds::new(point(at.x, at.y + line_h - px(2.)), size(frame.cell_w, px(2.))), color),
                _ => fill(Bounds::new(at, size(frame.cell_w, line_h)), crate::ui::ca(p.accent, 0.6)),
            };
            window.paint_quad(quad);
        }
    }
}

#[cfg(test)]
#[path = "terminal_paint_tests.rs"]
mod tests;
