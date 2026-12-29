//! Syntax highlighting: tree-sitter, incremental. Only the visible byte range
//! is queried; language queries compile on first use (an unused language costs no memory).

#[cfg(test)]
test_home::isolate!();

use std::cell::RefCell;
use std::ops::{ControlFlow, Range};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use ropey::Rope;
use tree_sitter::{InputEdit, ParseOptions, Parser, Point, Query, QueryCursor, StreamingIterator, TextProvider, Tree};

pub mod structural;

#[cfg(test)]
mod incremental_tests;

/// Temadaki syntax rolleri.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Keyword,
    String,
    Number,
    Function,
    Type,
    Comment,
    Tag,
    Punct,
}

/// Capture name -> role, by prefix: "function.method" -> Function.
fn role_for_capture(name: &str) -> Option<Role> {
    // Markdown (nvim-treesitter names): heading, code, link.
    match name {
        "text.title" => return Some(Role::Keyword),
        "text.literal" => return Some(Role::String),
        "text.uri" => return Some(Role::Function),
        "text.reference" => return Some(Role::Type),
        _ => {}
    }
    let head = name.split('.').next().unwrap_or(name);
    Some(match head {
        "keyword" | "conditional" | "repeat" | "include" | "exception" | "storageclass" => Role::Keyword,
        "string" | "escape" | "char" | "character" => Role::String,
        "number" | "float" | "boolean" | "constant" => Role::Number,
        "function" | "method" => Role::Function,
        "type" | "constructor" => Role::Type,
        "comment" => Role::Comment,
        "tag" | "attribute" | "label" => Role::Tag,
        "punctuation" | "operator" | "delimiter" => Role::Punct,
        _ => return None,
    })
}

pub struct Language {
    pub name: &'static str,
    ts: tree_sitter::Language,
    query_src: &'static [&'static str],
    compiled: OnceLock<Option<(Query, Vec<Option<Role>>)>>,
}

impl Language {
    fn query(&self) -> Option<&(Query, Vec<Option<Role>>)> {
        self.compiled
            .get_or_init(|| {
                let src = self.query_src.concat();
                match Query::new(&self.ts, &src) {
                    Ok(q) => {
                        let roles = q.capture_names().iter().map(|n| role_for_capture(n)).collect();
                        Some((q, roles))
                    }
                    Err(e) => {
                        eprintln!("syntax: {} query failed to compile: {e}", self.name);
                        None
                    }
                }
            })
            .as_ref()
    }
}

// The `tree-sitter-dockerfile` crate also pulls in an old tree-sitter runtime (duplicate symbols), so
// the parser's C source lives under `grammars/dockerfile` (MIT, camdencheek) and is built by `build.rs`.
unsafe extern "C" {
    fn tree_sitter_dockerfile() -> *const ();
}
// SAFETY: `tree_sitter_dockerfile` is the generated parser entry point built by `build.rs`; it takes no
// arguments and returns a pointer to a static `TSLanguage`.
const DOCKERFILE: tree_sitter_language::LanguageFn = unsafe { tree_sitter_language::LanguageFn::from_raw(tree_sitter_dockerfile) };

macro_rules! lang {
    ($name:literal, $ts:expr, [$($q:expr),+]) => {{
        static L: OnceLock<Language> = OnceLock::new();
        L.get_or_init(|| Language { name: $name, ts: $ts.into(), query_src: &[$($q),+], compiled: OnceLock::new() })
    }};
}

