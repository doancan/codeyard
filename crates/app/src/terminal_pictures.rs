//! The pictures of one terminal: what programs sent with Kitty's graphics protocol, where each is placed, and what is
//! answered. This part has no window and starts nothing: commands go in (`apply`), and what is to be done with a context
//! comes out (`take_jobs`, `take_released`; terminal_picture_view.rs).

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::RenderImage;

use super::graphics::{Command, Header, MAX_PAYLOAD};
use super::picture_cells::{Block, MAX_CELLS};
use super::picture_decode::{self as decode, Format, Refused};

/// Most pictures and placements of one terminal, and most memory for its decoded pictures.
const MAX_PICTURES: usize = 256;
const MAX_PLACEMENTS: usize = 1024;
const MAX_BYTES: usize = 128 * 1024 * 1024;
/// Most data that waits to be decoded: two of the largest pictures.
const MAX_WAITING: usize = MAX_PAYLOAD * 2;
/// Most cells written for pictures at the cursor in one turn of output: some full screens.
pub(super) const CELLS_PER_TURN: usize = 100_000;
/// Longest payload of a query that is counted.
const MAX_COUNTED: usize = 64 * 1024;
/// Numbers for pictures that came without one: the upper half, where programs do not start to count.
const OWN_IDS: u32 = 1 << 31;

const UNSUPPORTED_ACTION: Refused = "EINVAL:Unsupported action";
const UNSUPPORTED_FORMAT: Refused = "EINVAL:Unsupported format";
const UNSUPPORTED_KEY: Refused = "EINVAL:Unsupported key or value";
const UNSUPPORTED_DELETE: Refused = "EINVAL:Unsupported delete";
/// The same for every file, whether it is there or not: a program must not learn that from the answer.
const NO_FILES: Refused = "EBADF:Failed to read image file";
const NOT_FOUND: Refused = "ENOENT:Image not found";
const NO_ROOM: Refused = "ENOSPC:Too many images";

/// Order of use, over all terminals: the picture that was not shown for the longest time goes first.
fn now() -> u64 {
    static CLOCK: AtomicU64 = AtomicU64::new(1);
    CLOCK.fetch_add(1, Ordering::Relaxed)
}

/// A picture to be decoded.
#[derive(Debug)]
pub(super) struct Job {
    pub id: u32,
    pub serial: u64,
    pub text: Vec<u8>,
    pub format: Format,
    pub compressed: bool,
}

/// Who asked, and what they want to hear.
#[derive(Clone, Copy, Debug)]
struct Answer {
    id: u32,
    number: u32,
    placement: u32,
    quiet: u32,
}

impl Answer {
    fn to(h: &Header) -> Self {
        Self { id: h.id, number: h.number, placement: h.placement, quiet: h.quiet }
    }

    /// The answer as bytes for the program: none when it gave no number to answer to, or asked for silence.
    fn say(self, result: Result<(), Refused>) -> Option<String> {
        let silent = self.quiet > 1 || (self.quiet == 1 && result.is_ok());
        if silent || (self.id == 0 && self.number == 0) {
            return None;
        }
        let mut keys = Vec::new();
        for (key, value) in [("i", self.id), ("I", self.number), ("p", self.placement)] {
            if value > 0 {
                keys.push(format!("{key}={value}"));
            }
        }
        Some(format!("\x1b_G{};{}\x1b\\", keys.join(","), result.err().unwrap_or("OK")))
    }
}

#[derive(Debug)]
enum State {
    /// Not decoded yet; the picture that had the number before is shown until then.
    Loading(Option<Arc<RenderImage>>),
    Ready(Arc<RenderImage>),
    /// Refused, broken or given up for lack of memory: an empty frame.
    Missing,
}

#[derive(Debug)]
struct Placement {
    id: u32,
    cols: u32,
    rows: u32,
    /// The picture fills the box whatever its own shape: at the cursor, when both sides of the box were given.
    stretched: bool,
    source: [u32; 4],
}

/// A placement at the cursor: its cells name it by the number it has in `Pictures::at_cursor`.
#[derive(Debug)]
struct AtCursor {
    /// How many were placed before it.
    order: u64,
    image: u32,
    placement: Placement,
}

/// The most cells of a preview, across and down.
const PREVIEW: (f32, f32) = (32., 8.);

/// Cells to write at the cursor for a new placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Draw {
    pub serial: u32,
    pub cols: u32,
    pub rows: u32,
    pub cursor_stays: bool,
}

