//! Overloads in the signature popup: ↑/↓ walk them while it is open (wrapping around), the popup shows which one of how
//! many, a fresh answer for the same call keeps the one chosen, and the keys stay the caret's when there is nothing to
//! choose.

use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::json;

use super::*;
use crate::workbench::Workbench;

fn open_file<'a>(cx: &'a mut TestAppContext, name: &str, text: &str) -> (Entity<Workbench>, Entity<EditorView>, &'a mut VisualTestContext) {
    let dir = crate::qa_workbench_tests::project(name);
    let file = dir.join("src/imza.rs");
    std::fs::write(&file, text).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    crate::qa_workbench_tests::open_in(&wb, &file, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    (wb, ed, cx)
}

/// Three overloads of `çiz`, the server pointing at `active` and the second parameter.
fn answer(active: usize) -> serde_json::Value {
    json!({
        "signatures": [
            { "label": "çiz(nokta: Nokta)", "parameters": [{ "label": "nokta: Nokta" }] },
            { "label": "çiz(x: i32, y: i32)", "parameters": [{ "label": "x: i32" }, { "label": "y: i32" }] },
            { "label": "çiz(x: f64, y: f64, ölçek: f64)", "parameters": [{ "label": "x: f64" }, { "label": "y: f64" }, { "label": "ölçek: f64" }] }
        ],
        "activeSignature": active,
        "activeParameter": 1
    })
}

fn shown(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> Option<(String, Option<(usize, usize)>)> {
    ed.read_with(cx, |e, _| e.signature_text().map(|t| (t, e.signature_overload())))
}

#[gpui::test]
fn arrows_walk_the_overloads_and_wrap(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "signature-overloads", "çiz(1, 2)\nikinci satır\n");
    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(0, 6, cx));
    ed.update(cx, |e, cx| e.receive_signature_for_test(&answer(1), cx));
    assert_eq!(shown(&ed, cx), Some(("çiz(x: i32, [y: i32])".into(), Some((2, 3)))), "the server's choice, as 2 of 3");
    cx.simulate_keystrokes("down");
    assert_eq!(shown(&ed, cx), Some(("çiz(x: f64, [y: f64], ölçek: f64)".into(), Some((3, 3)))));
    cx.simulate_keystrokes("down");
    assert_eq!(shown(&ed, cx), Some(("çiz(nokta: Nokta)".into(), Some((1, 3)))), "past the last: the first, its only parameter not bold");
    cx.simulate_keystrokes("up");
    assert_eq!(shown(&ed, cx).map(|s| s.1), Some(Some((3, 3))), "before the first: the last");
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_position()), (1, 7), "the caret did not move");
    // A new answer for the same call (typing refreshes it) keeps the overload chosen by hand, also when the parameter
    // being typed moves on.
    ed.update(cx, |e, cx| e.receive_signature_for_test(&answer(1), cx));
    assert_eq!(shown(&ed, cx).map(|s| s.1), Some(Some((3, 3))));
    let mut next_parameter = answer(1);
    next_parameter["activeParameter"] = json!(2);
    ed.update(cx, |e, cx| e.receive_signature_for_test(&next_parameter, cx));
    assert_eq!(shown(&ed, cx), Some(("çiz(x: f64, y: f64, [ölçek: f64])".into(), Some((3, 3)))));
    // A different set of signatures is another call: the server's choice again.
    let other = json!({ "signatures": [{ "label": "a()" }, { "label": "a(b: u8)" }], "activeSignature": 0 });
    ed.update(cx, |e, cx| e.receive_signature_for_test(&other, cx));
    assert_eq!(shown(&ed, cx), Some(("a()".into(), Some((1, 2)))));
    cx.simulate_keystrokes("escape");
    assert_eq!(shown(&ed, cx), None, "Esc closes it");
    cx.simulate_keystrokes("down");
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_position()), (2, 7), "closed, ↓ moves the caret again");
}

#[gpui::test]
fn a_single_signature_leaves_the_arrows_to_the_caret(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "signature-single", "f(1)\nikinci\n");
    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(0, 2, cx));
    let one = json!({ "signatures": [{ "label": "f(a: u8)", "parameters": [{ "label": "a: u8" }] }] });
    ed.update(cx, |e, cx| e.receive_signature_for_test(&one, cx));
    assert_eq!(shown(&ed, cx), Some(("f([a: u8])".into(), None)), "no counter for one signature");
    cx.simulate_keystrokes("down");
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_position()), (2, 3), "↓ moves the caret");
    assert_eq!(shown(&ed, cx), None, "and moving closes the popup");
}

#[gpui::test]
fn an_empty_or_odd_answer_shows_nothing(cx: &mut TestAppContext) {
    let (_wb, ed, cx) = open_file(cx, "signature-empty", "f()\n");
    for v in [json!({ "signatures": [] }), json!(null), json!({ "signatures": [{ "label": "f()" }], "activeSignature": 9 })] {
        ed.update(cx, |e, cx| e.receive_signature_for_test(&v, cx));
        let expected = if v["activeSignature"] == 9 { Some(("f()".to_string(), None)) } else { None };
        assert_eq!(shown(&ed, cx), expected, "{v}");
    }
}
