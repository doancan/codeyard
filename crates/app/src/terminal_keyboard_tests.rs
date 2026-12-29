//! Keys as the program gets them: the legacy bytes, the kitty keyboard protocol and the stopgap for Shift+Enter.

use super::keys::{KeyAction, key_to_bytes, kitty_key};
use super::*;
use gpui::{Keystroke, TestAppContext};

fn legacy(key: &str) -> Option<String> {
    key_to_bytes(&Keystroke::parse(key).unwrap(), TermMode::empty()).map(|bytes| String::from_utf8(bytes).unwrap())
}

fn kitty(key: &str, action: KeyAction, flags: u8) -> Option<String> {
    kitty_key(&Keystroke::parse(key).unwrap(), action, TermMode::empty(), flags).map(|bytes| String::from_utf8(bytes).unwrap())
}

#[test]
fn control_keys_without_a_letter_reach_the_program() {
    for (key, want) in [
        ("ctrl-6", "\x1e"),
        ("ctrl-^", "\x1e"),
        ("ctrl-3", "\x1b"),
        ("ctrl-4", "\x1c"),
        ("ctrl-5", "\x1d"),
        ("ctrl-7", "\x1f"),
        ("ctrl-8", "\x7f"),
        ("ctrl-?", "\x7f"),
        ("ctrl-alt-a", "\x1b\x01"),
        ("alt-escape", "\x1b\x1b"),
        ("alt-enter", "\x1b\r"),
        ("f1", "\x1bOP"),
        ("shift-f1", "\x1b[1;2P"),
        ("ctrl-f4", "\x1b[1;5S"),
        ("f5", "\x1b[15~"),
        ("f12", "\x1b[24~"),
        ("f13", "\x1b[25~"),
        ("shift-f20", "\x1b[34;2~"),
    ] {
        assert_eq!(legacy(key).as_deref(), Some(want), "{key}");
    }
    assert_eq!(legacy("f21"), None);
    assert_eq!(legacy("alt-space").as_deref(), Some(if cfg!(target_os = "macos") { " " } else { "\x1b " }));
}

/// The protocol's own examples and its table of keys.
#[test]
fn ambiguous_keys_get_escape_codes_and_text_stays_text() {
    for (key, want) in [
        ("shift-enter", "\x1b[13;2u"),
        ("ctrl-enter", "\x1b[13;5u"),
        ("enter", "\r"),
        ("tab", "\t"),
        ("shift-tab", "\x1b[9;2u"),
        ("backspace", "\x7f"),
        ("ctrl-backspace", "\x1b[127;5u"),
        ("escape", "\x1b[27u"),
        ("ctrl-c", "\x1b[99;5u"),
        ("ctrl-i", "\x1b[105;5u"),
        ("ctrl-shift-i", "\x1b[105;6u"),
        ("ctrl-space", "\x1b[32;5u"),
        ("a", "a"),
        ("space", " "),
        ("up", "\x1b[A"),
        ("shift-up", "\x1b[1;2A"),
        ("pageup", "\x1b[5~"),
        ("f1", "\x1b[P"),
        ("f3", "\x1b[13~"),
        ("f13", "\x1b[57376u"),
        ("ctrl-f5", "\x1b[15;5~"),
    ] {
        assert_eq!(kitty(key, KeyAction::Press, 1).as_deref(), Some(want), "{key}");
    }
    assert_eq!(kitty("ctrl-shift-i", KeyAction::Press, 5).as_deref(), Some("\x1b[105:73;6u"), "with the shifted character");
    let app_cursor = kitty_key(&Keystroke::parse("up").unwrap(), KeyAction::Press, TermMode::APP_CURSOR, 1);
    assert_eq!(app_cursor.as_deref(), Some(&b"\x1b[A"[..]), "one form in every mode");
    // Turkish letters.
    let mut key = Keystroke::parse("ş").unwrap();
    key.key_char = Some("ş".into());
    assert_eq!(kitty_key(&key, KeyAction::Press, TermMode::empty(), 1).as_deref(), Some("ş".as_bytes()));
    assert_eq!(kitty("ctrl-ş", KeyAction::Press, 1).as_deref(), Some("\x1b[351;5u"));
}

#[test]
fn repeats_and_releases_are_told_only_when_asked_for() {
    assert_eq!(kitty("up", KeyAction::Repeat, 1).as_deref(), Some("\x1b[A"));
    assert_eq!(kitty("up", KeyAction::Repeat, 3).as_deref(), Some("\x1b[1;1:2A"));
    assert_eq!(kitty("up", KeyAction::Release, 3).as_deref(), Some("\x1b[1;1:3A"));
    assert_eq!(kitty("ctrl-c", KeyAction::Release, 3).as_deref(), Some("\x1b[99;5:3u"));
    for (key, flags) in [("up", 1), ("a", 3), ("enter", 3), ("shift-enter", 3), ("tab", 3), ("backspace", 3)] {
        assert_eq!(kitty(key, KeyAction::Release, flags), None, "{key}");
    }
}

