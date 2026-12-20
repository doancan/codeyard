//! Mirrored snippet stops in a real editor: the same `$1` in several places is one stop. The caret stays in its first
//! place and every other place repeats what is typed there, so completion and format-on-type keep working as with one
//! caret; the typed text and its copies are one undo step.

use gpui::{Entity, EntityInputHandler, TestAppContext, VisualTestContext};

use super::*;
use crate::workbench::Workbench;

/// A workbench with `src/ayna.rs` open, reading `text`.
fn open_file<'a>(cx: &'a mut TestAppContext, name: &str, text: &str) -> (Entity<Workbench>, Entity<EditorView>, &'a mut VisualTestContext) {
    let dir = crate::qa_workbench_tests::project(name);
    let file = dir.join("src/ayna.rs");
    std::fs::write(&file, text).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    crate::qa_workbench_tests::open_in(&wb, &file, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    (wb, ed, cx)
}

fn text(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    ed.read_with(cx, |e, _| e.text())
}

#[gpui::test]
fn typing_in_a_stop_writes_every_place_of_it(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "snippet-mirror-typing", "");
    ed.update(cx, |e, cx| e.insert_snippet("let ${1:ad} = $1 + ${2:b} * $1;$0", cx));
    assert_eq!(text(&ed, cx), "let ad = ad + b * ad;", "every place starts with the placeholder's text");
    assert_eq!(ed.read_with(cx, |e, _| e.selections_for_test()), vec![4..6], "one caret: the first place is selected");
    cx.simulate_input("İş🙂");
    assert_eq!(text(&ed, cx), "let İş🙂 = İş🙂 + b * İş🙂;");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors_for_test()), vec![7], "the caret stays after the typed text");
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&ed, cx), "let İş = İş + b * İş;", "deleting is repeated too");
    cx.simulate_keystrokes("tab");
    assert_eq!(ed.read_with(cx, |e, _| e.selections_for_test()), vec![14..15], "Tab goes on to the next stop");
    cx.simulate_input("c");
    assert_eq!(text(&ed, cx), "let İş = İş + c * İş;", "a stop with one place changes alone");
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(ed.read_with(cx, |e, _| e.selections_for_test()), vec![4..6], "Shift+Tab selects the typed text of the first stop");
    cx.simulate_input("x");
    assert_eq!(text(&ed, cx), "let x = x + c * x;", "back on it, its places follow again");
    cx.simulate_keystrokes("tab tab");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors_for_test()), vec![18], "the last Tab ends at $0");
    cx.simulate_input("y");
    assert_eq!(text(&ed, cx), "let x = x + c * x;y", "after the session, typing is plain again");
}

#[gpui::test]
fn empty_places_side_by_side_fill_in_order(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "snippet-mirror-adjacent", "");
    ed.update(cx, |e, cx| e.insert_snippet("$1$1-$1$0", cx));
    assert_eq!(text(&ed, cx), "-");
    cx.simulate_input("ab");
    assert_eq!(text(&ed, cx), "abab-ab");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors_for_test()), vec![2], "the caret is not pushed by a copy right after it");
}

#[gpui::test]
fn undo_takes_back_the_typed_text_and_its_copies_together(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "snippet-mirror-undo", "");
    ed.update(cx, |e, cx| e.insert_snippet("f($1, $1)$0", cx));
    cx.simulate_input("ç");
    assert_eq!(text(&ed, cx), "f(ç, ç)");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&ed, cx), "f(, )", "one undo step for the letter and its copy");
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(text(&ed, cx), "f(ç, ç)", "redo brings both back");
    cx.simulate_input("ö");
    assert_eq!(text(&ed, cx), "f(çö, ç)", "after undo or redo the session is over: typing goes to one place");
}

#[gpui::test]
fn a_second_caret_or_esc_stops_the_copying(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "snippet-mirror-esc", "");
    ed.update(cx, |e, cx| e.insert_snippet("$1 $1$0", cx));
    cx.simulate_keystrokes("escape");
    cx.simulate_input("a");
    assert_eq!(text(&ed, cx), "a ", "Esc ends the session");
    ed.update(cx, |e, cx| e.set_selections_for_test(&[0..0], cx));
    ed.update(cx, |e, cx| e.insert_snippet("$1|$1$0", cx));
    ed.update(cx, |e, cx| e.set_selections_for_test(&[0..0, 1..1], cx));
    cx.simulate_input("z");
    assert_eq!(text(&ed, cx), "z|za ", "with two carets each one types once, nothing is copied");
}

#[gpui::test]
fn an_accepted_suggestion_reaches_every_place(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "snippet-mirror-complete", "uzunkelime\n");
    ed.update(cx, |e, cx| e.set_selections_for_test(&[11..11], cx));
    ed.update(cx, |e, cx| e.insert_snippet("$1 = $1;${2:son}$0", cx));
    cx.simulate_input("uz");
    cx.run_until_parked();
    let labels = ed.read_with(cx, |e, _| e.completion_labels());
    assert_eq!(labels, Some(vec!["uzunkelime".to_string()]), "suggestions still open in a mirrored stop, without its copy `uz`");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&ed, cx), "uzunkelime\nuzunkelime = uzunkelime;son");
    cx.simulate_keystrokes("tab");
    assert_eq!(ed.read_with(cx, |e, _| e.selections_for_test()), vec![35..38], "the snippet goes on after the suggestion");
}

#[gpui::test]
fn a_word_typed_elsewhere_is_still_suggested(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "snippet-mirror-words", "uz uzun\n");
    ed.update(cx, |e, cx| e.set_selections_for_test(&[8..8], cx));
    cx.simulate_input("uz");
    cx.run_until_parked();
    let labels = ed.read_with(cx, |e, _| e.completion_labels()).unwrap_or_default();
    assert!(labels.contains(&"uz".to_string()) && labels.contains(&"uzun".to_string()), "outside a snippet a word equal to the typed one stays: {labels:?}");
}

#[gpui::test]
fn undo_in_a_snippet_without_copies_keeps_tab_going(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "snippet-plain-undo", "");
    ed.update(cx, |e, cx| e.insert_snippet("fn ${1:ad}(${2:args})$0", cx));
    cx.simulate_input("x");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&ed, cx), "fn ad(args)");
    cx.simulate_keystrokes("tab");
    assert_eq!(ed.read_with(cx, |e, _| e.selections_for_test()), vec![6..10], "Tab still goes to the next stop");
}

#[gpui::test]
fn a_dead_key_in_a_mirrored_stop_is_copied_once_and_undone_at_once(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "snippet-mirror-dead-key", "");
    ed.update(cx, |e, cx| e.insert_snippet("$1 = $1$0", cx));
    ed.update_in(cx, |e, window, cx| e.replace_and_mark_text_in_range(None, "¨", None, window, cx));
    assert_eq!(text(&ed, cx), "¨ = ", "nothing is copied while composing");
    ed.update_in(cx, |e, window, cx| e.replace_text_in_range(None, "ü", window, cx));
    assert_eq!(text(&ed, cx), "ü = ü");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&ed, cx), " = ", "one undo takes the composed letter and its copy");
}
