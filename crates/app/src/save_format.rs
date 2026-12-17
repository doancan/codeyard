//! `editor.formatOnSaveMode`: which part of a file a save formats. The modified lines are the ones the gutter marks
//! (`git::line_marks` against the same original text), so a save formats exactly what the gutter shows as changed. No
//! UI here: the editor reads the original and asks the formatter (editor_save_format.rs).

use std::collections::HashSet;
use std::ops::Range;

use crate::git::LineMark;
use crate::lsp::Range16;

/// `editor.formatOnSaveMode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FormatOnSaveMode {
    /// The whole file.
    #[default]
    File,
    /// Only the lines changed against source control's original; nothing when that is not known.
    Modifications,
    /// The changed lines when source control knows the original, else the whole file.
    ModificationsIfAvailable,
}

impl FormatOnSaveMode {
    pub const CHOICES: [&'static str; 3] = ["file", "modifications", "modificationsIfAvailable"];

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "file" => Some(Self::File),
            "modifications" => Some(Self::Modifications),
            "modificationsIfAvailable" => Some(Self::ModificationsIfAvailable),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Modifications => "modifications",
            Self::ModificationsIfAvailable => "modificationsIfAvailable",
        }
    }
}

/// What source control knows of the file's original text when it is saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Baseline {
    /// Not in a repository, or its original is still being read or could not be read.
    Unknown,
    /// In a repository but not in its last commit (new or untracked): every line counts as modified.
    Untracked,
    /// The marks of each line against the original (`git::line_marks`; empty when nothing changed).
    Marks(Vec<Option<LineMark>>),
}

impl Baseline {
    /// Compare the current text with the original, as the gutter does.
    pub fn compare(original: &str, current: &str) -> Self {
        Baseline::Marks(crate::git::line_marks(original, current))
    }
}

/// Most separate modified ranges a save formats one request each: every request carries the whole text and they are
/// answered in turn within one deadline. Beyond it `modifications` skips and `modificationsIfAvailable` formats the file.
pub const MAX_FORMAT_RANGES: usize = 64;

