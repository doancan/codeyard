//! Sequences in terminal output that the parser does not know: OSC 7 (the shell's folder), OSC 133 (prompt, command start and
//! end with its exit code), the notifications programs send (OSC 9 and OSC 777;notify) and the keyboard protocol (`CSI … u`).
//! The scanner only watches the bytes, which all still go to the terminal parser; it reports where in the stream each
//! sequence ended, so the caller can note the cursor's line at that moment. Sequences may be split across chunks. Payloads
//! are capped, and anything else (other numbers, broken sequences) is ignored.

use crate::terminal_keyboard::KeyboardRequest;

/// Longest OSC payload looked at.
const MAX_PAYLOAD: usize = 4096;
/// Longest OSC the parser gets: it keeps the whole of one until it ends, and one that never ends would take all memory.
const MAX_PARSED: usize = 1 << 20;
/// The same for a clipboard write (OSC 52), which carries the whole text.
const MAX_PARSED_CLIPBOARD: usize = 16 << 20;
/// Longest CSI looked at.
const MAX_CSI: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OscEvent {
    /// OSC 7: the shell's folder (decoded). The host is not compared: a shell inside `ssh` names the other machine's, so
    /// a user of the folder checks that it exists where the terminal runs.
    Cwd(String),
    /// OSC 133;A: a prompt starts.
    PromptStart,
    /// OSC 133;B: the prompt ends; what follows is typed. Integration scripts of older remote agents do not send it.
    PromptEnd,
    /// OSC 133;C: a command starts running.
    CommandStart,
    /// OSC 133;D[;code]: it finished.
    CommandEnd(Option<i32>),
    /// OSC 9;text (iTerm2, Windows Terminal) or OSC 777;notify;title;body (urxvt, kitty): a program wants the user,
    /// like Claude Code or Codex waiting for an answer. Control characters and hidden ones are removed.
    Notify { title: Option<String>, body: String },
    /// `CSI … u` with a marker: the keyboard protocol.
    Keyboard(KeyboardRequest),
    /// OSC 7501: what a program says about its own work.
    Status(crate::terminal_status::StatusReport),
    /// `ESC c`: a full reset.
    Reset,
    /// A question the parser has no answer for.
    Ask(Query),
    /// `CSI ? 2031 h` / `l`: the program wants to hear when the theme turns light or dark.
    FollowTheme(bool),
    /// The OSC got too long: the parser must leave it here (CAN) and see nothing more of it.
    CutStart,
    /// The end of what the parser must not see.
    CutEnd,
}

/// What a program asks the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Query {
    /// XTVERSION, `CSI > q`: name and version.
    Version,
    /// `CSI 16 t`: a cell in pixels.
    CellSize,
    /// `CSI ? 996 n`: light or dark.
    Theme,
    /// `CSI ? 2031 $ p`: whether changes of the theme are told.
    FollowsTheme,
}

impl OscEvent {
    /// It says something about the row the cursor is in, so all output before it must have been applied.
    pub fn marks_a_row(&self) -> bool {
        matches!(self, OscEvent::PromptStart | OscEvent::PromptEnd | OscEvent::CommandStart | OscEvent::CommandEnd(_))
    }

