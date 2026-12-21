//! Auto-closing tags (HTML, XML, SVG, Vue, Svelte, JSX, TSX): typing the `>` that ends an opening tag also writes the
//! closing tag after the cursor, typing `</` completes the nearest unclosed tag. Pure text functions over the document's
//! chars; the editor asks `completion` for each typed `>` or `/`. The same scan finds the tag that pairs with the one at
//! the cursor (`matching_tag`).
//!
//! The text before the cursors is scanned from the start of the document (once for all cursors), so comments, strings, attribute values,
//! `<script>` bodies and JavaScript expressions are told apart from markup. It is deliberately conservative: when the
//! scan cannot show that the cursor ends a real opening tag (`a < b`, `Array<string>`, `<T,>(x: T) => x`), nothing is written.

use std::ops::Range;

/// Text before the cursor is scanned from the document start; past this many chars nothing is completed.
pub const MAX_SCAN: usize = 1_000_000;
/// Chars after the cursor looked at to see whether the tag continues there.
pub const LOOKAHEAD: usize = 10_000;

const VOID_ELEMENTS: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

/// Words after which a `<` or `/` starts an expression, not a comparison or a division.
const EXPRESSION_KEYWORDS: [&str; 14] =
    ["return", "yield", "await", "case", "default", "else", "do", "in", "of", "throw", "typeof", "void", "delete", "instanceof"];

/// What the typed character also writes: `typed` right after it (the cursor ends behind it), `after` behind the cursor.
#[derive(Debug, PartialEq, Eq)]
pub struct Completion {
    pub typed: String,
    pub after: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flavor {
    /// HTML: void elements and `<script>` / `<style>` bodies, names are case-insensitive.
    Html,
    /// XML, SVG: every tag needs a closing tag or `/>`.
    Xml,
    /// Vue and Svelte: HTML plus `{ ... }` expressions.
    Component,
    Jsx,
    Tsx,
}

impl Flavor {
    /// The flavor for a file path (by extension), `None` for other languages.
    pub fn for_path(path: &str) -> Option<Self> {
        let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
        Some(match ext.as_str() {
            "html" | "htm" | "xhtml" => Self::Html,
            "xml" | "svg" => Self::Xml,
            "vue" | "svelte" => Self::Component,
            "jsx" => Self::Jsx,
            "tsx" => Self::Tsx,
            _ => return None,
        })
    }

    fn html_like(self) -> bool {
        matches!(self, Self::Html | Self::Component)
    }

    fn jsx_like(self) -> bool {
        matches!(self, Self::Jsx | Self::Tsx)
    }

    fn braces(self) -> bool {
        !matches!(self, Self::Html | Self::Xml)
    }
}

/// What typing `typed` at each of `cursors` (ascending char indices into `chars`, the document before the edit) also
/// writes. The document is scanned once for all cursors, not once per cursor.
pub fn completions(chars: &[char], cursors: &[usize], typed: char, flavor: Flavor) -> Vec<Option<Completion>> {
    let mut prefixes = Prefixes::new(chars, flavor);
    cursors.iter().map(|&cursor| complete(chars, cursor, typed, flavor, |end| prefixes.scan_to(end))).collect()
}

/// The char index of the `<` of the tag paired with the tag the cursor is in or next to (`<div|>` and `</div>|` both
/// count), in one scan of `chars`: from an opening tag to its closing tag and back. `None` when the cursor touches no
/// tag, the tag is self-closing, void, or never closed (HTML leaves `<li>` open), or sits in a comment, a string or a
/// `<script>` body. Between two touching tags (`</a>|<b>`) the one that starts at the cursor wins, so a jump (which lands on a
/// tag's start) is always undone by the next jump.
pub fn matching_tag(chars: &[char], cursor: usize, flavor: Flavor) -> Option<usize> {
    let mut scan = Scanner::new(chars, flavor);
    scan.probe = Some(Probe { cursor, tag_starts_here: chars.get(cursor) == Some(&'<'), found: None });
    while scan.i < scan.limit && scan.probe.as_ref().is_some_and(|p| !p.settled()) {
        scan.step();
    }
    scan.probe?.found.map(|(_, target)| target)
}

fn complete(chars: &[char], cursor: usize, typed: char, flavor: Flavor, scan_to: impl FnOnce(usize) -> PrefixState) -> Option<Completion> {
    if cursor > chars.len() || cursor > MAX_SCAN {
        return None;
    }
    match typed {
        '>' => close_after_gt(chars, cursor, flavor, scan_to),
        '/' => complete_closing(chars, cursor, scan_to),
        _ => None,
    }
}

fn close_after_gt(chars: &[char], cursor: usize, flavor: Flavor, scan_to: impl FnOnce(usize) -> PrefixState) -> Option<Completion> {
    if cursor > 0 && chars[cursor - 1] == '<' {
        return fragment(chars, cursor, flavor, scan_to);
    }
    let state = scan_to(cursor);
    let Mode::Tag(tag) = state.mode else { return None };
    if tag.quote.is_some() || tag.prev == '/' || tag.name_len == 0 || (flavor.jsx_like() && tag.prev == '=') {
        return None;
    }
    let name: String = chars[tag.start + 1..tag.start + 1 + tag.name_len].iter().collect();
    if flavor.html_like() && is_void(&name) {
        return None;
    }
    if flavor == Flavor::Tsx && is_generic_parameter(&name, &chars[tag.start..cursor]) {
        return None;
    }
    (!tag_continues(chars, cursor, flavor)).then(|| Completion { typed: String::new(), after: format!("</{name}>") })
}

/// `<>` in JSX: the fragment closes with `</>`. `chars[cursor - 1]` is the `<`.
fn fragment(chars: &[char], cursor: usize, flavor: Flavor, scan_to: impl FnOnce(usize) -> PrefixState) -> Option<Completion> {
    if !flavor.jsx_like() {
        return None;
    }
    let starts_element = match scan_to(cursor - 1).mode {
        Mode::Text => true,
        Mode::Code => expression_start(chars, cursor - 1),
        _ => false,
    };
    (starts_element && !tag_continues(chars, cursor, flavor)).then(|| Completion { typed: String::new(), after: "</>".into() })
}

/// `</` completes the nearest unclosed element: `typed` is its name and the `>`.
fn complete_closing(chars: &[char], cursor: usize, scan_to: impl FnOnce(usize) -> PrefixState) -> Option<Completion> {
    if cursor == 0 || chars[cursor - 1] != '<' || chars.get(cursor) == Some(&'>') {
        return None;
    }
    let state = scan_to(cursor - 1);
    if !matches!(state.mode, Mode::Text) {
        return None;
    }
    let name: String = chars[state.innermost_element?].iter().collect();
    Some(Completion { typed: format!("{name}>"), after: String::new() })
}

fn is_void(name: &str) -> bool {
    VOID_ELEMENTS.iter().any(|v| v.eq_ignore_ascii_case(name))
}

/// In TSX `<T>` and `<T extends U>` are generic parameters far more often than elements.
fn is_generic_parameter(name: &str, tag_text: &[char]) -> bool {
    let single_capital = name.len() == 1 && name.chars().all(|c| c.is_ascii_uppercase());
    let text: String = tag_text.iter().collect();
    single_capital || text.split_whitespace().any(|word| word == "extends")
}

/// Whether the tag goes on after the cursor (`<div| class="a">`): typing `>` there only ends it.
fn tag_continues(chars: &[char], cursor: usize, flavor: Flavor) -> bool {
    let end = (cursor + LOOKAHEAD).min(chars.len());
    let mut prev = cursor.checked_sub(1).map(|k| chars[k]);
    for &c in &chars[cursor..end] {
        match c {
            '<' => return false,
            '>' if flavor.braces() && prev == Some('=') => {}
            '>' => return true,
            _ => {}
        }
        prev = Some(c);
    }
    false
}

/// Whether a `<` or `/` at `index` begins an expression (JSX, a regular expression) rather than being an operator.
fn expression_start(chars: &[char], index: usize) -> bool {
    let mut end = index;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let Some(prev) = end.checked_sub(1).map(|k| chars[k]) else { return true };
    if is_identifier_char(prev) {
        let start = (0..end).rev().take_while(|&k| is_identifier_char(chars[k])).last().unwrap_or(end);
        let word: String = chars[start..end].iter().collect();
        return EXPRESSION_KEYWORDS.contains(&word.as_str());
    }
    match prev {
        '(' | ',' | '=' | ':' | '?' | '&' | '|' | '!' | '{' | '[' | ';' | '*' | '+' | '-' | '%' | '^' | '~' => true,
        '>' => end >= 2 && chars[end - 2] == '=',
        _ => false,
    }
}

/// Longest look-ahead of one scan step (`<![CDATA[`): a step that starts this far before an end reads nothing past it.
const STEP_REACH: usize = 10;

/// What the completions need of the scan state after `chars[..end]`.
struct PrefixState {
    mode: Mode,
    /// The name of the innermost open element; `None` when nothing is open or a `{ ... }` expression is innermost.
    innermost_element: Option<Range<usize>>,
}

/// The scan states for ascending ends, from one pass over the document. A state is what scanning `chars[..end]` alone
/// gives (look-aheads stop at `end`). A state reached at least `STEP_REACH` before an end is the same for any later
/// end, so it is committed; the steps after the last commit are undone once the state at `end` is read, and the next
/// end resumes from that commit. Nothing is copied, however deep the open elements nest.
struct Prefixes<'a> {
    scan: Scanner<'a>,
    /// Where the scan resumes for the next end; the stack's changes since then are in its undo log.
    committed: (usize, Mode),
}

