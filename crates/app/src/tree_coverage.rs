//! Explorer: the line coverage beside each file of the report (`set_coverage`), shown while the tree is wide enough for it.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{AnyElement, AppContext as _, Context, SharedString, div, prelude::*, px};

use super::{FileTree, Row};
use crate::ui::{self, Palette, c, text};

/// Width of a percentage: `100%` in the small figures.
pub const COVERAGE_W: f32 = 34.;
/// The column is shown only while the tree is this wide: below it a file name deep in the tree would keep too little room.
pub const COVERAGE_MIN_TREE_W: f32 = 232.;

/// One file's line coverage, as the Explorer shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoverageMark {
    pub percent: u8,
    /// The file changed after the report was written.
    pub stale: bool,
}

/// Percentages by the tree's row path.
pub type CoverageMarks = Arc<HashMap<String, CoverageMark>>;

/// What the tree knows of coverage: the marks pushed by the workbench and whether the last frame was wide enough.
#[derive(Default)]
pub(super) struct CoverageColumn {
    marks: CoverageMarks,
    wide: bool,
}

impl FileTree {
    /// The report's percentages for this tree's files (empty: coverage hidden or not about this folder).
    pub fn set_coverage(&mut self, marks: CoverageMarks, cx: &mut Context<Self>) {
        if *self.coverage.marks != *marks {
            self.coverage.marks = marks;
            cx.notify();
        }
    }

    /// The coverage of the file at `path`, as shown and said (whatever the tree's width; a deleted file has none).
    pub fn coverage_of(&self, path: &str) -> Option<CoverageMark> {
        if self.git.get(path) == Some(&crate::git::Mark::Deleted) {
            return None;
        }
        self.coverage.marks.get(path).copied()
    }

    /// Whether the percentages and the git-letter places are drawn on file rows.
    pub(super) fn coverage_column(&self) -> bool {
        self.coverage.wide && !self.coverage.marks.is_empty()
    }

    /// The tree was painted `width` wide; true when that shows or hides the column.
    pub(super) fn coverage_fits(&mut self, width: f32) -> bool {
        let wide = width >= COVERAGE_MIN_TREE_W;
        std::mem::replace(&mut self.coverage.wide, wide) != wide
    }

    /// A file row's percentage place: empty for a file without one, so the places line up. A stale value is set in italic
    /// (not dimmed, which would make it too faint to read) and says why on hover.
    pub(super) fn coverage_cell(&self, row: &Row, p: &Palette) -> AnyElement {
        let path = row.path.clone();
        let selector = format!("tree-coverage:{path}");
        let cell = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .flex_none()
            .w(px(COVERAGE_W))
            .flex()
            .justify_end()
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted));
        let Some(mark) = self.coverage_of(&path) else { return cell.into_any_element() };
        ui::tabular(cell)
            .when(mark.stale, |d| {
                d.italic().tooltip(|_, cx| {
                    cx.new(|_| crate::workbench::Tooltip(crate::i18n::t("The file changed after the coverage report was written.").into())).into()
                })
            })
            .child(format!("{}%", mark.percent))
            .into_any_element()
    }
}