/// Language from a file name. Unknown: `None` (plain text).
pub fn language_for_path(path: &str) -> Option<&'static Language> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    use tree_sitter_javascript as js;
    Some(match ext.as_str() {
        "rs" => lang!("Rust", tree_sitter_rust::LANGUAGE, [tree_sitter_rust::HIGHLIGHTS_QUERY]),
        "js" | "mjs" | "cjs" => lang!("JavaScript", js::LANGUAGE, [js::HIGHLIGHT_QUERY]),
        "jsx" => lang!("JavaScript JSX", js::LANGUAGE, [js::HIGHLIGHT_QUERY, js::JSX_HIGHLIGHT_QUERY]),
        // The TS query holds only TS-specific rules; it is combined with the JS query.
        "ts" | "mts" | "cts" => {
            lang!("TypeScript", tree_sitter_typescript::LANGUAGE_TYPESCRIPT, [tree_sitter_typescript::HIGHLIGHTS_QUERY, js::HIGHLIGHT_QUERY])
        }
        "tsx" => lang!(
            "TypeScript JSX",
            tree_sitter_typescript::LANGUAGE_TSX,
            [tree_sitter_typescript::HIGHLIGHTS_QUERY, js::JSX_HIGHLIGHT_QUERY, js::HIGHLIGHT_QUERY]
        ),
        "py" | "pyi" => lang!("Python", tree_sitter_python::LANGUAGE, [tree_sitter_python::HIGHLIGHTS_QUERY]),
        "go" => lang!("Go", tree_sitter_go::LANGUAGE, [tree_sitter_go::HIGHLIGHTS_QUERY]),
        "json" | "jsonc" => lang!("JSON", tree_sitter_json::LANGUAGE, [tree_sitter_json::HIGHLIGHTS_QUERY]),
        "sh" | "bash" | "zsh" => lang!("Shell", tree_sitter_bash::LANGUAGE, [tree_sitter_bash::HIGHLIGHT_QUERY]),
        "css" => lang!("CSS", tree_sitter_css::LANGUAGE, [tree_sitter_css::HIGHLIGHTS_QUERY]),
        "html" | "htm" => lang!("HTML", tree_sitter_html::LANGUAGE, [tree_sitter_html::HIGHLIGHTS_QUERY]),
        "toml" => lang!("TOML", tree_sitter_toml_ng::LANGUAGE, [tree_sitter_toml_ng::HIGHLIGHTS_QUERY]),
        "yaml" | "yml" => lang!("YAML", tree_sitter_yaml::LANGUAGE, [tree_sitter_yaml::HIGHLIGHTS_QUERY]),
        // The C++ query layers on top of C's (nvim-treesitter's `; inherits: c`).
        "c" | "h" => lang!("C", tree_sitter_c::LANGUAGE, [tree_sitter_c::HIGHLIGHT_QUERY]),
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "ipp" => {
            lang!("C++", tree_sitter_cpp::LANGUAGE, [tree_sitter_c::HIGHLIGHT_QUERY, tree_sitter_cpp::HIGHLIGHT_QUERY])
        }
        "java" => lang!("Java", tree_sitter_java::LANGUAGE, [tree_sitter_java::HIGHLIGHTS_QUERY]),
        "cs" => lang!("C#", tree_sitter_c_sharp::LANGUAGE, [tree_sitter_c_sharp::HIGHLIGHTS_QUERY]),
        "rb" | "rake" | "gemspec" => lang!("Ruby", tree_sitter_ruby::LANGUAGE, [tree_sitter_ruby::HIGHLIGHTS_QUERY]),
        "php" => lang!("PHP", tree_sitter_php::LANGUAGE_PHP, [tree_sitter_php::HIGHLIGHTS_QUERY]),
        "swift" => lang!("Swift", tree_sitter_swift::LANGUAGE, [tree_sitter_swift::HIGHLIGHTS_QUERY]),
        "kt" | "kts" => lang!("Kotlin", tree_sitter_kotlin_ng::LANGUAGE, [include_str!("../queries/kotlin.scm")]),
        "sql" => lang!("SQL", tree_sitter_sequel::LANGUAGE, [tree_sitter_sequel::HIGHLIGHTS_QUERY]),
        "lua" => lang!("Lua", tree_sitter_lua::LANGUAGE, [tree_sitter_lua::HIGHLIGHTS_QUERY]),
        "dockerfile" => lang!("Dockerfile", DOCKERFILE, [include_str!("../queries/dockerfile.scm")]),
        "mk" | "mak" => lang!("Makefile", tree_sitter_make::LANGUAGE, [tree_sitter_make::HIGHLIGHTS_QUERY]),
        // Block grammar: headings, code blocks, lists, quotes, link targets.
        "md" | "markdown" => lang!("Markdown", tree_sitter_md::LANGUAGE, [tree_sitter_md::HIGHLIGHT_QUERY_BLOCK]),
        _ => match name {
            ".bashrc" | ".zshrc" | ".profile" | ".bash_profile" => {
                lang!("Shell", tree_sitter_bash::LANGUAGE, [tree_sitter_bash::HIGHLIGHT_QUERY])
            }
            "Makefile" | "makefile" | "GNUmakefile" => {
                lang!("Makefile", tree_sitter_make::LANGUAGE, [tree_sitter_make::HIGHLIGHTS_QUERY])
            }
            "Rakefile" | "Gemfile" | "Podfile" => {
                lang!("Ruby", tree_sitter_ruby::LANGUAGE, [tree_sitter_ruby::HIGHLIGHTS_QUERY])
            }
            n if n == "Dockerfile" || n.starts_with("Dockerfile.") || n == "Containerfile" => {
                lang!("Dockerfile", DOCKERFILE, [include_str!("../queries/dockerfile.scm")])
            }
            "Cargo.lock" => lang!("TOML", tree_sitter_toml_ng::LANGUAGE, [tree_sitter_toml_ng::HIGHLIGHTS_QUERY]),
            _ => return None,
        },
    })
}

/// Feeds the rope to tree-sitter chunk by chunk, without copying.
struct RopeText<'a>(&'a Rope);

impl<'a> TextProvider<&'a [u8]> for RopeText<'a> {
    type I = Box<dyn Iterator<Item = &'a [u8]> + 'a>;
    fn text(&mut self, node: tree_sitter::Node) -> Self::I {
        let slice = self.0.byte_slice(node.byte_range());
        Box::new(slice.chunks().map(str::as_bytes))
    }
}

/// Route tree-sitter's C code to mimalloc. The system malloc doesn't return
/// freed small blocks to the OS, so the parser's temporary buffers (~7 MB on a
/// large file) would become permanent. Call once at startup, before the first
/// parse.
///
/// # Safety
/// No tree-sitter parser, tree or query may exist yet, and this must not run concurrently with
/// one being created: memory allocated by the old allocator would be freed by mimalloc.
pub unsafe fn use_mimalloc() {
    use libmimalloc_sys as mi;
    // SAFETY: the caller guarantees no tree-sitter object exists yet; all four
    // functions belong to the same allocator.
    unsafe {
        tree_sitter::set_allocator(Some(tree_sitter::Allocator { malloc: mi::mi_malloc, calloc: mi::mi_calloc, realloc: mi::mi_realloc, free: mi::mi_free }));
    }
}

