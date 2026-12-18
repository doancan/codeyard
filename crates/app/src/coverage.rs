//! Test coverage from reports the project's own tools already wrote: LCOV (`SF` and `DA` records) and Go's coverprofile.
//! Only parsing and path mapping live here; finding, reading and watching the reports is `workbench_coverage.rs`.

use std::collections::BTreeMap;
use std::sync::Arc;

/// Larger reports are refused instead of read (a report is read whole, over SSH too). The host's own limit for a read, so
/// a report that grows after it was measured cannot be read past it either.
pub const MAX_REPORT_BYTES: u64 = proto::MAX_FILE;
/// `testing.coverageFiles` when it is not set: what cargo-llvm-cov, Jest, Vitest, c8 and `go test` write by default.
pub const DEFAULT_FILES: [&str; 3] = ["lcov.info", "coverage/lcov.info", "coverage.out"];
/// Lines past this one are ignored: a damaged report must not make one file take gigabytes.
const MAX_LINE: usize = 4_000_000;
/// Bitset words one report may allocate (16 MB) and touch while parsing: a damaged or hostile report of a few megabytes
/// can name millions of files or lines, so lines past these are ignored. Real reports use a small part of them.
const MAX_WORDS: usize = 2 << 20;
const MAX_WORK: usize = 64 << 20;

/// What is left of a report's `MAX_WORDS` and `MAX_WORK`.
struct Budget {
    words: usize,
    work: usize,
}

impl Budget {
    fn new() -> Self {
        Self { words: MAX_WORDS, work: MAX_WORK }
    }

    /// Takes what recording `lines` in `file` costs, or refuses when it is spent.
    fn take(&mut self, file: &FileCoverage, lines: &std::ops::RangeInclusive<usize>) -> bool {
        let words = (lines.end() / 64 + 1).saturating_sub(file.measured.0.len()) * 2;
        let work = (lines.end() / 64 - lines.start() / 64 + 1) * 2;
        if words > self.words || work > self.work {
            return false;
        }
        self.words -= words;
        self.work -= work;
        true
    }
}

/// A set of 0-based line numbers, one bit per line.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
struct LineSet(Vec<u64>);

impl LineSet {
    /// Adds the lines `lines` (inclusive), a word at a time.
    fn insert(&mut self, lines: &std::ops::RangeInclusive<usize>) {
        let (first, last) = (lines.start() / 64, lines.end() / 64);
        if self.0.len() <= last {
            self.0.resize(last + 1, 0);
        }
        for (word, bits) in self.0[first..=last].iter_mut().enumerate().map(|(i, bits)| (first + i, bits)) {
            let from = if word == first { lines.start() % 64 } else { 0 };
            let to = if word == last { lines.end() % 64 } else { 63 };
            *bits |= (u64::MAX >> (63 - (to - from))) << from;
        }
    }

    fn contains(&self, line: usize) -> bool {
        self.0.get(line / 64).is_some_and(|w| w & (1 << (line % 64)) != 0)
    }

    fn len(&self) -> usize {
        self.0.iter().map(|w| w.count_ones() as usize).sum()
    }

    fn shrink(&mut self) {
        self.0.shrink_to_fit();
    }

    fn union(&mut self, other: &LineSet) {
        if self.0.len() < other.0.len() {
            self.0.resize(other.0.len(), 0);
        }
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            *a |= b;
        }
    }
}

/// What the report says about one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineCoverage {
    Covered,
    Uncovered,
}

/// One file's lines: the ones the tool measured, and of those the ones a test ran. A line run by any block or record is
/// covered.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct FileCoverage {
    measured: LineSet,
    covered: LineSet,
}

impl FileCoverage {
    /// Records the 0-based `lines` as measured, and as covered when `hit`.
    fn record(&mut self, lines: std::ops::RangeInclusive<usize>, hit: bool, budget: &mut Budget) {
        if lines.is_empty() || *lines.end() > MAX_LINE || !budget.take(self, &lines) {
            return;
        }
        self.measured.insert(&lines);
        if hit {
            self.covered.insert(&lines);
        }
    }

    fn merge(&mut self, other: &FileCoverage) {
        self.measured.union(&other.measured);
        self.covered.union(&other.covered);
    }

    fn shrink(&mut self) {
        self.measured.shrink();
        self.covered.shrink();
    }

    /// `line` is 0-based; `None` for a line the tool did not measure (a comment, a blank line).
    pub fn line(&self, line: usize) -> Option<LineCoverage> {
        if self.covered.contains(line) {
            Some(LineCoverage::Covered)
        } else if self.measured.contains(line) {
            Some(LineCoverage::Uncovered)
        } else {
            None
        }
    }