#[derive(Debug)]
struct Picture {
    /// Tells a late result for an earlier picture with the same number apart.
    serial: u64,
    number: u32,
    /// The program gave it no name: once it is not on the screen or in the history nobody can ask for it again.
    nameless: bool,
    /// As it was sent, in pixels; (0, 0) for one that was refused.
    size: (u32, u32),
    state: State,
    placements: Vec<Placement>,
    shown: Cell<u64>,
}

impl Picture {
    fn image(&self) -> Option<&Arc<RenderImage>> {
        match &self.state {
            State::Ready(image) | State::Loading(Some(image)) => Some(image),
            State::Loading(None) | State::Missing => None,
        }
    }
}

/// A placement as it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shown {
    /// `None`: an empty frame.
    pub image: Option<Arc<RenderImage>>,
    /// As it was sent, in pixels.
    pub size: (u32, u32),
    /// The box in cells.
    pub cols: u32,
    pub rows: u32,
    pub stretched: bool,
    /// The part to draw, in the pixels of `size`: x, y, width, height.
    pub source: [u32; 4],
    /// The picture's serial, when it is drawn smaller than it is: a click shows it in full.
    pub opens: Option<u64>,
}

/// Pictures on the screen that are deleted at the end of the turn: too many deletions came to look at the screen for each.
#[derive(Clone, Copy)]
pub(super) struct LateDelete {
    pub free: bool,
    /// The screen it is about.
    pub alt_screen: bool,
    /// Those placed later stay.
    before: u64,
}

struct Transfer {
    header: Header,
    text: Vec<u8>,
    too_long: bool,
}

pub(super) struct Pictures {
    /// `terminal.images`: off, commands are dropped without an answer.
    pub enabled: bool,
    /// Cells that may still be written for pictures in this turn of output.
    pub cells_left: usize,
    /// Cells that may still be looked at for pictures to delete in this turn.
    pub looks_left: usize,
    /// Cells looked at for that, for tests.
    #[cfg(test)]
    pub looked_at: usize,
    /// When the history is searched next for pictures that are still in it.
    pub next_search: std::time::Instant,
    /// A cell in device pixels, from the last paint.
    pub cell: (f32, f32),
    /// Big pictures at the cursor become previews: in the shell, not in a full-screen program, which lays its screen out itself.
    pub previews: bool,
    pictures: HashMap<u32, Picture>,
    at_cursor: HashMap<u32, AtCursor>,
    last_at_cursor: u32,
    placed: u64,
    late_delete: Option<LateDelete>,
    draw: Option<Draw>,
    transfer: Option<Transfer>,
    jobs: Vec<Job>,
    /// Bytes in `jobs` and in those being decoded.
    waiting: usize,
    released: Vec<Arc<RenderImage>>,
    serial: u64,
}