/// All files share one parser so its internal buffers (megabytes on a large
/// file) are paid once, not per file. Measurement: examples/parser_vs_tree.rs
static PARSER: Mutex<Option<Parser>> = Mutex::new(None);
/// The parser for parses that run off the UI thread (`ParseJob`), so they never hold up `PARSER`.
static BACKGROUND_PARSER: Mutex<Option<Parser>> = Mutex::new(None);
/// Numbers `ParseJob`s, so an answer only lands in the tree that asked for it.
static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

pub struct Syntax {
    lang: &'static Language,
    /// `None`: dropped from memory for a background tab (`unload`).
    tree: Option<Tree>,
    /// While a `ParseJob` runs: its number, and the edits made since it started (applied to its tree when it is back).
    job: Option<(u64, Vec<Edit>)>,
    /// Byte ranges colored for display (`highlights_shown`) since the tree last changed: what a parse that lands is
    /// compared on, to tell whether the screen needs a new frame.
    shown: RefCell<Vec<Range<usize>>>,
}

/// More ranges than this (several views, or scrolling while the tree stays) are merged into one that covers them all.
const SHOWN_MAX: usize = 8;

/// A `ParseJob`'s tree replaced the old one (`Syntax::finish`).
pub struct Landed {
    /// Something shown since the tree last changed now has other colors: draw it again.
    pub repaint: bool,
    /// The edits made while the job ran, to reparse on top of its tree: run this one too (`ParseJob::run`).
    pub next: Option<ParseJob>,
}

/// A reparse that did not fit in the time it was given (`Syntax::reparse_within`): finish it off the UI thread with
/// `run`, then hand the result to `Syntax::finish`. Until then the tree is the old one, moved by the edits, so
/// highlighting and the rest keep working on it.
pub struct ParseJob {
    id: u64,
    lang: &'static Language,
    old: Tree,
    rope: Rope,
}

/// The tree a `ParseJob` built.
pub struct Parsed {
    id: u64,
    tree: Option<Tree>,
}

impl ParseJob {
    /// Parse to the end (any thread).
    pub fn run(self) -> Parsed {
        let ParseJob { id, lang, old, rope } = self;
        let mut guard = BACKGROUND_PARSER.lock().unwrap_or_else(|e| e.into_inner());
        let parser = guard.get_or_insert_with(Parser::new);
        let tree = parser.set_language(&lang.ts).ok().and_then(|_| parser.parse_with_options(&mut reader(&rope), Some(&old), None));
        Parsed { id, tree }
    }
}

/// Free a tree on a thread of its own. Freeing the tree of a large file whose parse recovered from an error across all
/// of it (one node per token under the root) takes about 3 ms, and a tree is replaced on the UI thread. Trees share
/// their nodes through atomic reference counts, so any thread may free one. Without that thread, the tree is freed here.
fn retire(tree: Tree) {
    static RETIRED: OnceLock<Option<mpsc::Sender<Tree>>> = OnceLock::new();
    let sender = RETIRED.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Tree>();
        std::thread::Builder::new().name("syntax-free".into()).spawn(move || rx.into_iter().for_each(drop)).ok().map(|_| tx)
    });
    if let Some(Err(mpsc::SendError(tree))) = sender.as_ref().map(|tx| tx.send(tree)) {
        drop(tree);
    }
}

/// The rope, read by tree-sitter chunk by chunk.
fn reader<'a>(rope: &'a Rope) -> impl FnMut(usize, Point) -> &'a [u8] + 'a {
    move |byte: usize, _: Point| -> &[u8] {
        if byte >= rope.len_bytes() {
            return &[];
        }
        let (chunk, start, _, _) = rope.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - start..]
    }
}

/// (line, byte within line)
pub type Pos = (usize, usize);

/// An edit, in the form tree-sitter expects.
#[derive(Debug, Clone, Copy)]
pub struct Edit {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start: Pos,
    pub old_end: Pos,
    pub new_end: Pos,
}

fn pt((row, column): Pos) -> Point {
    Point { row, column }
}

fn input_edit(e: &Edit) -> InputEdit {
    InputEdit {
        start_byte: e.start_byte,
        old_end_byte: e.old_end_byte,
        new_end_byte: e.new_end_byte,
        start_position: pt(e.start),
        old_end_position: pt(e.old_end),
        new_end_position: pt(e.new_end),
    }
}

impl Syntax {
    pub fn new(lang: &'static Language, rope: &Rope) -> Option<Self> {
        let mut s = Syntax { lang, tree: None, job: None, shown: RefCell::default() };
        s.reparse(rope);
        s.tree.is_some().then_some(s)
    }

    /// Drop the tree (tab went to the background). A tree takes ~30x the source size.
    pub fn unload(&mut self) {
        self.set_tree(None);
        self.job = None;
    }

    /// Every new tree goes through here: what was shown is no longer what the tree colors. The old tree is freed off
    /// the caller's thread (`retire`).
    fn set_tree(&mut self, tree: Option<Tree>) {
        if let Some(old) = std::mem::replace(&mut self.tree, tree) {
            retire(old);
        }
        self.shown.get_mut().clear();
    }

    pub fn is_loaded(&self) -> bool {
        self.tree.is_some()
    }

    /// Reparse from scratch if it was dropped.
    pub fn ensure_loaded(&mut self, rope: &Rope) {
        if self.tree.is_none() {
            self.reparse(rope);
        }
    }

