//! Searching files: a parallel walk honoring .gitignore + `regex::bytes`.
//! Results are collected per file and sent in chunks; cancellable.
//!
//! A query is matched line by line, so `$`, `^` and `\s+` never cross a line. Only a query that itself holds a line break
//! (typed text with a newline, a regex with `\n`) is matched against the whole text; `Matcher` decides, for the search and for
//! the replacement preview alike.

use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use proto::{Error, FileMatches, LineMatch, SearchQuery};
use regex::bytes::{Captures, Regex, RegexBuilder};

/// Larger files are not searched (minified bundles, logs, data files).
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// The preview is limited to this many characters; the match is centered.
/// A single-file search keeps at most this much of one line; the rest of a longer line is not searched.
const MAX_LINE_BYTES: usize = 1024 * 1024;
const PREVIEW_CHARS: usize = 240;
/// Bytes after the start of a match that spans lines which are looked at for its preview: `PREVIEW_CHARS` characters of any
/// width, and a little more so that a character cut at the end is never one of them.
const PREVIEW_BYTES: usize = PREVIEW_CHARS * 4 + 8;
/// Time one file may take when a query spans lines. The engine is linear for one match, but a pattern that reads to the end of
/// the file before it settles on a short match does so again for every match.
const FILE_TIME: Duration = Duration::from_secs(5);

pub struct Summary {
    pub files: u32,
    pub matches: u32,
    pub truncated: bool,
    pub cancelled: bool,
}

/// Literal pattern. When case-insensitive, i/ı/İ/I are equivalent: Unicode's simple folding
/// doesn't map "İ" to "i", so in Turkish text a search for "iğne" would miss "İĞNE".
fn literal(pattern: &str, case_sensitive: bool) -> String {
    if case_sensitive {
        return regex::escape(pattern);
    }
    pattern
        .chars()
        .map(|c| match c {
            'i' | 'I' | 'ı' | 'İ' => "[iIıİ]".to_string(),
            c => regex::escape(c.encode_utf8(&mut [0; 4])),
        })
        .collect()
}

pub fn compile(q: &SearchQuery) -> Result<Regex, Error> {
    let mut pattern = if q.regex { q.pattern.clone() } else { literal(&q.pattern, q.case_sensitive) };
    if q.whole_word {
        // In plain text a boundary is added only on an edge that ends in a word character (VS Code: "foo(" can also
        // be searched as a whole word; \b would never match after the trailing "(").
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let (head, tail) = if q.regex { (true, true) } else { (word(q.pattern.chars().next()), word(q.pattern.chars().next_back())) };
        pattern = format!("{}(?:{pattern}){}", if head { r"\b" } else { "" }, if tail { r"\b" } else { "" });
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(!q.case_sensitive)
        .multi_line(true)
        .size_limit(10 * 1024 * 1024)
        .build()
        .map_err(|e| Error::InvalidPattern(e.to_string()))
}

/// The pattern of a query that spans lines, with every line break in it written as `\n` (`Text` has only those); `None` for
/// a query that is matched line by line.
fn pattern_across_lines(q: &SearchQuery) -> Option<String> {
    let pattern = q.pattern.replace("\r\n", "\n");
    if !q.regex {
        return pattern.contains('\n').then_some(pattern);
    }
    let (mut out, mut found) = (String::with_capacity(pattern.len()), false);
    // Inside `[…]` (they nest) `\r\n` names two characters, not one line break.
    let mut depth = 0usize;
    let mut rest = pattern.chars();
    while let Some(ch) = rest.next() {
        match ch {
            '\\' => match rest.next() {
                Some('r') if depth == 0 && rest.as_str().starts_with("\\n") => {}
                Some(escaped) => {
                    found |= escaped == 'n';
                    out.extend(['\\', escaped]);
                }
                None => out.push('\\'),
            },
            '[' => {
                depth += 1;
                out.push('[');
                // A `]` right after the opening (or its `^`) is an ordinary character.
                for literal in ['^', ']'] {
                    if rest.as_str().starts_with(literal) {
                        rest.next();
                        out.push(literal);
                    }
                }
            }
            _ => {
                if ch == ']' {
                    depth = depth.saturating_sub(1);
                }
                found |= ch == '\n';
                out.push(ch);
            }
        }
    }
    found.then_some(out)
}

/// Whether this query's matches may span lines.
pub fn spans_lines(q: &SearchQuery) -> bool {
    pattern_across_lines(q).is_some()
}

/// A compiled query and how it is applied to a text. The search, the replacement preview and opening a result all use it, so
/// they agree on what a match is.
pub struct Matcher {
    re: Regex,
    across_lines: bool,
}

/// A file's text as a `Matcher` reads it. For a query that spans lines every CRLF is folded to LF, so `\n`, `$`, `.` and `[^x]`
/// mean the same in LF, CRLF and mixed files; matches are mapped back to the bytes of the file.
pub struct Text<'a> {
    file: &'a [u8],
    read: Cow<'a, [u8]>,
}

