//! The pictures of one terminal: what programs sent with Kitty's graphics protocol, where each is placed, and what is
//! answered. This part has no window and starts nothing: commands go in (`apply`), and what is to be done with a context
//! comes out (`take_jobs`, `take_released`; terminal_picture_view.rs).

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::RenderImage;

use super::graphics::{Command, Header, MAX_PAYLOAD};
use super::picture_cells::MAX_CELLS;
use super::picture_decode::{self as decode, Format, Refused};

/// Most pictures and placements of one terminal, and most memory for its decoded pictures.
const MAX_PICTURES: usize = 256;
const MAX_PLACEMENTS: usize = 1024;
const MAX_BYTES: usize = 128 * 1024 * 1024;
/// Most data that waits to be decoded: two of the largest pictures.
const MAX_WAITING: usize = MAX_PAYLOAD * 2;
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
    answer: Answer,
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
    source: [u32; 4],
}

#[derive(Debug)]
struct Picture {
    /// Tells a late result for an earlier picture with the same number apart.
    serial: u64,
    number: u32,
    /// As it was sent, in pixels; (0, 0) while that is not known.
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
    /// The part to draw, in the pixels of `size`: x, y, width, height.
    pub source: [u32; 4],
}

struct Transfer {
    header: Header,
    text: Vec<u8>,
    too_long: bool,
}

pub(super) struct Pictures {
    /// `terminal.images`: off, commands are dropped without an answer.
    pub enabled: bool,
    /// A cell in device pixels, from the last paint.
    pub cell: (f32, f32),
    pictures: HashMap<u32, Picture>,
    transfer: Option<Transfer>,
    jobs: Vec<Job>,
    /// Bytes in `jobs` and in those being decoded.
    waiting: usize,
    released: Vec<Arc<RenderImage>>,
    serial: u64,
}