    pub fn language_name(&self) -> &'static str {
        self.lang.name
    }

    pub fn edit(&mut self, e: &Edit) {
        if let Some((_, since)) = &mut self.job {
            since.push(*e);
        }
        if let Some(tree) = &mut self.tree {
            tree.edit(&input_edit(e));
        }
        self.shown.get_mut().clear();
    }

    /// Reparse using the previous tree (only the changed part is processed).
    pub fn reparse(&mut self, rope: &Rope) {
        self.job = None;
        let mut guard = PARSER.lock().unwrap_or_else(|e| e.into_inner());
        let parser = guard.get_or_insert_with(Parser::new);
        if parser.set_language(&self.lang.ts).is_err() {
            self.set_tree(None);
            return;
        }
        let tree = parser.parse_with_options(&mut reader(rope), self.tree.as_ref(), None);
        self.set_tree(tree);
    }

    /// `reparse`, but for at most `budget`. Mostly an edit reparses in a millisecond or two; one that unsettles the
    /// whole file (a stray word between items makes tree-sitter recover from the error across all of it) can take
    /// tens of milliseconds on a large file, and typing must not wait for that. Such a reparse is stopped and comes
    /// back as a `ParseJob` to run elsewhere; until it is done, edits go on moving the old tree and this returns `None`.
    pub fn reparse_within(&mut self, rope: &Rope, budget: Duration) -> Option<ParseJob> {
        if self.job.is_some() {
            return None;
        }
        let Some(old) = self.tree.as_ref() else {
            // Dropped (a background tab): a parse from scratch, as `reparse` does.
            self.reparse(rope);
            return None;
        };
        let mut guard = PARSER.lock().unwrap_or_else(|e| e.into_inner());
        let parser = guard.get_or_insert_with(Parser::new);
        if parser.set_language(&self.lang.ts).is_err() {
            drop(guard);
            self.set_tree(None);
            return None;
        }
        let start = Instant::now();
        let mut in_time = |_: &tree_sitter::ParseState| if start.elapsed() > budget { ControlFlow::Break(()) } else { ControlFlow::Continue(()) };
        let options = ParseOptions::new().progress_callback(&mut in_time);
        let tree = parser.parse_with_options(&mut reader(rope), Some(old), Some(options));
        if tree.is_none() {
            // Stopped: the parser would resume this parse next time; it is done from the start elsewhere instead.
            parser.reset();
        }
        drop(guard);
        match tree {
            Some(tree) => {
                self.set_tree(Some(tree));
                None
            }
            None => self.start_job(rope),
        }
    }

    /// Hand the reparse of the current tree to a `ParseJob`.
    fn start_job(&mut self, rope: &Rope) -> Option<ParseJob> {
        let old = self.tree.clone()?;
        let id = NEXT_JOB.fetch_add(1, Ordering::Relaxed);
        self.job = Some((id, Vec::new()));
        Some(ParseJob { id, lang: self.lang, old, rope: rope.clone() })
    }

    /// A `ParseJob` is back: its tree, moved by the edits made meanwhile, replaces the old one. Those edits are not
    /// reparsed here, on the caller's thread: they go to the next job (`Landed::next`), coalesced into one reparse.
    /// Only what the two trees parse differently (`Tree::changed_ranges`) is colored again, and only where something
    /// was shown: `Landed::repaint` says whether any of it now has other colors. An answer to a job this tree no longer
    /// waits for (the language changed, the tab went to the background) is dropped.
    pub fn finish(&mut self, parsed: Parsed, rope: &Rope) -> Option<Landed> {
        let since = match &self.job {
            Some((id, _)) if *id == parsed.id => self.job.take().map(|(_, since)| since).unwrap_or_default(),
            _ => return None,
        };
        let mut tree = parsed.tree?;
        for e in &since {
            tree.edit(&input_edit(e));
        }
        let shown = std::mem::take(self.shown.get_mut());
        let repaint = match &self.tree {
            Some(old) if !shown.is_empty() => {
                let changed: Vec<Range<usize>> = old.changed_ranges(&tree).map(|r| r.start_byte..r.end_byte).collect();
                shown.iter().any(|s| {
                    changed.iter().any(|c| {
                        let r = c.start.max(s.start)..c.end.min(s.end);
                        !r.is_empty()
                            && colors(&highlights_in(old, self.lang, rope, r.clone()), r.clone())
                                != colors(&highlights_in(&tree, self.lang, rope, r.clone()), r.clone())
                    })
                })
            }
            _ => false,
        };
        self.set_tree(Some(tree));
        if !repaint {
            // What was shown has the same colors with this tree.
            *self.shown.get_mut() = shown;
        }
        let next = if since.is_empty() { None } else { self.start_job(rope) };
        Some(Landed { repaint, next })
    }

    /// A parse is running off the UI thread.
    pub fn parsing(&self) -> bool {
        self.job.is_some()
    }

    /// Smallest node strictly containing the range (for expanding the selection, bytes).
    pub fn enclosing_node(&self, bytes: Range<usize>) -> Option<Range<usize>> {
        let tree = self.tree.as_ref()?;
        let mut node = tree.root_node().descendant_for_byte_range(bytes.start, bytes.end)?;
        loop {
            let r = node.byte_range();
            if r.start <= bytes.start && r.end >= bytes.end && r != bytes {
                return Some(r);
            }
            node = node.parent()?;
        }
    }

    /// Colored spans within the given byte range. For nested nodes the narrow one
    /// (e.g. an escape inside a string) overrides the wide one, so spans come back
    /// wide -> narrow and the caller can apply them in order.
    pub fn highlights(&self, rope: &Rope, range: Range<usize>) -> Vec<(Range<usize>, Role)> {
        match &self.tree {
            Some(tree) => highlights_in(tree, self.lang, rope, range),
            None => Vec::new(),
        }
    }

    /// `highlights`, for spans that are drawn: a parse that lands later is compared on this range (`finish`).
    pub fn highlights_shown(&self, rope: &Rope, range: Range<usize>) -> Vec<(Range<usize>, Role)> {
        if self.tree.is_some() {
            let mut shown = self.shown.borrow_mut();
            if !shown.iter().any(|r| r.start <= range.start && range.end <= r.end) {
                shown.push(range.clone());
                if shown.len() > SHOWN_MAX {
                    let all = shown.iter().fold(range.clone(), |a, r| a.start.min(r.start)..a.end.max(r.end));
                    *shown = vec![all];
                }
            }
        }
        self.highlights(rope, range)
    }

    /// Something was drawn since the tree last changed (`highlights_shown`).
    pub fn is_shown(&self) -> bool {
        !self.shown.borrow().is_empty()
    }
}

