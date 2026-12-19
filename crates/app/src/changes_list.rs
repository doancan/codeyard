//! What the page of all changes lists: the changed files of both sections, each file's diff as a `DiffModel` (the same
//! blocks the single-file diff cuts, so a staged block is the one shown) or the reason it shows its header only, and the
//! flat list of lines one `uniform_list` scrolls. Reading the texts goes through the `Host`, so the page works the same
//! over SSH; everything else is pure.

use std::collections::BTreeSet;

use host::Host;

use crate::diff::colors::{self, Runs};
use crate::diff::fold::Item;
use crate::diff::guard::Unsupported;
use crate::diff::model::DiffModel;
use crate::diff::whitespace::Whitespace;
use crate::git::{Mark, Status};
use crate::i18n::{t, tf};

/// The page reads the texts of at most this many files ...
pub(crate) const MAX_FILES: usize = 300;
/// ... and at most this many bytes of text in all. Past either, a file shows its header and opens its own diff.
pub(crate) const MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    /// HEAD ↔ index: blocks are unstaged.
    Staged,
    /// Index ↔ working tree: blocks are staged.
    Changes,
}

impl Section {
    pub(crate) fn staged(self) -> bool {
        self == Section::Staged
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Section::Staged => t("Staged Changes"),
            Section::Changes => t("Changes"),
        }
    }
}

/// Why a file shows its header only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skip {
    Binary,
    Image,
    TooLarge,
    NotUtf8,
    Conflict,
    /// A staged rename: its blocks cannot be unstaged one by one (lines do not move between two paths).
    Renamed,
    /// A deleted file is staged or unstaged as a whole.
    Deleted,
    /// Only line endings, a byte order mark or the file mode changed.
    NoLineChanges,
    /// Past the page's limits.
    OverCap,
    /// The working file exists but could not be read (permission, I/O): why, short.
    Unreadable(String),
}

impl Skip {
    pub(crate) fn reason(&self) -> String {
        let fixed = match self {
            Skip::Binary => t("Binary file"),
            Skip::Image => t("Image file"),
            Skip::TooLarge => t("Too large to show here"),
            Skip::NotUtf8 => t("Not valid UTF-8"),
            Skip::Conflict => t("Conflict: resolve it in its own diff"),
            Skip::Renamed => t("Renamed: unstage it as a whole"),
            Skip::Deleted => t("Deleted"),
            Skip::NoLineChanges => t("No line changes (line endings or file mode)"),
            Skip::OverCap => t("Not loaded"),
            Skip::Unreadable(why) => return tf("Cannot read: {0}", &[why]),
        };
        fixed.to_string()
    }
}

/// A changed file as Source Control lists it, in one section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub section: Section,
    pub path: String,
    /// The path in HEAD of a staged rename.
    pub orig: Option<String>,
    pub mark: Mark,
}

/// The files of both sections in page order: staged first, each section by path.
pub(crate) fn listed(status: &Status) -> Vec<Listed> {
    let mut out: Vec<Listed> = status
        .changes
        .iter()
        .flat_map(|c| {
            let staged = c.staged.map(|mark| Listed { section: Section::Staged, path: c.path.clone(), orig: c.orig.clone(), mark });
            let changes = c.unstaged.map(|mark| Listed { section: Section::Changes, path: c.path.clone(), orig: None, mark });
            staged.into_iter().chain(changes)
        })
        .collect();
    out.sort_by(|a, b| (a.section, &a.path).cmp(&(b.section, &b.path)));
    out
}

/// A file's lined-up texts and their syntax colors (empty until `apply_syntax` brings them: coloring every file takes
/// longer than reading them, so the page shows first).
pub struct TextDiff {
    pub(crate) model: DiffModel,
    pub(crate) syn: (Vec<Runs>, Vec<Runs>),
}

pub enum Body {
    Text(Box<TextDiff>),
    Skipped(Skip),
}

/// One file of one section on the page.
pub struct FileDiff {
    pub section: Section,
    pub path: String,
    pub mark: Mark,
    pub body: Body,
    /// The reader folded the file to its header.
    pub collapsed: bool,
    /// Folds of unchanged lines the reader opened (by first row).
    pub expanded: BTreeSet<usize>,
}

impl FileDiff {
    pub(crate) fn new(section: Section, path: String, mark: Mark, body: Body) -> Self {
        let mut file = FileDiff { section, path, mark, body, collapsed: false, expanded: BTreeSet::new() };
        file.lay_out();
        file
    }

    /// The inline list with unchanged runs folded, except the folds the reader opened.
    pub(crate) fn lay_out(&mut self) {
        if let Body::Text(text) = &mut self.body {
            text.model.fold_items(true, true, &mut self.expanded);
        }
    }

    pub(crate) fn text(&self) -> Option<&TextDiff> {
        match &self.body {
            Body::Text(text) => Some(text),
            Body::Skipped(_) => None,
        }
    }

    pub(crate) fn skip(&self) -> Option<&Skip> {
        match &self.body {
            Body::Skipped(skip) => Some(skip),
            Body::Text(_) => None,
        }
    }
}