impl<'a> Prefixes<'a> {
    fn new(chars: &'a [char], flavor: Flavor) -> Self {
        let mut scan = Scanner::new(chars, flavor);
        scan.stack.undo = Some(Vec::new());
        Prefixes { committed: (scan.i, scan.mode), scan }
    }

    /// The state at `end`; `end` must not be smaller than in the previous call.
    fn scan_to(&mut self, end: usize) -> PrefixState {
        let scan = &mut self.scan;
        scan.limit = end;
        while scan.i < end {
            if scan.i + STEP_REACH <= end {
                self.committed = (scan.i, scan.mode);
                scan.stack.commit();
            }
            scan.step();
        }
        let state = scan.state();
        (scan.i, scan.mode) = self.committed;
        scan.stack.rollback();
        state
    }
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '_' | '$')
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.' | '$')
}

fn is_attribute_char(c: char) -> bool {
    is_name_char(c) || matches!(c, '@' | '#')
}

fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

#[derive(Clone, Copy)]
struct Tag {
    /// Index of the `<`.
    start: usize,
    name_len: usize,
    in_name: bool,
    quote: Option<char>,
    /// The last char of the tag that is not whitespace (`'<'` before any).
    prev: char,
    has_attribute: bool,
    /// Opened inside JavaScript (a JSX expression), not as markup.
    from_code: bool,
}

/// An element whose body is skipped up to its closing tag.
#[derive(Clone, Copy)]
enum RawElement {
    Script,
    Style,
}

impl RawElement {
    fn name(self) -> &'static str {
        match self {
            Self::Script => "script",
            Self::Style => "style",
        }
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Text,
    Code,
    Template,
    Tag(Tag),
    Close {
        /// The name is `name_len` chars from `start + 2`.
        name_len: usize,
        in_name: bool,
        /// Index of the `<` of `</`.
        start: usize,
    },
    Comment,
    CData,
    Declaration,
    /// `<script>` / `<style>` body, up to its closing tag.
    Raw(RawElement),
    /// The text ended inside a string, comment or regular expression.
    Opaque,
}

/// Index of a distinct element name (ASCII case folded in HTML) in `Names`.
type NameId = usize;

/// The element names seen so far, each with an id, so a closing tag finds its element by id instead of comparing names.
struct Names {
    ids: std::collections::HashMap<String, NameId>,
    /// The name being looked up, case folded when `fold_case`.
    key: String,
    fold_case: bool,
}

impl Names {
    /// Makes `name` the current key and returns it.
    fn set_key(&mut self, name: &[char]) -> &str {
        self.key.clear();
        let fold_case = self.fold_case;
        self.key.extend(name.iter().map(|c| if fold_case { c.to_ascii_lowercase() } else { *c }));
        &self.key
    }

    fn id(&self) -> Option<NameId> {
        self.ids.get(&self.key).copied()
    }

    fn intern(&mut self) -> NameId {
        if let Some(id) = self.id() {
            return id;
        }
        let id = self.ids.len();
        self.ids.insert(self.key.clone(), id);
        id
    }
}

enum Frame {
    Element {
        id: NameId,
        name: Range<usize>,
        from_code: bool,
        /// Chars of the opening tag, `<` up to and including `>`.
        open: Range<usize>,
    },
    /// A `{ ... }` expression; `resume` is the mode to return to at its closing brace.
    Brace { resume: Mode, depth: usize },
}

struct Entry {
    frame: Frame,
    /// The index of the next frame below of the same kind: an element of the same name, or a brace.
    outer: Option<usize>,
}

/// A change to the stack since the last commit, undone by `Stack::rollback`.
enum Undo {
    Push,
    Pop(Frame),
    Depth(usize),
}

/// The open elements and `{ ... }` expressions, innermost last, indexed so that a closing tag finds its element without
/// walking the stack.
#[derive(Default)]
struct Stack {
    entries: Vec<Entry>,
    /// By name id, the innermost open element of that name.
    innermost_by_name: Vec<Option<usize>>,
    innermost_brace: Option<usize>,
    /// The changes since the last commit, when they are recorded.
    undo: Option<Vec<Undo>>,
}

impl Stack {
    fn top(&self) -> Option<&Frame> {
        self.entries.last().map(|e| &e.frame)
    }

    fn get(&self, at: usize) -> &Frame {
        &self.entries[at].frame
    }

    /// Where the innermost frame of `frame`'s kind is kept.
    fn innermost_slot(&mut self, frame: &Frame) -> &mut Option<usize> {
        match frame {
            Frame::Element { id, .. } => {
                if self.innermost_by_name.len() <= *id {
                    self.innermost_by_name.resize(id + 1, None);
                }
                &mut self.innermost_by_name[*id]
            }
            Frame::Brace { .. } => &mut self.innermost_brace,
        }
    }

    fn push(&mut self, frame: Frame) {
        self.push_unrecorded(frame);
        self.record(Undo::Push);
    }

    fn push_unrecorded(&mut self, frame: Frame) {
        let at = self.entries.len();
        let outer = self.innermost_slot(&frame).replace(at);
        self.entries.push(Entry { frame, outer });
    }

    fn pop(&mut self) {
        let frame = self.pop_unrecorded();
        self.record(Undo::Pop(frame));
    }

    /// Closes frames down to `len` of them.
    fn truncate(&mut self, len: usize) {
        while self.entries.len() > len {
            self.pop();
        }
    }

    fn pop_unrecorded(&mut self) -> Frame {
        let Entry { frame, outer } = self.entries.pop().expect("pop from an empty stack");
        *self.innermost_slot(&frame) = outer;
        frame
    }

    fn set_brace_depth(&mut self, new: usize) {
        if let Some(Entry { frame: Frame::Brace { depth, .. }, .. }) = self.entries.last_mut() {
            let old = std::mem::replace(depth, new);
            self.record(Undo::Depth(old));
        }
    }