    /// The parser would answer it too, and wrongly: it does not know the mode.
    pub fn is_ours_alone(&self) -> bool {
        matches!(self, OscEvent::Ask(Query::FollowsTheme))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Esc,
    /// Inside `ESC ]`.
    Osc,
    /// `ESC` inside an OSC (maybe the start of `ESC \`).
    OscEsc,
    /// Inside `ESC [`.
    Csi,
}

/// Whether these four bytes start a sequence to read: an ESC that is no CSI, or a CSI that can be an event of ours (one with a
/// marker, `16t`, a control character inside). Colours and cursor moves, most of what programs print, are not. Without a
/// branch, so the compiler checks many places at once.
#[inline(always)]
fn starts_ours(at: u8, first: u8, second: u8, third: u8) -> bool {
    let control = (second < 0x20) | (second == 0x7f);
    let marker = (b'<'..=b'?').contains(&second);
    let cell_size = (second == b'1') & ((third == b'6') | (third < 0x20) | (third == 0x7f));
    (at == 0x1b) & ((first != b'[') | control | marker | cell_size)
}

/// Where the next sequence to read starts, or one too close to the end of `data` to tell.
fn next_start(data: &[u8]) -> Option<usize> {
    const BLOCK: usize = 64;
    let mut from = 0;
    while let Some(block) = data.get(from..from + BLOCK + 3) {
        let (at, first, second, third) = (&block[..BLOCK], &block[1..=BLOCK], &block[2..BLOCK + 2], &block[3..]);
        if (0..BLOCK).fold(false, |found, i| found | starts_ours(at[i], first[i], second[i], third[i])) {
            break;
        }
        from += BLOCK;
    }
    let rest = &data[from..];
    let starts = |at: &usize| rest[*at] == 0x1b && rest.get(at + 1..at + 4).is_none_or(|next| starts_ours(0x1b, next[0], next[1], next[2]));
    (0..rest.len()).find(starts).map(|at| from + at)
}

#[derive(Debug, Default)]
pub struct Scanner {
    state: State,
    payload: Vec<u8>,
    overflow: bool,
    /// Bytes of the OSC so far.
    length: usize,
    cut: bool,
}

impl Scanner {
    /// Events in `data`, each with the index just past the sequence that produced it.
    pub fn scan(&mut self, data: &[u8]) -> Vec<(usize, OscEvent)> {
        let mut out = Vec::new();
        // Fast path: nothing in progress and no ESC or BEL that could start or end one.
        if self.state == State::Ground && memchr::memchr(0x1b, data).is_none() {
            return out;
        }
        let mut i = 0;
        while let Some(&b) = data.get(i) {
            if self.state == State::Ground {
                // Text: on to the next sequence.
                let Some(at) = next_start(&data[i..]) else { break };
                self.state = State::Esc;
                i += at + 1;
                continue;
            }
            i += 1;
            if self.state == State::Osc {
                self.watch_length(b, i, &mut out);
            }
            self.state = match (self.state, b) {
                // CAN and SUB end a sequence for the parser too.
                (_, 0x18 | 0x1a) => State::Ground,
                (State::Esc | State::OscEsc, b']') => self.begin(State::Osc),
                (State::Esc | State::OscEsc, b'[') => self.begin(State::Csi),
                (State::OscEsc, b'\\') => {
                    out.extend(self.finish().map(|e| (i, e)));
                    State::Ground
                }
                (State::Esc | State::OscEsc, b'c') => {
                    out.push((i, OscEvent::Reset));
                    State::Ground
                }
                (State::Esc | State::OscEsc | State::Csi, 0x1b) => State::Esc,
                // The parser acts on a control character inside a sequence and goes on with it.
                (State::Esc | State::Csi, 0..=0x1f | 0x7f) => self.state,
                (State::Csi, 0x40..=0x7e) => {
                    out.extend(self.finish_csi(b).map(|e| (i, e)));
                    State::Ground
                }
                (State::Csi, b) => {
                    self.push(b, MAX_CSI);
                    State::Csi
                }
                (State::Osc, 0x07) => {
                    out.extend(self.finish().map(|e| (i, e)));
                    State::Ground
                }
                (State::Osc, 0x1b) => State::OscEsc,
                (State::Osc, b) => {
                    self.push(b, MAX_PAYLOAD);
                    State::Osc
                }
                (State::Ground | State::Esc | State::OscEsc, _) => State::Ground,
            };
        }
        out
    }

    /// `b`, ending at `at`, is part of the OSC or ends it.
    fn watch_length(&mut self, b: u8, at: usize, out: &mut Vec<(usize, OscEvent)>) {
        self.length += 1;
        if self.cut {
            // An ESC starts something the parser needs; the other ends are dropped with the rest.
            let end = match b {
                0x1b => at - 1,
                0x07 | 0x18 | 0x1a => at,
                _ => return,
            };
            self.cut = false;
            out.push((end, OscEvent::CutEnd));
        } else if self.length > if self.payload.starts_with(b"52;") { MAX_PARSED_CLIPBOARD } else { MAX_PARSED } {
            self.cut = true;
            out.push((at, OscEvent::CutStart));
        }
    }

    fn begin(&mut self, state: State) -> State {
        self.payload.clear();
        self.overflow = false;
        self.length = 0;
        state
    }

    fn push(&mut self, b: u8, max: usize) {
        if self.payload.len() < max {
            self.payload.push(b);
        } else {
            self.overflow = true;
        }
    }