/// One match (never empty).
pub struct Match<'t> {
    /// 1-based line the match starts on.
    pub line: u32,
    /// Byte range in the file's text, as it is there (a line break at an edge is covered whole, `\r` included).
    pub file: Range<usize>,
    /// What the pattern was run on (one line, or the whole folded text), where the match's first line starts in it, and the match.
    text: &'t [u8],
    line_start: usize,
    range: Range<usize>,
}

/// When to give up on one file: the search was cancelled, or the file took too long. Checked between matches that span lines.
pub struct Budget<'a> {
    cancel: Option<&'a AtomicBool>,
    deadline: Instant,
    spent: Cell<bool>,
}

impl<'a> Budget<'a> {
    pub fn new(cancel: Option<&'a AtomicBool>) -> Self {
        Budget::within(FILE_TIME, cancel)
    }

    fn within(time: Duration, cancel: Option<&'a AtomicBool>) -> Self {
        Budget { cancel, deadline: Instant::now() + time, spent: Cell::new(false) }
    }

    fn check(&self) -> bool {
        if self.cancel.is_some_and(|c| c.load(Ordering::Relaxed)) || Instant::now() >= self.deadline {
            self.spent.set(true);
        }
        self.spent.get()
    }

    /// The file was given up on: its matches are incomplete.
    pub fn is_spent(&self) -> bool {
        self.spent.get()
    }
}

impl Matcher {
    pub fn new(q: &SearchQuery) -> Result<Self, Error> {
        Ok(match pattern_across_lines(q) {
            Some(pattern) => Matcher { re: compile(&SearchQuery { pattern, ..q.clone() })?, across_lines: true },
            None => Matcher { re: compile(q)?, across_lines: false },
        })
    }

    pub fn text<'a>(&self, file: &'a [u8]) -> Text<'a> {
        let read = if self.across_lines { fold_line_ends(file) } else { Cow::Borrowed(file) };
        Text { file, read }
    }

    /// Every match in text order.
    pub fn matches<'t>(&'t self, text: &'t Text<'_>, budget: &'t Budget<'_>) -> Box<dyn Iterator<Item = Match<'t>> + 't> {
        if self.across_lines { Box::new(self.matches_across_lines(text, budget)) } else { Box::new(self.matches_per_line(text)) }
    }

    fn matches_per_line<'t>(&'t self, text: &'t Text<'_>) -> impl Iterator<Item = Match<'t>> + 't {
        let mut next = 0;
        text.file.split(|&b| b == b'\n').zip(1u32..).flat_map(move |(raw, line)| {
            let start = next;
            next += raw.len() + 1;
            let text = raw.strip_suffix(b"\r").unwrap_or(raw);
            let found = self.re.find_iter(text).filter(|m| !m.is_empty());
            found.map(move |m| Match { line, file: start + m.start()..start + m.end(), text, line_start: 0, range: m.range() })
        })
    }

    fn matches_across_lines<'t>(&'t self, text: &'t Text<'_>, budget: &'t Budget<'_>) -> impl Iterator<Item = Match<'t>> + 't {
        let mut at = Position { text, offset: 0, line: 1, line_start: 0, folded: 0 };
        // The budget is checked before empty matches are dropped: a pattern may find nothing else for a long time.
        self.re.find_iter(&text.read).take_while(|_| !budget.check()).filter(|m| !m.is_empty()).map(move |m| {
            let start = at.advance(m.start());
            let (line, line_start) = (at.line, at.line_start);
            Match { line, file: start..at.advance(m.end()), text: &text.read, line_start, range: m.range() }
        })
    }

    /// The capture groups of a match this matcher found (its line breaks read as `\n`).
    pub fn captures<'t>(&self, m: &Match<'t>) -> Option<Captures<'t>> {
        self.re.captures_at(m.text, m.range.start)
    }

    /// Where the match that starts at byte `start` of `text` (LF line ends, as in an editor) ends. `None` if there is none there
    /// (any more).
    pub fn match_end(&self, text: &str, start: usize) -> Option<usize> {
        let found = self.re.find_at(text.as_bytes(), Some(start).filter(|&s| s <= text.len())?)?;
        (found.start() == start && !found.is_empty()).then(|| found.end())
    }
}