    /// The index of the innermost open element with this name id inside the current expression.
    fn innermost_element(&self, id: NameId) -> Option<usize> {
        let at = self.innermost_by_name.get(id).copied().flatten()?;
        self.innermost_brace.is_none_or(|brace| at > brace).then_some(at)
    }

    fn record(&mut self, change: Undo) {
        if let Some(undo) = &mut self.undo {
            undo.push(change);
        }
    }

    /// Keeps the changes made so far: a rollback returns to this point.
    fn commit(&mut self) {
        if let Some(undo) = &mut self.undo {
            undo.clear();
        }
    }

    fn rollback(&mut self) {
        let Some(mut undo) = self.undo.take() else { return };
        while let Some(change) = undo.pop() {
            match change {
                Undo::Push => drop(self.pop_unrecorded()),
                Undo::Pop(frame) => self.push_unrecorded(frame),
                Undo::Depth(old) => match self.entries.last_mut() {
                    Some(Entry { frame: Frame::Brace { depth, .. }, .. }) => *depth = old,
                    _ => debug_assert!(false, "a depth change is undone with its brace innermost"),
                },
            }
        }
        self.undo = Some(undo);
    }
}

/// The scan state after reading `chars[..limit]`. Scanning stops at `limit` as if the text ended there.
struct Scanner<'a> {
    chars: &'a [char],
    limit: usize,
    flavor: Flavor,
    i: usize,
    mode: Mode,
    stack: Stack,
    names: Names,
    /// Set while looking for the tag that pairs with the one at a cursor.
    probe: Option<Probe>,
}

/// How strongly a tag claims a cursor (lower wins): the cursor is at its start (where a jump lands), inside it, or at its end.
type Claim = u8;
const CLAIM_START: Claim = 0;
const CLAIM_INSIDE: Claim = 1;
const CLAIM_END: Claim = 2;

/// The search of `matching_tag`: the cursor, and the strongest claim on it seen so far with the start of the tag paired with the claiming tag.
#[derive(Clone)]
struct Probe {
    cursor: usize,
    /// A `<` sits at the cursor, so a tag starting there may still close later and outrank a tag that ends there.
    tag_starts_here: bool,
    found: Option<(Claim, usize)>,
}

impl Probe {
    fn claim(&self, tag: &Range<usize>) -> Option<Claim> {
        match self.cursor {
            c if c == tag.start => Some(CLAIM_START),
            c if c > tag.start && c < tag.end => Some(CLAIM_INSIDE),
            c if c == tag.end => Some(CLAIM_END),
            _ => None,
        }
    }

    /// An element was closed: if the cursor touches one of its two tags, the other one is a candidate answer.
    fn pair(&mut self, open: &Range<usize>, close: &Range<usize>) {
        let candidates = [(self.claim(open), close.start), (self.claim(close), open.start)];
        for (claim, target) in candidates {
            if let Some(claim) = claim.filter(|&claim| self.found.is_none_or(|(best, _)| claim < best)) {
                self.found = Some((claim, target));
            }
        }
    }

    /// Nothing later can outrank what was found: a tag at the cursor's start is the strongest claim, and only an end claim can be outranked.
    fn settled(&self) -> bool {
        match self.found {
            None => false,
            Some((CLAIM_END, _)) => !self.tag_starts_here,
            Some((claim, _)) => claim <= CLAIM_INSIDE,
        }
    }
}

impl<'a> Scanner<'a> {
    fn new(chars: &'a [char], flavor: Flavor) -> Self {
        let mode = if flavor.jsx_like() { Mode::Code } else { Mode::Text };
        let names = Names { ids: std::collections::HashMap::new(), key: String::new(), fold_case: flavor.html_like() };
        Scanner { chars, limit: chars.len(), flavor, i: 0, mode, stack: Stack::default(), names, probe: None }
    }

    #[cfg(test)]
    fn finish(&mut self) {
        while self.i < self.limit {
            self.step();
        }
    }

    fn state(&self) -> PrefixState {
        let innermost_element = match self.stack.top() {
            Some(Frame::Element { name, .. }) => Some(name.clone()),
            _ => None,
        };
        PrefixState { mode: self.mode, innermost_element }
    }

    fn step(&mut self) {
        let c = self.chars[self.i];
        match std::mem::replace(&mut self.mode, Mode::Text) {
            Mode::Text => self.text(c),
            Mode::Code => self.code(c),
            Mode::Template => self.template(c),
            Mode::Tag(tag) => self.tag(tag, c),
            Mode::Close { name_len, in_name, start } => self.close(name_len, in_name, start, c),
            Mode::Comment => self.until("-->", Mode::Comment),
            Mode::CData => self.until("]]>", Mode::CData),
            Mode::Declaration => {
                self.i += 1;
                if c != '>' {
                    self.mode = Mode::Declaration;
                }
            }
            Mode::Raw(element) => self.raw(element, c),
            Mode::Opaque => self.i += 1,
        }
    }

    fn peek(&self, offset: usize) -> Option<char> {
        (self.i + offset < self.limit).then(|| self.chars[self.i + offset])
    }

    fn starts(&self, literal: &str) -> bool {
        literal.chars().enumerate().all(|(k, l)| self.peek(k) == Some(l))
    }

    /// Skip over a construct that ends at `end`; the mode stays `inside` until then.
    fn until(&mut self, end: &str, inside: Mode) {
        if self.starts(end) {
            self.i += end.chars().count();
        } else {
            self.i += 1;
            self.mode = inside;
        }
    }

    fn text(&mut self, c: char) {
        let next = self.peek(1);
        let flavor = self.flavor;
        if c == '{' && flavor.braces() {
            return self.enter_braces(Mode::Text);
        }
        if c != '<' {
            self.i += 1;
            return;
        }
        match next {
            Some('!') if !flavor.jsx_like() => {
                if self.starts("<!--") {
                    self.i += 4;
                    self.mode = Mode::Comment;
                } else if self.starts("<![CDATA[") {
                    self.i += 9;
                    self.mode = Mode::CData;
                } else {
                    self.i += 2;
                    self.mode = Mode::Declaration;
                }
            }
            Some('?') if !flavor.jsx_like() => {
                self.i += 2;
                self.mode = Mode::Declaration;
            }
            Some('/') => {
                self.mode = Mode::Close { name_len: 0, in_name: true, start: self.i };
                self.i += 2;
            }
            Some('>') if flavor.jsx_like() => self.open_tag(false),
            Some(n) if is_name_start(n) => self.open_tag(false),
            _ => self.i += 1,
        }
    }

    fn open_tag(&mut self, from_code: bool) {
        self.mode = Mode::Tag(Tag { start: self.i, name_len: 0, in_name: true, quote: None, prev: '<', has_attribute: false, from_code });
        self.i += 1;
    }

    fn enter_braces(&mut self, resume: Mode) {
        self.stack.push(Frame::Brace { resume, depth: 0 });
        self.mode = Mode::Code;
        self.i += 1;
    }

    fn code(&mut self, c: char) {
        self.mode = Mode::Code;
        let next = self.peek(1);
        match c {
            '\'' | '"' => self.skip_string(c),
            '`' => {
                self.i += 1;
                self.mode = Mode::Template;
            }
            '/' if next == Some('/') => self.skip_line_comment(),
            '/' if next == Some('*') => self.skip_block_comment(),
            // Only in JavaScript files: `{/if}` in Svelte is no regular expression.
            '/' if self.flavor.jsx_like() && expression_start(self.chars, self.i) => self.skip_regex(),
            '{' => {
                if let Some(&Frame::Brace { depth, .. }) = self.stack.top() {
                    self.stack.set_brace_depth(depth + 1);
                }
                self.i += 1;
            }
            '}' => self.close_brace(),
            '<' if self.flavor.jsx_like() && next.is_some_and(|n| n == '>' || is_name_start(n)) && expression_start(self.chars, self.i) => self.open_tag(true),
            _ => self.i += 1,
        }
    }