/// AltGr is Ctrl+Alt on some Windows layouts: the character counts, in both ways of sending keys.
#[test]
fn a_character_typed_with_altgr_is_text() {
    for typed in ["@", "{", "}", "[", "]", "\\", "|", "€", "#", "$"] {
        let mut key = Keystroke::parse("ctrl-alt-q").unwrap();
        key.key_char = Some(typed.into());
        assert_eq!(key_to_bytes(&key, TermMode::empty()).as_deref(), Some(typed.as_bytes()));
        assert_eq!(kitty_key(&key, KeyAction::Press, TermMode::empty(), 7).as_deref(), Some(typed.as_bytes()));
        assert_eq!(kitty_key(&key, KeyAction::Release, TermMode::empty(), 7), None);
    }
}

fn setup(cx: &mut TestAppContext) -> (gpui::Entity<TerminalView>, &mut gpui::VisualTestContext) {
    crate::qa_workbench_tests::globals(cx);
    let (term, cx) = cx.add_window_view(|_, cx| TerminalView::output_only(Arc::new(host::local()), "test".into(), cx));
    term.update_in(cx, |t, window, _| {
        t.starting = true;
        window.focus(&t.focus_handle);
    });
    (term, cx)
}

/// What the program got since the last call.
fn sent(term: &gpui::Entity<TerminalView>, cx: &mut gpui::VisualTestContext) -> String {
    term.update(cx, |t, cx| {
        t.drain_events(cx);
        String::from_utf8(std::mem::take(&mut t.pending_input)).unwrap()
    })
}

fn feed(term: &gpui::Entity<TerminalView>, cx: &mut gpui::VisualTestContext, data: &[u8]) {
    term.update(cx, |t, _| t.feed(data));
}

/// Claude Code's start, as seen on the wire: it asks, then pushes 5; Shift+Enter is then a key of its own.
#[gpui::test]
fn a_program_that_asks_gets_shift_enter_as_its_own_key(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(sent(&term, cx), "\r", "nobody asked");
    feed(&term, cx, b"\x1b[?u\x1b[c");
    let answers = sent(&term, cx);
    assert!(answers.starts_with("\x1b[?0u\x1b[?"), "in the order asked: {answers:?}");
    feed(&term, cx, b"\x1b[>5u\x1b[?u");
    assert_eq!(sent(&term, cx), "\x1b[?5u");
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(sent(&term, cx), "\x1b[13;2u");
    feed(&term, cx, b"\x1b[<u");
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(sent(&term, cx), "\r", "as before once the program is done");
}

#[gpui::test]
fn the_other_screen_and_a_reset_do_not_keep_a_programs_keys(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, b"\x1b[?1049h\x1b[>1u");
    cx.simulate_keystrokes("escape");
    assert_eq!(sent(&term, cx), "\x1b[27u");
    feed(&term, cx, b"\x1b[?1049l");
    cx.simulate_keystrokes("escape");
    assert_eq!(sent(&term, cx), "\x1b", "the shell under it");
    // Inside a synchronized update the screen has changed by the time the request counts.
    feed(&term, cx, b"\x1b[?2026h\x1b[?1049h\x1b[>1u\x1b[?2026l");
    cx.simulate_keystrokes("escape");
    assert_eq!(sent(&term, cx), "\x1b[27u");
    feed(&term, cx, b"\x1bc");
    cx.simulate_keystrokes("escape");
    assert_eq!(sent(&term, cx), "\x1b");
}

/// A program that crashed cannot switch its keys off: the shell gets its own back with the end of the command.
#[gpui::test]
fn the_shell_has_its_keys_back_when_a_command_ends(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    feed(&term, cx, b"\x1b]133;A\x07$ \x1b]133;B\x07agent\r\n\x1b]133;C\x07\x1b[>5u");
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(sent(&term, cx), "\x1b[99;5u");
    feed(&term, cx, b"\x1b]133;D;137\x07\x1b]133;A\x07$ ");
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(sent(&term, cx), "\x03");
}

#[gpui::test]
fn shift_enter_without_the_protocol_is_a_new_line_for_agents_only(cx: &mut TestAppContext) {
    let (term, cx) = setup(cx);
    for (line, want) in [("claude --continue", "\x1b\r"), ("LANG=C /opt/bin/codex", "\x1b\r"), ("vim claude", "\r"), ("cat", "\r")] {
        feed(&term, cx, format!("\x1b]133;A\x07$ \x1b]133;B\x07{line}\r\n\x1b]133;C\x07").as_bytes());
        cx.simulate_keystrokes("shift-enter");
        assert_eq!(sent(&term, cx), want, "{line}");
        feed(&term, cx, b"\x1b]133;D;0\x07");
    }
}
