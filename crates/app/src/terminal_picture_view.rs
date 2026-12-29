//! Pictures and the app around them: commands from the output, decoding on the background executor, the memory all terminals
//! share, and textures given back to the windows.

use std::collections::{HashMap, VecDeque};

use alacritty_terminal::term::cell::LineLength as _;
use alacritty_terminal::vte::ansi::Handler as _;
use gpui::{EntityId, Global, WeakEntity};

use super::pictures::Job;
use super::*;

/// Pictures decoded at the same time, over all terminals.
const DECODERS: usize = 2;
/// Memory for the decoded pictures of all terminals.
const MAX_BYTES: usize = 320 * 1024 * 1024;

/// How often the history is searched for the cells of pictures placed at the cursor, at most.
const SEARCH_EVERY: std::time::Duration = std::time::Duration::from_secs(10);
/// The pause after a search, in times of what it took: a long history is searched less often.
const SEARCH_PAUSE: u32 = 2000;

/// Tells Claude Code that this terminal draws Kitty graphics with Unicode placeholders. It goes by a list of terminal names
/// otherwise, and Codeyard is not on it.
const CLAUDE_CODE_DRAWS: &str = "CLAUDE_CODE_FORCE_TERMINAL_IMAGES";

/// What the terminals share.
#[derive(Default)]
struct Shared {
    running: usize,
    waiting: VecDeque<(WeakEntity<TerminalView>, Job)>,
    /// Memory of each terminal's decoded pictures.
    bytes: HashMap<EntityId, (WeakEntity<TerminalView>, usize)>,
}

impl Global for Shared {}

impl TerminalView {
    /// A graphics command in the output. Its answer goes the way of the parser's own, in the order they were asked for.
    pub(super) fn on_graphics(&mut self, piece: graphics::Piece) {
        match piece {
            graphics::Piece::Text(text) => self.feed_text(&text),
            graphics::Piece::Command(command) => {
                let deleted = (command.header.action == b'd' && !command.header.invalid).then_some(command.header.delete);
                let answer = self.pictures.apply(command);
                if let Some(draw) = self.pictures.take_draw() {
                    self.write_picture_cells(draw);
                }
                self.answer_program(answer);
                match deleted {
                    Some(what @ (b'a' | b'A')) => self.delete_on_screen(what == b'A'),
                    Some(what @ (b'c' | b'C')) => self.delete_under_cursor(what == b'C'),
                    _ => {}
                }
            }
            graphics::Piece::Cut => self.pictures.forget_transfer(),
        }
    }

    /// The environment of a new shell: programs are told that pictures work, unless they are off or the profile says
    /// otherwise. Not on a Windows host: whether its console passes graphics commands on is not known, and a program would
    /// leave out the text it prints instead of a picture. Not in `tmux` or `screen` either: they do not pass pictures on.
    pub(super) fn with_picture_support(&self, mut env: Vec<(String, String)>, cx: &App) -> Vec<(String, String)> {
        let told = env.iter().any(|(name, _)| name == CLAUDE_CODE_DRAWS);
        let multiplexer = self.shell().is_some_and(|shell| matches!(crate::ui::file_name(shell), "tmux" | "screen"));
        if cx.global::<crate::settings::Settings>().terminal_images && !told && !multiplexer && self.host.info().os != "windows" {
            env.push((CLAUDE_CODE_DRAWS.into(), "1".into()));
        }
        env
    }

    /// A picture placed at the cursor becomes cells like those a program prints for one. The cursor ends up behind its last
    /// row, as in Kitty; with `C=1` it stays, and what does not fit under it is not drawn.
    fn write_picture_cells(&mut self, draw: pictures::Draw) {
        self.release_sync();
        if self.term.grid().cursor.input_needs_wrap && !draw.cursor_stays {
            self.term.carriage_return();
            self.term.linefeed();
        }
        let first = self.term.grid().cursor.point.column.0;
        let cols = (draw.cols as usize).min(self.term.columns() - first);
        if !self.picture_cells_left(cols * draw.rows as usize) {
            self.keep_view_in_history();
            return self.pictures.remove_at_cursor(|serial| serial == draw.serial, false);
        }
        let mut line = self.term.grid().cursor.point.line;
        for row in 0..draw.rows {
            if row > 0 && draw.cursor_stays {
                line += 1;
                if line > self.term.bottommost_line() {
                    break;
                }
            } else if row > 0 {
                self.term.linefeed();
                line = self.term.grid().cursor.point.line;
            }
            self.blank_cut_characters(line, first, first + cols);
            for col in 0..cols {
                self.term.grid_mut()[line][Column(first + col)] = picture_cells::at_cursor(draw.serial, row, col as u32);
            }
        }
        if !draw.cursor_stays {
            let last = self.term.last_column();
            let cursor = &mut self.term.grid_mut().cursor;
            cursor.input_needs_wrap = first + cols > last.0;
            cursor.point.column = Column(first + cols).min(last);
        }
        self.keep_view_in_history();
        self.update_mark_shift();
        self.forget_find_match();
    }

