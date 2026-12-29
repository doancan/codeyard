//! Kitty graphics commands in terminal output (`ESC _ G … ESC \`), taken out before the clear-screen search and the parser.
//! The parser would swallow them, and a picture inside a synchronized update would fill its buffer. What a program sends is
//! not trusted: a command may be cut at any byte, never end or hold anything, and only a bounded part of it is kept.

use std::borrow::Cow;

/// How a graphics command starts.
const START: &[u8] = b"\x1b_G";
/// Longest header (the keys before the `;`).
const MAX_HEADER: usize = 512;
/// Longest payload: a picture of `image_size::MAX_BYTES` in base64.
pub(super) const MAX_PAYLOAD: usize = (crate::image_size::MAX_BYTES as usize).div_ceil(3) * 4;
/// The most output the agent keeps for a client that is away, and so the most of a cut picture that can follow a gap.
const MAX_CUT: usize = 256 * 1024;
/// Text after a gap that could also be a picture's rest is held back only from this length on: a line of text ends sooner.
const MIN_CUT: usize = 512;

/// One graphics command as it came.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Command {
    pub header: Header,
    /// Base64, not decoded.
    pub payload: Vec<u8>,
    /// The header or the payload was longer than allowed; nothing of the payload is kept.
    pub too_long: bool,
}

#[allow(dead_code, reason = "read by the picture store")]
/// The keys of a command. Keys that are not known are ignored, as the protocol asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Header {
    /// `a`: transmit, `T` and place, `p`lace, `q`uery, `d`elete.
    pub action: u8,
    /// `q`: 1 leaves out the good answers, 2 all of them.
    pub quiet: u32,
    /// `i`, `I`, `p`: 0 when not given.
    pub id: u32,
    pub number: u32,
    pub placement: u32,
    /// `f`: 24 and 32 are raw pixels, 100 is PNG.
    pub format: u32,
    /// `t`: `d` is data in the command itself.
    pub medium: u8,
    /// `m`: more chunks follow.
    pub more: bool,
    /// `o`: `z` is zlib.
    pub compression: Option<u8>,
    /// `s`, `v`: the size of raw pixels.
    pub width: u32,
    pub height: u32,
    /// `c`, `r`: the box it is drawn in, in cells.
    pub cols: u32,
    pub rows: u32,
    /// `U`: drawn where the program prints placeholder characters.
    pub placeholders: bool,
    /// `C`: the cursor stays where it is.
    pub cursor_stays: bool,
    /// `x`, `y`, `w`, `h`: the part of the picture to draw.
    pub source: [u32; 4],
    /// `d`: what is deleted.
    pub delete: u8,
    /// Keys only the first chunk of a picture has were given (`f`, `s`, `c`, …).
    pub starts: bool,
    /// `m` was given.
    pub chunk: bool,
    /// A known key has a value that is not a number, or the header asks for something that is not drawn here.
    pub invalid: bool,
}

impl Default for Header {
    fn default() -> Self {
        Self {
            action: b't',
            quiet: 0,
            id: 0,
            number: 0,
            placement: 0,
            format: 32,
            medium: b'd',
            more: false,
            compression: None,
            width: 0,
            height: 0,
            cols: 0,
            rows: 0,
            placeholders: false,
            cursor_stays: false,
            source: [0; 4],
            delete: b'a',
            starts: false,
            chunk: false,
            invalid: false,
        }
    }
}

