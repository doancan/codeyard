//! Markdown authoring on a real editor: Enter in a list item, and a URL pasted over selected text.

use std::ops::Range;

use gpui::{ClipboardItem, Entity, TestAppContext, VisualTestContext};

use crate::editor::{EditorView, Newline, Paste, SCANNED_LINES, Undo};
use crate::qa_workbench_tests::{fresh, open, setup};
use crate::settings::Settings;
use crate::workbench::Workbench;

fn editor<'a>(cx: &'a mut TestAppContext, name: &str, file_name: &str, content: &str) -> (Entity<Workbench>, Entity<EditorView>, &'a mut VisualTestContext) {
    let dir = fresh(name);
    let file = dir.join(file_name);
    std::fs::write(&file, content).unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &file, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    wb.update_in(cx, |wb, window, cx| wb.focus_active_editor(window, cx));
    (wb, ed, cx)
}

fn text(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    ed.read_with(cx, |e, _| e.text())
}

fn select(ed: &Entity<EditorView>, cx: &mut VisualTestContext, ranges: &[Range<usize>]) {
    ed.update(cx, |e, cx| e.set_selections_for_test(ranges, cx));
}

fn enter_at(content: &str, cursors: &[usize], cx: &mut TestAppContext, name: &str) -> (String, Vec<usize>) {
    let (_wb, ed, cx) = editor(cx, name, "notes.md", content);
    let ranges: Vec<Range<usize>> = cursors.iter().map(|&c| c..c).collect();
    select(&ed, cx, &ranges);
    cx.dispatch_action(Newline);
    (text(&ed, cx), ed.read_with(cx, |e, _| e.cursors_for_test()))
}

#[gpui::test]
fn enter_continues_bullets_numbers_and_tasks(cx: &mut TestAppContext) {
    assert_eq!(enter_at("- a", &[3], cx, "md-bullet"), ("- a\n- ".into(), vec![6]));
    assert_eq!(enter_at("  1. çay", &[8], cx, "md-number"), ("  1. çay\n  2. ".into(), vec![14]));
    assert_eq!(enter_at("- [x] done", &[10], cx, "md-task"), ("- [x] done\n- [ ] ".into(), vec![17]));
}

#[gpui::test]
fn enter_inside_the_item_splits_it(cx: &mut TestAppContext) {
    assert_eq!(enter_at("- çay evi\n", &[5], cx, "md-split"), ("- çay\n-  evi\n".into(), vec![8]));
}

#[gpui::test]
fn enter_on_an_empty_item_ends_the_list_and_keeps_the_indentation(cx: &mut TestAppContext) {
    assert_eq!(enter_at("- a\n- ", &[6], cx, "md-empty"), ("- a\n".into(), vec![4]));
    assert_eq!(enter_at("- a\n  - [ ] ", &[12], cx, "md-empty-nested"), ("- a\n  ".into(), vec![6]));
}

#[gpui::test]
fn every_cursor_continues_its_own_list_in_one_undo_step(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = editor(cx, "md-multi", "notes.md", "- a\n\n1. b\n");
    select(&ed, cx, &[3..3, 9..9]);
    cx.dispatch_action(Newline);
    assert_eq!(text(&ed, cx), "- a\n- \n\n1. b\n2. \n");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors_for_test()), vec![6, 16]);
    cx.dispatch_action(Undo);
    assert_eq!(text(&ed, cx), "- a\n\n1. b\n", "one undo reverts both");
}

#[gpui::test]
fn undoing_an_enter_restores_the_cursors_as_they_were(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = editor(cx, "md-undo-clear", "notes.md", "- a\n- ");
    select(&ed, cx, &[6..6]);
    cx.dispatch_action(Newline);
    assert_eq!(text(&ed, cx), "- a\n");
    cx.dispatch_action(Undo);
    assert_eq!(text(&ed, cx), "- a\n- ");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors_for_test()), vec![6], "no selection is left on the marker");
    assert_eq!(ed.read_with(cx, |e, _| e.selections_for_test()), vec![6..6]);
}