    /// Columns `from` to `to` are overwritten: of a wide character that is only half in them the other half goes too, as when
    /// text is written over it.
    fn blank_cut_characters(&mut self, line: Line, from: usize, to: usize) {
        let row = &mut self.term.grid_mut()[line];
        let blank = |cell: &mut alacritty_terminal::term::cell::Cell| {
            cell.c = ' ';
            cell.flags.remove(Flags::WIDE_CHAR | Flags::WIDE_CHAR_SPACER);
            // Its combining characters.
            cell.extra = None;
        };
        if from > 0 && row[Column(from)].flags.contains(Flags::WIDE_CHAR_SPACER) {
            blank(&mut row[Column(from - 1)]);
        }
        if to < row.len() && row[Column(to)].flags.contains(Flags::WIDE_CHAR_SPACER) {
            blank(&mut row[Column(to)]);
        }
    }

    /// Whether `cells` more cells of pictures may be written in this turn of output. A command of a few bytes can ask for
    /// thousands, so a flood of them would hold up the window.
    fn picture_cells_left(&mut self, cells: usize) -> bool {
        let left = self.pictures.cells_left.checked_sub(cells);
        self.pictures.cells_left = left.unwrap_or(self.pictures.cells_left);
        left.is_some()
    }

    /// What a synchronized update holds back comes first: where the cursor is depends on it.
    fn release_sync(&mut self) {
        if self.parser.sync_timeout().sync_timeout().is_some() {
            self.parser.stop_sync(&mut self.term);
            self.keep_view_in_history();
        }
    }

    /// Delete the pictures placed at the cursor that the screen shows. The command is a few bytes and looks at every cell, so
    /// only the first ones of a turn are carried out at once; the rest become one at its end.
    fn delete_on_screen(&mut self, free: bool) {
        if !self.pictures.has_at_cursor() {
            return;
        }
        self.release_sync();
        let Some(left) = self.pictures.looks_left.checked_sub(self.term.screen_lines() * self.term.columns()) else {
            return self.pictures.delete_late(free, self.term.mode().contains(TermMode::ALT_SCREEN));
        };
        self.pictures.looks_left = left;
        let on_screen = self.serials_on_screen();
        self.pictures.remove_at_cursor(|serial| on_screen.contains(&serial), free);
    }

    fn finish_late_delete(&mut self) {
        let Some(late) = self.pictures.take_late_delete() else { return };
        // The screen it was about is gone: what it showed goes when the history is searched.
        if late.alt_screen != self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let mut on_screen = self.serials_on_screen();
        on_screen.retain(|&serial| self.pictures.is_before(serial, late));
        self.pictures.remove_at_cursor(|serial| on_screen.contains(&serial), late.free);
    }

    /// The placements the screen shows.
    fn serials_on_screen(&mut self) -> std::collections::HashSet<u32> {
        let (rows, cols) = (self.term.screen_lines(), self.term.columns());
        #[cfg(test)]
        {
            self.pictures.looked_at += rows * cols;
        }
        let grid = self.term.grid();
        (0..rows).flat_map(|r| (0..cols).filter_map(move |c| picture_cells::serial(&grid[Line(r as i32)][Column(c)]))).collect()
    }

    fn delete_under_cursor(&mut self, free: bool) {
        self.release_sync();
        let grid = self.term.grid();
        if let Some(under) = picture_cells::serial(&grid[grid.cursor.point]) {
            self.pictures.remove_at_cursor(|serial| serial == under, free);
        }
    }

