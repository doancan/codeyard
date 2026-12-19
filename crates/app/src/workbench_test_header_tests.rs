//! The Testing view's header in a narrow side bar: every button is either whole inside the header or wrapped out of sight,
//! never cut at its right edge, and the "…" menu that holds them all stays in reach.

use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext, px};

use crate::qa_integration_tests::{qa_dir, setup_with, wait_ticking};
use crate::ui;
use crate::workbench::Workbench;

/// The quick buttons, in the order they give way from the end.
const QUICK: [&str; 6] = ["tests-run-coverage", "tests-run-failed", "tests-only-failed", "tests-coverage", "tests-refresh", "tests-collapse"];

fn settle(wb: &Entity<Workbench>, cx: &mut VisualTestContext, width: f32) {
    wb.update(cx, |wb, _| wb.set_sidebar_width_for_test(width));
    for _ in 0..3 {
        cx.run_until_parked();
        cx.simulate_resize(gpui::size(px(1000. + width), px(800.)));
    }
    cx.run_until_parked();
}

fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is laid out"))
}

fn within(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    let slack = px(0.5);
    inner.left() + slack >= outer.left()
        && inner.right() <= outer.right() + slack
        && inner.top() + slack >= outer.top()
        && inner.bottom() <= outer.bottom() + slack
}

#[gpui::test]
fn the_testing_header_keeps_its_buttons_whole_in_a_narrow_side_bar(cx: &mut TestAppContext) {
    let dir = qa_dir("testing-header-narrow");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "#[test]\nfn çalışır() {}\n").unwrap();
    let (wb, cx) = setup_with(cx, crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    wb.update(cx, |wb, cx| wb.set_root(ui::local_path(&dir), cx));
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("View: Testing", window, cx));
    wait_ticking(cx, "the tests to be found", |cx| wb.read_with(cx, |wb, _| !wb.testing_rows_for_test().is_empty()));
    // The side bar's minimum, the width the defect was seen at, and room for every button.
    for width in [crate::ui::layout::SIDEBAR_MIN, 217., 600.] {
        settle(&wb, cx, width);
        let header = bounds(cx, "testing-header");
        assert!(header.size.width <= px(width + 0.5), "the header keeps to the side bar at {width}: {header:?}");
        let tools = bounds(cx, "testing-header-tools");
        let shown: Vec<bool> = QUICK
            .iter()
            .map(|&id| {
                let b = bounds(cx, id);
                let whole = within(b, header) && within(b, tools);
                assert!(whole || b.top() >= tools.bottom(), "{id} is whole or out of sight at {width}: {b:?} in {header:?}");
                whole
            })
            .collect();
        assert!(shown.windows(2).all(|w| w[0] || !w[1]), "the last ones give way first at {width}: {shown:?}");
        for id in ["tests-run-all", "tests-more"] {
            assert!(within(bounds(cx, id), header), "{id} stays whole in the header at {width}");
        }
        if width >= 600. {
            assert_eq!(shown, [true; 6], "with room every button shows");
        } else {
            assert!(shown.contains(&false), "a narrow side bar wraps some buttons out of sight at {width}: {shown:?}");
        }
    }
}

/// The "…" menu holds every header action, shows the two toggles' state, and its own choices do what the buttons do.
#[gpui::test]
fn the_testing_menu_holds_every_header_action(cx: &mut TestAppContext) {
    let (wb, cx) = setup_with(cx, crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("View: Testing", window, cx));
    settle(&wb, cx, crate::ui::layout::SIDEBAR_MIN);
    let more = bounds(cx, "tests-more");
    cx.simulate_click(more.center(), gpui::Modifiers::none());
    let labels = wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).expect("the menu opens");
    let want = ["Run All Tests", "Run All Tests with Coverage", "Run Failed Tests", "Show Only Failed Tests", "Show Coverage", "Refresh Tests", "Collapse All"];
    assert_eq!(labels, want);
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_checked_for_test("Show Only Failed Tests", cx)), Some(false));
    wb.update(cx, |wb, cx| wb.select_menu_for_test("Show Only Failed Tests", cx));
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, _| wb.jobs.tests.only_failed), "the menu turns the filter on");

    wb.update(cx, |wb, _| {
        wb.jobs.tests.expanded.insert("src/lib.rs".into());
    });
    cx.simulate_click(more.center(), gpui::Modifiers::none());
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_checked_for_test("Show Only Failed Tests", cx)), Some(true), "its state is shown");
    wb.update(cx, |wb, cx| wb.select_menu_for_test("Collapse All", cx));
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, _| wb.jobs.tests.expanded.is_empty()), "Collapse All closes every file");

    // An entry sent as an action reaches the workbench with no editor open.
    cx.simulate_click(more.center(), gpui::Modifiers::none());
    wb.update(cx, |wb, cx| wb.select_menu_for_test("Show Coverage", cx));
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, _| wb.jobs.coverage.shown), "Show Coverage from the menu turns coverage on");
}