/// CRLF → LF. A lone `\r` is an ordinary character, as it is line by line.
fn fold_line_ends(file: &[u8]) -> Cow<'_, [u8]> {
    if !file.contains(&b'\r') {
        return Cow::Borrowed(file);
    }
    let mut out = Vec::with_capacity(file.len());
    for line in file.split_inclusive(|&b| b == b'\n') {
        match line.strip_suffix(b"\r\n") {
            Some(text) => {
                out.extend_from_slice(text);
                out.push(b'\n');
            }
            None => out.extend_from_slice(line),
        }
    }
    Cow::Owned(out)
}

/// A place in a folded text that only moves forward: its line, and how many `\r` were folded away before it.
struct Position<'t, 'a> {
    text: &'t Text<'a>,
    offset: usize,
    line: u32,
    line_start: usize,
    folded: usize,
}

impl Position<'_, '_> {
    /// Move to `offset` of the folded text; returns the same place in the file. In front of a line break that is in front of
    /// its `\r`.
    fn advance(&mut self, offset: usize) -> usize {
        while let Some(i) = self.text.read[self.offset..offset].iter().position(|&b| b == b'\n') {
            let at = self.offset + i;
            self.folded += usize::from(self.text.file[at + self.folded] == b'\r');
            self.line += 1;
            self.line_start = at + 1;
            self.offset = at + 1;
        }
        self.offset = offset;
        offset + self.folded
    }
}

/// Search; each file's results are sent via `emit`. `cancel` is checked per file, and per match when the query spans lines.
pub fn run(q: &SearchQuery, root: &Path, cancel: &AtomicBool, mut emit: impl FnMut(FileMatches)) -> Result<Summary, Error> {
    if q.pattern.is_empty() {
        return Ok(Summary { files: 0, matches: 0, truncated: false, cancelled: false });
    }
    let matcher = Arc::new(Matcher::new(q)?);
    // Single file (find in the big-file view): no size limit, read line by line; a 500 MB
    // log is not loaded into memory (memory is bounded by the longest line).
    if root.is_file() {
        if matcher.across_lines {
            return Err(Error::InvalidPattern("a single large file is searched line by line, so the text cannot contain a line break".into()));
        }
        return search_one_file(&matcher.re, root, q.max_results, cancel, FLUSH_INTERVAL, Instant::now, emit);
    }
    let mut overrides = ignore::overrides::OverrideBuilder::new(root);
    for g in q.include.iter().filter(|g| !g.trim().is_empty()) {
        overrides.add(g.trim()).map_err(|e| Error::InvalidPattern(e.to_string()))?;
    }
    for g in q.exclude.iter().filter(|g| !g.trim().is_empty()) {
        overrides.add(&format!("!{}", g.trim())).map_err(|e| Error::InvalidPattern(e.to_string()))?;
    }
    let overrides = overrides.build().map_err(|e| Error::InvalidPattern(e.to_string()))?;

    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .overrides(overrides)
        .threads(threads)
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".git" | "node_modules")))
        .build_parallel();

    let max = q.max_results;
    let total = AtomicU32::new(0);
    let files = AtomicU32::new(0);
    let gave_up = AtomicBool::new(false);
    let (tx, rx) = mpsc::channel::<FileMatches>();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            walker.run(|| {
                let tx = tx.clone();
                let matcher = matcher.clone();
                let (total, files, gave_up) = (&total, &files, &gave_up);
                Box::new(move |entry| {
                    use ignore::WalkState;
                    if cancel.load(Ordering::Relaxed) || total.load(Ordering::Relaxed) >= max {
                        return WalkState::Quit;
                    }
                    let Ok(entry) = entry else { return WalkState::Continue };
                    if !entry.file_type().is_some_and(|t| t.is_file()) {
                        return WalkState::Continue;
                    }
                    if entry.metadata().is_ok_and(|m| m.len() > MAX_FILE_BYTES) {
                        return WalkState::Continue;
                    }
                    let Ok(data) = std::fs::read(entry.path()) else { return WalkState::Continue };
                    files.fetch_add(1, Ordering::Relaxed);
                    if data[..data.len().min(8192)].contains(&0) {
                        return WalkState::Continue; // binary file
                    }
                    let budget = Budget::new(Some(cancel));
                    let mut matches = search_bytes(&matcher, &data, max.saturating_sub(total.load(Ordering::Relaxed)) as usize, &budget);
                    gave_up.fetch_or(budget.is_spent(), Ordering::Relaxed);
                    if matches.is_empty() {
                        return WalkState::Continue;
                    }
                    // Reserve the allowance atomically: workers that all read the same total would each emit up to
                    // `max`, and a slow client would have to queue `workers * max` results.
                    let n: u32 = matches.iter().map(|m| m.ranges.len() as u32).sum();
                    let before = total.fetch_add(n, Ordering::Relaxed);
                    if before >= max {
                        total.fetch_sub(n, Ordering::Relaxed);
                        return WalkState::Quit;
                    }
                    if before + n > max {
                        let allowed = max - before;
                        let mut kept = 0u32;
                        matches.retain_mut(|m| {
                            let take = kept < allowed;
                            if take {
                                m.ranges.truncate((allowed - kept) as usize);
                                kept += m.ranges.len() as u32;
                            }
                            take
                        });
                        total.fetch_sub(n - kept, Ordering::Relaxed);
                    }
                    let rel = entry.path().strip_prefix(root).unwrap_or(entry.path());
                    let _ = tx.send(FileMatches { path: crate::relative_path(rel), matches });
                    WalkState::Continue
                })
            });
            drop(tx);
        });
        for fm in rx {
            emit(fm);
        }
    });
    let matches = total.load(Ordering::Relaxed);
    let cancelled = cancel.load(Ordering::Relaxed);
    let truncated = matches >= max || (gave_up.load(Ordering::Relaxed) && !cancelled);
    Ok(Summary { files: files.load(Ordering::Relaxed), matches, truncated, cancelled })
}

