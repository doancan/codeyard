//! Editor: test coverage marks in the gutter, just left of git's strip. A covered line has a thin solid bar, a line no test
//! ran a wider hollow box, so the two differ in shape as well as colour. While the report is older than the file (or the
//! file has unsaved edits) the marks are dimmed: its lines may have moved.

use super::*;
use crate::coverage::{LineCoverage, Shown};

/// Distance of the marks from the gutter's right edge: git's strip takes `SPACE[3]` to `SPACE[3] + 3`.
const RIGHT: f32 = theme::SPACE[3] + 4.;
const COVERED_W: f32 = 2.;
const UNCOVERED_W: f32 = 4.;
/// The hollow box stops short of the line's top and bottom, so boxes of consecutive lines stay apart.
const UNCOVERED_INSET: f32 = 2.;
const STALE_OPACITY: f32 = 0.45;

impl EditorView {
    /// Coverage of this file from the workbench (`None`: hidden, or the report does not have the file).
    pub fn set_coverage(&mut self, coverage: Option<Shown>, cx: &mut Context<Self>) {
        self.coverage = coverage;
        cx.notify();
    }

    pub fn has_coverage(&self) -> bool {
        self.coverage.is_some()
    }

    /// The gutter mark of line `ix` (0-based), named for assistive technology the way git's strip is.
    pub(super) fn coverage_mark(&self, ix: usize, p: &Palette) -> Option<gpui::AnyElement> {
        let shown = self.coverage.as_ref()?;
        let mark = shown.lines.line(ix)?;
        let stale = shown.stale || self.is_dirty();
        let mut what = match mark {
            LineCoverage::Covered => crate::i18n::tf("Line {} covered by tests", &[&(ix + 1)]),
            LineCoverage::Uncovered => crate::i18n::tf("Line {} not covered by tests", &[&(ix + 1)]),
        };
        if stale {
            what.push_str(&format!(" ({})", crate::i18n::t("the file changed after the coverage report")));
        }
        let color = c(crate::coverage::mark_color(p, mark));
        let bar = div().absolute().right(px(RIGHT)).when(stale, |d| d.opacity(STALE_OPACITY)).child(crate::a11y_controls::said(
            self.name.to_string(),
            format!("coverage{ix}"),
            accesskit::Role::Label,
            what,
        ));
        Some(
            match mark {
                LineCoverage::Covered => bar.top_0().bottom_0().w(px(COVERED_W)).bg(color),
                LineCoverage::Uncovered => bar.top(px(UNCOVERED_INSET)).bottom(px(UNCOVERED_INSET)).w(px(UNCOVERED_W)).border_1().border_color(color),
            }
            .into_any_element(),
        )
    }

    /// The mark of line `ix` (0-based) and whether it is dimmed.
    #[cfg(test)]
    pub fn coverage_mark_for_test(&self, ix: usize) -> Option<(LineCoverage, bool)> {
        let shown = self.coverage.as_ref()?;
        Some((shown.lines.line(ix)?, shown.stale || self.is_dirty()))
    }
}