impl Pictures {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            cells_left: CELLS_PER_TURN,
            looks_left: CELLS_PER_TURN,
            #[cfg(test)]
            looked_at: 0,
            next_search: std::time::Instant::now(),
            cell: (8., 16.),
            previews: false,
            pictures: HashMap::new(),
            at_cursor: HashMap::new(),
            last_at_cursor: 0,
            placed: 0,
            late_delete: None,
            draw: None,
            transfer: None,
            jobs: Vec::new(),
            waiting: 0,
            released: Vec::new(),
            serial: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }

    /// Carry out a command; the answer to it comes back. It is given at once, so that answers keep the order of the questions
    /// and none is missing: that a picture's data is broken further in shows only later, as an empty frame.
    pub fn apply(&mut self, command: Command) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let Command { header, payload, too_long } = command;
        if matches!(header.action, b't' | b'T') {
            return self.transmit(header, payload, too_long);
        }
        let result = match header.action {
            _ if header.invalid => Err(UNSUPPORTED_KEY),
            b'q' => query(&header, &payload, too_long).map(|_| ()),
            b'p' => self.place_existing(&header),
            b'd' => self.delete(&header),
            _ => Err(UNSUPPORTED_ACTION),
        };
        // Nothing is said about a deletion that worked.
        if header.action == b'd' && result.is_ok() {
            return None;
        }
        Answer::to(&header).say(result)
    }

    fn transmit(&mut self, header: Header, payload: Vec<u8>, too_long: bool) -> Option<String> {
        // Without an `m` too: kitty's `icat` leaves out keys that have their default, so its last piece has none.
        let continues = self
            .transfer
            .as_ref()
            .is_some_and(|t| !header.starts && (header.id == 0 || header.id == t.header.id) && (header.number == 0 || header.number == t.header.number));
        if continues {
            let transfer = self.transfer.as_mut()?;
            transfer.too_long |= too_long || transfer.text.len() + payload.len() > MAX_PAYLOAD;
            if transfer.too_long {
                transfer.text = Vec::new();
            } else {
                transfer.text.extend_from_slice(&payload);
            }
            transfer.header.quiet = transfer.header.quiet.max(header.quiet);
        } else {
            // The rest of a picture whose start was lost.
            if header.chunk && !header.starts {
                self.transfer = None;
                return None;
            }
            self.transfer = Some(Transfer { header: header.clone(), text: payload, too_long });
        }
        if header.more {
            return None;
        }
        let transfer = self.transfer.take()?;
        self.receive(transfer)
    }

    /// A picture arrived whole.
    fn receive(&mut self, Transfer { header, text, too_long }: Transfer) -> Option<String> {
        let nameless = header.id == 0 && header.number == 0;
        // Nothing could ever show it.
        if nameless && (header.action != b'T' || header.placeholders) {
            return None;
        }
        let id = if header.id == 0 { self.free_id() } else { header.id };
        let answer = Answer { id: if nameless { 0 } else { id }, ..Answer::to(&header) };
        let checked = if header.invalid { Err(UNSUPPORTED_KEY) } else { query(&header, &text, too_long) }
            .and_then(|checked| if self.waiting + text.len() > MAX_WAITING { Err(NO_ROOM) } else { Ok(checked) });
        self.serial += 1;
        // The placements of an earlier picture with this number go with it.
        self.at_cursor.retain(|_, p| p.image != id);
        let before = self.pictures.remove(&id).and_then(|p| match p.state {
            State::Ready(image) | State::Loading(Some(image)) => Some(image),
            _ => None,
        });
        let size = checked.map_or((0, 0), |(_, size)| size);
        let state = match checked {
            Ok((format, _)) => {
                self.waiting += text.len();
                self.jobs.push(Job { id, serial: self.serial, text, format, compressed: header.compression.is_some() });
                State::Loading(before)
            }
            // At the cursor a program goes on as if nothing had been sent.
            Err(refused) if !header.placeholders => {
                self.released.extend(before);
                return answer.say(Err(refused));
            }
            Err(_) => {
                self.released.extend(before);
                State::Missing
            }
        };
        self.pictures
            .insert(id, Picture { serial: self.serial, number: header.number, nameless, size, state, placements: Vec::new(), shown: Cell::new(now()) });
        let placed = if header.action == b'T' { self.place(id, &header) } else { Ok(()) };
        self.keep_within_limits();
        answer.say(checked.map(|_| ()).and(placed))
    }

    /// A picture was decoded, or could not be: an empty frame is drawn then.
    pub fn decoded(&mut self, job: &Job, result: Result<(Arc<RenderImage>, (u32, u32)), Refused>) {
        self.waiting = self.waiting.saturating_sub(job.text.len());
        // Deleted, replaced or forgotten since: the result is dropped.
        let Some(picture) = self.pictures.get_mut(&job.id).filter(|p| p.serial == job.serial) else { return };
        let state = match result {
            Ok((image, size)) => {
                picture.size = size;
                State::Ready(image)
            }
            Err(_) => State::Missing,
        };
        if let State::Loading(Some(before)) = std::mem::replace(&mut picture.state, state) {
            self.released.push(before);
        }
        picture.shown.set(now());
        self.keep_within_limits();
    }

    /// Whether the picture of `job` is still wanted.
    pub fn wants(&self, job: &Job) -> bool {
        self.pictures.get(&job.id).is_some_and(|p| p.serial == job.serial)
    }

    fn free_id(&self) -> u32 {
        (OWN_IDS..=u32::MAX).find(|id| !self.pictures.contains_key(id)).unwrap_or(u32::MAX)
    }

    /// The picture a header names: by id, else the newest one with that number.
    fn find(&self, h: &Header) -> Option<u32> {
        match (h.id, h.number) {
            (0, 0) => None,
            (0, number) => self.pictures.iter().filter(|(_, p)| p.number == number).max_by_key(|(_, p)| p.serial).map(|(id, _)| *id),
            (id, _) => self.pictures.contains_key(&id).then_some(id),
        }
    }

    fn place_existing(&mut self, h: &Header) -> Result<(), Refused> {
        let id = self.find(h).ok_or(NOT_FOUND)?;
        self.place(id, h)
    }

    fn place(&mut self, id: u32, h: &Header) -> Result<(), Refused> {
        if !h.placeholders {
            return self.place_at_cursor(id, h);
        }
        let others: usize = self.pictures.values().map(|p| p.placements.len()).sum();
        let picture = self.pictures.get_mut(&id).ok_or(NOT_FOUND)?;
        let new = Placement { id: h.placement, cols: h.cols.min(MAX_CELLS), rows: h.rows.min(MAX_CELLS), stretched: false, source: h.source };
        match picture.placements.iter_mut().find(|p| p.id == h.placement) {
            Some(same) => *same = new,
            None if others >= MAX_PLACEMENTS => return Err(NO_ROOM),
            None => picture.placements.push(new),
        }
        Ok(())
    }

    fn place_at_cursor(&mut self, id: u32, h: &Header) -> Result<(), Refused> {
        let picture = self.pictures.get(&id).ok_or(NOT_FOUND)?;
        let source = source_in(h.source, picture.size);
        let (cols, rows) = box_of(h.cols.min(MAX_CELLS), h.rows.min(MAX_CELLS), (source[2], source[3]), self.cell);
        // With `C=1` the program moves the cursor itself, by the size it asked for.
        let (cols, rows) = if self.previews && !h.cursor_stays { preview_of(cols, rows) } else { (cols, rows) };
        // A placement with a number of its own is moved.
        self.at_cursor.retain(|_, p| h.placement == 0 || (p.image, p.placement.id) != (id, h.placement));
        while self.at_cursor.len() >= MAX_PLACEMENTS {
            let Some(oldest) = self.at_cursor.keys().min().copied() else { break };
            self.at_cursor.remove(&oldest);
        }
        // 24 bits fit in a cell's colour.
        self.last_at_cursor = self.last_at_cursor % 0xff_ffff + 1;
        let serial = self.last_at_cursor;
        self.placed += 1;
        self.at_cursor.insert(
            serial,
            AtCursor {
                order: self.placed,
                image: id,
                placement: Placement { id: h.placement, cols, rows, stretched: h.cols > 0 && h.rows > 0, source: h.source },
            },
        );
        self.draw = Some(Draw { serial, cols, rows, cursor_stays: h.cursor_stays });
        Ok(())
    }

    /// The cells to write for the command that was just carried out.
    pub fn take_draw(&mut self) -> Option<Draw> {
        self.draw.take()
    }

    /// Whether a program ever sent one here.
    pub fn had_any(&self) -> bool {
        self.serial > 0
    }

    /// Whether anything was placed at the cursor.
    pub fn has_at_cursor(&self) -> bool {
        !self.at_cursor.is_empty()
    }

    /// Placements at the cursor go when `gone` says so, and pictures nobody can show any more with them; `free`: those with
    /// a name too.
    pub fn remove_at_cursor(&mut self, gone: impl Fn(u32) -> bool, free: bool) {
        let mut images = HashSet::new();
        self.at_cursor.retain(|serial, p| {
            let gone = gone(*serial);
            if gone {
                images.insert(p.image);
            }
            !gone
        });
        for id in images {
            let unused = self.pictures.get(&id).is_some_and(|p| (free || p.nameless) && p.placements.is_empty());
            if unused && !self.at_cursor.values().any(|p| p.image == id) {
                self.remove(id);
            }
        }
    }

    /// Delete what is on screen once this turn of output is over.
    pub fn delete_late(&mut self, free: bool, alt_screen: bool) {
        let free = free || self.late_delete.is_some_and(|late| late.free && late.alt_screen == alt_screen);
        self.late_delete = Some(LateDelete { free, alt_screen, before: self.placed });
    }

    pub fn take_late_delete(&mut self) -> Option<LateDelete> {
        self.late_delete.take()
    }

    /// Whether the placement `serial` was there when `late` was asked for.
    pub fn is_before(&self, serial: u32, late: LateDelete) -> bool {
        self.at_cursor.get(&serial).is_some_and(|p| p.order <= late.before)
    }

    fn delete(&mut self, h: &Header) -> Result<(), Refused> {
        match h.delete {
            // These are about pictures at the cursor, which only the view can find (`on_graphics`). Those in placeholders stay
            // until their text is gone: Claude Code sends `d=a` and keeps its own.
            b'a' | b'A' | b'c' | b'C' => Ok(()),
            b'i' | b'I' | b'n' | b'N' => {
                let by_number = matches!(h.delete, b'n' | b'N');
                let named = Header { id: if by_number { 0 } else { h.id }, number: if by_number { h.number } else { 0 }, ..Header::default() };
                let Some(id) = self.find(&named) else { return Ok(()) };
                let Some(picture) = self.pictures.get_mut(&id) else { return Ok(()) };
                picture.placements.retain(|p| h.placement != 0 && p.id != h.placement);
                let unused = picture.placements.is_empty();
                self.at_cursor.retain(|_, p| p.image != id || (h.placement != 0 && p.placement.id != h.placement));
                if h.delete.is_ascii_uppercase() && unused && !self.at_cursor.values().any(|p| p.image == id) {
                    self.remove(id);
                }
                Ok(())
            }
            _ => Err(UNSUPPORTED_DELETE),
        }
    }

    fn remove(&mut self, id: u32) {
        self.at_cursor.retain(|_, p| p.image != id);
        if let Some(Picture { state: State::Ready(image) | State::Loading(Some(image)), .. }) = self.pictures.remove(&id) {
            self.released.push(image);
        }
    }

    /// Forget everything (the setting went off, the terminal was reset or closed).
    pub fn clear(&mut self) {
        self.transfer = None;
        self.late_delete = None;
        self.waiting = self.waiting.saturating_sub(self.jobs.drain(..).map(|j| j.text.len()).sum());
        for id in self.pictures.keys().copied().collect::<Vec<_>>() {
            self.remove(id);
        }
    }

    /// The rest of the picture that was arriving is lost.
    pub fn forget_transfer(&mut self) {
        self.transfer = None;
    }

    pub fn take_jobs(&mut self) -> Vec<Job> {
        std::mem::take(&mut self.jobs)
    }

    /// Pictures that are not drawn any more: the window still holds a texture of each.
    pub fn take_released(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.released)
    }

    /// Memory of the decoded pictures.
    pub fn bytes(&self) -> usize {
        self.pictures.values().filter_map(Picture::image).map(|image| decode::bytes_of(image)).sum()
    }

    /// When the decoded picture that was shown least recently was last shown.
    pub fn oldest(&self) -> Option<u64> {
        self.least_recent().map(|(shown, _)| shown)
    }

    fn least_recent(&self) -> Option<(u64, u32)> {
        self.pictures.iter().filter(|(_, p)| p.image().is_some()).map(|(id, p)| (p.shown.get(), *id)).min()
    }

    /// Give up the pixels of the picture that was shown least recently; an empty frame stays in its place.
    pub fn give_up_oldest(&mut self) {
        let Some((_, id)) = self.least_recent() else { return };
        let Some(picture) = self.pictures.get_mut(&id) else { return };
        let state = match picture.state {
            State::Loading(_) => State::Loading(None),
            _ => State::Missing,
        };
        if let State::Ready(image) | State::Loading(Some(image)) = std::mem::replace(&mut picture.state, state) {
            self.released.push(image);
        }
    }

    fn keep_within_limits(&mut self) {
        while self.pictures.len() > MAX_PICTURES {
            let Some(id) = self.pictures.iter().min_by_key(|(_, p)| p.shown.get()).map(|(id, _)| *id) else { break };
            self.remove(id);
        }
        while self.bytes() > MAX_BYTES {
            self.give_up_oldest();
        }
    }

    /// What the cells of `block` belong to; `None` when the program never sent it or deleted it: they are blank.
    pub fn shown(&self, block: &Block) -> Option<Shown> {
        if block.at_cursor {
            let at = self.at_cursor.get(&block.image)?;
            return Some(self.pictures.get(&at.image)?.shown(&at.placement, self.cell));
        }
        let picture = self.pictures.get(&block.image)?;
        let place = picture.placements.iter().find(|p| block.placement == 0 || p.id == block.placement)?;
        Some(picture.shown(place, self.cell))
    }

    /// The picture a click opened, with its size in pixels, for as long as it is there.
    pub fn opened(&self, serial: u64) -> Option<(Arc<RenderImage>, (u32, u32))> {
        let picture = self.pictures.values().find(|p| p.serial == serial)?;
        picture.shown.set(now());
        Some((picture.image()?.clone(), picture.size))
    }
}