    /// (covered lines, measured lines).
    pub fn counts(&self) -> (usize, usize) {
        (self.covered.len(), self.measured.len())
    }

    /// Whole percent of the measured lines that ran, rounded down (99.9 is not shown as 100).
    pub fn percent(&self) -> Option<u8> {
        let (covered, measured) = self.counts();
        Self::percent_of(covered, measured)
    }

    /// Whole percent of `measured` lines that `covered` ran, rounded down.
    fn percent_of(covered: usize, measured: usize) -> Option<u8> {
        (measured > 0).then(|| (covered * 100 / measured) as u8)
    }

    #[cfg(test)]
    pub fn heap_bytes(&self) -> usize {
        (self.measured.0.capacity() + self.covered.0.capacity()) * std::mem::size_of::<u64>()
    }
}

/// Coverage by path relative to the folder.
pub type Coverage = BTreeMap<String, FileCoverage>;

/// Adds one file's lines from another report (a line run in either is covered).
pub fn merge(into: &mut Coverage, rel: String, lines: FileCoverage) {
    match into.entry(rel) {
        std::collections::btree_map::Entry::Vacant(v) => {
            v.insert(lines);
        }
        std::collections::btree_map::Entry::Occupied(mut o) => o.get_mut().merge(&lines),
    }
}

/// The percentage over `files`.
pub fn total<'a>(files: impl IntoIterator<Item = &'a FileCoverage>) -> Option<u8> {
    let (covered, measured) = files.into_iter().map(FileCoverage::counts).fold((0, 0), |(c, m), (fc, fm)| (c + fc, m + fm));
    FileCoverage::percent_of(covered, measured)
}

/// A file changed after the report was written: its lines may have moved, so the marks are shown dimmed.
pub fn is_stale(report_mtime_ms: i64, file_mtime_ms: i64) -> bool {
    file_mtime_ms > report_mtime_ms
}

/// A report's text: Go's coverprofile (it starts with `mode:`) or LCOV. Paths are made relative to `root`; files outside it
/// are left out. `go_module` is the `module` line of the folder's `go.mod`, which Go's import paths start with.
pub fn parse(text: &str, root: &str, go_module: Option<&str>) -> Coverage {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty());
    if first.is_some_and(|l| l.starts_with("mode:")) { parse_go(text, root, go_module) } else { parse_lcov(text, root) }
}

fn parse_lcov(text: &str, root: &str) -> Coverage {
    let mut out = Coverage::new();
    let mut budget = Budget::new();
    let mut current: Option<(String, FileCoverage)> = None;
    for line in text.lines().map(|l| l.trim_end_matches('\r')) {
        if let Some(path) = line.strip_prefix("SF:") {
            finish(&mut out, current.take());
            current = relative_to(root, path.trim()).map(|rel| (rel, FileCoverage::default()));
        } else if line == "end_of_record" {
            finish(&mut out, current.take());
        } else if let (Some(da), Some((_, file))) = (line.strip_prefix("DA:"), current.as_mut()) {
            // `DA:<line>,<count>[,<checksum>]`, lines from 1.
            let mut parts = da.split(',');
            let line = parts.next().and_then(|n| n.trim().parse::<usize>().ok()).filter(|n| *n > 0);
            let count = parts.next().and_then(|n| n.trim().parse::<u64>().ok());
            if let (Some(line), Some(count)) = (line, count) {
                file.record(line - 1..=line - 1, count > 0, &mut budget);
            }
        }
    }
    finish(&mut out, current);
    out.values_mut().for_each(FileCoverage::shrink);
    out
}

fn finish(out: &mut Coverage, record: Option<(String, FileCoverage)>) {
    if let Some((rel, file)) = record.filter(|(_, f)| f.counts().1 > 0) {
        out.entry(rel).or_default().merge(&file);
    }
}

/// `path/file.go:<line>.<col>,<line>.<col> <statements> <count>`; merged profiles repeat the `mode:` line.
fn parse_go(text: &str, root: &str, module: Option<&str>) -> Coverage {
    let mut out = Coverage::new();
    let mut budget = Budget::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("mode:") {
            continue;
        }
        let Some(block) = go_block(line) else { continue };
        let Some(rel) = go_path(block.path, root, module) else { continue };
        out.entry(rel).or_default().record(block.lines, block.hit, &mut budget);
    }
    out.retain(|_, f| f.counts().1 > 0);
    out.values_mut().for_each(FileCoverage::shrink);
    out
}

struct GoBlock<'a> {
    path: &'a str,
    /// 0-based lines.
    lines: std::ops::RangeInclusive<usize>,
    hit: bool,
}