/// The role of each byte of `range`, run by run.
fn colors(spans: &[(Range<usize>, Role)], range: Range<usize>) -> Vec<(usize, Option<Role>)> {
    line_runs(range.start, range.end - range.start, spans)
}

/// `Syntax::highlights` on a given tree.
fn highlights_in(tree: &Tree, lang: &'static Language, rope: &Rope, range: Range<usize>) -> Vec<(Range<usize>, Role)> {
    let Some((query, roles)) = lang.query() else { return Vec::new() };
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(range.clone());
    let mut out: Vec<(Range<usize>, Role, usize)> = Vec::new();
    let mut captures = cursor.captures(query, tree.root_node(), RopeText(rope));
    while let Some((m, ix)) = captures.next() {
        let cap = m.captures()[*ix];
        if let Some(role) = roles[cap.index as usize] {
            let r = cap.node.byte_range();
            if r.end > range.start && r.start < range.end {
                out.push((r, role, m.pattern_index));
            }
        }
    }
    // Wide first; for an identical range the pattern that comes first in the query wins (it is put last).
    out.sort_by(|a, b| (b.0.end - b.0.start).cmp(&(a.0.end - a.0.start)).then(b.2.cmp(&a.2)));
    out.into_iter().map(|(r, role, _)| (r, role)).collect()
}