    fn close_brace(&mut self) {
        self.i += 1;
        match self.stack.top() {
            Some(&Frame::Brace { depth, .. }) if depth > 0 => self.stack.set_brace_depth(depth - 1),
            Some(&Frame::Brace { resume, .. }) => {
                self.mode = resume;
                self.stack.pop();
            }
            _ => {}
        }
    }

    fn template(&mut self, c: char) {
        self.mode = Mode::Template;
        match (c, self.peek(1)) {
            ('\\', _) => self.i += 2,
            ('`', _) => {
                self.i += 1;
                self.mode = Mode::Code;
            }
            ('$', Some('{')) => {
                self.stack.push(Frame::Brace { resume: Mode::Template, depth: 0 });
                self.mode = Mode::Code;
                self.i += 2;
            }
            _ => self.i += 1,
        }
    }

    fn skip_string(&mut self, quote: char) {
        self.i += 1;
        while self.i < self.limit {
            match self.chars[self.i] {
                '\\' => self.i += 2,
                '\n' => return,
                c if c == quote => {
                    self.i += 1;
                    return;
                }
                _ => self.i += 1,
            }
        }
        self.mode = Mode::Opaque;
    }

    fn skip_line_comment(&mut self) {
        while self.i < self.limit && self.chars[self.i] != '\n' {
            self.i += 1;
        }
        if self.i >= self.limit {
            self.mode = Mode::Opaque;
        }
    }

    fn skip_block_comment(&mut self) {
        self.i += 2;
        while self.i < self.limit && !self.starts("*/") {
            self.i += 1;
        }
        if self.i >= self.limit {
            self.mode = Mode::Opaque;
        } else {
            self.i += 2;
        }
    }

    fn skip_regex(&mut self) {
        self.i += 1;
        let mut in_class = false;
        while self.i < self.limit {
            match self.chars[self.i] {
                '\\' => self.i += 2,
                '\n' => return,
                '[' => {
                    in_class = true;
                    self.i += 1;
                }
                ']' => {
                    in_class = false;
                    self.i += 1;
                }
                '/' if !in_class => {
                    self.i += 1;
                    return;
                }
                _ => self.i += 1,
            }
        }
        self.mode = Mode::Opaque;
    }

    /// An invalid tag is not one: its chars are read again as text or code.
    fn abort(&mut self, tag: &Tag) {
        self.mode = if tag.from_code { Mode::Code } else { Mode::Text };
    }

    fn tag(&mut self, mut tag: Tag, c: char) {
        let jsx = self.flavor.jsx_like();
        if let Some(quote) = tag.quote {
            if c == quote {
                tag.quote = None;
            }
            self.i += 1;
            self.mode = Mode::Tag(tag);
            return;
        }
        if tag.in_name {
            if is_name_char(c) {
                tag.name_len += 1;
                tag.prev = c;
                self.i += 1;
                self.mode = Mode::Tag(tag);
                return;
            }
            tag.in_name = false;
        }
        match c {
            c if c.is_whitespace() => {}
            '>' if jsx && tag.prev == '=' => return self.abort(&tag),
            '>' => {
                self.i += 1;
                return self.finish_open(tag);
            }
            '"' | '\'' if jsx && tag.prev != '=' => return self.abort(&tag),
            '"' | '\'' => {
                tag.quote = Some(c);
                tag.prev = c;
            }
            '=' if jsx && !(tag.has_attribute && is_attribute_char(tag.prev)) => return self.abort(&tag),
            '{' if self.flavor.braces() => {
                tag.prev = '}';
                tag.has_attribute = true;
                self.stack.push(Frame::Brace { resume: Mode::Tag(tag), depth: 0 });
                self.mode = Mode::Code;
                self.i += 1;
                return;
            }
            '/' if jsx && self.peek(1).is_some_and(|n| n != '>') => return self.abort(&tag),
            '<' => return self.abort(&tag),
            c if jsx && (!is_attribute_char(c) && c != '=' && c != '/' || tag.prev == '=') => return self.abort(&tag),
            c => {
                tag.has_attribute |= is_attribute_char(c);
                tag.prev = c;
            }
        }
        self.i += 1;
        self.mode = Mode::Tag(tag);
    }

    /// The `>` of an opening tag was read.
    fn finish_open(&mut self, tag: Tag) {
        let resume = if tag.from_code { Mode::Code } else { Mode::Text };
        let name = tag.start + 1..tag.start + 1 + tag.name_len;
        let key = self.names.set_key(&self.chars[name.clone()]);
        let html = self.flavor.html_like();
        if tag.prev == '/' || (html && is_void(key)) {
            self.mode = resume;
            return;
        }
        let raw = match key {
            "script" if html => Some(RawElement::Script),
            "style" if html => Some(RawElement::Style),
            _ => None,
        };
        self.mode = raw.map_or(Mode::Text, Mode::Raw);
        let id = self.names.intern();
        self.stack.push(Frame::Element { id, name, from_code: tag.from_code, open: tag.start..self.i });
    }

    fn raw(&mut self, element: RawElement, c: char) {
        let name = element.name();
        let closes = c == '<'
            && self.peek(1) == Some('/')
            && name.chars().enumerate().all(|(k, n)| self.peek(2 + k).is_some_and(|p| p.eq_ignore_ascii_case(&n)))
            && !self.peek(2 + name.len()).is_some_and(is_name_char);
        if closes {
            self.mode = Mode::Close { name_len: 0, in_name: true, start: self.i };
            self.i += 2;
        } else {
            self.i += 1;
            self.mode = Mode::Raw(element);
        }
    }

    fn close(&mut self, name_len: usize, in_name: bool, start: usize, c: char) {
        self.i += 1;
        if c == '>' {
            return self.pop_element(start + 2..start + 2 + name_len, start..self.i);
        }
        let in_name = in_name && is_name_char(c);
        let name_len = name_len + usize::from(in_name);
        self.mode = Mode::Close { name_len, in_name, start };
    }