/// Why a file is not read at all, from its status.
fn skip_unread(file: &Listed) -> Option<Skip> {
    match file.mark {
        Mark::Conflict => return Some(Skip::Conflict),
        Mark::Deleted => return Some(Skip::Deleted),
        _ => {}
    }
    if file.section.staged() && file.orig.as_ref().is_some_and(|orig| *orig != file.path) {
        return Some(Skip::Renamed);
    }
    crate::large::image_format(&file.path).filter(|f| *f != gpui::ImageFormat::Svg).map(|_| Skip::Image)
}

/// The body of a file whose two texts were read (`None`: the side does not have the file).
pub(crate) fn body_of(old: Option<&str>, new: Option<&str>) -> Body {
    let (old, new) = (old.unwrap_or(""), new.unwrap_or(""));
    let model = DiffModel::build(old, new, Whitespace::Exact);
    let skip = match model.unsupported {
        Some(Unsupported::Binary) => Some(Skip::Binary),
        Some(Unsupported::TooLarge(_)) => Some(Skip::TooLarge),
        None if model.invalid_bytes => Some(Skip::NotUtf8),
        None if model.blocks.is_empty() => Some(Skip::NoLineChanges),
        None => None,
    };
    if let Some(skip) = skip {
        return Body::Skipped(skip);
    }
    Body::Text(Box::new(TextDiff { model, syn: Default::default() }))
}

/// The syntax colors of one shown file, to work out on a worker.
pub(crate) struct SyntaxJob {
    section: Section,
    path: String,
    old: String,
    new: String,
}

/// A job's colors, with the texts they were worked out for.
pub(crate) struct Colored {
    job: SyntaxJob,
    syn: (Vec<Runs>, Vec<Runs>),
}

impl SyntaxJob {
    pub(crate) fn run(self) -> Colored {
        let syn = (colors::highlight(&self.path, &self.old).unwrap_or_default(), colors::highlight(&self.path, &self.new).unwrap_or_default());
        Colored { job: self, syn }
    }
}

/// A job for every file that shows its lines, in page order.
pub(crate) fn syntax_jobs(files: &[FileDiff]) -> Vec<SyntaxJob> {
    files
        .iter()
        .filter_map(|f| {
            let text = f.text()?;
            Some(SyntaxJob { section: f.section, path: f.path.clone(), old: text.model.old_text.clone(), new: text.model.new_text.clone() })
        })
        .collect()
}

/// Put the colors on their files. A file read again since its job was made (a stage) keeps what it has.
pub(crate) fn apply_syntax(files: &mut [FileDiff], done: Vec<Colored>) {
    for Colored { job, syn } in done {
        let Ok(i) = files.binary_search_by(|f| (f.section, f.path.as_str()).cmp(&(job.section, job.path.as_str()))) else {
            continue;
        };
        if let Body::Text(text) = &mut files[i].body
            && text.model.old_text == job.old
            && text.model.new_text == job.new
        {
            text.syn = syn;
        }
    }
}

/// What is left of the page's limits. Once a file does not fit, no later file is read either, so the files that are
/// not loaded are the last ones of the page.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Budget {
    files: usize,
    bytes: usize,
    full: bool,
}

impl Budget {
    pub(crate) fn new(files: usize, bytes: usize) -> Self {
        Budget { files, bytes, full: false }
    }

    pub(crate) fn is_full(&self) -> bool {
        self.full
    }

    /// Room for one more file of `bytes`: taken if there is.
    pub(crate) fn take(&mut self, bytes: usize) -> bool {
        if self.full || self.files == 0 || bytes > self.bytes {
            self.full = true;
            return false;
        }
        self.files -= 1;
        self.bytes -= bytes;
        true
    }
}

/// Read every listed file within `budget`. Runs on a worker.
pub(crate) fn load(host: &dyn Host, root: &str, files: Vec<Listed>, mut budget: Budget) -> Vec<FileDiff> {
    files
        .into_iter()
        .map(|file| {
            let body = match skip_unread(&file) {
                Some(skip) => Body::Skipped(skip),
                None if budget.is_full() => Body::Skipped(Skip::OverCap),
                None => {
                    let orig = file.orig.as_deref().unwrap_or(&file.path);
                    match super::read::read_texts(host, root, &file.path, orig, file.section.staged()) {
                        Err(skip) => Body::Skipped(skip),
                        Ok((old, new)) => {
                            let size = old.as_ref().map_or(0, String::len) + new.as_ref().map_or(0, String::len);
                            if budget.take(size) { body_of(old.as_deref(), new.as_deref()) } else { Body::Skipped(Skip::OverCap) }
                        }
                    }
                }
            };
            FileDiff::new(file.section, file.path, file.mark, body)
        })
        .collect()
}

