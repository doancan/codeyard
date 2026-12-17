//! `editor.formatOnSaveMode`: which part of a file a save formats. The modified lines are the ones the gutter marks
//! (`git::line_marks` against the same original text), so a save formats exactly what the gutter shows as changed. No
//! UI here: the editor reads the original and asks the formatter (editor_save_format.rs).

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
    } else if can_format_ranges {
        SaveFormat::Lines(lines)
    } else if only_modified {
        SaveFormat::Skipped(SkipReason::NoRangeFormatting)
    } else {
        SaveFormat::Document
    }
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
    for edits in per_range {
        let earlier = out.len();
        for edit in edits {
            if out[..earlier].contains(&edit) {
                continue;
            }
            if out[..earlier].iter().any(|(range, _)| overlap(*range, edit.0)) {
                return None;
            }
            out.push(edit);
        }
    }
    Some(out)
}

/// Whether two edits touch the same text, or insert at the same place (their order would be a guess).
fn overlap((a_start, a_end): Range16, (b_start, b_end): Range16) -> bool {
    (a_start < b_end && b_start < a_end) || (a_start == b_start && (a_start == a_end || b_start == b_end))
}

#[cfg(test)]
#[path = "save_format_tests.rs"]
mod tests;