    /// Pictures placed at the cursor go once their cells have left the history. The other screen's cells cannot be seen, so
    /// nothing is decided while a full-screen program runs.
    pub(super) fn free_pictures_out_of_history(&mut self) {
        if !self.pictures.has_at_cursor() || self.term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let grid = self.term.grid();
        let mut left = std::collections::HashSet::new();
        for line in grid.topmost_line().0..=grid.bottommost_line().0 {
            let row = &grid[Line(line)];
            // Blank ends of rows are most of a history.
            left.extend((0..row.line_length().0).filter_map(|c| picture_cells::serial(&row[Column(c)])));
        }
        self.pictures.remove_at_cursor(|serial| !left.contains(&serial), false);
    }

    fn answer_program(&mut self, answer: Option<String>) {
        if let Some(answer) = answer {
            // What a synchronized update holds back was asked earlier.
            self.release_sync();
            self.events.0.borrow_mut().push(TermEvent::PtyWrite(answer));
        }
    }

    /// Output is missing before what comes next.
    pub(super) fn note_output_gap(&mut self) {
        self.graphics.note_gap();
        self.pictures.forget_transfer();
    }

    /// A program that resets the terminal (`ESC c`, the `reset` command) is done with its pictures.
    pub(super) fn forget_pictures_on_reset(&mut self, text: &[u8]) {
        if !self.pictures.is_empty() && memchr::memmem::find(text, b"\x1bc").is_some() {
            self.pictures.clear();
        }
    }

    /// `terminal.images` changed (or was read again): off, the pictures go and their cells are blank. Also in a terminal that
    /// is not shown, which is not drawn.
    pub(super) fn show_pictures(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.pictures.enabled, enabled) && !enabled {
            self.pictures.clear();
            self.work_on_pictures(cx);
        }
    }

    /// Start decoding what arrived and give back what is not shown any more. Costs nothing without pictures.
    pub(super) fn work_on_pictures(&mut self, cx: &mut Context<Self>) {
        self.finish_late_delete();
        self.pictures.cells_left = pictures::CELLS_PER_TURN;
        self.pictures.looks_left = pictures::CELLS_PER_TURN;
        let started = std::time::Instant::now();
        if self.pictures.has_at_cursor() && started >= self.pictures.next_search {
            self.free_pictures_out_of_history();
            self.pictures.next_search = started + SEARCH_EVERY.max(started.elapsed() * SEARCH_PAUSE);
        }
        let released = self.pictures.take_released();
        let jobs = self.pictures.take_jobs();
        if released.is_empty() && jobs.is_empty() {
            return;
        }
        let (view, id, bytes) = (cx.weak_entity(), cx.entity_id(), self.pictures.bytes());
        // Once this update is over: every window is then there to give its texture back, and other terminals can be asked.
        cx.defer(move |cx| {
            give_back(released, cx);
            let shared = cx.default_global::<Shared>();
            shared.waiting.extend(jobs.into_iter().map(|job| (view.clone(), job)));
            note_bytes(view, id, bytes, cx);
            decode_next(cx);
        });
    }

    /// The terminal is closed: its pictures go with it.
    pub(super) fn drop_pictures(&mut self, id: EntityId, cx: &mut App) {
        self.pictures.clear();
        let released = self.pictures.take_released();
        if cx.has_global::<Shared>() {
            cx.global_mut::<Shared>().bytes.remove(&id);
        }
        cx.defer(move |cx| give_back(released, cx));
    }

    fn picture_decoded(&mut self, job: &Job, result: DecodeResult, cx: &mut Context<Self>) {
        self.pictures.decoded(job, result);
        self.work_on_pictures(cx);
        cx.notify();
    }

    /// The rows on screen as text for the accessibility tree. A picture is said on the first row that shows it, over its own
    /// cells, so that every other character stays the cell it is.
    pub(super) fn describe_pictures(&self, rows: &mut [String]) {
        if self.pictures.is_empty() {
            return;
        }
        let content = self.term.renderable_content();
        let offset = content.display_offset as i32;
        let (mut reader, mut blocks) = (picture_cells::Reader::default(), picture_cells::Blocks::default());
        // The place of each cell in its row's text (a wide character is one).
        let mut column = 0;
        for cell in content.display_iter {
            if cell.point.column.0 == 0 {
                column = 0;
            }
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            if picture_cells::is_picture(cell.c) {
                blocks.push((cell.point.line.0 + offset) as usize, column, reader.read(cell.point, &cell));
            }
            column += 1;
        }
        let mut said = std::collections::HashSet::new();
        for block in blocks.finish() {
            let Some(shown) = self.pictures.shown(&block) else { continue };
            let (Some(row), true) = (rows.get_mut(block.rows.0), said.insert((block.image, block.at_cursor, block.placement, block.origin))) else { continue };
            let room = block.cols.1 - block.cols.0;
            let full = crate::i18n::tf("Picture, {0} by {1} pixels", &[&shown.size.0, &shown.size.1]);
            let short = crate::i18n::t("Picture");
            let label = if full.chars().count() <= room { &full } else { short };
            let mut text: Vec<char> = row.chars().collect();
            for (cell, letter) in text.iter_mut().skip(block.cols.0).zip(label.chars().take(room)) {
                *cell = letter;
            }
            *row = text.into_iter().collect();
        }
    }

    /// The selected text; `None` when there is none, also when only pictures are selected.
    pub(super) fn selection_text(&self) -> Option<String> {
        self.term.selection_to_string().map(|text| self.without_pictures(text)).filter(|text| !text.is_empty())
    }

    /// `text` of the terminal without the cells of pictures. Where no program ever sent one, their character is
    /// text, unless it is numbered as a cell: the pictures of the time before a restart are gone, their cells are not.
    pub(super) fn without_pictures(&self, text: String) -> String {
        if self.pictures.had_any() || picture_cells::has_numbered_cells(&text) { picture_cells::without_pictures(text) } else { text }
    }
}