#[gpui::test]
fn undoing_an_enter_with_several_cursors_restores_all_of_them(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = editor(cx, "md-undo-multi", "notes.md", "- a\n- \n\n1. b\n2. ");
    select(&ed, cx, &[6..6, 16..16]);
    cx.dispatch_action(Newline);
    assert_eq!(text(&ed, cx), "- a\n\n\n1. b\n");
    cx.dispatch_action(Undo);
    assert_eq!(text(&ed, cx), "- a\n- \n\n1. b\n2. ");
    assert_eq!(ed.read_with(cx, |e, _| e.selections_for_test()), vec![6..6, 16..16]);
}

#[gpui::test]
fn a_fence_inside_a_list_item_keeps_enter_plain(cx: &mut TestAppContext) {
    let doc = "- item\n\n    ```\n    - a";
    assert_eq!(enter_at(doc, &[doc.chars().count()], cx, "md-fence-indented").0, format!("{doc}\n    "));
    let closed = "- item\n\n    ```\n    x\n    ```\n- b";
    assert_eq!(enter_at(closed, &[closed.chars().count()], cx, "md-fence-indented-closed").0, format!("{closed}\n- "));
}

#[gpui::test]
fn a_huge_document_is_scanned_once_and_a_too_long_one_stays_plain(cx: &mut TestAppContext) {
    let body = "- a\n".repeat(100_000);
    let doc = format!("{body}- b");
    // Counted, not timed: a busy machine is slow with any document. Two cursors do not scan twice.
    let (out, _) = enter_at(&doc, &[3, doc.chars().count()], cx, "md-large");
    assert!(out.starts_with("- a\n- \n") && out.ends_with("- b\n- "), "both lists continued");
    assert_eq!(SCANNED_LINES.take(), 100_001, "every line up to the last cursor, once");
    let long = format!("{}- b", "- a\n".repeat(200_010));
    assert!(enter_at(&long, &[long.chars().count()], cx, "md-too-long").0.ends_with("- b\n"), "too long to tell: a plain break");
    assert_eq!(SCANNED_LINES.take(), 0, "and not scanned at all");
}

#[gpui::test]
fn a_cursor_outside_a_list_makes_every_cursor_an_ordinary_break(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = editor(cx, "md-mixed", "notes.md", "- a\n  text\n");
    select(&ed, cx, &[3..3, 10..10]);
    cx.dispatch_action(Newline);
    assert_eq!(text(&ed, cx), "- a\n\n  text\n  \n", "the second break keeps its indentation, the first gets no marker");
}

#[gpui::test]
fn two_cursors_on_one_line_are_ordinary_breaks(cx: &mut TestAppContext) {
    assert_eq!(enter_at("- a b", &[3, 5], cx, "md-same-line").0, "- a\n b\n");
}

#[gpui::test]
fn selected_text_is_replaced_by_an_ordinary_break(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = editor(cx, "md-selection", "notes.md", "- abc");
    select(&ed, cx, &[2..5]);
    cx.dispatch_action(Newline);
    assert_eq!(text(&ed, cx), "- \n");
}

#[gpui::test]
fn code_blocks_and_other_languages_are_left_alone(cx: &mut TestAppContext) {
    assert_eq!(enter_at("```\n- a", &[7], cx, "md-fence").0, "```\n- a\n");
    assert_eq!(enter_at("```\n- a\n```\n- b", &[15], cx, "md-fence-closed").0, "```\n- a\n```\n- b\n- ");
    let (_wb, ed, cx) = editor(cx, "md-txt", "notes.txt", "- a");
    select(&ed, cx, &[3..3]);
    cx.dispatch_action(Newline);
    assert_eq!(text(&ed, cx), "- a\n");
}

#[gpui::test]
fn the_setting_turns_list_continuation_off(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = editor(cx, "md-off", "notes.md", "- a");
    cx.update(|_, cx| cx.global_mut::<Settings>().markdown_list_continuation = false);
    select(&ed, cx, &[3..3]);
    cx.dispatch_action(Newline);
    assert_eq!(text(&ed, cx), "- a\n");
}

#[gpui::test]
fn crlf_files_keep_their_line_endings(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = editor(cx, "md-crlf", "notes.md", "- a\r\n- b\r\n");
    select(&ed, cx, &[3..3]);
    cx.dispatch_action(Newline);
    assert_eq!(text(&ed, cx), "- a\r\n- \r\n- b\r\n");
    select(&ed, cx, &[6..6]);
    cx.dispatch_action(Newline);
    assert_eq!(text(&ed, cx), "- a\r\n\r\n- b\r\n", "the empty item is cleared");
}