impl Picture {
    fn shown(&self, place: &Placement, cell: (f32, f32)) -> Shown {
        self.shown.set(now());
        let source = source_in(place.source, self.size);
        let (cols, rows) = box_of(place.cols, place.rows, (source[2], source[3]), cell);
        // A box of whole cells may be a hair smaller than the picture it was made for (`box_of`).
        let scale = (cols as f32 * cell.0 / source[2].max(1) as f32).min(rows as f32 * cell.1 / source[3].max(1) as f32);
        let opens = (scale < 0.98 && self.image().is_some()).then_some(self.serial);
        Shown { image: self.image().cloned(), size: self.size, cols, rows, stretched: place.stretched, source, opens }
    }
}

/// How the data of a picture is to be read.
fn format_of(h: &Header) -> Result<Format, Refused> {
    match h.medium {
        b'd' => {}
        b'f' | b't' | b's' => return Err(NO_FILES),
        _ => return Err(UNSUPPORTED_KEY),
    }
    if h.compression.is_some_and(|o| o != b'z') {
        return Err(UNSUPPORTED_FORMAT);
    }
    match h.format {
        100 => Ok(Format::Png),
        24 => Ok(Format::Raw { width: h.width, height: h.height, bytes: 3 }),
        32 => Ok(Format::Raw { width: h.width, height: h.height, bytes: 4 }),
        _ => Err(UNSUPPORTED_FORMAT),
    }
}

