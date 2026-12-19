//! Every side bar view's header at the side bar's narrowest widths, in English and Turkish: a button on the header's row is
//! whole inside the header, never cut at its right edge (a button that gives way wraps below the row, out of sight).

use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext, px};

use super::*;
use crate::qa_integration_tests::{qa_dir, setup_with, wait_ticking};

/// A view: the side bar view it is in, its header's selector and the buttons drawn in that header.
struct ViewHeader {
    panel: Panel,
    header: &'static str,
    buttons: &'static [&'static str],
}

const VIEWS: &[ViewHeader] = &[
    ViewHeader {
        panel: Panel::Explorer,
        header: "explorer-header",
        buttons: &["exp-new-file", "exp-new-folder", "exp-filter", "exp-refresh", "exp-expand", "exp-collapse", "exp-more"],
    },
    ViewHeader { panel: Panel::Search, header: "view-header", buttons: &[] },
    ViewHeader { panel: Panel::Scm, header: "scm-header", buttons: &["scm-refresh", "scm-more"] },
    ViewHeader { panel: Panel::Debug, header: "debug-header", buttons: &["dbg-open-launch"] },
    ViewHeader { panel: Panel::Debug, header: "sec-dbg-watch", buttons: &["dbg-watch-add"] },
    ViewHeader { panel: Panel::Debug, header: "sec-dbg-breakpoints", buttons: &["dbg-function-bp", "dbg-bp-active", "dbg-bp-clear"] },
    ViewHeader {
        panel: Panel::Testing,
        header: "testing-header",
        buttons: &[
            "tests-run-all",
            "tests-run-coverage",
            "tests-run-failed",
            "tests-only-failed",
            "tests-coverage",
            "tests-refresh",
            "tests-collapse",
            "tests-more",
        ],
    },
    ViewHeader { panel: Panel::Remote, header: "remote-header", buttons: &["remote-add", "remote-config", "remote-refresh"] },
    ViewHeader { panel: Panel::Extensions, header: "ext-header", buttons: &["ext-install-file", "ext-install-folder", "ext-refresh"] },
];

/// The side bar's minimum and the width the Testing header was seen cut at.
const WIDTHS: [f32; 2] = [crate::ui::layout::SIDEBAR_MIN, 217.];

fn project() -> std::path::PathBuf {
    let dir = qa_dir("side-headers-narrow");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "#[test]\nfn çalışır() {}\n").unwrap();
    let git = std::process::Command::new("git").args(["init", "-q"]).current_dir(&dir).status().expect("git runs");
    assert!(git.success(), "git init");
    dir
}

fn settle(wb: &Entity<Workbench>, cx: &mut VisualTestContext, width: f32) {
    wb.update(cx, |wb, _| wb.set_sidebar_width_for_test(width));
    for _ in 0..3 {
        cx.run_until_parked();
        cx.simulate_resize(gpui::size(px(1000. + width), px(1100.)));
    }
    cx.run_until_parked();
}

/// The buttons of `view` on the header's row that are not whole inside it.
fn cut_buttons(cx: &mut VisualTestContext, view: &ViewHeader) -> Vec<String> {
    let header = cx.debug_bounds(view.header).unwrap_or_else(|| panic!("{} is laid out", view.header));
    let on_row = |b: &Bounds<Pixels>| (b.center().y - header.center().y).abs() < px(2.);
    let bounds: Vec<(&str, Bounds<Pixels>)> = view.buttons.iter().map(|&id| (id, cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is laid out")))).collect();
    // The last button (Refresh, or the "…" menu that holds the rest) always stays in reach.
    if let Some((id, b)) = bounds.last() {
        assert!(on_row(b), "{id} stays on the row of {}: {b:?}", view.header);
    }
    bounds
        .into_iter()
        .filter_map(|(id, b)| {
            let whole = b.left() + px(0.5) >= header.left() && b.right() <= header.right() + px(0.5);
            (on_row(&b) && !whole).then(|| format!("{id} {b:?} in {header:?}"))
        })
        .collect()
}

#[gpui::test]
fn every_side_bar_header_keeps_its_buttons_whole_when_narrow(cx: &mut TestAppContext) {
    let dir = project();
    let (wb, cx) = setup_with(cx, crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    wb.update(cx, |wb, cx| wb.set_root(ui::local_path(&dir), cx));
    // A breakpoint, so the Breakpoints header shows its count as well.
    wb.update(cx, |wb, _| wb.dbg.bps.toggle_line(&ui::local_path(&dir.join("src/lib.rs")), 1));
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("View: Testing", window, cx));
    wait_ticking(cx, "the tests to be found", |cx| wb.read_with(cx, |wb, _| !wb.testing_rows_for_test().is_empty()));
    let mut cut = Vec::new();
    for (language, code) in [(0, "en"), (crate::i18n::LANGUAGES.iter().position(|l| l.code == "tr").expect("Turkish"), "tr")] {
        crate::i18n::set(language);
        for view in VIEWS {
            wb.update(cx, |wb, cx| {
                wb.chrome.panel = Some(view.panel);
                cx.notify();
            });
            for width in WIDTHS {
                settle(&wb, cx, width);
                cut.extend(cut_buttons(cx, view).into_iter().map(|b| format!("{code} {width}: {b}")));
            }
        }
    }
    crate::i18n::set(0);
    assert!(cut.is_empty(), "buttons cut at the header's edge:\n{}", cut.join("\n"));
}

/// The Explorer's "…" menu holds every button of its header, and a line of it does what the button does.
#[gpui::test]
fn the_explorer_menu_holds_every_header_action(cx: &mut TestAppContext) {
    let dir = project();
    let (wb, cx) = setup_with(cx, crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    wb.update(cx, |wb, cx| wb.set_root(ui::local_path(&dir), cx));
    settle(&wb, cx, crate::ui::layout::SIDEBAR_MIN);
    let src = format!("{}/src", ui::local_path(&dir));
    let names = |wb: &Entity<Workbench>, cx: &mut VisualTestContext| wb.read_with(cx, |wb, cx| wb.tree_row_names_for_test(cx));
    wb.update(cx, |wb, cx| wb.tree_reveal_dir_for_test(&src, cx));
    wait_ticking(cx, "src opens", |cx| names(&wb, cx).iter().any(|n| n == "lib.rs"));
    let more = cx.debug_bounds("exp-more").expect("the Explorer's \"…\"");
    cx.simulate_click(more.center(), gpui::Modifiers::none());
    let labels = wb.read_with(cx, |wb, cx| wb.menu_labels(cx)).expect("the menu opens");
    assert_eq!(labels, ["New File…", "New Folder…", "Filter Files…", "Refresh Explorer", "Expand Folders", "Collapse Folders"]);
    wb.update(cx, |wb, cx| wb.select_menu_for_test("Collapse Folders", cx));
    cx.run_until_parked();
    assert!(!names(&wb, cx).iter().any(|n| n == "lib.rs"), "Collapse Folders from the menu closes src");
}