impl Pictures {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, cell: (8., 16.), pictures: HashMap::new(), transfer: None, jobs: Vec::new(), waiting: 0, released: Vec::new(), serial: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.pictures.is_empty()
    }

    /// Carry out a command; what is to be answered now comes back (a picture is answered for once it is decoded).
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
            b'q' => query(&header, &payload, too_long),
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
        let continues = self.transfer.as_ref().is_some_and(|t| {
            header.chunk && !header.starts && (header.id == 0 || header.id == t.header.id) && (header.number == 0 || header.number == t.header.number)
        });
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
        let answer = Answer::to(&header);
        let id = match (header.id, header.number) {
            (0, 0) => return None,
            (0, _) => self.free_id(),
            (id, _) => id,
        };
        let answer = Answer { id, ..answer };
        let checked = if header.invalid { Err(UNSUPPORTED_KEY) } else { format_of(&header) }
            .and_then(|format| check(format, &header, &text, too_long).map(|size| (format, size)))
            .and_then(|checked| if self.waiting + text.len() > MAX_WAITING { Err(NO_ROOM) } else { Ok(checked) });
        self.serial += 1;
        // The placements of an earlier picture with this number go with it.
        let before = self.pictures.remove(&id).and_then(|p| match p.state {
            State::Ready(image) | State::Loading(Some(image)) => Some(image),
            _ => None,
        });
        let size = checked.map_or((0, 0), |(_, size)| size);
        let state = match checked {
            Ok((format, _)) => {
                self.waiting += text.len();
                self.jobs.push(Job { id, serial: self.serial, text, format, compressed: header.compression.is_some(), answer });
                State::Loading(before)
            }
            Err(_) => {
                self.released.extend(before);
                State::Missing
            }
        };
        self.pictures.insert(id, Picture { serial: self.serial, number: header.number, size, state, placements: Vec::new(), shown: Cell::new(now()) });
        let placed = if header.action == b'T' { self.place(id, &header) } else { Ok(()) };
        self.keep_within_limits();
        checked.map(|_| ()).and(placed).err().and_then(|refused| answer.say(Err(refused)))
    }

    /// A picture was decoded, or could not be; the answer to its program comes back.
    pub fn decoded(&mut self, job: &Job, result: Result<(Arc<RenderImage>, (u32, u32)), Refused>) -> Option<String> {
        self.waiting = self.waiting.saturating_sub(job.text.len());
        // Deleted, replaced or forgotten since: the result is dropped.
        let picture = self.pictures.get_mut(&job.id).filter(|p| p.serial == job.serial)?;
        let answer = result.as_ref().map(|_| ()).map_err(|e| *e);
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
        job.answer.say(answer)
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
        // A picture at the cursor is not drawn yet.
        if !h.placeholders {
            return Err(UNSUPPORTED_KEY);
        }
        let others: usize = self.pictures.values().map(|p| p.placements.len()).sum();
        let picture = self.pictures.get_mut(&id).ok_or(NOT_FOUND)?;
        let new = Placement { id: h.placement, cols: h.cols.min(MAX_CELLS), rows: h.rows.min(MAX_CELLS), source: h.source };
        match picture.placements.iter_mut().find(|p| p.id == h.placement) {
            Some(same) => *same = new,
            None if others >= MAX_PLACEMENTS => return Err(NO_ROOM),
            None => picture.placements.push(new),
        }
        Ok(())
    }

    fn delete(&mut self, h: &Header) -> Result<(), Refused> {
        match h.delete {
            // These are about pictures placed at the cursor; those in placeholders stay until their text is gone.
            b'a' | b'A' | b'c' | b'C' => Ok(()),
            b'i' | b'I' | b'n' | b'N' => {
                let by_number = matches!(h.delete, b'n' | b'N');
                let named = Header { id: if by_number { 0 } else { h.id }, number: if by_number { h.number } else { 0 }, ..Header::default() };
                let Some(id) = self.find(&named) else { return Ok(()) };
                let Some(picture) = self.pictures.get_mut(&id) else { return Ok(()) };
                picture.placements.retain(|p| h.placement != 0 && p.id != h.placement);
                if h.delete.is_ascii_uppercase() && picture.placements.is_empty() {
                    self.remove(id);
                }
                Ok(())
            }
            _ => Err(UNSUPPORTED_DELETE),
        }
    }

    fn remove(&mut self, id: u32) {
        if let Some(Picture { state: State::Ready(image) | State::Loading(Some(image)), .. }) = self.pictures.remove(&id) {
            self.released.push(image);
        }
    }

    /// Forget everything (the setting went off, the terminal was reset or closed).
    pub fn clear(&mut self) {
        self.transfer = None;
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

    /// What a picture cell belongs to; `None` when the program never sent it or deleted it: the cell is blank.
    pub fn shown(&self, image: u32, placement: u32) -> Option<Shown> {
        let picture = self.pictures.get(&image)?;
        let place = picture.placements.iter().find(|p| placement == 0 || p.id == placement)?;
        picture.shown.set(now());
        let (width, height) = picture.size;
        let source = source_in(place.source, picture.size);
        let (cols, rows) = box_of(place.cols, place.rows, (source[2], source[3]), self.cell);
        Some(Shown { image: picture.image().cloned(), size: (width, height), cols, rows, source })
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

/// Whether a picture like this would be drawn. Answered at once and in order, so the data is not decoded; the few bytes a
/// program asks with are counted.
fn query(h: &Header, text: &[u8], too_long: bool) -> Result<(), Refused> {
    let format = format_of(h)?;
    check(format, h, text, too_long)?;
    if let Format::Raw { width, height, bytes } = format
        && h.compression.is_none()
        && text.len() <= MAX_COUNTED
        && decode::from_base64(text)?.len() as u64 != width as u64 * height as u64 * bytes as u64
    {
        return Err(decode::WRONG_LENGTH);
    }
    Ok(())
}

/// The size of the picture, from what can be seen without decoding it; (0, 0) when that takes decoding.
fn check(format: Format, h: &Header, text: &[u8], too_long: bool) -> Result<(u32, u32), Refused> {
    if too_long {
        return Err(decode::TOO_LARGE);
    }
    match format {
        Format::Raw { width, height, .. } => decode::check_size(width as u64, height as u64),
        Format::Png if h.compression.is_some() => Ok((0, 0)),
        Format::Png => decode::png_size(text).ok_or(decode::BAD_DATA).and_then(|(w, h)| decode::check_size(w, h)),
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

#[cfg(test)]
#[path = "terminal_pictures_tests.rs"]
mod tests;
