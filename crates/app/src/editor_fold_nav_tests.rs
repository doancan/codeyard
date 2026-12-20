//! Go to Next / Previous / Parent Fold from the palette in a real editor: the caret lands on the region's header at its
//! first non-blank character, folds stay as they are, and nothing moves where there is no such region.

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::workbench::Workbench;

const TEXT: &str = "\
fn ilk() {
    if a {
        şu();
    }
    if b {
        öteki();
    }
}

fn ikinci() {
    çağır();
}
";

fn open_file<'a>(cx: &'a mut TestAppContext, name: &str, text: &str) -> (Entity<Workbench>, Entity<EditorView>, &'a mut VisualTestContext) {
    let dir = crate::qa_workbench_tests::project(name);
    let file = dir.join("src/katlar.rs");
    std::fs::write(&file, text).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    crate::qa_workbench_tests::open_in(&wb, &file, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    (wb, ed, cx)
}

/// Runs `command` from the palette with the caret at (`line`, `col`), both from 1; returns where the caret ends.
fn run(wb: &Entity<Workbench>, ed: &Entity<EditorView>, at: (usize, usize), command: &str, cx: &mut VisualTestContext) -> (usize, usize) {
    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(at.0 - 1, at.1 - 1, cx));
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
    cx.run_until_parked();
    ed.read_with(cx, |e, _| e.cursor_position())
}

#[gpui::test]
fn fold_navigation_walks_beside_and_out_of_regions(cx: &mut TestAppContext) {
    let (wb, ed, cx) = open_file(cx, "fold-nav", TEXT);
    assert_eq!(run(&wb, &ed, (3, 3), "Editor: Go to Next Fold", cx), (5, 5), "from inside the first if: the second");
    assert_eq!(run(&wb, &ed, (6, 1), "Editor: Go to Previous Fold", cx), (2, 5));
    assert_eq!(run(&wb, &ed, (8, 1), "Editor: Go to Next Fold", cx), (10, 1), "from the function's body: the next function");
    assert_eq!(run(&wb, &ed, (10, 4), "Editor: Go to Previous Fold", cx), (1, 1));
    assert_eq!(run(&wb, &ed, (6, 7), "Editor: Go to Parent Fold", cx), (5, 5), "inside a region: its header");
    assert_eq!(run(&wb, &ed, (5, 5), "Editor: Go to Parent Fold", cx), (1, 1), "on a header: the region around it");
    assert_eq!(run(&wb, &ed, (1, 4), "Editor: Go to Parent Fold", cx), (1, 4), "a top-level header has none: the caret stays");
    assert_eq!(run(&wb, &ed, (10, 4), "Editor: Go to Next Fold", cx), (10, 4), "the last function has none after it");
}

#[gpui::test]
fn folds_stay_as_they_are(cx: &mut TestAppContext) {
    let (wb, ed, cx) = open_file(cx, "fold-nav-folded", TEXT);
    ed.update(cx, |e, cx| e.toggle_fold_for_test(0, cx));
    assert_eq!(ed.read_with(cx, |e, _| e.folded_lines_for_test()), vec![0]);
    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(0, 0, cx));
    // From the folded function's header, nothing at its depth comes before it, but the next function does.
    assert_eq!(run(&wb, &ed, (1, 1), "Editor: Go to Next Fold", cx), (10, 1));
    assert_eq!(ed.read_with(cx, |e, _| e.folded_lines_for_test()), vec![0], "a fold the caret does not enter stays closed");
}

#[gpui::test]
fn an_empty_file_has_nowhere_to_go(cx: &mut TestAppContext) {
    let (wb, ed, cx) = open_file(cx, "fold-nav-empty", "");
    for command in ["Editor: Go to Next Fold", "Editor: Go to Previous Fold", "Editor: Go to Parent Fold"] {
        assert_eq!(run(&wb, &ed, (1, 1), command, cx), (1, 1), "{command}");
    }
}
