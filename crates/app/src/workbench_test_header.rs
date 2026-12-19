//! Workbench: the Testing view's header. Run All (or Stop) and the "…" menu always show; the quick buttons between them give
//! way from the end in a narrow side bar (`view_header_glue`).

use gpui::{App, Context, Window, px};

use super::view_header_glue::{HeaderEntry, quick_buttons, whole_title};
use super::*;

/// The surface the header's buttons are reported under to assistive technology.
const SURFACE: &str = "Testing";

impl Workbench {
    pub(super) fn testing_header(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = &self.jobs.tests;
        let coverage_shown = self.jobs.coverage.shown;
        let coverage_label = if coverage_shown { crate::i18n::t("Hide Coverage") } else { crate::i18n::t("Show Coverage") };
        let run = if t.run.is_some() {
            ui::icon_button("tests-stop", "square", crate::i18n::t("Stop"), p)
                .debug_selector(|| "tests-run-all".into())
                .on_click(cx.listener(|this, _, _, cx| this.stop_tests(cx)))
        } else {
            ui::icon_button("tests-run-all", "play", crate::i18n::t("Run All Tests"), p).on_click(cx.listener(|this, _, w, cx| this.run_all_tests(w, cx)))
        };
        let quick = quick_buttons("testing-header-tools")
            .child({
                let label = crate::i18n::t("Run All Tests with Coverage");
                ui::icon_button("tests-run-coverage", "circle-play", label, p)
                    .relative()
                    .child(self.ctl(crate::i18n::t(SURFACE), "tests-run-coverage", label, cx, |this, w, cx| this.run_all_tests_with_coverage(w, cx)))
                    .on_click(cx.listener(|this, _, w, cx| this.run_all_tests_with_coverage(w, cx)))
            })
            .child(
                ui::icon_button("tests-run-failed", "rotate-ccw", crate::i18n::t("Run Failed Tests"), p)
                    .on_click(cx.listener(|this, _, w, cx| this.run_failed_tests(w, cx))),
            )
            .child(
                ui::icon_button("tests-only-failed", "list-filter", crate::i18n::t("Show Only Failed Tests"), p)
                    .when(t.only_failed, |b| b.bg(c(p.surface_active)))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_only_failed(w, cx))),
            )
            .child(
                ui::icon_button("tests-coverage", "gauge", coverage_label, p)
                    .when(coverage_shown, |b| b.bg(c(p.surface_active)))
                    .relative()
                    .child(self.ctl(crate::i18n::t(SURFACE), "tests-coverage", coverage_label, cx, |this, w, cx| this.toggle_coverage(&ToggleCoverage, w, cx)))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_coverage(&ToggleCoverage, w, cx))),
            )
            .child(
                ui::icon_button("tests-refresh", "refresh-cw", crate::i18n::t("Refresh Tests"), p)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_tests(cx))),
            )
            .child(
                ui::icon_button("tests-collapse", "chevrons-down-up", crate::i18n::t("Collapse All"), p)
                    .relative()
                    .child(self.ctl(crate::i18n::t(SURFACE), "tests-collapse", crate::i18n::t("Collapse All"), cx, Self::collapse_all_tests))
                    .on_click(cx.listener(|this, _, w, cx| this.collapse_all_tests(w, cx))),
            );
        ui::pane_header(p)
            .debug_selector(|| "testing-header".into())
            .gap(px(theme::SPACE[1]))
            .pl(px(theme::SPACE[6]))
            .pr(px(theme::SPACE[3]))
            .text_size(px(text::SM.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(c(p.text))
            .child(whole_title(crate::i18n::t(SURFACE)))
            .child(run.ml_auto())
            .child(quick)
            .child(self.header_more_button(SURFACE, "tests-more", Self::testing_menu, p, cx))
    }

    /// The Testing "…" menu: every action of the header.
    fn testing_menu(&self, _: &App) -> Vec<HeaderEntry> {
        let t = crate::i18n::t;
        let run_all = if self.jobs.tests.run.is_some() {
            HeaderEntry::new(t("Stop"), |this, _, cx| this.stop_tests(cx)).shortcut(&StopTests)
        } else {
            HeaderEntry::new(t("Run All Tests"), |this, w, cx| this.run_all_tests(w, cx)).shortcut(&RunAllTests)
        };
        vec![
            run_all,
            HeaderEntry::new(t("Run All Tests with Coverage"), |this, w, cx| this.run_all_tests_with_coverage(w, cx)).shortcut(&RunTestsWithCoverage),
            HeaderEntry::new(t("Run Failed Tests"), |this, w, cx| this.run_failed_tests(w, cx)).shortcut(&RunFailedTests),
            HeaderEntry::new(t("Show Only Failed Tests"), Self::toggle_only_failed).checked(self.jobs.tests.only_failed).separator(),
            HeaderEntry::new(t("Show Coverage"), |this, w, cx| this.toggle_coverage(&ToggleCoverage, w, cx))
                .checked(self.jobs.coverage.shown)
                .shortcut(&ToggleCoverage),
            HeaderEntry::new(t("Refresh Tests"), |this, _, cx| this.refresh_tests(cx)).shortcut(&RefreshTests).separator(),
            HeaderEntry::new(t("Collapse All"), Self::collapse_all_tests),
        ]
    }

    fn toggle_only_failed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.jobs.tests.only_failed = !self.jobs.tests.only_failed;
        cx.notify();
    }

    fn collapse_all_tests(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.jobs.tests.expanded.clear();
        cx.notify();
    }
}

#[cfg(test)]
#[path = "workbench_test_header_tests.rs"]
mod tests;
