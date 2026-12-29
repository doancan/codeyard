//! Pictures and the app around them: commands from the output, decoding on the background executor, the memory all terminals
//! share, and textures given back to the windows.

use std::collections::{HashMap, VecDeque};

use gpui::{EntityId, Global, WeakEntity};

use super::pictures::Job;
use super::*;

/// Pictures decoded at the same time, over all terminals.
const DECODERS: usize = 2;
/// Memory for the decoded pictures of all terminals.
const MAX_BYTES: usize = 320 * 1024 * 1024;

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
                let answer = self.pictures.apply(command);
                self.answer_program(answer);
            }
            graphics::Piece::Cut => self.pictures.forget_transfer(),
        }
    }

    /// The environment of a new shell: programs are told that pictures work, unless they are off or the profile says
    /// otherwise. Not on a Windows host: whether its console passes graphics commands on is not known, and a program would
    /// leave out the text it prints instead of a picture.
    pub(super) fn with_picture_support(&self, mut env: Vec<(String, String)>, cx: &App) -> Vec<(String, String)> {
        let told = env.iter().any(|(name, _)| name == CLAUDE_CODE_DRAWS);
        if cx.global::<crate::settings::Settings>().terminal_images && !told && self.host.info().os != "windows" {
            env.push((CLAUDE_CODE_DRAWS.into(), "1".into()));
        }
        env
    }

    fn answer_program(&self, answer: Option<String>) {
        if let Some(answer) = answer {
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

    /// `terminal.images` changed (or was read again): off, the pictures go and their cells are blank.
    pub(super) fn show_pictures(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.pictures.enabled, enabled) && !enabled {
            self.pictures.clear();
            self.work_on_pictures(cx);
        }
    }

    /// Start decoding what arrived and give back what is not shown any more. Costs nothing without pictures.
    pub(super) fn work_on_pictures(&mut self, cx: &mut Context<Self>) {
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
        let answer = self.pictures.decoded(job, result);
        self.answer_program(answer);
        self.drain_events(cx);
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
            let Some(shown) = self.pictures.shown(block.image, block.placement) else { continue };
            let (Some(row), true) = (rows.get_mut(block.rows.0), said.insert((block.image, block.placement, block.origin))) else { continue };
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
        self.term.selection_to_string().map(picture_cells::without_pictures).filter(|text| !text.is_empty())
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
