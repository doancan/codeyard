//! Palette commands that rewrite text around the cursors (number stepping) and fold additions, on a real editor.

use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::editor::EditorView;
use crate::qa_workbench_tests::{fresh, open, setup};
use crate::workbench::Workbench;

fn editor<'a>(cx: &'a mut TestAppContext, name: &str, content: &str) -> (Entity<Workbench>, Entity<EditorView>, &'a mut VisualTestContext) {
    let dir = fresh(name);
    let file = dir.join("sample.txt");
    std::fs::write(&file, content).unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &file, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    wb.update_in(cx, |wb, window, cx| wb.focus_active_editor(window, cx));
    (wb, ed, cx)
}

fn run(wb: &Entity<Workbench>, cx: &mut VisualTestContext, command: &str) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
    cx.run_until_parked();
}

fn text(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    ed.read_with(cx, |e, _| e.text())
}

fn select(ed: &Entity<EditorView>, cx: &mut VisualTestContext, ranges: &[std::ops::Range<usize>]) {
    ed.update(cx, |e, cx| e.set_selections_for_test(ranges, cx));
}

#[gpui::test]
fn increment_steps_the_number_at_every_cursor_in_one_undo_step(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "inc-multi", "a 9 b\nc -1 d\nçay 0.9\nnone\n");
    select(&ed, cx, &[2..2, 8..8, 17..17, 21..21]);
    run(&wb, cx, "Editor: Increment Number by 1");
    assert_eq!(text(&ed, cx), "a 10 b\nc 0 d\nçay 1.9\nnone\n");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors_for_test()).len(), 4, "the cursors stay");
    run(&wb, cx, "Editor: Decrement Number by 10");
    assert_eq!(text(&ed, cx), "a 0 b\nc -10 d\nçay -8.1\nnone\n");
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Editor: Undo", window, cx));
    assert_eq!(text(&ed, cx), "a 10 b\nc 0 d\nçay 1.9\nnone\n", "one undo reverts the whole command");
}

#[gpui::test]
fn increment_by_a_tenth_keeps_digits_and_selections_step_each_line(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "inc-tenth", "v 0.9\nw 009\n3\n");
    select(&ed, cx, &[0..11]);
    run(&wb, cx, "Editor: Increment Number by 0.1");
    assert_eq!(text(&ed, cx), "v 1.0\nw 009.1\n3\n");
}

#[gpui::test]
fn a_command_without_a_number_makes_no_edit(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "inc-none", "0x1F 1e5 abc\n");
    for at in [0, 3, 5, 6, 9] {
        select(&ed, cx, &[at..at]);
        run(&wb, cx, "Editor: Increment Number by 1");
    }
    assert_eq!(text(&ed, cx), "0x1F 1e5 abc\n");
    assert!(!ed.read_with(cx, |e, _| e.history_for_test().0), "no undo step was recorded");
}

#[gpui::test]
fn increment_keeps_crlf_line_endings(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "inc-crlf", "n 1\r\nn 2\r\n");
    select(&ed, cx, &[0..9]);
    run(&wb, cx, "Editor: Increment Number by 10");
    assert_eq!(text(&ed, cx), "n 11\r\nn 12\r\n");
}

#[gpui::test]
fn remove_brackets_keeps_the_content_for_every_cursor_in_one_undo_step(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "brackets-multi", "f(a, [b])\r\nçay {şeker}\r\n");
    // After `a`, after `b` (the nearest pair is the square one), and inside the Turkish word.
    select(&ed, cx, &[3..3, 7..7, 17..17]);
    run(&wb, cx, "Editor: Remove Brackets");
    assert_eq!(text(&ed, cx), "fa, b\r\nçay şeker\r\n");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors_for_test()).len(), 3, "the cursors stay");
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Editor: Undo", window, cx));
    assert_eq!(text(&ed, cx), "f(a, [b])\r\nçay {şeker}\r\n");
}

#[gpui::test]
fn remove_brackets_outside_any_pair_changes_nothing(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "brackets-none", "a, b (c)\n");
    select(&ed, cx, &[1..1]);
    run(&wb, cx, "Editor: Remove Brackets");
    assert_eq!(text(&ed, cx), "a, b (c)\n");
    assert!(!ed.read_with(cx, |e, _| e.history_for_test().0), "no undo step was recorded");
}

const REGIONS: &str = "// region A\na\n// region B\nb\n// endregion\n// endregion\ntail\n// region lone\n";

fn folded(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<usize> {
    ed.read_with(cx, |e, _| e.folded_lines_for_test())
}

#[gpui::test]
fn fold_all_regions_folds_only_balanced_marker_pairs(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "fold-regions", REGIONS);
    select(&ed, cx, &[54..54]);
    run(&wb, cx, "Editor: Fold All Regions");
    assert_eq!(folded(&ed, cx), [0, 2], "nested pair included, the unpaired start (line 7) ignored");
    // The markers follow edits: closing the lone region makes it foldable.
    ed.update(cx, |e, cx| e.replace_all_text_for_test("// region\nx\n// endregion\n", cx));
    run(&wb, cx, "Editor: Unfold All");
    run(&wb, cx, "Editor: Fold All Regions");
    assert_eq!(folded(&ed, cx), [0]);
}

#[gpui::test]
fn a_large_document_rescans_its_region_markers_after_a_pause_not_on_every_edit(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "fold-regions-large", "x\n");
    let large = format!("// region\n{}// endregion\n", "x\n".repeat(140_000));
    ed.update(cx, |e, cx| e.replace_all_text_for_test(&large, cx));
    run(&wb, cx, "Editor: Fold All Regions");
    assert_eq!(folded(&ed, cx), Vec::<usize>::new(), "the scan of a large document waits for a pause in typing");
    cx.executor().advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
    run(&wb, cx, "Editor: Fold All Regions");
    assert_eq!(folded(&ed, cx), [0], "the markers are found once typing pauses");
}

#[gpui::test]
fn toggle_fold_folds_and_unfolds_the_region_at_the_cursor(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "fold-toggle", REGIONS);
    select(&ed, cx, &[26..26]); // on `b`: the innermost region is B
    run(&wb, cx, "Editor: Toggle Fold");
    assert_eq!(folded(&ed, cx), [2]);
    select(&ed, cx, &[14..14]); // on the folded header
    run(&wb, cx, "Editor: Toggle Fold");
    assert_eq!(folded(&ed, cx), Vec::<usize>::new());
}

#[gpui::test]
fn fold_all_except_selected_keeps_the_regions_around_the_cursor_open(cx: &mut TestAppContext) {
    let (wb, ed, cx) = editor(cx, "fold-except", REGIONS);
    select(&ed, cx, &[26..26]);
    run(&wb, cx, "Editor: Fold All Except Selected");
    assert_eq!(folded(&ed, cx), Vec::<usize>::new(), "A and B both contain the cursor");
    select(&ed, cx, &[54..54]);
    run(&wb, cx, "Editor: Fold All Except Selected");
    assert_eq!(folded(&ed, cx), [0, 2]);
}