/// A pending batch is sent once this long has passed since the previous one, so a big file with few matches shows them early.
const FLUSH_INTERVAL: Duration = Duration::from_millis(100);
/// The clock is read once per this many lines, not per line.
const LINES_PER_CLOCK_READ: u32 = 1024;

fn search_one_file(
    re: &Regex,
    path: &Path,
    max: u32,
    cancel: &AtomicBool,
    flush_interval: Duration,
    mut now: impl FnMut() -> Instant,
    mut emit: impl FnMut(FileMatches),
) -> Result<Summary, Error> {
    let file = std::fs::File::open(path).map_err(|e| Error::NotFound(format!("{}: {e}", path.display())))?;
    let mut reader = std::io::BufReader::with_capacity(256 * 1024, file);
    let mut line = Vec::new();
    let (mut matches, mut count, mut line_no) = (Vec::new(), 0u32, 0u32);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Results are sent in chunks: the first matches show up without waiting for the end of the file.
    let mut flush = |matches: &mut Vec<LineMatch>| {
        if !matches.is_empty() {
            emit(FileMatches { path: name.clone(), matches: std::mem::take(matches) });
        }
    };
    let mut last_flush = now();
    loop {
        if count >= max || cancel.load(Ordering::Relaxed) {
            break;
        }
        if line_no % LINES_PER_CLOCK_READ == 0 && !matches.is_empty() {
            let at = now();
            if at.duration_since(last_flush) >= flush_interval {
                flush(&mut matches);
                last_flush = at;
            }
        }
        line.clear();
        if read_line_capped(&mut reader, &mut line, MAX_LINE_BYTES, cancel).map_err(|e| Error::Other(e.to_string()))? == 0 {
            break;
        }
        line_no += 1;
        if line_no == 1 && line[..line.len().min(8192)].contains(&0) {
            break; // binary file
        }
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        let allowed = (max - count) as usize;
        let ranges: Vec<(usize, usize)> = re.find_iter(text).map(|m| (m.start(), m.end())).filter(|(a, b)| b > a).take(allowed).collect();
        if ranges.is_empty() {
            continue;
        }
        count += ranges.len() as u32;
        matches.push(preview(line_no, text, &ranges, false));
        if matches.len() >= 500 {
            flush(&mut matches);
            last_flush = now();
        }
    }
    flush(&mut matches);
    Ok(Summary { files: 1, matches: count, truncated: count >= max, cancelled: cancel.load(Ordering::Relaxed) })
}

/// Reads one line (up to and including `\n`) into `line`, keeping at most `cap` bytes of it; the rest of a longer line is
/// consumed and dropped. Returns the bytes consumed, 0 at EOF or cancellation (a partial line is not searched).
fn read_line_capped(reader: &mut impl std::io::BufRead, line: &mut Vec<u8>, cap: usize, cancel: &AtomicBool) -> std::io::Result<usize> {
    let mut consumed = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(0);
        }
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return Ok(consumed);
        }
        let (used, done) = match buf.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        let keep = used.min(cap.saturating_sub(line.len()));
        line.extend_from_slice(&buf[..keep]);
        reader.consume(used);
        consumed += used;
        if done {
            return Ok(consumed);
        }
    }
}