    /// `</name>` (the closing tag is `close`): closes the nearest open element of that name inside the current
    /// expression; elements opened after it are closed with it (HTML leaves some open, like `<li>`).
    fn pop_element(&mut self, name: Range<usize>, close: Range<usize>) {
        self.mode = Mode::Text;
        self.names.set_key(&self.chars[name]);
        let Some(at) = self.names.id().and_then(|id| self.stack.innermost_element(id)) else { return };
        let Frame::Element { open, from_code, .. } = self.stack.get(at) else { return };
        if let Some(probe) = self.probe.as_mut() {
            probe.pair(open, &close);
        }
        if *from_code {
            self.mode = Mode::Code;
        }
        self.stack.truncate(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn completion(chars: &[char], cursor: usize, typed: char, flavor: Flavor) -> Option<Completion> {
        completions(chars, &[cursor], typed, flavor).pop().flatten()
    }

    /// The result of scanning from the document start for every cursor on its own.
    fn per_cursor(chars: &[char], cursors: &[usize], typed: char, flavor: Flavor) -> Vec<Option<Completion>> {
        cursors
            .iter()
            .map(|&cursor| {
                complete(chars, cursor, typed, flavor, |end| {
                    let mut scan = Scanner::new(&chars[..end], flavor);
                    scan.finish();
                    scan.state()
                })
            })
            .collect()
    }

    /// `text` holds the cursor as `|`; the result is the text after typing `typed`, cursor again as `|`,
    /// or `None` when nothing beyond the typed char is written.
    fn typing(text: &str, typed: char, flavor: Flavor) -> Option<String> {
        let (before, after) = text.split_once('|').unwrap();
        let chars: Vec<char> = format!("{before}{after}").chars().collect();
        let c = completion(&chars, before.chars().count(), typed, flavor)?;
        Some(format!("{before}{typed}{}|{}{after}", c.typed, c.after))
    }

    fn html(text: &str, typed: char) -> Option<String> {
        typing(text, typed, Flavor::Html)
    }

    fn tsx(text: &str, typed: char) -> Option<String> {
        typing(text, typed, Flavor::Tsx)
    }

    #[test]
    fn flavors_by_extension() {
        assert_eq!(Flavor::for_path("/a/b.HTML"), Some(Flavor::Html));
        assert_eq!(Flavor::for_path("x.svg"), Some(Flavor::Xml));
        assert_eq!(Flavor::for_path("x.vue"), Some(Flavor::Component));
        assert_eq!(Flavor::for_path("x.svelte"), Some(Flavor::Component));
        assert_eq!(Flavor::for_path("x.jsx"), Some(Flavor::Jsx));
        assert_eq!(Flavor::for_path("x.tsx"), Some(Flavor::Tsx));
        assert_eq!(Flavor::for_path("x.ts"), None);
        assert_eq!(Flavor::for_path("Makefile"), None);
    }

    #[test]
    fn closing_tag_follows_the_opening_tag() {
        assert_eq!(html("<div|", '>').as_deref(), Some("<div>|</div>"));
        assert_eq!(html("<div class=\"a b\" id='x'|", '>').as_deref(), Some("<div class=\"a b\" id='x'>|</div>"));
        assert_eq!(html("<ul>\n  <li|\n</ul>", '>').as_deref(), Some("<ul>\n  <li>|</li>\n</ul>"));
        assert_eq!(html("<my-element data-x=1|", '>').as_deref(), Some("<my-element data-x=1>|</my-element>"));
        // Names keep the case typed; HTML void elements are matched without case.
        assert_eq!(html("<Section|", '>').as_deref(), Some("<Section>|</Section>"));
        assert_eq!(typing("<Svg:Rect|", '>', Flavor::Xml).as_deref(), Some("<Svg:Rect>|</Svg:Rect>"));
    }

    #[test]
    fn unicode_names_and_content() {
        assert_eq!(html("<p>şğüöçı İ</p><başlık|", '>').as_deref(), Some("<p>şğüöçı İ</p><başlık>|</başlık>"));
        assert_eq!(html("<p>😀</p>\n<ürün|", '>').as_deref(), Some("<p>😀</p>\n<ürün>|</ürün>"));
        assert_eq!(html("<başlık>içerik <|", '/').as_deref(), Some("<başlık>içerik </başlık>|"));
    }

    #[test]
    fn crlf_line_breaks_inside_a_tag() {
        assert_eq!(html("<div\r\n  class=\"a\"\r\n  id=\"b\"|", '>').as_deref(), Some("<div\r\n  class=\"a\"\r\n  id=\"b\">|</div>"));
        assert_eq!(html("<ul>\r\n  <li>a</li>\r\n  <|", '/').as_deref(), Some("<ul>\r\n  <li>a</li>\r\n  </ul>|"));
    }

    #[test]
    fn void_elements_stay_open_in_html_only() {
        for name in ["br", "img", "input", "meta", "link", "hr", "area", "base", "col", "embed", "source", "track", "wbr", "BR", "Img"] {
            assert_eq!(html(&format!("<{name}|"), '>'), None, "{name}");
            assert_eq!(typing(&format!("<{name}|"), '>', Flavor::Component), None, "{name} in a component");
        }
        // XML and JSX need an explicit `/>`: `<br>` is an open element there.
        assert_eq!(typing("<br|", '>', Flavor::Xml).as_deref(), Some("<br>|</br>"));
        assert_eq!(typing("<br|", '>', Flavor::Jsx).as_deref(), Some("<br>|</br>"));
        assert_eq!(tsx("<input|", '>').as_deref(), Some("<input>|</input>"));
    }

    #[test]
    fn nothing_after_a_self_closing_slash() {
        assert_eq!(html("<div /|", '>'), None);
        assert_eq!(html("<div/|", '>'), None);
        assert_eq!(typing("<circle r=\"4\" /|", '>', Flavor::Xml), None);
        assert_eq!(tsx("const a = <Icon name=\"x\" /|", '>'), None);
    }

    #[test]
    fn nothing_in_comments_strings_attribute_values_or_text() {
        assert_eq!(html("<!-- <div|", '>'), None);
        assert_eq!(html("<!-- a --> <p|", '>').as_deref(), Some("<!-- a --> <p>|</p>"));
        assert_eq!(html("<a title=\"<b|", '>'), None);
        assert_eq!(html("<a title='x > y' href=\"<i|", '>'), None);
        assert_eq!(html("<p>1 < 2 and 3 >|", '>'), None);
        assert_eq!(html("<p>text|", '>'), None);
        assert_eq!(html("<![CDATA[ <b|", '>'), None);
        assert_eq!(html("<script>if (a <b|", '>'), None);
        assert_eq!(html("<style>a <b|", '>'), None);
        // The script body ends at its own closing tag.
        assert_eq!(html("<script>var a;</script><p|", '>').as_deref(), Some("<script>var a;</script><p>|</p>"));
        assert_eq!(html("<SCRIPT>x</SCRIPT ><p|", '>').as_deref(), Some("<SCRIPT>x</SCRIPT ><p>|</p>"));
        assert_eq!(typing("<?xml version=\"1.0\"?><root|", '>', Flavor::Xml).as_deref(), Some("<?xml version=\"1.0\"?><root>|</root>"));
        assert_eq!(html("<!DOCTYPE html><html|", '>').as_deref(), Some("<!DOCTYPE html><html>|</html>"));
    }

    #[test]
    fn nothing_when_the_tag_goes_on_after_the_cursor() {
        assert_eq!(html("<div| class=\"x\">", '>'), None);
        assert_eq!(html("<div|>", '>'), None);
        assert_eq!(html("<div|\n  class=\"x\"\n>", '>'), None);
        assert_eq!(html("<div|\n<span>x</span>", '>').as_deref(), Some("<div>|</div>\n<span>x</span>"));
        // A JavaScript arrow after the cursor is not the end of the tag.
        assert_eq!(tsx("const a = <div|\nconst f = () => 1", '>').as_deref(), Some("const a = <div>|</div>\nconst f = () => 1"));
    }

    #[test]
    fn typing_slash_completes_the_nearest_unclosed_tag() {
        assert_eq!(html("<div><span>x</span><|", '/').as_deref(), Some("<div><span>x</span></div>|"));
        assert_eq!(html("<div><p>a<|", '/').as_deref(), Some("<div><p>a</p>|"));
        assert_eq!(html("<div>\n  <br>\n  <img src=x>\n  <|", '/').as_deref(), Some("<div>\n  <br>\n  <img src=x>\n  </div>|"));
        assert_eq!(html("<ul><li>a</li><li>b</li><|", '/').as_deref(), Some("<ul><li>a</li><li>b</li></ul>|"));
        assert_eq!(html("<a><b></b><c/><|", '/').as_deref(), Some("<a><b></b><c/></a>|"));
        // Nothing open, in a comment, inside a script, before a `>`.
        assert_eq!(html("<|", '/'), None);
        assert_eq!(html("<div></div><|", '/'), None);
        assert_eq!(html("<div><!-- <|", '/'), None);
        assert_eq!(html("<script><|", '/'), None);
        assert_eq!(html("<div><|>", '/'), None);
        assert_eq!(html("<div>a|", '/'), None);
    }

    #[test]
    fn closing_tags_match_by_name_when_html_leaves_elements_open() {
        assert_eq!(html("<ul><li>a<li>b</ul><|", '/'), None);
        assert_eq!(html("<div><ul><li>a<li>b</ul><|", '/').as_deref(), Some("<div><ul><li>a<li>b</ul></div>|"));
        assert_eq!(html("<DIV><p>x</div><|", '/'), None);
        assert_eq!(typing("<A><b>x</B><|", '/', Flavor::Xml).as_deref(), Some("<A><b>x</B></b>|"));
    }

    #[test]
    fn components_skip_expressions_in_braces() {
        let vue = |t: &str, c| typing(t, c, Flavor::Component);
        assert_eq!(vue("<template><div :a=\"x > 1\" @click=\"() => y\"|", '>').as_deref(), Some("<template><div :a=\"x > 1\" @click=\"() => y\">|</div>"));
        assert_eq!(vue("<p>{{ a < b }}</p><span|", '>').as_deref(), Some("<p>{{ a < b }}</p><span>|</span>"));
        assert_eq!(vue("<p>{{ '<b' }}</p><span|", '>').as_deref(), Some("<p>{{ '<b' }}</p><span>|</span>"));
        assert_eq!(vue("<Counter {count} on:click={() => n++}|", '>').as_deref(), Some("<Counter {count} on:click={() => n++}>|</Counter>"));
        assert_eq!(
            vue("<script setup>\nconst a = 1 < 2\n</script>\n<template><b|", '>').as_deref(),
            Some("<script setup>\nconst a = 1 < 2\n</script>\n<template><b>|</b>")
        );
        assert_eq!(vue("{#if a < 1}<p>x</p>{/if}<div><|", '/').as_deref(), Some("{#if a < 1}<p>x</p>{/if}<div></div>|"));
        assert_eq!(vue("<input|", '>'), None);
    }

    #[test]
    fn jsx_elements_close_but_comparisons_and_generics_do_not() {
        assert_eq!(tsx("function A() {\n  return <div|", '>').as_deref(), Some("function A() {\n  return <div>|</div>"));
        assert_eq!(tsx("const a = (<Card title=\"x\"|", '>').as_deref(), Some("const a = (<Card title=\"x\">|</Card>"));
        assert_eq!(tsx("const a = cond && <b|", '>').as_deref(), Some("const a = cond && <b>|</b>"));
        assert_eq!(tsx("const a = <Foo.Bar x={1}|", '>').as_deref(), Some("const a = <Foo.Bar x={1}>|</Foo.Bar>"));
        assert_eq!(tsx("<ul>{items.map(i => <li key={i}|", '>').as_deref(), Some("<ul>{items.map(i => <li key={i}>|</li>"));
        assert_eq!(tsx("<a onClick={() => go()}|", '>').as_deref(), Some("<a onClick={() => go()}>|</a>"));
        assert_eq!(tsx("<a {...props}|", '>').as_deref(), Some("<a {...props}>|</a>"));
        // TypeScript.
        assert_eq!(tsx("const a: Array<string|", '>'), None);
        assert_eq!(tsx("const a = useState<Item[]|", '>'), None);
        assert_eq!(tsx("if (a <b|", '>'), None);
        assert_eq!(tsx("const ok = a < b && c <d|", '>'), None);
        assert_eq!(tsx("const id = <T,>(x: T) => x;\nconst f = <T|", '>'), None);
        assert_eq!(tsx("const id = <T extends object|", '>'), None);
        assert_eq!(tsx("const id = <T,|", '>'), None);
        assert_eq!(tsx("const a = x <y|", '>'), None);
        assert_eq!(tsx("type F = <T = any|", '>'), None);
    }

    #[test]
    fn jsx_ignores_markers_in_strings_comments_and_templates() {
        assert_eq!(tsx("// <div|", '>'), None);
        assert_eq!(tsx("/* <div */ const a = <p|", '>').as_deref(), Some("/* <div */ const a = <p>|</p>"));
        assert_eq!(tsx("const s = '<div|", '>'), None);
        assert_eq!(tsx("const s = \"a\" + <b|", '>').as_deref(), Some("const s = \"a\" + <b>|</b>"));
        assert_eq!(tsx("const s = `<div ${x} <b|", '>'), None);
        assert_eq!(tsx("const s = `a${<i></i>}`; const t = <u|", '>').as_deref(), Some("const s = `a${<i></i>}`; const t = <u>|</u>"));
        assert_eq!(tsx("const r = /\"<b/; const a = <p|", '>').as_deref(), Some("const r = /\"<b/; const a = <p>|</p>"));
        assert_eq!(tsx("<div title=\"<b|", '>'), None);
        assert_eq!(tsx("<div>{/* <b|", '>'), None);
        assert_eq!(tsx("<div>text <b|", '>').as_deref(), Some("<div>text <b>|</b>"));
        assert_eq!(tsx("<div>{a < b ? <i|", '>').as_deref(), Some("<div>{a < b ? <i>|</i>"));
    }

    #[test]
    fn jsx_fragments() {
        assert_eq!(tsx("const a = <|", '>').as_deref(), Some("const a = <>|</>"));
        assert_eq!(tsx("return (\n  <|\n)", '>').as_deref(), Some("return (\n  <>|</>\n)"));
        assert_eq!(tsx("<div>\n  <|", '>').as_deref(), Some("<div>\n  <>|</>"));
        assert_eq!(tsx("<><b>x</b><|", '/').as_deref(), Some("<><b>x</b></>|"));
        assert_eq!(tsx("const a = <>x</>;\nconst b = <i>y<|", '/').as_deref(), Some("const a = <>x</>;\nconst b = <i>y</i>|"));
        // Not an element: a comparison, a generic call, plain HTML.
        assert_eq!(tsx("const a = b <|", '>'), None);
        assert_eq!(tsx("f<|", '>'), None);
        assert_eq!(tsx("// <|", '>'), None);
        assert_eq!(tsx("const s = '<|", '>'), None);
        assert_eq!(html("<|", '>'), None);
    }

    #[test]
    fn jsx_closing_completion_stays_in_markup() {
        assert_eq!(tsx("<div>{cond && <b>x</b>}<|", '/').as_deref(), Some("<div>{cond && <b>x</b>}</div>|"));
        assert_eq!(tsx("<div>{items.map(i => <li>{i}</li>)}<|", '/').as_deref(), Some("<div>{items.map(i => <li>{i}</li>)}</div>|"));
        // `</` inside an expression is not a closing tag.
        assert_eq!(tsx("<div>{a <|", '/'), None);
        assert_eq!(tsx("<div>{[1].map(x => { return <|", '/'), None);
        assert_eq!(tsx("const a = 1 <|", '/'), None);
        assert_eq!(tsx("<div><|", '/').as_deref(), Some("<div></div>|"));
        assert_eq!(tsx("<div>\n  <p>ünïcode</p>\n  <|", '/').as_deref(), Some("<div>\n  <p>ünïcode</p>\n  </div>|"));
    }

    #[test]
    fn other_characters_and_out_of_range_cursors_complete_nothing() {
        assert_eq!(html("<div|", ' '), None);
        assert_eq!(html("<div|", 'a'), None);
        let chars: Vec<char> = "<div".chars().collect();
        assert_eq!(completion(&chars, 9, '>', Flavor::Html), None);
        assert_eq!(completion(&[], 0, '>', Flavor::Html), None);
        assert_eq!(completion(&[], 0, '/', Flavor::Html), None);
        let long: Vec<char> = "a".repeat(MAX_SCAN + 10).chars().collect();
        assert_eq!(completion(&long, MAX_SCAN + 5, '>', Flavor::Html), None);
    }

    /// Asserts that `run` over the text `build(8 * N)` takes about eight times as long as over `build(N)`, not sixty-four
    /// times. The two sizes take turns and each keeps its best time, so load on a busy machine (other tests running
    /// alongside) slows both alike instead of landing on one of them; the wide gap between linear and quadratic leaves
    /// room for what noise is left.
    fn assert_linear_time(build: impl Fn(usize) -> String, run: impl Fn(&[char])) {
        const SMALL: usize = 6_250;
        const FACTOR: u32 = 8;
        let small_text: Vec<char> = build(SMALL).chars().collect();
        let large_text: Vec<char> = build(SMALL * FACTOR as usize).chars().collect();
        let time = |chars: &[char]| {
            let started = std::time::Instant::now();
            run(chars);
            started.elapsed()
        };
        let (mut small, mut large) = (std::time::Duration::MAX, std::time::Duration::MAX);
        for _ in 0..7 {
            small = small.min(time(&small_text));
            large = large.min(time(&large_text));
        }
        // Linear is about 8×, quadratic about 64×; 24× still fails a quadratic scan.
        assert!(large < small * (3 * FACTOR), "{FACTOR}× the text took {:.1}× as long ({small:?} → {large:?})", large.as_secs_f64() / small.as_secs_f64());
    }

    #[test]
    fn a_long_document_is_scanned_in_linear_time() {
        assert_linear_time(
            |lines| "<div>\n".repeat(lines) + "<span",
            |chars| assert_eq!(completion(chars, chars.len(), '>', Flavor::Html).unwrap().after, "</span>"),
        );
    }

    #[test]
    fn many_cursors_in_deeply_nested_elements_are_completed_in_linear_time() {
        assert_linear_time(
            |lines| ("<div>\n".repeat(99) + "<i\n").repeat(lines / 100),
            |chars| {
                let cursors: Vec<usize> = (2..chars.len()).filter(|&k| chars[k - 2] == '<' && chars[k - 1] == 'i').collect();
                let done = completions(chars, &cursors, '>', Flavor::Html);
                assert!(done.iter().all(|c| c.as_ref().is_some_and(|c| c.after == "</i>")), "{done:?}");
            },
        );
    }

    #[test]
    fn closing_tags_inside_deeply_nested_elements_are_matched_in_linear_time() {
        assert_linear_time(
            |lines| "<div><b>x</b>\n".repeat(lines) + "<span",
            |chars| assert_eq!(completion(chars, chars.len(), '>', Flavor::Html).unwrap().after, "</span>"),
        );
    }

    #[test]
    fn closing_tags_that_close_nothing_are_skipped_in_linear_time() {
        assert_linear_time(
            |lines| "<div>\n".repeat(lines) + &"</span>\n".repeat(lines) + "<i></i>",
            |chars| assert_eq!(matching_tag(chars, chars.len() - 7, Flavor::Html), Some(chars.len() - 4)),
        );
    }

    #[test]
    fn one_pass_over_all_cursors_matches_scanning_for_each() {
        let samples: [(&str, Flavor); 6] = [
            (
                "<!DOCTYPE html>\n<html>\n<head><style>a > b {}</style></head>\n<body>\n<!-- <x> -->\n<ul class=\"a > b\">\n<li>şğü</li>\n<br>\n<p>\n</p>\n<script>if (a <b) { x = '</p>' }</script>\n<div>\n</ul>\n</body>\n</html>\n",
                Flavor::Html,
            ),
            ("<?xml version=\"1.0\"?>\n<a>\n<b x=\"1\">\n<![CDATA[ < > ]]>\n<c/>\n</b>\n</a>\n", Flavor::Xml),
            ("<template>\n<div :a=\"x > 1\">{{ a < b }}</div>\n<p>\n</p>\n</template>\n{#if a < 1}<i>x</i>{/if}\n", Flavor::Component),
            (
                "function A() {\n  const r = /<b/; const s = `a${<i></i>}`;\n  return <div>\n    {items.map(i => <li key={i}>{i}</li>)}\n    <>\n    </>\n  </div>;\n}\n",
                Flavor::Tsx,
            ),
            ("const a = <A b={1}>\r\n  <B />\r\n</A>;\r\nconst c = x < y;\r\n", Flavor::Jsx),
            (
                "const e = <A b={{x: {y: 1}}} c={() => { if (a) { return <i>{`${x}`}</i>; } }}>\n  <B>{[1].map(n => { return <p>{n}</p>; })}</B>\n</A>;\n",
                Flavor::Tsx,
            ),
        ];
        for (text, flavor) in samples {
            let chars: Vec<char> = text.chars().collect();
            let all: Vec<usize> = (0..=chars.len()).collect();
            for typed in ['>', '/'] {
                assert_eq!(completions(&chars, &all, typed, flavor), per_cursor(&chars, &all, typed, flavor), "{flavor:?} {typed}");
            }
        }
    }

    #[test]
    fn a_resumed_scan_matches_a_fresh_one_across_long_documents() {
        let mut text = String::new();
        for k in 0..3_000 {
            text.push_str(&format!("<div id=\"{k}\">\n  <!-- <x> -->\n  <p>ışık</p>\n"));
            if k % 7 == 0 {
                text.push_str("<script>var s = '<';</script>\n");
            }
        }
        let chars: Vec<char> = text.chars().collect();
        let cursors: Vec<usize> = chars.iter().enumerate().filter(|(_, c)| **c == '<').map(|(k, _)| k + 1).step_by(37).collect();
        assert!(cursors.len() > 100 && chars.len() > 100_000);
        for typed in ['>', '/'] {
            assert_eq!(completions(&chars, &cursors, typed, Flavor::Html), per_cursor(&chars, &cursors, typed, Flavor::Html), "{typed}");
        }
    }

    #[test]
    fn several_cursors_in_a_million_chars_stay_within_a_keystroke_budget() {
        let unit = "<div class=\"row\">\n  <span>x</span>\n</div>\n";
        let chunk = (MAX_SCAN - 100) / 8 / unit.len();
        let mut text = String::new();
        let mut cursors = Vec::new();
        for _ in 0..8 {
            text.push_str(&unit.repeat(chunk));
            text.push_str("<em");
            cursors.push(text.chars().count());
            text.push('\n');
        }
        let chars: Vec<char> = text.chars().collect();
        assert!(chars.len() > MAX_SCAN - 1_000 && chars.len() < MAX_SCAN);
        let started = std::time::Instant::now();
        let done = completions(&chars, &cursors, '>', Flavor::Html);
        let elapsed = started.elapsed();
        assert!(done.iter().all(|c| c.as_ref().is_some_and(|c| c.after == "</em>")), "{done:?}");
        assert!(elapsed < std::time::Duration::from_secs(2), "{elapsed:?}");
    }

    /// `text` holds `|` at the cursor; the answer is the text with `|` at the jump target.
    fn jump(text: &str, flavor: Flavor) -> Option<String> {
        let cursor = text.chars().position(|c| c == '|').expect("a cursor");
        let chars: Vec<char> = text.chars().filter(|&c| c != '|').collect();
        let target = matching_tag(&chars, cursor, flavor)?;
        let mut out = chars;
        out.insert(target, '|');
        Some(out.into_iter().collect())
    }

    fn html_jump(text: &str) -> Option<String> {
        jump(text, Flavor::Html)
    }

    #[test]
    fn an_opening_tag_jumps_to_its_closing_tag_and_back() {
        assert_eq!(html_jump("|<div>a</div>").as_deref(), Some("<div>a|</div>"));
        assert_eq!(html_jump("<div>a|</div>").as_deref(), Some("|<div>a</div>"));
        assert_eq!(html_jump("<d|iv class=\"a\">a</div>").as_deref(), Some("<div class=\"a\">a|</div>"));
        assert_eq!(html_jump("<div class=\"a\"|>a</div>").as_deref(), Some("<div class=\"a\">a|</div>"));
        assert_eq!(html_jump("<div>a</d|iv>").as_deref(), Some("|<div>a</div>"));
        assert_eq!(html_jump("<div>a</div>|").as_deref(), Some("|<div>a</div>"));
    }

    #[test]
    fn nested_tags_of_one_name_pair_up_by_depth() {
        assert_eq!(html_jump("|<a><a></a></a>").as_deref(), Some("<a><a></a>|</a>"));
        assert_eq!(html_jump("<a>|<a></a></a>").as_deref(), Some("<a><a>|</a></a>"));
        assert_eq!(html_jump("<a><a></a>|</a>").as_deref(), Some("|<a><a></a></a>"), "the tag that starts at the cursor is the one it is on");
        assert_eq!(html_jump("<ul><li><b>x</b></li></u|l>").as_deref(), Some("|<ul><li><b>x</b></li></ul>"));
    }

    #[test]
    fn a_jump_between_adjacent_tags_is_undone_by_the_next_jump() {
        let text = "|<div><p>x</p></div>";
        let there = html_jump(text).expect("a partner");
        assert_eq!(there, "<div><p>x</p>|</div>");
        assert_eq!(html_jump(&there).as_deref(), Some(text));
        assert_eq!(html_jump("|<p>x</p></div>").as_deref(), Some("<p>x|</p></div>"));
        assert_eq!(html_jump("<div><p>x</p>|</div>").as_deref(), Some("|<div><p>x</p></div>"));
        assert_eq!(html_jump("<ul><li><a></a>|</li></ul>").as_deref(), Some("<ul>|<li><a></a></li></ul>"));
    }

    #[test]
    fn an_empty_element_cycles_between_its_tags() {
        assert_eq!(html_jump("<b>|</b>").as_deref(), Some("|<b></b>"));
        assert_eq!(html_jump("|<b></b>").as_deref(), Some("<b>|</b>"));
        assert_eq!(html_jump("<b></b>|").as_deref(), Some("|<b></b>"));
    }

    #[test]
    fn self_closing_tags_next_to_a_pair_do_not_steal_the_cursor() {
        assert_eq!(html_jump("<div><br>|</div>").as_deref(), Some("|<div><br></div>"));
        assert_eq!(jump("<a><b/>|</a>", Flavor::Xml).as_deref(), Some("|<a><b/></a>"));
        assert_eq!(jump("|<a/><b></b>", Flavor::Xml), None);
        assert_eq!(jump("<a/>|<b></b>", Flavor::Xml).as_deref(), Some("<a/><b>|</b>"));
    }

    #[test]
    fn nested_adjacent_tags_of_one_name_stay_reversible() {
        let text = "|<a><a></a></a>";
        let there = html_jump(text).expect("a partner");
        assert_eq!(there, "<a><a></a>|</a>");
        assert_eq!(html_jump(&there).as_deref(), Some(text));
    }

    #[test]
    fn nothing_for_text_void_self_closing_unclosed_or_commented_tags() {
        assert_eq!(html_jump("<p>te|xt</p>"), None);
        assert_eq!(html_jump("|<br>"), None);
        assert_eq!(html_jump("<img src=\"a\"|>"), None);
        assert_eq!(jump("|<item/>", Flavor::Xml), None);
        assert_eq!(html_jump("<ul><l|i>one<li>two</ul>"), None, "an unclosed li has no closing tag");
        assert_eq!(html_jump("<!-- |<a></a> -->"), None);
        assert_eq!(html_jump("<a title=\"<b>|</b>\">x</a>").as_deref(), Some("<a title=\"<b></b>\">x|</a>"), "an attribute value is part of its tag");
        assert_eq!(html_jump("|"), None);
        assert_eq!(html_jump("<div>a|"), None);
    }

    #[test]
    fn a_comment_before_the_tags_changes_nothing() {
        assert_eq!(html_jump("<!-- </div> --><div>a|b</div>"), None);
        assert_eq!(html_jump("<!-- </div> -->|<div>a</div>").as_deref(), Some("<!-- </div> --><div>a|</div>"));
    }

    #[test]
    fn names_are_case_insensitive_in_html_only() {
        assert_eq!(html_jump("|<DIV>a</div>").as_deref(), Some("<DIV>a|</div>"));
        assert_eq!(jump("|<A>a</a>", Flavor::Xml), None);
        assert_eq!(jump("|<A>a</A>", Flavor::Xml).as_deref(), Some("<A>a|</A>"));
    }

    #[test]
    fn unicode_names_and_content_count_chars() {
        assert_eq!(html_jump("<p>çay ışık</p> |<çay>ğ</çay>").as_deref(), Some("<p>çay ışık</p> <çay>ğ|</çay>"));
        assert_eq!(html_jump("<p>çay ışık</p> <çay>ğ</çay|>").as_deref(), Some("<p>çay ışık</p> |<çay>ğ</çay>"));
    }

    #[test]
    fn crlf_line_breaks_are_ordinary_text() {
        assert_eq!(html_jump("|<div>\r\n  <p>x</p>\r\n</div>").as_deref(), Some("<div>\r\n  <p>x</p>\r\n|</div>"));
        assert_eq!(html_jump("<div>\r\n  <p\r\n  id=\"a\"|>x</p>\r\n</div>").as_deref(), Some("<div>\r\n  <p\r\n  id=\"a\">x|</p>\r\n</div>"));
    }

    #[test]
    fn script_and_style_bodies_are_skipped() {
        assert_eq!(html_jump("|<script>if (a < b) { x = '</div>'; }</script>").as_deref(), Some("<script>if (a < b) { x = '</div>'; }|</script>"));
        assert_eq!(html_jump("<div>|<style>a > b {}</style></div>").as_deref(), Some("<div><style>a > b {}|</style></div>"));
    }

    #[test]
    fn jsx_elements_fragments_and_expressions() {
        let tsx = |text: &str| jump(text, Flavor::Tsx);
        assert_eq!(tsx("const x = |<A><B/></A>;").as_deref(), Some("const x = <A><B/>|</A>;"));
        assert_eq!(tsx("const x = <A><B/></A|>;").as_deref(), Some("const x = |<A><B/></A>;"));
        assert_eq!(tsx("const x = |<><A/></>;").as_deref(), Some("const x = <><A/>|</>;"));
        assert_eq!(tsx("const x = <A>{n < 3 ? <B>y</B> : null}</A|>;").as_deref(), Some("const x = |<A>{n < 3 ? <B>y</B> : null}</A>;"));
        assert_eq!(tsx("const f = <T,>(a: T) => a; |<div></div>").as_deref(), Some("const f = <T,>(a: T) => a; <div>|</div>"));
        assert_eq!(tsx("let a = b |< c;"), None);
    }

    #[test]
    fn component_files_with_braces() {
        assert_eq!(jump("|<div>{a < b}</div>", Flavor::Component).as_deref(), Some("<div>{a < b}|</div>"));
        assert_eq!(jump("<ul>{#each xs as x}<li>{x}</li>{/each}</ul|>", Flavor::Component).as_deref(), Some("|<ul>{#each xs as x}<li>{x}</li>{/each}</ul>"));
    }

    #[test]
    fn a_cursor_past_the_text_finds_nothing() {
        let chars: Vec<char> = "<a></a>".chars().collect();
        assert_eq!(matching_tag(&chars, 99, Flavor::Html), None);
    }
}
