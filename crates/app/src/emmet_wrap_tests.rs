//! "Emmet: Wrap with Abbreviation…" from the command to the text: the prompt, selections, indentation, undo.

use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::qa_editor_tests::{file, open, setup, text};
use crate::workbench::{Workbench, WrapWithEmmet};

const PAGE: &str = "<body>\n\t<p>one</p>\n\t<p>two</p>\n</body>\n";

fn start_wrap(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wb.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(WrapWithEmmet), cx));
    cx.run_until_parked();
}

fn prompt_open(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    wb.read_with(cx, |wb, _| wb.has_overlay_for_test())
}

/// Opens the prompt, types the abbreviation and confirms it.
fn wrap_with(wb: &Entity<Workbench>, abbreviation: &str, cx: &mut VisualTestContext) {
    start_wrap(wb, cx);
    assert!(prompt_open(wb, cx), "the abbreviation prompt opens");
    cx.simulate_input(abbreviation);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

#[gpui::test]
fn without_a_selection_the_current_line_is_wrapped_and_keeps_its_indent(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &file("emmet-wrap-line", "a.html", PAGE.as_bytes()), cx);
    cx.simulate_keystrokes("down");
    wrap_with(&wb, "section.box", cx);
    assert!(!prompt_open(&wb, cx), "the prompt closes");
    assert_eq!(text(&ed, cx), "<body>\n\t<section class=\"box\"><p>one</p></section>\n\t<p>two</p>\n</body>\n");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&ed, cx), PAGE, "one undo step restores the file");
}

#[gpui::test]
fn a_bare_star_wraps_every_selected_line_in_the_file_indent(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &file("emmet-wrap-lines", "a.html", PAGE.as_bytes()), cx);
    cx.simulate_keystrokes("down shift-down shift-down");
    wrap_with(&wb, "ul>li.item$*", cx);
    assert_eq!(text(&ed, cx), "<body>\n\t<ul>\n\t\t<li class=\"item1\"><p>one</p></li>\n\t\t<li class=\"item2\"><p>two</p></li>\n\t</ul>\n</body>\n");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&ed, cx), PAGE, "the whole command is one undo step");
    cx.simulate_keystrokes("cmd-shift-z");
    assert!(text(&ed, cx).contains("<li class=\"item2\">"), "redo applies it again");
}

#[gpui::test]
fn without_a_star_the_selected_lines_stay_together(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &file("emmet-wrap-block", "a.html", PAGE.as_bytes()), cx);
    cx.simulate_keystrokes("down shift-down shift-down");
    wrap_with(&wb, "div", cx);
    assert_eq!(text(&ed, cx), "<body>\n\t<div>\n\t\t<p>one</p>\n\t\t<p>two</p>\n\t</div>\n</body>\n");
}

#[gpui::test]
fn every_cursor_is_wrapped(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &file("emmet-wrap-cursors", "a.html", PAGE.as_bytes()), cx);
    cx.simulate_keystrokes("down alt-cmd-down");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors().len()), 2);
    wrap_with(&wb, "div", cx);
    assert_eq!(text(&ed, cx), "<body>\n\t<div><p>one</p></div>\n\t<div><p>two</p></div>\n</body>\n");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors().len()), 2, "the cursors stay");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(&ed, cx), PAGE);
}

#[gpui::test]
fn selections_on_one_line_are_each_wrapped(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &file("emmet-wrap-same", "a.html", PAGE.as_bytes()), cx);
    // Both `p` of `<p>one</p>` selected.
    cx.simulate_keystrokes("down right right shift-right cmd-d");
    assert_eq!(ed.read_with(cx, |e, _| e.cursors().len()), 2);
    wrap_with(&wb, "b", cx);
    assert_eq!(text(&ed, cx), "<body>\n\t<<b>p</b>>one</<b>p</b>>\n\t<p>two</p>\n</body>\n");
}

#[gpui::test]
fn crlf_files_stay_crlf(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &file("emmet-wrap-crlf", "a.html", PAGE.replace('\n', "\r\n").as_bytes()), cx);
    cx.simulate_keystrokes("down shift-down shift-down");
    wrap_with(&wb, "ul>li*", cx);
    assert_eq!(text(&ed, cx), "<body>\r\n\t<ul>\r\n\t\t<li><p>one</p></li>\r\n\t\t<li><p>two</p></li>\r\n\t</ul>\r\n</body>\r\n");
}

#[gpui::test]
fn turkish_text_and_spaces_indent(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let page = "<div>\n    şeker\n    çay\n    İğdır\n</div>\n";
    let ed = open(&wb, &file("emmet-wrap-tr", "a.html", page.as_bytes()), cx);
    cx.simulate_keystrokes("down shift-down shift-down shift-down");
    wrap_with(&wb, "ul>li*", cx);
    assert_eq!(text(&ed, cx), "<div>\n    <ul>\n        <li>şeker</li>\n        <li>çay</li>\n        <li>İğdır</li>\n    </ul>\n</div>\n");
}

#[gpui::test]
fn an_invalid_abbreviation_keeps_the_prompt_and_the_text(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &file("emmet-wrap-bad", "a.html", PAGE.as_bytes()), cx);
    cx.simulate_keystrokes("down");
    for bad in ["div>", "img", "div*200>div*200>div*200"] {
        wrap_with(&wb, bad, cx);
        assert!(prompt_open(&wb, cx), "{bad}: the prompt stays open");
        assert_eq!(text(&ed, cx), PAGE, "{bad}: nothing is edited");
        cx.simulate_keystrokes("escape");
    }
    assert!(!prompt_open(&wb, cx));
    let reason = ed.update(cx, |e, cx| e.wrap_with_emmet("div>", cx)).unwrap_err();
    assert_eq!(reason, "Not a valid Emmet abbreviation.");
    assert_eq!(ed.update(cx, |e, cx| e.wrap_with_emmet("  ", cx)).unwrap_err(), "Type an abbreviation");
    assert_eq!(text(&ed, cx), PAGE);
}

#[gpui::test]
fn style_sheets_and_other_files_say_why_there_is_no_prompt(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    for (name, body) in [("a.css", "a { color: red; }\n"), ("a.txt", "hello\n")] {
        let ed = open(&wb, &file("emmet-wrap-none", name, body.as_bytes()), cx);
        start_wrap(&wb, cx);
        assert!(!prompt_open(&wb, cx), "{name}: no prompt");
        assert!(ed.read_with(cx, |e, _| e.emmet_wrap_unavailable()).is_some(), "{name}");
        assert_eq!(text(&ed, cx), body);
    }
}

#[gpui::test]
fn a_large_selection_wraps_as_one_block(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    let body = "<p>line</p>\n".repeat(20_000);
    let ed = open(&wb, &file("emmet-wrap-large", "a.html", body.as_bytes()), cx);
    cx.simulate_keystrokes("cmd-a");
    wrap_with(&wb, "div", cx);
    let wrapped = text(&ed, cx);
    assert!(wrapped.starts_with("<div>\n"), "{:?}", &wrapped[..40]);
    assert!(wrapped.ends_with("</p>\n</div>\n"));
    assert_eq!(wrapped.matches("<p>line</p>").count(), 20_000);
    // A per-line repeat over that many lines is refused, not half done.
    cx.simulate_keystrokes("cmd-z cmd-a");
    wrap_with(&wb, "li*", cx);
    assert!(prompt_open(&wb, cx));
    assert_eq!(text(&ed, cx), body);
}