type DecodeResult = Result<(Arc<gpui::RenderImage>, (u32, u32)), picture_decode::Refused>;

/// The windows drop their textures of these pictures.
fn give_back(released: Vec<Arc<gpui::RenderImage>>, cx: &mut App) {
    for image in released {
        cx.drop_image(image, None);
    }
}

/// Start decoding while there is work and a decoder is free.
fn decode_next(cx: &mut App) {
    while cx.global::<Shared>().running < DECODERS {
        let Some((view, job)) = cx.global_mut::<Shared>().waiting.pop_front() else { return };
        // Deleted or sent again while it waited, or its terminal is closed.
        let wanted = view.read_with(cx, |t, _| t.pictures.wants(&job)).unwrap_or(false);
        if !wanted {
            view.update(cx, |t, _| t.pictures.decoded(&job, Err(picture_decode::BAD_DATA))).ok();
            continue;
        }
        cx.global_mut::<Shared>().running += 1;
        let work = cx.background_executor().spawn(async move {
            let result = picture_decode::decode(&job.text, job.format, job.compressed);
            (job, result)
        });
        cx.spawn(async move |cx| {
            let (job, result) = work.await;
            cx.update(|cx| {
                cx.global_mut::<Shared>().running -= 1;
                if let Some(terminal) = view.upgrade() {
                    let bytes = terminal.update(cx, |t, cx| {
                        t.picture_decoded(&job, result, cx);
                        t.pictures.bytes()
                    });
                    note_bytes(view, terminal.entity_id(), bytes, cx);
                    give_back(terminal.update(cx, |t, _| t.pictures.take_released()), cx);
                }
                decode_next(cx);
            })
            .ok();
        })
        .detach();
    }
}

/// A terminal's pictures now take `bytes`. Over the limit for all terminals, those shown least recently are given up.
fn note_bytes(view: WeakEntity<TerminalView>, id: EntityId, bytes: usize, cx: &mut App) {
    if view.upgrade().is_none() {
        cx.default_global::<Shared>().bytes.remove(&id);
        return;
    }
    cx.default_global::<Shared>().bytes.insert(id, (view, bytes));
    while cx.global::<Shared>().bytes.values().map(|(_, bytes)| bytes).sum::<usize>() > MAX_BYTES {
        let views: Vec<_> = cx.global::<Shared>().bytes.values().filter_map(|(view, _)| view.upgrade()).collect();
        let Some((_, view)) = views.into_iter().filter_map(|v| v.read(cx).pictures.oldest().map(|shown| (shown, v))).min_by_key(|(shown, _)| *shown) else {
            return;
        };
        let (left, released) = view.update(cx, |t, cx| {
            t.pictures.give_up_oldest();
            cx.notify();
            (t.pictures.bytes(), t.pictures.take_released())
        });
        give_back(released, cx);
        if let Some(entry) = cx.global_mut::<Shared>().bytes.get_mut(&view.entity_id()) {
            entry.1 = left;
        }
    }
}

/// How many terminals are known to hold pictures.
#[cfg(test)]
pub(super) fn terminals_with_pictures(cx: &App) -> usize {
    cx.try_global::<Shared>().map_or(0, |shared| shared.bytes.len())
}