fn paste(content: &str, selections: &[Range<usize>], clipboard: &str, cx: &mut TestAppContext, name: &str) -> (String, Vec<usize>) {
    let (_wb, ed, cx) = editor(cx, name, "notes.md", content);
    select(&ed, cx, selections);
    cx.write_to_clipboard(ClipboardItem::new_string(clipboard.into()));
    cx.dispatch_action(Paste);
    (text(&ed, cx), ed.read_with(cx, |e, _| e.cursors_for_test()))
}

#[gpui::test]
fn a_url_over_selected_text_makes_a_link(cx: &mut TestAppContext) {
    assert_eq!(paste("çay evi", &[0..3], "https://example.com/ç?a=1", cx, "md-link"), ("[çay](https://example.com/ç?a=1) evi".into(), vec![32]));
}

#[gpui::test]
fn every_selection_becomes_a_link_and_empty_cursors_get_the_url(cx: &mut TestAppContext) {
    let (text, cursors) = paste("one two three", &[0..3, 4..7, 13..13], "https://a.com", cx, "md-link-multi");
    assert_eq!(text, "[one](https://a.com) [two](https://a.com) threehttps://a.com");
    assert_eq!(cursors.len(), 3);
}

#[gpui::test]
fn the_link_is_one_undo_step(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = editor(cx, "md-link-undo", "notes.md", "a b");
    select(&ed, cx, &[0..1, 2..3]);
    cx.write_to_clipboard(ClipboardItem::new_string("https://a.com".into()));
    cx.dispatch_action(Paste);
    cx.dispatch_action(Undo);
    assert_eq!(text(&ed, cx), "a b");
}

#[gpui::test]
fn code_is_never_turned_into_a_link(cx: &mut TestAppContext) {
    assert_eq!(paste("```\nabc\n```", &[4..7], "https://a.com", cx, "md-link-fence").0, "```\nhttps://a.com\n```");
    assert_eq!(paste("a `b c` d", &[3..4], "https://a.com", cx, "md-link-inline").0, "a `https://a.com c` d");
    assert_eq!(paste("`x` abc", &[4..7], "https://a.com", cx, "md-link-after-code").0, "`x` [abc](https://a.com)");
}

#[gpui::test]
fn a_selected_url_is_replaced_not_wrapped(cx: &mut TestAppContext) {
    assert_eq!(paste("see https://old.com now", &[4..19], "https://new.com", cx, "md-link-url").0, "see https://new.com now");
}

#[gpui::test]
fn other_pastes_stay_plain(cx: &mut TestAppContext) {
    assert_eq!(paste("abc", &[0..3], "not a url", cx, "md-plain").0, "not a url");
    assert_eq!(paste("abc", &[3..3], "https://a.com", cx, "md-cursor").0, "abchttps://a.com", "no selection, no link");
    assert_eq!(paste("a\nb", &[0..3], "https://a.com", cx, "md-lines").0, "https://a.com", "several lines cannot be link text");
    assert_eq!(paste("a]b", &[0..3], "https://a.com", cx, "md-bracket").0, "https://a.com");
}

#[gpui::test]
fn the_setting_and_the_language_decide_whether_a_url_becomes_a_link(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = editor(cx, "md-link-off", "notes.md", "abc");
    cx.update(|_, cx| cx.global_mut::<Settings>().markdown_paste_url_as_link = false);
    select(&ed, cx, &[0..3]);
    cx.write_to_clipboard(ClipboardItem::new_string("https://a.com".into()));
    cx.dispatch_action(Paste);
    assert_eq!(text(&ed, cx), "https://a.com");
    let (_wb, ed, cx) = editor(cx, "md-link-txt", "notes.txt", "abc");
    select(&ed, cx, &[0..3]);
    cx.write_to_clipboard(ClipboardItem::new_string("https://a.com".into()));
    cx.dispatch_action(Paste);
    assert_eq!(text(&ed, cx), "https://a.com");
}