/// A file read again in both sections after a stage: its mark and body there, or `None` when that section no longer
/// has a line change in it. Git says first which sections list the file (when it can), so a side that is too large or
/// cannot be read does not make up a change. Runs on a worker.
pub(crate) fn reload(host: &dyn Host, root: &str, path: &str) -> Vec<(Section, Option<(Mark, Body)>)> {
    let change = crate::git::path_status(host, root, path).ok();
    let listed = change.as_ref().map(|change| change.as_ref().map_or((false, false), |c| (c.staged.is_some(), c.unstaged.is_some())));
    let staged_rename = change.flatten().filter(|c| c.orig.as_deref().is_some_and(|orig| orig != path)).and_then(|c| c.staged);
    [Section::Staged, Section::Changes]
        .into_iter()
        .map(|section| {
            if let Some((staged, unstaged)) = listed
                && !if section.staged() { staged } else { unstaged }
            {
                return (section, None);
            }
            // A staged rename shows its header only, as `load` shows it: its HEAD side is another path.
            if let (Section::Staged, Some(mark)) = (section, staged_rename) {
                return (section, Some((mark, Body::Skipped(Skip::Renamed))));
            }
            let (old, new) = match super::read::read_texts(host, root, path, path, section.staged()) {
                Ok(texts) => texts,
                // A file that is there but cannot be read is still a change, whatever its text is.
                Err(skip) => return (section, Some((Mark::Modified, Body::Skipped(skip)))),
            };
            if old == new {
                return (section, None);
            }
            // Gone from the newer side: a deletion shows its header only, as `load` shows it.
            if new.is_none() {
                return (section, Some((Mark::Deleted, Body::Skipped(Skip::Deleted))));
            }
            let mark = match (section, &old) {
                (_, Some(_)) => Mark::Modified,
                (Section::Staged, None) => Mark::Added,
                (Section::Changes, None) => Mark::Untracked,
            };
            let mut body = body_of(old.as_deref(), new.as_deref());
            if let Body::Text(text) = &mut body {
                text.syn =
                    (colors::highlight(path, &text.model.old_text).unwrap_or_default(), colors::highlight(path, &text.model.new_text).unwrap_or_default());
            }
            (section, Some((mark, body)))
        })
        .collect()
}

/// One line of the page's list. Every line has the same height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// Neither section has a change.
    Empty,
    /// A section's title and how many files it has.
    Section(Section, usize),
    /// A file's header.
    File(usize),
    /// Inline row `ix` of a file, and the block (index into its `blocks`) it belongs to.
    Row { file: usize, ix: usize, block: Option<usize> },
    /// Unchanged side-by-side rows of a file, folded.
    Fold { file: usize, start: usize, len: usize },
    /// How many files of the section were not loaded (they follow).
    More(usize),
    /// Room after a file's rows.
    Gap,
}

/// A changed block F7 visits: its file, its index in the file's blocks, its first line and its file's header line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub file: usize,
    pub block: usize,
    pub line: usize,
    pub header: usize,
}

#[derive(Debug, Default)]
pub struct Flat {
    pub lines: Vec<Line>,
    /// The blocks of the files that are open, in page order.
    pub targets: Vec<Target>,
}

/// The page as one list: each section's title and files, an open file's rows and folds, and the note before the files
/// that were not loaded.
pub(crate) fn flatten(files: &[FileDiff]) -> Flat {
    let mut flat = Flat::default();
    if files.is_empty() {
        flat.lines.push(Line::Empty);
        return flat;
    }
    let mut at = 0;
    while at < files.len() {
        let section = files[at].section;
        let end = files[at..].iter().position(|f| f.section != section).map_or(files.len(), |n| at + n);
        flat.lines.push(Line::Section(section, end - at));
        let over = files[at..end].iter().filter(|f| matches!(f.skip(), Some(Skip::OverCap))).count();
        let mut noted = false;
        for (ix, file) in files.iter().enumerate().take(end).skip(at) {
            if !noted && matches!(file.skip(), Some(Skip::OverCap)) {
                flat.lines.push(Line::More(over));
                noted = true;
            }
            push_file(&mut flat, ix, file);
        }
        at = end;
    }
    flat
}

fn push_file(flat: &mut Flat, ix: usize, file: &FileDiff) {
    let header = flat.lines.len();
    flat.lines.push(Line::File(ix));
    let Some(text) = file.text().filter(|_| !file.collapsed) else { return };
    let model = &text.model;
    let mut block_of_row = vec![None; model.rows.len()];
    for (b, range) in model.blocks.iter().enumerate() {
        block_of_row[range.clone()].fill(Some(b));
    }
    for item in &model.items {
        match *item {
            Item::Row(row) => {
                let block = model.inline_src.get(row).and_then(|&src| block_of_row.get(src).copied().flatten());
                if let Some(b) = block
                    && flat.targets.last().is_none_or(|t| t.file != ix || t.block != b)
                {
                    flat.targets.push(Target { file: ix, block: b, line: flat.lines.len(), header });
                }
                flat.lines.push(Line::Row { file: ix, ix: row, block });
            }
            Item::Fold { start, len } => flat.lines.push(Line::Fold { file: ix, start, len }),
        }
    }
    flat.lines.push(Line::Gap);
}

/// The line to scroll to so target `t` shows with some context above it, never above its file's header.
pub(crate) fn scroll_line(t: &Target) -> usize {
    t.line.saturating_sub(crate::diff::fold::CONTEXT + 1).max(t.header)
}
