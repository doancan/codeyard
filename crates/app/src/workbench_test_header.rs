//! Workbench: the Testing view's header. Run All (or Stop) and the "…" menu always show; the quick buttons between them give
//! way from the end in a narrow side bar (a button that does not fit wraps out of sight, whole), and the menu holds every one
//! of them, so nothing is out of reach at any width.

use gpui::{Context, Window, div, px};

use super::*;

/// What the Testing "…" menu does that is not an action of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TestingOption {
    OnlyFailed,
    CollapseAll,
}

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
            ui::icon_button("tests-run-all", "play", crate::i18n::t("Run All Tests"), p)
                .debug_selector(|| "tests-run-all".into())
                .on_click(cx.listener(|this, _, w, cx| this.run_all_tests(w, cx)))
        };
        // The quick buttons, the last ones cut first: a button that does not fit wraps to a second, hidden line and goes
        // whole, not as a cut-off icon.
        let quick = div()
            .debug_selector(|| "testing-header-tools".into())
            .flex_shrink()
            .min_w_0()
            .h(px(22.))
            .flex()
            .flex_wrap()
            .gap(px(theme::SPACE[1]))
            .overflow_hidden()
            .child({
                let label = crate::i18n::t("Run All Tests with Coverage");
                ui::icon_button("tests-run-coverage", "circle-play", label, p)
                    .debug_selector(|| "tests-run-coverage".into())
                    .relative()
                    .child(self.ctl(crate::i18n::t(SURFACE), "tests-run-coverage", label, cx, |this, w, cx| this.run_all_tests_with_coverage(w, cx)))
                    .on_click(cx.listener(|this, _, w, cx| this.run_all_tests_with_coverage(w, cx)))
            })
            .child(
                ui::icon_button("tests-run-failed", "rotate-ccw", crate::i18n::t("Run Failed Tests"), p)
                    .debug_selector(|| "tests-run-failed".into())
                    .on_click(cx.listener(|this, _, w, cx| this.run_failed_tests(w, cx))),
            )
            .child(
                ui::icon_button("tests-only-failed", "list-filter", crate::i18n::t("Show Only Failed Tests"), p)
                    .debug_selector(|| "tests-only-failed".into())
                    .when(t.only_failed, |b| b.bg(c(p.surface_active)))
                    .on_click(cx.listener(|this, _, _, cx| this.apply_testing_option(TestingOption::OnlyFailed, cx))),
            )
            .child(
                ui::icon_button("tests-coverage", "gauge", coverage_label, p)
                    .debug_selector(|| "tests-coverage".into())
                    .when(coverage_shown, |b| b.bg(c(p.surface_active)))
                    .relative()
                    .child(self.ctl(crate::i18n::t(SURFACE), "tests-coverage", coverage_label, cx, |this, w, cx| this.toggle_coverage(&ToggleCoverage, w, cx)))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_coverage(&ToggleCoverage, w, cx))),
            )
            .child(
                ui::icon_button("tests-refresh", "refresh-cw", crate::i18n::t("Refresh Tests"), p)
                    .debug_selector(|| "tests-refresh".into())
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_tests(cx))),
            )
            .child(
                ui::icon_button("tests-collapse", "chevrons-down-up", crate::i18n::t("Collapse All"), p)
                    .debug_selector(|| "tests-collapse".into())
                    .relative()
                    .child(self.ctl(crate::i18n::t(SURFACE), "tests-collapse", crate::i18n::t("Collapse All"), cx, |this, _, cx| {
                        this.apply_testing_option(TestingOption::CollapseAll, cx)
                    }))
                    .on_click(cx.listener(|this, _, _, cx| this.apply_testing_option(TestingOption::CollapseAll, cx))),
            );
        let more = ui::icon_button("tests-more", "ellipsis", crate::i18n::t("More Actions…"), p)
            .debug_selector(|| "tests-more".into())
            .relative()
            .child(self.ctl(crate::i18n::t(SURFACE), "tests-more", crate::i18n::t("More Actions…"), cx, |this, w, cx| this.open_testing_menu(None, w, cx)))
            .on_click(cx.listener(|this, ev: &gpui::ClickEvent, w, cx| {
                let pointer = (!ev.is_keyboard()).then(|| ev.position());
                this.open_testing_menu(pointer, w, cx)
            }));
        ui::pane_header(p)
            .debug_selector(|| "testing-header".into())
            .gap(px(theme::SPACE[1]))
            .pl(px(theme::SPACE[6]))
            .pr(px(theme::SPACE[3]))
            .text_size(px(text::SM.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(c(p.text))
            // The title keeps its room: the quick buttons give way first, and the menu still holds them.
            .child(div().flex_none().whitespace_nowrap().child(crate::i18n::heading(crate::i18n::t(SURFACE))))
            .child(run.ml_auto())
            .child(quick)
            .child(more)
    }

    /// The Testing "…" menu: every action of the header, at the pointer or (from the keyboard) under its button.
    fn open_testing_menu(&mut self, pointer: Option<gpui::Point<gpui::Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        use crate::menu::MenuItem;
        let at = pointer.or_else(|| crate::a11y_controls::bounds_of(cx, window, SURFACE, "tests-more").map(|b| b.bottom_left())).unwrap_or_default();
        let key = |a: &dyn gpui::Action| Command { label: String::new(), run: Run::Action(a.boxed_clone()) }.shortcut(cx);
        let t = &self.jobs.tests;
        let run_all: (&str, Box<dyn gpui::Action>) =
            if t.run.is_some() { (crate::i18n::t("Stop"), Box::new(StopTests)) } else { (crate::i18n::t("Run All Tests"), Box::new(RunAllTests)) };
        let runs = [
            run_all,
            (crate::i18n::t("Run All Tests with Coverage"), Box::new(RunTestsWithCoverage)),
            (crate::i18n::t("Run Failed Tests"), Box::new(RunFailedTests)),
        ];
        let (mut items, mut commands, mut actions) = (Vec::new(), Vec::new(), Vec::<Box<dyn gpui::Action>>::new());
        for (label, action) in runs {
            items.push(MenuItem::new(label).shortcut(key(action.as_ref())));
            commands.push(MenuCmd::Dispatch(actions.len()));
            actions.push(action);
        }
        items.push(MenuItem::new(crate::i18n::t("Show Only Failed Tests")).checked(t.only_failed).separator());
        commands.push(MenuCmd::Testing(TestingOption::OnlyFailed));
        items.push(MenuItem::new(crate::i18n::t("Show Coverage")).checked(self.jobs.coverage.shown).shortcut(key(&ToggleCoverage)));
        commands.push(MenuCmd::Dispatch(actions.len()));
        actions.push(Box::new(ToggleCoverage));
        items.push(MenuItem::new(crate::i18n::t("Refresh Tests")).shortcut(key(&RefreshTests)).separator());
        commands.push(MenuCmd::Dispatch(actions.len()));
        actions.push(Box::new(RefreshTests));
        items.push(MenuItem::new(crate::i18n::t("Collapse All")));
        commands.push(MenuCmd::Testing(TestingOption::CollapseAll));
        let target = MenuTarget { path: String::new(), is_dir: false, tab: None };
        self.show_menu(items, commands, actions, target, at, window, cx);
    }

    pub(super) fn apply_testing_option(&mut self, option: TestingOption, cx: &mut Context<Self>) {
        let t = &mut self.jobs.tests;
        match option {
            TestingOption::OnlyFailed => t.only_failed = !t.only_failed,
            TestingOption::CollapseAll => t.expanded.clear(),
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "workbench_test_header_tests.rs"]
mod tests;
