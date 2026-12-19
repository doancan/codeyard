//! The text model of a diff: two texts lined up as rows, the changed blocks, the inline rows, the changed words and the
//! list with its folds. Plain data with no UI, so a page of many files can build it on a worker thread; every view cuts
//! the same blocks from it, which is what staging a block relies on.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use crate::diff::fold::{self, Item};
use crate::diff::guard::{self, Unsupported};
use crate::diff::whitespace::{self, Whitespace};
use crate::git::{self, DiffRow};

/// Changed character ranges of each line, by line number (ranges in the tab-expanded text).
pub type Marks = HashMap<usize, Vec<Range<usize>>>;

#[derive(Clone, Debug, Default)]
pub struct DiffModel {
    /// The texts shown (`old` on the left), as given.
    pub(crate) old_text: String,
    pub(crate) new_text: String,
    pub(crate) left: Vec<String>,
    pub(crate) right: Vec<String>,
    pub(crate) rows: Vec<DiffRow>,
    /// First lines of the changed blocks (for navigation).
    pub(crate) hunks: Vec<usize>,
    /// Row ranges of the changed blocks.
    pub(crate) blocks: Vec<Range<usize>>,
    /// Lines added and removed.
    pub(crate) stats: (usize, usize),
    pub(crate) inline_rows: Vec<git::InlineRow>,
    /// The side-by-side row each inline row shows.
    pub(crate) inline_src: Vec<usize>,
    /// Inline (character-level) diffs of either side.
    pub(crate) left_marks: Marks,
    pub(crate) right_marks: Marks,
    /// Foldable side-by-side row ranges.
    pub(crate) folds: Vec<Range<usize>>,
    /// What the list shows: rows, and folds standing in for runs of unchanged ones.
    pub(crate) items: Vec<Item>,
    /// Why the texts are not lined up, if they are not.
    pub(crate) unsupported: Option<Unsupported>,
    /// A side had bytes that are not valid UTF-8 (shown as replacement characters).
    pub(crate) invalid_bytes: bool,
    /// The longest line of either side, in characters once tabs are expanded.
    pub(crate) longest: usize,
}

/// The rendered line text: tabs expand to four spaces (mark ranges are computed against this text).
pub(crate) fn expand_tabs(line: &str) -> String {
    line.replace('\t', "    ")
}

/// For each inline row, the side-by-side row it shows: a block's removed lines first, then its added ones.
pub(crate) fn inline_sources(rows: &[DiffRow], blocks: &[Range<usize>]) -> Vec<usize> {
    let mut out = Vec::with_capacity(rows.len());
    let mut upcoming = blocks.iter().peekable();
    let mut i = 0;
    while i < rows.len() {
        match upcoming.next_if(|b| b.start == i) {
            Some(b) => {
                out.extend(b.clone().filter(|&r| matches!(rows[r], DiffRow::Changed(Some(_), _))));
                out.extend(b.clone().filter(|&r| matches!(rows[r], DiffRow::Changed(_, Some(_)))));
                i = b.end;
            }
            None => {
                out.push(i);
                i += 1;
            }
        }
    }
    out
}

impl DiffModel {
    /// The texts lined up as `ws` says. The list is empty until [`DiffModel::fold_items`] lays it out for a view.
    pub(crate) fn build(old: &str, new: &str, ws: Whitespace) -> Self {
        let split = |s: &str| git::split_lines(s).into_iter().map(str::to_string).collect::<Vec<_>>();
        let unsupported = guard::check(old, new);
        let shown = unsupported.is_none();
        let left = if shown { split(old) } else { Vec::new() };
        let right = if shown { split(new) } else { Vec::new() };
        let longest = left.iter().chain(&right).map(|l| expand_tabs(l).chars().count()).max().unwrap_or(0);
        let mut model = DiffModel {
            old_text: old.to_string(),
            new_text: new.to_string(),
            left,
            right,
            unsupported,
            invalid_bytes: guard::has_invalid_bytes(old, new),
            longest,
            ..Self::default()
        };
        model.lay_out(ws);
        model
    }

    /// Line up the texts as they are (`ws` decides what counts as a difference): rows, changes, word marks and stats.
    pub(crate) fn lay_out(&mut self, ws: Whitespace) {
        self.rows = if self.unsupported.is_none() { whitespace::side_by_side(&self.old_text, &self.new_text, ws) } else { Vec::new() };
        self.inline_rows = git::inline_rows(&self.rows);
        self.blocks = git::blocks(&self.rows);
        self.inline_src = inline_sources(&self.rows, &self.blocks);
        self.hunks.clear();
        self.left_marks.clear();
        self.right_marks.clear();
        let (mut added, mut removed) = (0, 0);
        for (i, row) in self.rows.iter().enumerate() {
            if let DiffRow::Changed(a, b) = row {
                if let (Some(a), Some(b)) = (*a, *b) {
                    let (old_marks, new_marks) = git::intraline(&expand_tabs(&self.left[a]), &expand_tabs(&self.right[b]));
                    if !old_marks.is_empty() {
                        self.left_marks.insert(a, old_marks);
                    }
                    if !new_marks.is_empty() {
                        self.right_marks.insert(b, new_marks);
                    }
                }
                if i == 0 || !matches!(self.rows[i - 1], DiffRow::Changed(..)) {
                    self.hunks.push(i);
                }
                removed += a.is_some() as usize;
                added += b.is_some() as usize;
            }
        }
        self.stats = (added, removed);
    }

    /// The folds (none unless `collapse`) and the list of the inline or the side-by-side view, with the folds that
    /// start in `expanded` open. Folds that no longer exist leave `expanded`, so the ones the reader opened stay open
    /// while they are still there (after a stage reloads the texts).
    pub(crate) fn fold_items(&mut self, inline: bool, collapse: bool, expanded: &mut BTreeSet<usize>) {
        self.folds = if collapse { fold::fold_ranges(&self.blocks, self.rows.len(), fold::CONTEXT) } else { Vec::new() };
        expanded.retain(|start| self.folds.iter().any(|f| f.start == *start));
        self.items = if inline {
            fold::items(self.inline_rows.len(), |ix| self.inline_src[ix], &self.folds, expanded)
        } else {
            fold::items(self.rows.len(), |ix| ix, &self.folds, expanded)
        };
    }

    /// The block (index into `blocks`) a side-by-side row is in.
    pub(crate) fn block_of(&self, row: usize) -> Option<usize> {
        self.blocks.iter().position(|b| b.contains(&row))
    }

    /// The scope the change below fold `start..start + len` sits in, read on the side that has its line.
    pub(crate) fn fold_scope(&self, start: usize, len: usize) -> Option<&str> {
        match self.rows.get(start + len)? {
            DiffRow::Same(_, b) | DiffRow::Changed(_, Some(b)) => fold::scope_of(&self.right, *b),
            DiffRow::Changed(Some(a), None) => fold::scope_of(&self.left, *a),
            DiffRow::Changed(None, None) => None,
        }
    }
}