    /// The CSI in `payload` that ends with `last`.
    fn finish_csi(&mut self, last: u8) -> Option<OscEvent> {
        if self.overflow {
            return None;
        }
        match (self.payload.as_slice(), last) {
            (b">" | b">0", b'q') => return Some(OscEvent::Ask(Query::Version)),
            (b"16", b't') => return Some(OscEvent::Ask(Query::CellSize)),
            (b"?996", b'n') => return Some(OscEvent::Ask(Query::Theme)),
            (b"?2031$", b'p') => return Some(OscEvent::Ask(Query::FollowsTheme)),
            ([b'?', modes @ ..], b'h' | b'l') if modes.split(|b| *b == b';').any(|mode| mode == b"2031") => {
                return Some(OscEvent::FollowTheme(last == b'h'));
            }
            (_, b'u') => {}
            _ => return None,
        }
        let (marker, rest) = self.payload.split_first()?;
        let mut numbers = std::str::from_utf8(rest).ok()?.split(';').map(|n| if n.is_empty() { Some(None) } else { n.parse::<u16>().ok().map(Some) });
        // A missing number has its default; anything that is not a number is another sequence.
        let mut number = |default: u16| numbers.next().unwrap_or(Some(None)).map(|n| n.unwrap_or(default));
        // Bits above the known ones are for later versions of the protocol.
        let flags = |n: u16| (n & 0xff) as u8;
        Some(OscEvent::Keyboard(match marker {
            b'>' => KeyboardRequest::Push(flags(number(0)?)),
            b'<' => KeyboardRequest::Pop(number(1)?.into()),
            b'=' => KeyboardRequest::Set { flags: flags(number(0)?), how: number(1)? },
            b'?' if rest.is_empty() => KeyboardRequest::Query,
            _ => return None,
        }))
    }