impl Header {
    fn parse(text: &[u8]) -> Self {
        let mut h = Self::default();
        for pair in text.split(|&b| b == b',') {
            let [key, b'=', value @ ..] = pair else { continue };
            let number = || std::str::from_utf8(value).ok()?.parse::<u32>().ok();
            let letter = || if let [letter] = value { Some(*letter) } else { None };
            // `None`: the value makes no sense for its key.
            let read = match key {
                b'a' => letter().map(|v| h.action = v),
                b't' => letter().map(|v| h.medium = v),
                b'o' => letter().map(|v| h.compression = Some(v)),
                b'd' => letter().map(|v| h.delete = v),
                b'q' => number().map(|v| h.quiet = v),
                b'i' => number().map(|v| h.id = v),
                b'I' => number().map(|v| h.number = v),
                b'p' => number().map(|v| h.placement = v),
                b'f' => number().map(|v| h.format = v),
                b'm' => number().map(|v| (h.more, h.chunk) = (v != 0, true)),
                b's' => number().map(|v| h.width = v),
                b'v' => number().map(|v| h.height = v),
                b'c' => number().map(|v| h.cols = v),
                b'r' => number().map(|v| h.rows = v),
                b'U' => number().map(|v| h.placeholders = v != 0),
                b'C' => number().map(|v| h.cursor_stays = v != 0),
                b'x' => number().map(|v| h.source[0] = v),
                b'y' => number().map(|v| h.source[1] = v),
                b'w' => number().map(|v| h.source[2] = v),
                b'h' => number().map(|v| h.source[3] = v),
                // Placed relative to another picture: drawn at the wrong place it would be worse than not at all.
                b'P' | b'Q' | b'H' | b'V' => None,
                _ => Some(()),
            };
            h.invalid |= read.is_none();
            h.starts |= b"ftosvcrUCxywh".contains(key);
        }
        h
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Piece<'a> {
    /// Output for the parser.
    Text(Cow<'a, [u8]>),
    Command(Command),
    /// A command ended without its end: the picture it belongs to will not be complete.
    Cut,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Text,
    Header,
    Payload,
    /// `ESC` inside a command (maybe the start of `ESC \`).
    End,
}

#[derive(Debug, Default)]
pub(super) struct Scanner {
    state: State,
    /// `ESC` or `ESC _` at the end of the last read: maybe the start of a command.
    carry: Vec<u8>,
    header: Vec<u8>,
    payload: Vec<u8>,
    too_long: bool,
    /// Output is missing before the next bytes, which may be the rest of a picture: what was held back of them so far.
    after_gap: Option<Vec<u8>>,
}

/// How many bytes at the end of `data` may start a command.
fn partial_start(data: &[u8]) -> usize {
    match data {
        [.., 0x1b, b'_'] => 2,
        [.., 0x1b] => 1,
        _ => 0,
    }
}

impl Scanner {
    /// Whether `data` is output for the parser from its first to its last byte. The usual case: nothing is copied.
    pub fn is_plain(&self, data: &[u8]) -> bool {
        self.state == State::Text
            && self.carry.is_empty()
            && self.after_gap.is_none()
            && (memchr::memchr(0x1b, data).is_none() || (partial_start(data) == 0 && memchr::memmem::find(data, START).is_none()))
    }

    /// Output was lost before what comes next. The sequence it was cut in ends here.
    pub fn note_gap(&mut self) {
        *self = Self { after_gap: Some(Vec::new()), ..Self::default() };
    }

    /// The next piece of `data`, which is cut down to what follows it; `None` when all of it is used up.
    pub fn next<'a>(&mut self, data: &mut &'a [u8]) -> Option<Piece<'a>> {
        while !data.is_empty() {
            match self.state {
                State::Text => {
                    if let Some(text) = self.text(data) {
                        return Some(Piece::Text(text));
                    }
                }
                State::Header => {
                    let end = data.iter().position(|b| matches!(b, b';' | 0x1b | 0x18 | 0x1a)).unwrap_or(data.len());
                    self.too_long |= self.header.len() + end > MAX_HEADER;
                    if !self.too_long {
                        self.header.extend_from_slice(&data[..end]);
                    }
                    if self.end_of_part(data, end) {
                        return Some(Piece::Cut);
                    }
                }
                State::Payload => {
                    let end = memchr::memchr3(0x1b, 0x18, 0x1a, data).unwrap_or(data.len());
                    self.too_long |= self.payload.len() + end > MAX_PAYLOAD;
                    if self.too_long {
                        self.payload = Vec::new();
                    } else {
                        self.payload.extend_from_slice(&data[..end]);
                    }
                    if self.end_of_part(data, end) {
                        return Some(Piece::Cut);
                    }
                }
                State::End => {
                    self.state = State::Text;
                    if data[0] != b'\\' {
                        // Another sequence starts inside the command: the `ESC` was its own.
                        self.carry.push(0x1b);
                        return Some(Piece::Cut);
                    }
                    *data = &data[1..];
                    return Some(Piece::Command(Command {
                        header: Header::parse(&self.header),
                        payload: std::mem::take(&mut self.payload),
                        too_long: self.too_long,
                    }));
                }
            }
        }
        None
    }

