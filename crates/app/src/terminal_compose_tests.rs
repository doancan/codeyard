//! Dead keys and input methods, driven as macOS drives them.

use gpui::{Keystroke, Modifiers, TestAppContext, VisualTestContext};

use super::*;

fn setup(cx: &mut TestAppContext) -> (Entity<TerminalView>, &mut VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "compose".into(), cx));
    term.update(cx, |t, _| t.starting = true);
    cx.update(|window, cx| term.read(cx).focus_handle.clone().focus(window));
    cx.run_until_parked();
    (term, cx)
}

/// What was sent since the last call: it is held back until a shell has started.
fn sent(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> String {
    cx.run_until_parked();
    term.update(cx, |t, _| String::from_utf8(std::mem::take(&mut t.pending_input)).unwrap())
}

fn system(term: &Entity<TerminalView>, cx: &mut VisualTestContext, does: impl FnOnce(&mut TerminalView, &mut Window, &mut Context<TerminalView>)) {
    cx.update(|window, cx| term.update(cx, |t, cx| does(t, window, cx)));
}

fn mark(term: &Entity<TerminalView>, cx: &mut VisualTestContext, text: &str) {
    system(term, cx, |t, window, cx| t.replace_and_mark_text_in_range(None, text, None, window, cx));
}

fn marked(term: &Entity<TerminalView>, cx: &mut VisualTestContext) -> Option<Range<usize>> {
    let mut range = None;
    system(term, cx, |t, window, cx| range = t.marked_text_range(window, cx));
    range
}

/// A key with its text, as a keyboard layout gives it.
fn key(key: &str, text: &str, modifiers: Modifiers) -> Keystroke {
    Keystroke { modifiers, key: key.into(), key_char: Some(text.into()) }
}

#[gpui::test]
fn typed_text_comes_once_with_and_without_the_keyboard_protocol(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    for mode in ["", "\x1b[>1u", "\x1b[>7u"] {
        term.update(cx, |t, _| t.feed(mode.as_bytes()));
        // Turkish Q: the letters are keys of their own, Shift gives the capital, Option another character.
        for (k, text, shift) in [("ğ", "ğ", false), ("ı", "ı", false), ("i", "İ", true), ("ş", "ş", false), ("space", " ", false), ("ü", "ü", false)] {
            let stroke = key(k, text, Modifiers { shift, ..Default::default() });
            cx.update(|window, cx| window.dispatch_keystroke(stroke, cx));
        }
        assert_eq!(sent(&term, cx), "ğıİş ü", "{mode:?}");
    }
    // The other keys are sent as before.
    cx.simulate_keystrokes("enter ctrl-c tab");
    assert_eq!(sent(&term, cx), "\r\x1b[99;5u\t");
}

#[gpui::test]
fn a_dead_key_waits_for_its_letter(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    // "kâğıt" on Turkish Q: Shift+3 is a dead circumflex. The layout says "^"; the system marks it.
    let stroke = key("^", "^", Modifiers::default());
    let mut goes_on = false;
    system(&term, cx, |t, window, cx| {
        t.on_key_down(&KeyDownEvent { keystroke: stroke, is_held: false }, window, cx);
        goes_on = t.pending_input.is_empty();
    });
    assert!(goes_on, "left to the system");
    mark(&term, cx, "^");
    assert_eq!((sent(&term, cx).as_str(), marked(&term, cx)), ("", Some(0..1)));
    system(&term, cx, |t, window, cx| t.replace_text_in_range(None, "â", window, cx));
    assert_eq!((sent(&term, cx).as_str(), marked(&term, cx)), ("â", None));
}

#[gpui::test]
fn an_input_method_composes_and_its_text_is_sent_once(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    for text in ["n", "に", "にh", "にほ", "日本"] {
        mark(&term, cx, text);
    }
    assert_eq!((sent(&term, cx).as_str(), marked(&term, cx)), ("", Some(0..2)));
    system(&term, cx, |t, window, cx| {
        assert_eq!(t.text_for_range(1..2, &mut None, window, cx).as_deref(), Some("本"));
        assert_eq!(t.selected_text_range(false, window, cx).unwrap().range, 2..2);
        t.replace_text_in_range(None, "日本", window, cx);
        t.unmark_text(window, cx);
    });
    assert_eq!(sent(&term, cx), "日本");
    // It is taken as it stands when the system lets go of it.
    mark(&term, cx, "é");
    system(&term, cx, |t, window, cx| t.unmark_text(window, cx));
    assert_eq!(sent(&term, cx), "é");
    // Text from elsewhere (dictation, the character picker) cannot press a key.
    system(&term, cx, |t, window, cx| t.replace_text_in_range(None, "ls\r\x1b[A😀", window, cx));
    assert_eq!(sent(&term, cx), "ls[A😀");
}

#[gpui::test]
fn escape_cancels_and_does_not_reach_the_program(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    mark(&term, cx, "に");
    cx.simulate_keystrokes("escape");
    assert_eq!((sent(&term, cx).as_str(), marked(&term, cx)), ("", None));
    // The system ends it first, and then hands the key on.
    mark(&term, cx, "に");
    system(&term, cx, |t, window, cx| {
        t.replace_and_mark_text_in_range(None, "", None, window, cx);
        let escape = KeyDownEvent { keystroke: Keystroke::parse("escape").unwrap(), is_held: false };
        t.on_key_down(&escape, window, cx);
    });
    assert_eq!(sent(&term, cx), "");
    // A dead key alone: macOS gives its accent first.
    for (key, text, bytes) in [("escape", "^", ""), ("enter", "^", "^\r"), ("escape", "한", "한\x1b")] {
        mark(&term, cx, text);
        system(&term, cx, |t, window, cx| {
            t.replace_text_in_range(None, text, window, cx);
            t.on_key_down(&KeyDownEvent { keystroke: Keystroke::parse(key).unwrap(), is_held: false }, window, cx);
        });
        assert_eq!(sent(&term, cx), bytes, "{key}");
    }
    cx.simulate_keystrokes("escape");
    assert_eq!(sent(&term, cx), "\x1b", "the next one is the program's");
}

#[gpui::test]
fn it_is_shown_at_the_cursor_and_inside_the_grid(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    term.update(cx, |t, _| t.feed(format!("{}\x1b[3;5H", "row\r\n".repeat(80)).as_bytes()));
    cx.run_until_parked();
    let place = |cx: &mut VisualTestContext| {
        let mut at = None;
        let bounds = cx.update(|window, _| Bounds::new(Point::default(), window.viewport_size()));
        system(&term, cx, |t, window, cx| at = t.bounds_for_range(0..0, bounds, window, cx));
        let ((origin, cell_w), line_h) = term.read_with(cx, |t, _| (t.grid, t.line_h()));
        let at = at.unwrap().origin;
        (((at.x - origin.x) / cell_w).round() as i32, ((at.y - origin.y) / line_h).round() as i32)
    };
    term.update(cx, |t, _| t.term.scroll_display(Scroll::Delta(20)));
    mark(&term, cx, "に");
    cx.run_until_parked();
    assert_eq!(place(cx), (4, 2), "back at the end, at the cursor");
    let cols = term.read_with(cx, |t, _| t.term.columns());
    term.update(cx, |t, _| t.feed(format!("\x1b[3;{cols}H").as_bytes()));
    mark(&term, cx, "abcdef");
    cx.run_until_parked();
    let (col, row) = place(cx);
    assert!(row == 2 && col > 0 && col <= cols as i32 - 5, "{col} of {cols}");
}

#[gpui::test]
fn another_field_gets_the_keyboard_and_the_text_stays(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    // Only a window in front tells that the keyboard goes elsewhere.
    cx.update(|window, _| window.activate_window());
    mark(&term, cx, "に");
    cx.run_until_parked();
    assert!(marked(&term, cx).is_some());
    cx.dispatch_action(TermFind);
    cx.run_until_parked();
    // Mac apps write it as it stands; elsewhere the other field goes on with it.
    let written = if cfg!(target_os = "macos") { "に" } else { "" };
    assert_eq!((sent(&term, cx).as_str(), marked(&term, cx)), (written, None));
}