/// How to read a picture and its size, as far as that can be told without decoding it; the few bytes a program asks with
/// are counted.
fn query(h: &Header, text: &[u8], too_long: bool) -> Result<(Format, (u32, u32)), Refused> {
    let format = format_of(h)?;
    let size = check(format, h, text, too_long)?;
    if let Format::Raw { width, height, bytes } = format
        && h.compression.is_none()
        && text.len() <= MAX_COUNTED
        && decode::from_base64(text)?.len() as u64 != width as u64 * height as u64 * bytes as u64
    {
        return Err(decode::WRONG_LENGTH);
    }
    Ok((format, size))
}

/// The size of the picture, from what can be seen without decoding it.
fn check(format: Format, h: &Header, text: &[u8], too_long: bool) -> Result<(u32, u32), Refused> {
    if too_long {
        return Err(decode::TOO_LARGE);
    }
    match format {
        Format::Raw { width, height, .. } => decode::check_size(width as u64, height as u64),
        Format::Png => decode::png_size(text, h.compression.is_some()).ok_or(decode::BAD_DATA).and_then(|(w, h)| decode::check_size(w, h)),
    }
}

/// The part to draw, inside the picture; a width or height of 0 goes to its edge.
fn source_in([x, y, w, h]: [u32; 4], (width, height): (u32, u32)) -> [u32; 4] {
    let part = |at: u32, len: u32, whole: u32| {
        let at = if at < whole { at } else { 0 };
        (at, if len == 0 { whole - at } else { len.min(whole - at) })
    };
    let ((x, w), (y, h)) = (part(x, w, width), part(y, h, height));
    [x, y, w, h]
}

/// The box in cells: what was asked for, else what the picture takes at its own size (with one side given, in proportion).
fn box_of(cols: u32, rows: u32, (width, height): (u32, u32), (cell_w, cell_h): (f32, f32)) -> (u32, u32) {
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let cells = |length: f32, cell: f32| ((length / cell - 0.01).ceil() as u32).clamp(1, MAX_CELLS);
    match (cols, rows) {
        (0, 0) => (cells(width, cell_w), cells(height, cell_h)),
        (cols, 0) => (cols, cells(cols as f32 * cell_w * height / width, cell_h)),
        (0, rows) => (cells(rows as f32 * cell_h * width / height, cell_w), rows),
        both => both,
    }
}

/// A box shrunk to a preview in its own shape; one that is small enough stays.
fn preview_of(cols: u32, rows: u32) -> (u32, u32) {
    let scale = (PREVIEW.0 / cols as f32).min(PREVIEW.1 / rows as f32).min(1.);
    let shrunk = |cells: u32| ((cells as f32 * scale).round() as u32).max(1);
    (shrunk(cols), shrunk(rows))
}

#[cfg(test)]
#[path = "terminal_pictures_tests.rs"]
mod tests;