/// Search within a file: at most `limit` matches, one result per line that a match starts on.
pub fn search_bytes(matcher: &Matcher, data: &[u8], limit: usize, budget: &Budget<'_>) -> Vec<LineMatch> {
    let text = matcher.text(data);
    let mut out = Vec::new();
    let mut found = matcher.matches(&text, budget).take(limit).peekable();
    while let Some(first) = found.next() {
        let in_line = |m: &Match<'_>| (m.range.start - m.line_start, m.range.end - m.line_start);
        let mut ranges = vec![in_line(&first)];
        while let Some(m) = found.next_if(|m| m.line == first.line) {
            ranges.push(in_line(&m));
        }
        let text = &first.text[first.line_start..];
        out.push(if matcher.across_lines {
            preview(first.line, matched_lines(text, &ranges), &ranges, true)
        } else {
            preview(first.line, text, &ranges, false)
        });
    }
    out
}

/// The part of `text` a preview of these matches needs: the lines they cover, cut where no preview can reach.
fn matched_lines<'t>(text: &'t [u8], ranges: &[(usize, usize)]) -> &'t [u8] {
    let cap = text.len().min(ranges[0].0 + PREVIEW_BYTES);
    let end = ranges[ranges.len() - 1].1;
    if end >= cap {
        return &text[..cap];
    }
    // A match that ends with a line break covers nothing of the line after it.
    let rest = if text[end - 1] == b'\n' { 0 } else { text[end..cap].iter().position(|&b| b == b'\n').unwrap_or(cap - end) };
    &text[..end + rest]
}

/// Where byte `off` of `line` lands in `String::from_utf8_lossy(line)`. An offset inside an invalid run maps to the start of
/// its replacement character, or to the end of it when `end` (so a range keeps covering what it covered).
fn lossy_offset(line: &[u8], off: usize, end: bool) -> usize {
    const REPLACEMENT: usize = '\u{FFFD}'.len_utf8();
    let (mut raw, mut lossy) = (0, 0);
    for chunk in line.utf8_chunks() {
        let valid = chunk.valid().len();
        // `<=`: an offset right at the end of the valid text is where a replacement character would start, so a range that ends
        // there (`ab` before an invalid byte) must not be stretched over the replacement.
        if off <= raw + valid {
            return lossy + (off - raw);
        }
        raw += valid;
        lossy += valid;
        let invalid = chunk.invalid().len();
        if invalid > 0 {
            if off < raw + invalid {
                return lossy + if end { REPLACEMENT } else { 0 };
            }
            raw += invalid;
            lossy += REPLACEMENT;
        }
    }
    lossy
}