/// What a save asks the formatter for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveFormat {
    Document,
    /// These lines (zero-based, end exclusive), each a separate request.
    Lines(Vec<Range<usize>>),
    /// No line changed: nothing to format.
    Unchanged,
    /// Saved without formatting, and the user is told why.
    Skipped(SkipReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipReason {
    /// `modifications`, and the original is not known.
    NoBaseline,
    /// `modifications`, and the formatter cannot format a range (a language server that does not offer it, or a
    /// formatter that answered a range with edits outside it).
    NoRangeFormatting,
    /// `modifications`, and more ranges changed than `MAX_FORMAT_RANGES`.
    TooManyRanges,
}

/// What to format on save under `mode`; `can_format_ranges`: the formatter formats a range of the document.
pub fn plan(mode: FormatOnSaveMode, baseline: &Baseline, can_format_ranges: bool) -> SaveFormat {
    let only_modified = match mode {
        FormatOnSaveMode::File => return SaveFormat::Document,
        FormatOnSaveMode::Modifications => true,
        FormatOnSaveMode::ModificationsIfAvailable => false,
    };
    let marks = match baseline {
        Baseline::Untracked => return SaveFormat::Document,
        Baseline::Unknown if only_modified => return SaveFormat::Skipped(SkipReason::NoBaseline),
        Baseline::Unknown => return SaveFormat::Document,
        Baseline::Marks(marks) => marks,
    };
    let lines = modified_lines(marks);
    if lines.is_empty() {
        SaveFormat::Unchanged
    } else if !can_format_ranges {
        whole_file_or_skip(only_modified, SkipReason::NoRangeFormatting)
    } else if lines.len() > MAX_FORMAT_RANGES {
        whole_file_or_skip(only_modified, SkipReason::TooManyRanges)
    } else {
        SaveFormat::Lines(lines)
    }
}

fn whole_file_or_skip(only_modified: bool, reason: SkipReason) -> SaveFormat {
    if only_modified { SaveFormat::Skipped(reason) } else { SaveFormat::Document }
}

/// The marked lines as ranges (zero-based, end exclusive), adjacent lines merged. A deletion counts as a change of the
/// line below it (the last line for a deletion at the end), where the gutter shows it.
pub fn modified_lines(marks: &[Option<LineMark>]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (line, _) in marks.iter().enumerate().filter(|(_, m)| m.is_some()) {
        match out.last_mut() {
            Some(last) if last.end == line => last.end = line + 1,
            _ => out.push(line..line + 1),
        }
    }
    out
}

/// Whether to apply a formatter's answer to a request for `ranges` (empty: the whole document). An edit outside every
/// range means the formatter ignored them and formatted the whole document: one that cannot format ranges, which
/// `modifications` refuses and `modificationsIfAvailable` takes as its whole-file fallback.
pub fn accept_range_answer(mode: FormatOnSaveMode, ranges: &[Range16], edits: &[(Range16, String)]) -> bool {
    let kept_to_ranges = edits.iter().all(|((start, end), _)| ranges.iter().any(|(from, to)| from <= start && end <= to));
    ranges.is_empty() || kept_to_ranges || mode != FormatOnSaveMode::Modifications
}

/// The edits a formatter gave for each range, as one list to apply in a single step. An edit already given for an earlier
/// range counts once (a formatter that answers every range with the same edits). `None` when an edit overlaps one of
/// another range: they cannot both apply, and the file is better saved as it is than half formatted.
pub fn combine_range_edits(per_range: Vec<Vec<(Range16, String)>>) -> Option<Vec<(Range16, String)>> {
    let mut out: Vec<(Range16, String)> = Vec::new();
    let mut earlier: HashSet<(Range16, String)> = HashSet::new();
    // (start, end, the range's number) of every kept edit.
    let mut spans: Vec<(Pos, Pos, usize)> = Vec::new();
    for (group, edits) in per_range.into_iter().enumerate() {
        let kept: Vec<_> = edits.into_iter().filter(|edit| !earlier.contains(edit)).collect();
        spans.extend(kept.iter().map(|((start, end), _)| (*start, *end, group)));
        earlier.extend(kept.iter().cloned());
        out.extend(kept);
    }
    spans.sort_unstable();
    let mut reach = Reach::default();
    let mut same_start = SameStart::default();
    for (start, end, group) in spans {
        if reach.passes(start, group) || same_start.seen_other(start, group) {
            return None;
        }
        reach.add(end, group);
        same_start.add(start, group);
    }
    Some(out)
}

type Pos = (u32, u32);

/// The furthest end among the edits so far, and the furthest among those of another range than that one: whatever range
/// the next edit is from, the best end of the others is one of the two.
#[derive(Default)]
struct Reach {
    furthest: Option<(Pos, usize)>,
    other: Option<(Pos, usize)>,
}

impl Reach {
    /// Whether an edit of another range than `group` reaches past `start`.
    fn passes(&self, start: Pos, group: usize) -> bool {
        [self.furthest, self.other].into_iter().flatten().find(|(_, g)| *g != group).is_some_and(|(end, _)| end > start)
    }

    fn add(&mut self, end: Pos, group: usize) {
        match self.furthest {
            None => self.furthest = Some((end, group)),
            Some((far, g)) if g == group => self.furthest = Some((far.max(end), g)),
            Some((far, _)) if end > far => {
                self.other = self.furthest;
                self.furthest = Some((end, group));
            }
            Some(_) if self.other.is_none_or(|(far, _)| end > far) => self.other = Some((end, group)),
            Some(_) => {}
        }
    }
}

/// The ranges that have an edit at the current start: an edit from another range at the same start overlaps (or inserts
/// at the same place), whatever the lengths.
#[derive(Default)]
struct SameStart {
    start: Pos,
    first: usize,
    mixed: bool,
    any: bool,
}

impl SameStart {
    fn seen_other(&self, start: Pos, group: usize) -> bool {
        self.any && self.start == start && (self.mixed || self.first != group)
    }

    fn add(&mut self, start: Pos, group: usize) {
        if self.any && self.start == start {
            self.mixed |= self.first != group;
        } else {
            *self = Self { start, first: group, mixed: false, any: true };
        }
    }
}

#[cfg(test)]
#[path = "save_format_tests.rs"]
mod tests;