    fn finish(&mut self) -> Option<OscEvent> {
        if self.overflow {
            return None;
        }
        let text = std::str::from_utf8(&self.payload).ok()?;
        let (code, rest) = text.split_once(';').unwrap_or((text, ""));
        match code {
            "7" => parse_cwd(rest).map(OscEvent::Cwd),
            "133" => match rest.split(';').next() {
                Some("A") => Some(OscEvent::PromptStart),
                Some("B") => Some(OscEvent::PromptEnd),
                Some("C") => Some(OscEvent::CommandStart),
                Some("D") => Some(OscEvent::CommandEnd(rest.split(';').nth(1).and_then(|c| c.trim().parse().ok()))),
                _ => None,
            },
            "9" => parse_osc9(rest),
            "7501" => crate::terminal_status::StatusReport::parse(rest).map(OscEvent::Status),
            "777" => {
                let mut parts = rest.splitn(3, ';');
                if parts.next() != Some("notify") {
                    return None;
                }
                let title = clean(parts.next().unwrap_or(""));
                let body = clean(parts.next().unwrap_or(""));
                (!title.is_empty() || !body.is_empty()).then(|| OscEvent::Notify { title: (!title.is_empty()).then_some(title), body })
            }
            _ => None,
        }
    }
}

/// Longest notification text kept.
const MAX_NOTIFY: usize = 300;

/// OSC 9 is also ConEmu's command family (`9;4;state;percent` is the progress bar Windows Terminal shows): a number
/// followed by `;` or nothing is one of those, not a message.
fn parse_osc9(rest: &str) -> Option<OscEvent> {
    let (head, _) = rest.split_once(';').unwrap_or((rest, ""));
    if !head.is_empty() && head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let body = clean(rest);
    (!body.is_empty()).then_some(OscEvent::Notify { title: None, body })
}

/// Control characters become spaces, runs of white space one space, what hides or reorders text goes, and the text is capped.
fn clean(text: &str) -> String {
    let words: Vec<String> = text.split(|c: char| c.is_control() || c.is_whitespace()).map(crate::texttools::strip_unsafe).filter(|w| !w.is_empty()).collect();
    words.join(" ").chars().take(MAX_NOTIFY).collect()
}

/// `file://host/path` (path percent-encoded or not) → an absolute path; `None` for other schemes, relative paths or
/// control characters. The host is not checked here (any host name the shell knows itself by); see `Cwd`.
pub fn parse_cwd(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    let path = &rest[rest.find('/')?..];
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(v) = path.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    let mut path = String::from_utf8(out).ok()?;
    // Windows (PowerShell): `file://host/C:/Users/a` names `C:/Users/a`, the form the workbench keeps a local folder in
    // (`ui::local_path`); a share `file://host//server/share` stays `//server/share`.
    let drive = matches!(path.as_bytes(), [b'/', d, b':', rest @ ..] if d.is_ascii_alphabetic() && matches!(rest.first(), None | Some(b'/')));
    if drive {
        path.remove(0);
        if path.len() == 2 {
            path.push('/');
        }
    }
    ((drive || path.starts_with('/')) && !path.chars().any(char::is_control) && path.len() <= MAX_PAYLOAD).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequences_are_found_with_either_terminator() {
        let mut s = Scanner::default();
        let data = b"$ \x1b]133;A\x07prompt\x1b]133;B\x07ls\x1b]133;C\x1b\\out\x1b]133;D;1\x07\x1b]7;file://box/home/a%20b\x07";
        let ev = s.scan(data);
        assert_eq!(
            ev.iter().map(|(_, e)| e.clone()).collect::<Vec<_>>(),
            vec![OscEvent::PromptStart, OscEvent::PromptEnd, OscEvent::CommandStart, OscEvent::CommandEnd(Some(1)), OscEvent::Cwd("/home/a b".into())]
        );
        assert_eq!(&data[..ev[0].0], b"$ \x1b]133;A\x07", "the index is just past the sequence");
    }

    #[test]
    fn a_sequence_split_anywhere_is_still_found() {
        let data = b"ab\x1b]133;D;0\x07cd\x1b]7;file:///tmp\x1b\\";
        for cut in 0..data.len() {
            let mut s = Scanner::default();
            let mut ev = s.scan(&data[..cut]);
            ev.extend(s.scan(&data[cut..]).into_iter().map(|(i, e)| (i + cut, e)));
            assert_eq!(ev, vec![(12, OscEvent::CommandEnd(Some(0))), (data.len(), OscEvent::Cwd("/tmp".into()))], "cut at {cut}");
        }
    }

    #[test]
    fn a_notification_holds_no_character_that_reorders_or_hides_text() {
        let mut s = Scanner::default();
        let ev = s.scan("\x1b]777;notify;\u{202e}Claude;İzin\u{200b} ver\u{2069} \u{feff} 👩‍💻\x07\x1b]9;\u{200e}\u{200b}\x07".as_bytes());
        let events: Vec<_> = ev.into_iter().map(|(_, e)| e).collect();
        assert_eq!(events, [OscEvent::Notify { title: Some("Claude".into()), body: "İzin ver 👩‍💻".into() }]);
    }

    /// What a program draws with is skipped, and nothing that follows it is missed, wherever the output is cut.
    #[test]
    fn a_sequence_after_any_other_is_found_wherever_the_output_is_cut() {
        for before in
            ["\x1b[m", "\x1b[1m", "\x1b[16;1H", "\x1b[1;16t", "\x1b[38;2;1;2;3m", "\x1b[3\x181", "\x1b[\x0716t", "\x1b[1\x076t", "\x1b[", "\x1b[1", "\x1b[38;5"]
        {
            for (sequence, event) in [
                ("\x1b[>1u", OscEvent::Keyboard(KeyboardRequest::Push(1))),
                ("\x1b[16t", OscEvent::Ask(Query::CellSize)),
                ("\x1b]133;A\x07", OscEvent::PromptStart),
            ] {
                let data = format!("{before}{sequence}");
                for cut in 0..=data.len() {
                    let mut s = Scanner::default();
                    let mut ev = s.scan(&data.as_bytes()[..cut]);
                    ev.extend(s.scan(&data.as_bytes()[cut..]).into_iter().map(|(i, e)| (i + cut, e)));
                    assert_eq!(ev.last(), Some(&(data.len(), event.clone())), "{data:?} cut at {cut}");
                    let asks = before.ends_with("6t") && !before.contains(';');
                    assert_eq!(ev.len(), 1 + usize::from(asks), "{data:?} cut at {cut}");
                }
            }
        }
    }

    #[test]
    fn other_and_broken_sequences_are_ignored() {
        let mut s = Scanner::default();
        let huge = format!("\x1b]7;file:///{}\x07", "x".repeat(10_000));
        assert!(s.scan(huge.as_bytes()).is_empty(), "oversized payloads");
        assert!(s.scan(b"\x1b]0;title\x07\x1b]52;c;aGk=\x07\x1b[31m\x1b]133;Z\x07").is_empty());
        assert!(s.scan(b"\x1b]133;D;notanumber\x07").first().is_some_and(|(_, e)| *e == OscEvent::CommandEnd(None)));
        assert_eq!(s.scan(b"\x1b]7;file://h/ok\x1bX\x1b]133;A\x07"), vec![(25, OscEvent::PromptStart)], "an aborted OSC does not hide the next one");
        assert_eq!(parse_cwd("http://x/y"), None);
        assert_eq!(parse_cwd("file://host"), None);
        assert_eq!(parse_cwd("file:///a%0Ab"), None, "no control characters");
        assert_eq!(parse_cwd("file:///a%zzb").as_deref(), Some("/a%zzb"), "a bad escape stays as it is");
    }

    /// What PowerShell's integration reports on Windows: a drive folder in the workbench's form, a share as it is.
    #[test]
    fn windows_folders_from_powershell() {
        assert_eq!(parse_cwd("file://PC/C:/Users/a b/%25x").as_deref(), Some("C:/Users/a b/%x"));
        assert_eq!(parse_cwd("file://PC/d:").as_deref(), Some("d:/"), "the root of a drive");
        assert_eq!(parse_cwd("file://PC/C:/").as_deref(), Some("C:/"));
        assert_eq!(parse_cwd("file://PC//server/share/dir").as_deref(), Some("//server/share/dir"));
        assert_eq!(parse_cwd("file://PC/C:x").as_deref(), Some("/C:x"), "not a drive: a Unix name with a colon");
        assert_eq!(parse_cwd("file://PC/ab:/x").as_deref(), Some("/ab:/x"));
        assert_eq!(parse_cwd("file://PC/C:/a%0Ab"), None, "no control characters");
    }

    #[test]
    fn keyboard_requests_are_read_like_the_parser_reads_a_sequence() {
        use KeyboardRequest::{Pop, Push, Query, Set};
        let read = |data: &[u8]| Scanner::default().scan(data).into_iter().map(|(_, e)| e).collect::<Vec<_>>();
        for (data, want) in [
            (b"\x1b[>5u".as_slice(), Push(5)),
            (b"\x1b[>u", Push(0)),
            (b"\x1b[<u", Pop(1)),
            (b"\x1b[<3u", Pop(3)),
            (b"\x1b[=5;2u", Set { flags: 5, how: 2 }),
            (b"\x1b[=5u", Set { flags: 5, how: 1 }),
            (b"\x1b[?u", Query),
            (b"\x1b[>\n5u", Push(5)),
            (b"\x1b]0;cut\x1b[>5u", Push(5)),
        ] {
            assert_eq!(read(data), [OscEvent::Keyboard(want)], "{:?}", String::from_utf8_lossy(data));
        }
        for other in [b"\x1b[u".as_slice(), b"\x1b[>5m", b"\x1b[>4;2m", b"\x1b[?1u", b"\x1b[>5\x18u", b"\x1b[> u", b"\x1b(cu", b"\x1b[>x"] {
            assert_eq!(read(other), [], "{:?}", String::from_utf8_lossy(other));
        }
        assert_eq!(read(b"text\x1bcmore"), [OscEvent::Reset]);
        let long = format!("\x1b[>{}u", "1;".repeat(200));
        assert_eq!(read(long.as_bytes()), []);
        // Split anywhere.
        let data = b"a\x1b[31mb\x1b[>5uc";
        for cut in 0..data.len() {
            let mut s = Scanner::default();
            let mut ev = s.scan(&data[..cut]);
            ev.extend(s.scan(&data[cut..]).into_iter().map(|(i, e)| (i + cut, e)));
            assert_eq!(ev, [(12, OscEvent::Keyboard(Push(5)))], "cut at {cut}");
        }
    }

    #[test]
    fn an_endless_sequence_is_cut_until_it_ends() {
        let mut s = Scanner::default();
        let start = b"a\x1b]0;";
        assert_eq!(s.scan(start), []);
        let filler = vec![b'x'; MAX_PARSED - 1];
        assert_eq!(s.scan(&filler), [(MAX_PARSED - 1, OscEvent::CutStart)]);
        assert_eq!(s.scan(&filler), [], "said once");
        assert_eq!(s.scan(b"xx\x07b\x1b]133;A\x07"), [(3, OscEvent::CutEnd), (12, OscEvent::PromptStart)]);
        s.scan(start);
        s.scan(&filler);
        assert_eq!(s.scan(b"x\x1b\\"), [(1, OscEvent::CutEnd)], "the parser sees the ESC");
        s.scan(b"\x1b]52;c;");
        assert_eq!(s.scan(&filler), [], "a long copy is kept");
        assert_eq!(s.scan(b"\x07"), []);
    }

    #[test]
    fn programs_ask_for_the_user_with_osc_9_and_777() {
        let mut s = Scanner::default();
        let notify = |title: Option<&str>, body: &str| OscEvent::Notify { title: title.map(Into::into), body: body.into() };
        let ev: Vec<OscEvent> = s
            .scan(b"\x1b]9;\n\nClaude needs your permission\x07\x1b]777;notify;Codex;Approve\tthe edit?\x1b\\\x1b]9;\x07")
            .into_iter()
            .map(|(_, e)| e)
            .collect();
        assert_eq!(ev, [notify(None, "Claude needs your permission"), notify(Some("Codex"), "Approve the edit?")], "an empty OSC 9 says nothing");
        assert!(s.scan(b"\x1b]9;4;1;50\x07\x1b]9;9;C:\\\x07\x1b]777;preexec\x07").is_empty(), "progress, ConEmu commands");
    }
}