fn go_block(line: &str) -> Option<GoBlock<'_>> {
    let mut words = line.rsplitn(3, ' ');
    let count: u64 = words.next()?.parse().ok()?;
    let _statements: u64 = words.next()?.parse().ok()?;
    let (path, range) = words.next()?.rsplit_once(':')?;
    let (start, end) = range.split_once(',')?;
    let position = |p: &str| -> Option<(usize, usize)> {
        let (line, col) = p.split_once('.')?;
        Some((line.parse().ok()?, col.parse().ok()?))
    };
    let ((start_line, _), (end_line, end_col)) = (position(start)?, position(end)?);
    if start_line == 0 || end_line < start_line || end_line > MAX_LINE {
        return None;
    }
    // A block that ends in column 1 of a later line stops before that line (the line of a closing brace).
    let last = if end_col <= 1 && end_line > start_line { end_line - 1 } else { end_line };
    Some(GoBlock { path, lines: start_line - 1..=last - 1, hit: count > 0 })
}

/// Go writes a file by its import path (`<module>/<package dir>/<file>`), an absolute path, or `_/<absolute path>` outside
/// a module. Without a module the path is taken as relative to the folder.
fn go_path(path: &str, root: &str, module: Option<&str>) -> Option<String> {
    if let Some(abs) = path.strip_prefix("_/") {
        return relative_to(root, &format!("/{abs}"));
    }
    if crate::ui::is_absolute_path(path) {
        return relative_to(root, path);
    }
    match module {
        Some(m) => relative_to(root, path.strip_prefix(m)?.strip_prefix('/')?),
        None => relative_to(root, path),
    }
}

/// The module path of a `go.mod`.
pub fn go_module(go_mod: &str) -> Option<&str> {
    go_mod.lines().find_map(|l| {
        let rest = l.trim().strip_prefix("module")?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let name = rest.split("//").next()?.trim().trim_matches('"');
        (!name.is_empty()).then_some(name)
    })
}

/// `path` relative to `root`, with `/` separators, `.` and `..` resolved. `None` outside the folder or for the folder itself.
pub fn relative_to(root: &str, path: &str) -> Option<String> {
    let path = path.trim().replace('\\', "/");
    let inner = if crate::ui::is_absolute_path(&path) {
        let root = root.replace('\\', "/");
        let root = root.trim_end_matches('/');
        if root.is_empty() { path.strip_prefix('/')?.to_string() } else { strip_root(&path, root)?.strip_prefix('/')?.to_string() }
    } else {
        path
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in inner.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// `path` without the leading `root`: a Windows root (a drive or share) matches whatever the case, Windows paths being
/// case-insensitive, a Unix root exactly.
fn strip_root<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    if !crate::ui::windows_path(root) {
        return path.strip_prefix(root);
    }
    let head = path.get(..root.len())?;
    (head.to_lowercase() == root.to_lowercase()).then(|| &path[root.len()..])
}

/// One entry of `testing.coverageFiles`, relative to the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pattern {
    /// A plain path: looked up directly (it may not exist yet; it is watched all the same).
    File(String),
    /// A glob (`*`, `?`, `**`): the folder `base` (relative, empty for the folder itself) is read and its files matched.
    Glob { base: String, glob: String },
}

impl Pattern {
    /// `None` for an empty entry or one that leaves the folder: reports are read inside it only.
    pub fn parse(entry: &str) -> Option<Pattern> {
        let entry = entry.trim();
        if crate::ui::is_absolute_path(entry) || entry.contains('\\') {
            return None;
        }
        let parts: Vec<&str> = entry.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
        if parts.is_empty() || parts.contains(&"..") {
            return None;
        }
        let path = parts.join("/");
        let Some(first_glob) = parts.iter().position(|p| p.contains(['*', '?'])) else { return Some(Pattern::File(path)) };
        Some(Pattern::Glob { base: parts[..first_glob].join("/"), glob: path })
    }

    pub fn matches(&self, rel: &str) -> bool {
        match self {
            Pattern::File(path) => path == rel,
            Pattern::Glob { glob, .. } => crate::globs::path_matches(glob, rel),
        }
    }
}

/// What an editor shows for its file: the lines, and whether the report is older than the file.
#[derive(Clone, Debug)]
pub struct Shown {
    pub lines: Arc<FileCoverage>,
    pub stale: bool,
}

/// The gutter colour of a mark. Neither is the red/green pair, and the shapes differ too (a thin solid bar for covered, a
/// wider hollow box for not covered), so the marks read the same without colour vision. `info` is left to git's strip.
pub fn mark_color(p: &theme::Palette, mark: LineCoverage) -> u32 {
    match mark {
        LineCoverage::Covered => p.text_muted,
        LineCoverage::Uncovered => p.warning,
    }
}

#[cfg(test)]
#[path = "coverage_tests.rs"]
mod tests;