    /// Text up to the next command, together with what the last read held back; `None` when there is none.
    fn text<'a>(&mut self, data: &mut &'a [u8]) -> Option<Cow<'a, [u8]>> {
        // A command whose start was split between two reads.
        let missing = &START[self.carry.len()..];
        if !self.carry.is_empty() && missing.starts_with(&data[..data.len().min(missing.len())]) {
            let n = data.len().min(missing.len());
            self.carry.extend_from_slice(&data[..n]);
            *data = &data[n..];
            if self.carry == START {
                self.carry.clear();
                self.begin();
            }
            return None;
        }
        let before = std::mem::take(&mut self.carry);
        let text;
        if let Some(at) = memchr::memmem::find(data, START) {
            text = &data[..at];
            *data = &data[at + START.len()..];
            self.begin();
        } else {
            let end = data.len() - partial_start(data);
            text = &data[..end];
            self.carry.extend_from_slice(&data[end..]);
            *data = &[];
        }
        match (before.is_empty(), text.is_empty()) {
            (true, true) => None,
            (true, false) => Some(text.into()),
            (false, _) => Some([&before, text].concat().into()),
        }
    }

    fn begin(&mut self) {
        self.state = State::Header;
        self.header.clear();
        self.payload = Vec::new();
        self.too_long = false;
    }

    /// The header or the payload goes up to `end` in `data`: go on with what ends it. `true`: the command was given up
    /// (CAN and SUB end a sequence for the parser too).
    fn end_of_part(&mut self, data: &mut &[u8], end: usize) -> bool {
        let stop = data.get(end).copied();
        *data = &data[(end + 1).min(data.len())..];
        match stop {
            Some(b';') => self.state = State::Payload,
            Some(0x1b) => self.state = State::End,
            Some(_) => {
                self.payload = Vec::new();
                self.state = State::Text;
                return true;
            }
            None => {}
        }
        false
    }

    /// What of `data` is to be read now. The first bytes after a gap may be the rest of a picture: it is dropped up to its end,
    /// and anything else is returned as it came. While that is not clear they are held back (nothing is returned).
    pub fn admit<'a>(&mut self, data: &'a [u8]) -> Cow<'a, [u8]> {
        if data.is_empty() {
            return data.into();
        }
        let Some(mut held) = self.after_gap.take() else { return data.into() };
        held.extend_from_slice(data);
        // Cut inside the end itself, with the next chunk right behind it.
        if held.starts_with(b"\\\x1b_G") {
            held.remove(0);
        }
        let of_picture = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b',' | b';');
        let end = held.iter().position(|b| !of_picture(b));
        let unclear = match end {
            Some(at) => held[at..] == *b"\x1b",
            None => held.len() >= MIN_CUT,
        };
        if unclear && held.len() <= MAX_CUT {
            self.after_gap = Some(held);
            return Cow::Borrowed(&[]);
        }
        if let Some(at) = end
            && held[at..].starts_with(b"\x1b\\")
        {
            held.drain(..at + 2);
        }
        held.into()
    }
}

#[cfg(test)]
#[path = "terminal_graphics_tests.rs"]
mod tests;