/// Color run for one line: `(byte length, role)` pieces covering the whole line.
/// `spans` must be ordered wide -> narrow (the output of `highlights`).
pub fn line_runs(line_start: usize, line_len: usize, spans: &[(Range<usize>, Role)]) -> Vec<(usize, Option<Role>)> {
    let mut roles: Vec<Option<Role>> = vec![None; line_len];
    let line_end = line_start + line_len;
    for (r, role) in spans {
        let a = r.start.max(line_start);
        let b = r.end.min(line_end);
        for slot in roles.iter_mut().take(b.saturating_sub(line_start)).skip(a.saturating_sub(line_start)) {
            *slot = Some(*role);
        }
    }
    let mut runs: Vec<(usize, Option<Role>)> = Vec::new();
    for role in roles {
        match runs.last_mut() {
            Some((len, last)) if *last == role => *len += 1,
            _ => runs.push((1, role)),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roles_of(path: &str, src: &str) -> Vec<(String, Role)> {
        let rope = Rope::from_str(src);
        let s = Syntax::new(language_for_path(path).unwrap(), &rope).unwrap();
        let mut spans = s.highlights(&rope, 0..rope.len_bytes());
        spans.sort_by_key(|(r, _)| r.start);
        spans.into_iter().map(|(r, role)| (src[r].to_string(), role)).collect()
    }

    /// Every arm of `language_for_path`, not a hand-kept list: the arms are read from this file's own source, so a language added later is
    /// compiled by this test without anyone remembering to add it. A query that fails to compile makes the language silently plain text.
    #[test]
    fn every_language_query_compiles() {
        let src = include_str!("lib.rs");
        let body = src.split("pub fn language_for_path").nth(1).and_then(|t| t.split("/// Feeds the rope").next()).expect("language_for_path");
        let (by_ext, by_name) = body.split_once("_ => match name {").expect("the file-name arms");
        // Left of `=>`, the quoted tokens of each arm: extensions in the first half, whole file names in the second.
        let tokens = |text: &str| -> Vec<String> {
            let mut out = Vec::new();
            for line in text.lines().filter(|l| l.contains("=>")) {
                let left = line.split("=>").next().unwrap_or("");
                out.extend(left.split('"').skip(1).step_by(2).map(str::to_string));
            }
            out
        };
        let mut paths: Vec<String> = tokens(by_ext).into_iter().map(|e| format!("a.{e}")).collect();
        // `starts_with("Dockerfile.")` is a prefix, not a name.
        paths.extend(tokens(by_name).into_iter().map(|n| if n.ends_with('.') { format!("{n}dev") } else { n }));
        assert!(paths.len() > 55, "only {} paths were derived from language_for_path; did its shape change?", paths.len());
        let mut names = std::collections::BTreeSet::new();
        for p in &paths {
            let l = language_for_path(p).unwrap_or_else(|| panic!("{p} is listed in language_for_path but resolves to no language"));
            assert!(l.query().is_some(), "the {} query ({p}) does not compile", l.name);
            names.insert(l.name);
        }
        // The derivation above must really reach the languages that ship their own query file.
        for must in ["Kotlin", "Dockerfile", "Markdown", "TypeScript JSX", "C++"] {
            assert!(names.contains(must), "{must} was not reached ({names:?})");
        }
        assert!(language_for_path("README").is_none());
    }

    /// A query that compiles but captures nothing the theme knows would still pass the test above and leave the file uncoloured.
    #[test]
    #[allow(clippy::type_complexity)]
    fn older_languages_color_comment_string_number() {
        let cases: &[(&str, &str, &[(&str, Role)])] = &[
            (
                "a.go",
                "package main\n// c\nfunc f() string { return \"x\" }\nvar n = 42\n",
                &[("// c", Role::Comment), ("func", Role::Keyword), ("\"x\"", Role::String), ("42", Role::Number)],
            ),
            ("a.json", "{\"a\": 1, \"b\": true}\n", &[("\"a\"", Role::String), ("1", Role::Number)]),
            ("a.sh", "# c\nif true; then echo \"x\"; fi\n", &[("# c", Role::Comment), ("if", Role::Keyword), ("\"x\"", Role::String)]),
            ("a.css", "/* c */\na { color: red; margin: 4px; }\n", &[("/* c */", Role::Comment), ("a", Role::Tag), ("4px", Role::Number)]),
            ("a.html", "<!-- c -->\n<p class=\"a\">x</p>\n", &[("<!-- c -->", Role::Comment), ("p", Role::Tag), ("a", Role::String)]),
            ("a.toml", "# c\na = \"x\"\nn = 1\n", &[("# c", Role::Comment), ("\"x\"", Role::String), ("1", Role::Number)]),
            ("a.yaml", "# c\na: \"x\"\nn: 1\n", &[("# c", Role::Comment), ("\"x\"", Role::String), ("1", Role::Number)]),
            ("a.py", "# c\ndef f():\n    return \"x\" + 1\n", &[("# c", Role::Comment), ("def", Role::Keyword), ("\"x\"", Role::String), ("1", Role::Number)]),
            (
                "a.js",
                "// c\nfunction f() { return \"x\" + 1 }\n",
                &[("// c", Role::Comment), ("function", Role::Keyword), ("\"x\"", Role::String), ("1", Role::Number)],
            ),
        ];
        for (path, src, want) in cases {
            let r = roles_of(path, src);
            for w in *want {
                assert!(r.iter().any(|(t, role)| t == w.0 && *role == w.1), "{path}: expected {w:?}\n{r:?}");
            }
        }
    }

    /// A small snippet per new language: a comment, a string and a keyword must all get colored.
    #[test]
    #[allow(clippy::type_complexity)]
    fn added_languages_highlight_comment_string_keyword() {
        let cases: &[(&str, &str, &[(&str, Role)])] = &[
            ("a.c", "// c\nint main() { return 0; } char *s = \"x\";\n", &[("// c", Role::Comment), ("return", Role::Keyword), ("\"x\"", Role::String)]),
            (
                "a.cpp",
                "// c\nclass A { public: int f() { return 1; } }; auto s = \"x\";\n",
                &[("// c", Role::Comment), ("class", Role::Keyword), ("\"x\"", Role::String)],
            ),
            (
                "A.java",
                "// c\nclass A { String s = \"x\"; int f() { return 1; } }\n",
                &[("// c", Role::Comment), ("class", Role::Keyword), ("\"x\"", Role::String)],
            ),
            (
                "a.cs",
                "// c\nclass A { string s = \"x\"; int F() { return 1; } }\n",
                &[("// c", Role::Comment), ("class", Role::Keyword), ("\"x\"", Role::String)],
            ),
            ("a.rb", "# c\ndef f\n  puts \"x\"\nend\n", &[("# c", Role::Comment), ("def", Role::Keyword), ("\"x\"", Role::String)]),
            ("a.php", "<?php\n// c\nfunction f() { return \"x\"; }\n", &[("// c", Role::Comment), ("function", Role::Keyword), ("\"x\"", Role::String)]),
            ("a.swift", "// c\nfunc f() -> String { return \"x\" }\n", &[("// c", Role::Comment), ("func", Role::Keyword), ("x", Role::String)]),
            ("a.kt", "// c\nfun f(): String { return \"x\" }\n", &[("// c", Role::Comment), ("fun", Role::Keyword), ("x", Role::String)]),
            ("a.sql", "-- c\nSELECT a FROM t WHERE b = 'x';\n", &[("-- c", Role::Comment), ("SELECT", Role::Keyword), ("'x'", Role::String)]),
            ("a.lua", "-- c\nlocal function f() return \"x\" end\n", &[("-- c", Role::Comment), ("function", Role::Keyword), ("\"x\"", Role::String)]),
            ("Dockerfile", "# c\nFROM alpine\nENV A=\"x\"\n", &[("# c", Role::Comment), ("FROM", Role::Keyword), ("\"x\"", Role::String)]),
            ("Makefile", "# c\nall: dep\n\techo \"x\"\nifeq ($(A),b)\nendif\n", &[("# c", Role::Comment), ("ifeq", Role::Keyword)]),
        ];
        for (path, src, want) in cases {
            let r = roles_of(path, src);
            for w in *want {
                assert!(r.iter().any(|(t, role)| t == w.0 && *role == w.1), "{path}: expected {w:?}\n{r:?}");
            }
        }
    }

    #[test]
    fn kotlin_highlights() {
        let src = r#"package app.demo

import kotlin.collections.List

/** Doc comment. */
@Serializable
data class User(val name: String, var age: Int = 3)

// line comment
interface Greeter { fun greet(user: User): String }

enum class Mode { FAST, SLOW }

fun main() {
    val user = User("Ada", 36)
    val note: String? = null
    val ok = true && user.age >= 18
    println("Hi ${user.name}!\n")
    val c = 'x'
    val f = listOf(1, 2).map { it * 2.5 }
    val kind = when (mode) {
        Mode.FAST -> "fast"
        else -> "slow"
    }
    if (user is User && ok) return
    outer@ for (i in 1..3) { break@outer }
}
"#;
        let r = roles_of("x.kt", src);
        let has = |t: &str, role: Role| r.iter().any(|(x, y)| x == t && *y == role);
        for (t, role) in [
            ("/** Doc comment. */", Role::Comment),
            ("// line comment", Role::Comment),
            ("package", Role::Keyword),
            ("import", Role::Keyword),
            ("data", Role::Keyword),
            ("class", Role::Keyword),
            ("interface", Role::Keyword),
            ("enum", Role::Keyword),
            ("val", Role::Keyword),
            ("fun", Role::Keyword),
            ("when", Role::Keyword),
            ("else", Role::Keyword),
            ("if", Role::Keyword),
            ("for", Role::Keyword),
            ("return", Role::Keyword),
            ("is", Role::Keyword),
            ("in", Role::Keyword),
            ("@Serializable", Role::Tag),
            ("outer@", Role::Tag),
            ("User", Role::Type),
            ("Greeter", Role::Type),
            ("String", Role::Type),
            ("FAST", Role::Number),
            ("main", Role::Function),
            ("greet", Role::Function),
            ("println", Role::Function),
            ("listOf", Role::Function),
            ("map", Role::Function),
            ("fast", Role::String),
            ("Hi ", Role::String),
            ("'x'", Role::String),
            ("\\n", Role::String),
            ("null", Role::Number),
            ("true", Role::Number),
            ("36", Role::Number),
            ("2.5", Role::Number),
            ("->", Role::Punct),
            ("&&", Role::Punct),
            ("${", Role::Punct),
        ] {
            assert!(has(t, role), "{t:?} should be {role:?}\n{r:?}");
        }
    }

    #[test]
    fn file_names_pick_the_language() {
        for (path, name) in [
            ("/p/Makefile", "Makefile"),
            ("/p/GNUmakefile", "Makefile"),
            ("/p/x.mk", "Makefile"),
            ("/p/Dockerfile", "Dockerfile"),
            ("/p/Dockerfile.prod", "Dockerfile"),
            ("/p/Containerfile", "Dockerfile"),
            ("/p/Gemfile", "Ruby"),
            ("/p/x.h", "C"),
            ("/p/x.hpp", "C++"),
            ("/p/x.kts", "Kotlin"),
        ] {
            assert_eq!(language_for_path(path).map(|l| l.name), Some(name), "{path}");
        }
    }

    #[test]
    fn markdown_headings_code_and_links() {
        let r = roles_of("x.md", "# Başlık\n\n- madde\n\n```rust\nfn x() {}\n```\n\n[ad](https://ornek.dev)\n");
        assert!(r.contains(&("Başlık".into(), Role::Keyword)), "{r:?}");
        assert!(r.iter().any(|(t, role)| t.contains("fn x()") && *role == Role::String), "{r:?}");
        assert!(r.contains(&("-".into(), Role::Punct)) || r.iter().any(|(t, role)| t.starts_with('-') && *role == Role::Punct), "{r:?}");
    }

    #[test]
    fn rust_highlights() {
        let r = roles_of("x.rs", "// not\nfn main() { let s = \"ğ\"; 42 }\n");
        assert!(r.contains(&("// not".into(), Role::Comment)), "{r:?}");
        assert!(r.contains(&("fn".into(), Role::Keyword)));
        assert!(r.contains(&("main".into(), Role::Function)));
        assert!(r.iter().any(|(t, role)| t.contains('ğ') && *role == Role::String));
        assert!(r.contains(&("42".into(), Role::Number)) || r.iter().any(|(t, _)| t == "42"));
    }

    #[test]
    fn typescript_gets_js_rules_too() {
        let r = roles_of("x.ts", "const x: number = 1; // c\n");
        assert!(r.contains(&("const".into(), Role::Keyword)), "{r:?}");
        assert!(r.contains(&("// c".into(), Role::Comment)));
    }

    #[test]
    fn incremental_edit_matches_full_parse() {
        let mut rope = Rope::from_str("fn a() {}\n");
        let mut s = Syntax::new(language_for_path("x.rs").unwrap(), &rope).unwrap();
        // "fn a() {}" → "fn ab() {}" : bayt 4'e "b"
        rope.insert(4, "b");
        s.edit(&Edit { start_byte: 4, old_end_byte: 4, new_end_byte: 5, start: (0, 4), old_end: (0, 4), new_end: (0, 5) });
        s.reparse(&rope);
        let spans = s.highlights(&rope, 0..rope.len_bytes());
        assert!(spans.iter().any(|(r, role)| rope.byte_slice(r.clone()) == "ab" && *role == Role::Function), "{spans:?}");
    }

    #[test]
    fn unload_and_reload() {
        let rope = Rope::from_str("fn a() {}\n");
        let mut s = Syntax::new(language_for_path("x.rs").unwrap(), &rope).unwrap();
        s.unload();
        assert!(!s.is_loaded());
        assert!(s.highlights(&rope, 0..rope.len_bytes()).is_empty(), "empty when dropped");
        s.ensure_loaded(&rope);
        assert!(!s.highlights(&rope, 0..rope.len_bytes()).is_empty());
    }

    #[test]
    fn shared_parser_switches_languages() {
        let a = Rope::from_str("fn a() {}\n");
        let b = Rope::from_str("def b():\n    pass\n");
        let sa = Syntax::new(language_for_path("x.rs").unwrap(), &a).unwrap();
        let sb = Syntax::new(language_for_path("x.py").unwrap(), &b).unwrap();
        assert!(sa.highlights(&a, 0..a.len_bytes()).iter().any(|(_, r)| *r == Role::Keyword));
        assert!(sb.highlights(&b, 0..b.len_bytes()).iter().any(|(_, r)| *r == Role::Keyword));
    }

    #[test]
    fn line_runs_cover_line_and_inner_wins() {
        // "a \"x\\n\" b": string 2..8, escape 4..6 (narrow, applied after)
        let spans = vec![(2..8, Role::String), (4..6, Role::Number)];
        let runs = line_runs(0, 10, &spans);
        assert_eq!(runs, vec![(2, None), (2, Some(Role::String)), (2, Some(Role::Number)), (2, Some(Role::String)), (2, None)]);
        assert_eq!(runs.iter().map(|r| r.0).sum::<usize>(), 10);
    }

    /// Insert `text` at byte `at` (ASCII on one line) into the rope and the tree.
    fn type_at(s: &mut Syntax, rope: &mut Rope, at: usize, text: &str) {
        let line = rope.byte_to_line(at);
        let col = at - rope.line_to_byte(line);
        rope.insert(rope.byte_to_char(at), text);
        s.edit(&Edit {
            start_byte: at,
            old_end_byte: at,
            new_end_byte: at + text.len(),
            start: (line, col),
            old_end: (line, col),
            new_end: (line, col + text.len()),
        });
    }

    /// 2000 Rust functions.
    fn big_rust() -> String {
        "/// Doc.\npub fn handler(req: &Request) -> Result<Response, Error> {\n    let id = req.param(\"id\")?;\n    Ok(Response::json(&id))\n}\n\n"
            .repeat(2000)
    }

    /// A reparse that does not fit its budget comes back as a job and leaves the moved old tree in place; the job's
    /// tree, with the edits made while it ran, ends where a full reparse would.
    #[test]
    fn a_reparse_over_budget_finishes_in_the_background() {
        let src = big_rust();
        let item = &src[..src.find("\n\n").unwrap() + 2];
        let lang = language_for_path("a.rs").unwrap();
        let mut rope = Rope::from_str(&src);
        let mut s = Syntax::new(lang, &rope).unwrap();
        // A small edit fits any sensible budget.
        type_at(&mut s, &mut rope, item.len() + 30, "x");
        assert!(s.reparse_within(&rope, Duration::from_secs(5)).is_none());
        assert!(!s.parsing());
        // Nothing fits no time at all: a job.
        type_at(&mut s, &mut rope, 0, "ab ab ");
        let job = s.reparse_within(&rope, Duration::ZERO).expect("over budget");
        assert!(s.parsing());
        assert!(s.is_loaded(), "the old tree stays for highlighting");
        // Typing goes on while the job runs: the edits move the old tree and wait for the job.
        type_at(&mut s, &mut rope, 6, "a");
        assert!(s.reparse_within(&rope, Duration::from_secs(5)).is_none());
        let parsed = std::thread::spawn(move || job.run()).join().unwrap();
        // The key typed meanwhile is reparsed by the next job, not on the thread that takes the answer.
        let next = s.finish(parsed, &rope).expect("its own job").next.expect("a job for the edit made meanwhile");
        assert!(s.parsing());
        assert!(s.finish(next.run(), &rope).expect("its own job").next.is_none());
        assert!(!s.parsing());
        let full = Syntax::new(lang, &rope).unwrap();
        assert_eq!(s.tree.as_ref().unwrap().root_node().to_sexp(), full.tree.as_ref().unwrap().root_node().to_sexp());
    }

    /// An answer for a tree that stopped waiting (unloaded, or a newer job) is dropped.
    #[test]
    fn a_stale_parse_is_dropped() {
        let lang = language_for_path("a.rs").unwrap();
        let mut rope = Rope::from_str(&big_rust());
        let mut s = Syntax::new(lang, &rope).unwrap();
        type_at(&mut s, &mut rope, 0, "x ");
        let job = s.reparse_within(&rope, Duration::ZERO).expect("over budget");
        s.unload();
        s.ensure_loaded(&rope);
        let before = s.tree.as_ref().unwrap().root_node().to_sexp();
        assert!(s.finish(job.run(), &rope).is_none());
        assert_eq!(s.tree.as_ref().unwrap().root_node().to_sexp(), before);
        assert!(!s.parsing());
    }
}
