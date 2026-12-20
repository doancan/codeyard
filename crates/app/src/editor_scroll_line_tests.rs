//! Scroll Line Up / Down: the view moves by one screen row and the caret stays where it is, even off screen; the view
//! stops at the top and at the end.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

use super::*;
use crate::workbench::Workbench;

fn open_file<'a>(cx: &'a mut TestAppContext, name: &str, text: &str) -> (Entity<Workbench>, Entity<EditorView>, &'a mut VisualTestContext) {
    let dir = crate::qa_workbench_tests::project(name);
    let file = dir.join("src/kaydır.rs");
    std::fs::write(&file, text).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    crate::qa_workbench_tests::open_in(&wb, &file, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    // The test platform draws a frame only when asked: a pointer move over the window does.
    cx.simulate_mouse_move(gpui::point(gpui::px(400.), gpui::px(300.)), None, Modifiers::none());
    cx.run_until_parked();
    (wb, ed, cx)
}

/// Scrolls `times` rows (`down` or up) by the command's action; the palette path is checked once per test.
fn scroll(ed: &Entity<EditorView>, down: bool, times: usize, cx: &mut VisualTestContext) {
    for _ in 0..times {
        ed.update_in(cx, |e, window, cx| if down { e.scroll_line_down(&ScrollLineDown, window, cx) } else { e.scroll_line_up(&ScrollLineUp, window, cx) });
        cx.run_until_parked();
    }
}

fn palette(wb: &Entity<Workbench>, command: &str, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
    cx.run_until_parked();
}

fn first(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> usize {
    ed.read_with(cx, |e, _| e.first_visible_line()).unwrap_or(usize::MAX)
}

#[gpui::test]
fn the_view_moves_a_row_and_the_caret_stays(cx: &mut TestAppContext) {
    let text: String = (1..=150).map(|i| format!("satır {i} ğüşiöç\n")).collect();
    let (wb, ed, cx) = open_file(cx, "scroll-line", &text);
    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(1, 3, cx));
    palette(&wb, "Editor: Scroll Line Down", cx);
    scroll(&ed, true, 2, cx);
    assert_eq!(first(&ed, cx), 3);
    scroll(&ed, true, 60, cx);
    assert_eq!(first(&ed, cx), 63, "the caret's line went out of view and the view did not come back to it");
    palette(&wb, "Editor: Scroll Line Up", cx);
    assert_eq!(first(&ed, cx), 62);
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_position()), (2, 4), "the caret never moved");
    scroll(&ed, false, 70, cx);
    assert_eq!(first(&ed, cx), 0, "it stops at the top");
    // At the end: one more row down changes nothing.
    scroll(&ed, true, 150, cx);
    let end = first(&ed, cx);
    assert!(end > 75, "the view reached the end: {end}");
    scroll(&ed, true, 1, cx);
    assert_eq!(first(&ed, cx), end, "it stops at the end");
}

#[gpui::test]
fn a_short_or_empty_file_does_not_scroll(cx: &mut TestAppContext) {
    for (name, text) in [("scroll-line-empty", ""), ("scroll-line-short", "bir\niki\n")] {
        let (wb, ed, cx) = open_file(cx, name, text);
        palette(&wb, "Editor: Scroll Line Down", cx);
        scroll(&ed, true, 1, cx);
        assert_eq!(first(&ed, cx), 0, "{name}");
        palette(&wb, "Editor: Scroll Line Up", cx);
        assert_eq!(first(&ed, cx), 0, "{name}");
    }
}

#[gpui::test]
fn a_folded_region_counts_as_one_row(cx: &mut TestAppContext) {
    let text = format!("fn katlı() {{\n{}}}\n{}", "    gövde();\n".repeat(50), (1..=200).map(|i| format!("satır {i}\n")).collect::<String>());
    let (_wb, ed, cx) = open_file(cx, "scroll-line-fold", &text);
    ed.update(cx, |e, cx| e.toggle_fold_for_test(0, cx));
    cx.run_until_parked();
    scroll(&ed, true, 1, cx);
    let next = first(&ed, cx);
    assert!(next == 51 || next == 52, "the folded function is one row: the next one is the first line after it, not {next}");
}