/// Trim a long line (or the lines a match spans) around the first match; shift the ranges to match the preview. A range that
/// goes past the end of the preview is dropped, or cut there with `clamp`.
fn preview(line_no: u32, line: &[u8], ranges: &[(usize, usize)], clamp: bool) -> LineMatch {
    let text = String::from_utf8_lossy(line);
    // The ranges are offsets into `line`; lossy decoding replaces each invalid run with a 3-byte U+FFFD, which moves
    // everything after it. Without the remap, offsets land inside a character and slicing `text` panics.
    let remapped: Vec<(usize, usize)>;
    let ranges = if matches!(text, std::borrow::Cow::Borrowed(_)) {
        ranges
    } else {
        remapped = ranges.iter().map(|&(a, b)| (lossy_offset(line, a, false), lossy_offset(line, b, true))).collect();
        &remapped
    };
    // A byte pattern (`(?-u:\xa9)`) can match inside a character: widen the range to the whole character, so that the client
    // can slice the preview with it.
    let ranges: Vec<(usize, usize)> = ranges.iter().map(|&(a, b)| (text.floor_char_boundary(a), text.ceil_char_boundary(b))).collect();
    let column = text[..text.floor_char_boundary(ranges[0].0)].chars().count() as u32;
    // Drop leading whitespace (so indentation doesn't take up preview space).
    let indent = text.len() - text.trim_start().len();
    let mut start = indent.min(ranges[0].0);
    let mut end = text.len();
    if text[start..].chars().count() > PREVIEW_CHARS {
        // Leave at most 40 characters before the first match.
        let before: usize = text[start..ranges[0].0.min(text.len())].chars().rev().take(40).map(char::len_utf8).sum();
        start = ranges[0].0.saturating_sub(before).max(start);
        start = text.floor_char_boundary(start);
        let after: usize = text[start..].chars().take(PREVIEW_CHARS).map(char::len_utf8).sum();
        end = start + after;
    }
    let preview = text[start..end].to_string();
    let shown = |&&(a, b): &&(usize, usize)| a >= start && if clamp { a < end } else { b <= end };
    let ranges = ranges.iter().filter(shown).map(|&(a, b)| ((a - start) as u32, (b.min(end) - start) as u32)).collect();
    LineMatch { line: line_no, preview, ranges, column }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search_bytes(re: &Matcher, data: &[u8], limit: usize) -> Vec<LineMatch> {
        super::search_bytes(re, data, limit, &Budget::new(None))
    }

    fn q(pattern: &str) -> SearchQuery {
        SearchQuery {
            root: String::new(),
            pattern: pattern.into(),
            regex: false,
            case_sensitive: false,
            whole_word: false,
            include: vec![],
            exclude: vec![],
            max_results: 1000,
        }
    }

    #[test]
    fn a_single_big_file_is_streamed_without_the_size_cap() {
        let dir = std::env::temp_dir().join(format!("codeyard-agent-onefile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("büyük.log");
        // A file over 5 MB (skipped in folder search), the line to find is at the end.
        let mut text = "INFO sıradan satır\r\n".repeat(260_000);
        text.push_str("ERROR bozuldu\n");
        std::fs::write(&f, &text).unwrap();
        assert!(std::fs::metadata(&f).unwrap().len() > MAX_FILE_BYTES);
        let mut got = Vec::new();
        let sum = run(&q("error"), &f, &AtomicBool::new(false), |fm| got.push(fm)).unwrap();
        assert_eq!((sum.files, sum.matches, sum.truncated), (1, 1, false));
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].path.as_str(), got[0].matches[0].line, got[0].matches[0].preview.as_str()), ("büyük.log", 260_001, "ERROR bozuldu"));
        // Limit: at most max_results; chunks of 500 lines.
        let mut many = q("info");
        many.max_results = 1200;
        let mut chunks = Vec::new();
        let sum = run(&many, &f, &AtomicBool::new(false), |fm| chunks.push(fm.matches.len())).unwrap();
        assert!(sum.truncated && sum.matches == 1200, "{} matches", sum.matches);
        assert_eq!(chunks, [500, 500, 200]);
        // Folder search still skips the same file (size limit).
        let sum = run(&q("error"), &dir, &AtomicBool::new(false), |_| {}).unwrap();
        assert_eq!(sum.matches, 0);
    }

    #[test]
    fn a_pending_batch_is_sent_when_the_flush_interval_has_passed() {
        let dir = std::env::temp_dir().join(format!("codeyard-agent-timeflush-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("big.log");
        let mut text = "filler\n".repeat(9);
        text.push_str("needle one\n");
        text.push_str(&"filler\n".repeat(2000));
        text.push_str("needle two\n");
        text.push_str(&"filler\n".repeat(3000));
        std::fs::write(&f, &text).unwrap();
        let re = Matcher::new(&q("needle")).unwrap();
        // Every clock read is a full interval later than the one before.
        let start = Instant::now();
        let mut reads = 0u32;
        let clock = || {
            reads += 1;
            start + FLUSH_INTERVAL * reads
        };
        let mut chunks = Vec::new();
        let sum = search_one_file(&re.re, &f, 1000, &AtomicBool::new(false), FLUSH_INTERVAL, clock, |fm| {
            chunks.push(fm.matches.iter().map(|m| m.line).collect::<Vec<_>>())
        })
        .unwrap();
        assert_eq!(sum.matches, 2);
        assert_eq!(chunks, [vec![10], vec![2011]], "each match goes out at the first clock check after it");
        // A clock that never advances keeps the single send at the end of the file.
        let mut chunks = Vec::new();
        search_one_file(&re.re, &f, 1000, &AtomicBool::new(false), FLUSH_INTERVAL, || start, |fm| chunks.push(fm.matches.len())).unwrap();
        assert_eq!(chunks, [2]);
    }

    fn ranges_in(got: &[FileMatches]) -> usize {
        got.iter().flat_map(|f| &f.matches).map(|m| m.ranges.len()).sum()
    }

    #[test]
    fn many_matches_on_one_line_do_not_overshoot_max_results() {
        let dir = std::env::temp_dir().join(format!("codeyard-agent-overshoot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "x ".repeat(50) + "\n").unwrap();
        let mut query = q("x");
        query.max_results = 3;
        let (mut single, mut folder) = (Vec::new(), Vec::new());
        let sum = run(&query, &dir.join("a.txt"), &AtomicBool::new(false), |fm| single.push(fm)).unwrap();
        assert_eq!((sum.matches, ranges_in(&single)), (3, 3));
        let sum = run(&query, &dir, &AtomicBool::new(false), |fm| folder.push(fm)).unwrap();
        assert_eq!((sum.matches, ranges_in(&folder)), (3, 3));
        let re = Matcher::new(&query).unwrap();
        let found = search_bytes(&re, "x ".repeat(50).as_bytes(), 3);
        assert_eq!(found.iter().map(|m| m.ranges.len()).sum::<usize>(), 3);
    }

    #[test]
    fn a_huge_line_is_capped_and_the_next_lines_still_count() {
        let dir = std::env::temp_dir().join(format!("codeyard-agent-longline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("long.log");
        let mut text = "a".repeat(MAX_LINE_BYTES * 3);
        text.push_str("needle\nsecond needle\n");
        std::fs::write(&f, &text).unwrap();
        let mut got = Vec::new();
        let sum = run(&q("needle"), &f, &AtomicBool::new(false), |fm| got.push(fm)).unwrap();
        // The match past the cap is not searched; the following line keeps its number.
        assert_eq!(sum.matches, 1);
        assert_eq!(got[0].matches[0].line, 2);
        let mut line = Vec::new();
        let mut reader = std::io::Cursor::new(text.into_bytes());
        read_line_capped(&mut reader, &mut line, MAX_LINE_BYTES, &AtomicBool::new(false)).unwrap();
        assert_eq!(line.len(), MAX_LINE_BYTES);
    }

    #[test]
    fn cancelling_while_skipping_a_huge_line_stops_before_its_end() {
        struct CancelDuringRead<'a> {
            cancel: &'a AtomicBool,
            reads: usize,
        }
        impl std::io::Read for CancelDuringRead<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.reads += 1;
                if self.reads == 64 {
                    return Ok(0);
                }
                buf.fill(b'x');
                if self.reads == 3 {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                Ok(buf.len())
            }
        }
        for cap in [16, MAX_LINE_BYTES] {
            let cancel = AtomicBool::new(false);
            let mut reader = std::io::BufReader::with_capacity(16, CancelDuringRead { cancel: &cancel, reads: 0 });
            let mut line = Vec::new();
            let n = read_line_capped(&mut reader, &mut line, cap, &cancel).unwrap();
            assert_eq!(reader.get_ref().reads, 3, "cancellation stops both buffering and discarding a line");
            assert_eq!(n, 0, "a partial line must not become a search result");
        }
    }

    #[test]
    fn literal_is_escaped_and_case_insensitive() {
        let re = Matcher::new(&q("a.b(")).unwrap();
        let m = search_bytes(&re, b"x\n  A.B( ve a.b(\naxb(\n", 100);
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].line, m[0].preview.as_str()), (2, "A.B( ve a.b("));
        assert_eq!(m[0].ranges, vec![(0, 4), (8, 12)]);
        assert_eq!(m[0].column, 2);
    }

    #[test]
    fn whole_word_regex_and_invalid_pattern() {
        let mut query = q("ad");
        query.whole_word = true;
        let re = Matcher::new(&query).unwrap();
        assert_eq!(search_bytes(&re, b"ad adres yeni_ad ad\n", 100)[0].ranges.len(), 2);
        let mut bad = q("(");
        bad.regex = true;
        assert!(matches!(compile(&bad), Err(Error::InvalidPattern(_))));
    }

    #[test]
    fn long_lines_are_clipped_around_the_match() {
        let line = format!("{}İĞNE{}", "ş".repeat(500), "x".repeat(500));
        let re = Matcher::new(&q("iğne")).unwrap();
        let m = &search_bytes(&re, line.as_bytes(), 10)[0];
        assert!(m.preview.chars().count() <= PREVIEW_CHARS);
        let (a, b) = m.ranges[0];
        assert_eq!(&m.preview[a as usize..b as usize], "İĞNE");
        assert_eq!(m.column, 500);
    }

    #[test]
    fn lossy_offsets_follow_the_replacement_characters() {
        // "ab", one invalid byte, "cd", a truncated 3-byte sequence (2 bytes, one replacement), "ef".
        let line = b"ab\xffcd\xe2\x82ef";
        assert_eq!(String::from_utf8_lossy(line), "ab\u{FFFD}cd\u{FFFD}ef");
        // (raw offset, start, end) in the lossy text; a replacement is 3 bytes.
        for (off, start, end) in [(0, 0, 0), (2, 2, 2), (3, 5, 5), (4, 6, 6), (5, 7, 7), (6, 7, 10), (7, 10, 10), (9, 12, 12)] {
            assert_eq!(lossy_offset(line, off, false), start, "start offset {off}");
            assert_eq!(lossy_offset(line, off, true), end, "end offset {off}");
        }
    }

    #[test]
    fn a_match_next_to_invalid_bytes_keeps_its_own_range() {
        let line = b"ab\xffcd";
        let re = Matcher::new(&q("ab")).unwrap();
        let m = &search_bytes(&re, line, 10)[0];
        let (a, b) = m.ranges[0];
        assert_eq!(&m.preview[a as usize..b as usize], "ab", "the range ends before the replacement character");
        let m = &search_bytes(&Matcher::new(&q("cd")).unwrap(), line, 10)[0];
        let (a, b) = m.ranges[0];
        assert_eq!(&m.preview[a as usize..b as usize], "cd");
        // A match that ends in the middle of an invalid run (here the first byte of a truncated 3-byte sequence) covers its whole replacement.
        let regex = SearchQuery { regex: true, ..q(r"(?-u:\xe2)") };
        let m = &search_bytes(&Matcher::new(&regex).unwrap(), b"x\xe2\x82y", 10)[0];
        let (a, b) = m.ranges[0];
        assert_eq!(&m.preview[a as usize..b as usize], "\u{FFFD}");
    }

    #[test]
    fn a_byte_pattern_matching_inside_a_character_keeps_the_preview_sliceable() {
        // `(?-u:\xa9)` matches the second byte of `é`: the range must not start or end inside the character, in a short
        // line and in a long one (which is clipped around the match).
        let regex = SearchQuery { regex: true, ..q(r"(?-u:\xa9)") };
        let re = Matcher::new(&regex).unwrap();
        for line in ["aéb".to_string(), format!("{}é{}", "ü".repeat(400), "z".repeat(400))] {
            let m = &search_bytes(&re, line.as_bytes(), 10)[0];
            for &(a, b) in &m.ranges {
                assert_eq!(&m.preview[a as usize..b as usize], "é", "{line:.12}");
            }
        }
    }

    #[test]
    fn invalid_utf8_before_a_match_does_not_panic_the_preview() {
        // Lossy decoding grows each bad byte to 3 bytes, so raw match offsets would land inside a U+FFFD.
        let mut line = vec![0xffu8; 300];
        line.extend_from_slice(b"needle");
        let re = Matcher::new(&q("needle")).unwrap();
        let m = &search_bytes(&re, &line, 10)[0];
        let (a, b) = m.ranges[0];
        assert_eq!(&m.preview[a as usize..b as usize], "needle");
        assert_eq!(m.column, 300);
    }

    #[test]
    fn walks_tree_with_ignore_include_and_cancel() {
        let d = std::env::temp_dir().join(format!("codeyard-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::write(d.join(".gitignore"), "gizli.txt\n").unwrap();
        std::fs::write(d.join("gizli.txt"), "hedef\n").unwrap();
        std::fs::write(d.join("src/a.rs"), "// hedef\nfn hedef() {}\n").unwrap();
        std::fs::write(d.join("notlar.md"), "hedef burada\n").unwrap();
        std::fs::write(d.join("resim.bin"), b"\x00\x01hedef").unwrap();

        let mut found = Vec::new();
        let s = run(&q("hedef"), &d, &AtomicBool::new(false), |fm| found.push(fm)).unwrap();
        found.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(found.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["notlar.md", "src/a.rs"]);
        assert_eq!(s.matches, 3);
        assert!(!s.truncated);

        let mut only_rs = q("hedef");
        only_rs.include = vec!["*.rs".into()];
        let mut found = Vec::new();
        run(&only_rs, &d, &AtomicBool::new(false), |fm| found.push(fm.path)).unwrap();
        assert_eq!(found, ["src/a.rs"]);

        let mut limited = q("hedef");
        limited.max_results = 1;
        let s = run(&limited, &d, &AtomicBool::new(false), |_| {}).unwrap();
        assert!(s.truncated);

        let s = run(&q("hedef"), &d, &AtomicBool::new(true), |_| panic!("no result expected once cancelled")).unwrap();
        assert!(s.cancelled);
    }

    /// `max_results` bounds what crosses the wire (and what a slow consumer can queue): the parallel walker must not let every
    /// worker take the whole allowance at once.
    #[test]
    fn parallel_workers_never_emit_more_than_max_results() {
        let d = std::env::temp_dir().join(format!("codeyard-search-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let body = "hedef\n".repeat(100);
        for i in 0..64 {
            std::fs::write(d.join(format!("f{i:02}.txt")), &body).unwrap();
        }
        for max in [1u32, 7, 150, 1000] {
            let mut query = q("hedef");
            query.max_results = max;
            let mut emitted = 0u32;
            let s = run(&query, &d, &AtomicBool::new(false), |fm| emitted += fm.matches.iter().map(|m| m.ranges.len() as u32).sum::<u32>()).unwrap();
            assert_eq!(emitted, max, "max_results {max}: emitted {emitted}");
            assert_eq!(s.matches, max);
            assert!(s.truncated);
        }
        // Below the cap nothing is cut.
        let mut query = q("hedef");
        query.max_results = 10_000;
        let mut emitted = 0u32;
        let sum = run(&query, &d, &AtomicBool::new(false), |fm| emitted += fm.matches.len() as u32).unwrap();
        assert_eq!((emitted, sum.matches, sum.truncated), (6400, 6400, false));
    }
}

#[cfg(test)]
#[path = "search_multiline_tests.rs"]
mod multiline_tests;
