//! The keystroke display in a real workbench: it is a runtime toggle, shows what `screencast.mode` says, and keeps quiet while
//! a hidden input or (for typed text) a terminal has the keyboard.

use gpui::{Entity, Keystroke, TestAppContext, VisualTestContext};
use host::askpass::{AskKind, AskRequest};

use super::*;

fn setup(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    crate::qa_workbench_tests::setup(cx)
}

fn turn_on(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Help: Toggle Keystroke Display", window, cx));
    cx.run_until_parked();
}

fn mode(cx: &mut VisualTestContext, mode: crate::screencast::Mode) {
    cx.update(|_, cx| cx.global_mut::<Settings>().screencast_mode = mode);
}

fn shown(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    wb.read_with(cx, |wb, cx| wb.keystrokes_shown(cx))
}

fn label(spec: &str) -> String {
    crate::commands::format_keystroke(&Keystroke::parse(spec).unwrap())
}

fn ask(wb: &Entity<Workbench>, cx: &mut VisualTestContext, kind: AskKind) {
    let (tx, _rx) = std::sync::mpsc::channel();
    wb.update_in(cx, |wb, window, cx| wb.ask(AskRequest { kind, prompt: "deploy@node-dev's password:".into() }, tx, window, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn it_is_off_until_the_command_turns_it_on_and_off_again(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    assert!(!wb.read_with(cx, |wb, _| wb.keystroke_display_on()));
    cx.simulate_keystrokes("ctrl-k");
    assert!(shown(&wb, cx).is_empty(), "nothing is listened to while it is off");

    turn_on(&wb, cx);
    assert!(wb.read_with(cx, |wb, _| wb.keystroke_display_on()));
    cx.simulate_keystrokes("ctrl-k ctrl-s");
    assert_eq!(shown(&wb, cx), [label("ctrl-k"), label("ctrl-s")]);

    turn_on(&wb, cx);
    assert!(!wb.read_with(cx, |wb, _| wb.keystroke_display_on()));
    assert!(shown(&wb, cx).is_empty(), "turning it off takes the keys off the screen");
    cx.simulate_keystrokes("ctrl-k");
    assert!(shown(&wb, cx).is_empty());
}

#[gpui::test]
fn shortcuts_mode_leaves_typed_characters_out(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    turn_on(&wb, cx);
    cx.simulate_input("merhaba şifre");
    assert!(shown(&wb, cx).is_empty());
    cx.simulate_keystrokes("escape");
    assert_eq!(shown(&wb, cx), [label("escape")]);
}

#[gpui::test]
fn all_mode_shows_typed_keys_in_the_editor_area(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    mode(cx, crate::screencast::Mode::All);
    turn_on(&wb, cx);
    cx.simulate_keystrokes("a b");
    assert_eq!(shown(&wb, cx), [label("a"), label("b")]);
}

#[cfg(unix)]
#[gpui::test]
fn a_password_prompt_shows_no_key_and_the_display_resumes_after_it(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    mode(cx, crate::screencast::Mode::All);
    turn_on(&wb, cx);
    ask(&wb, cx, AskKind::Secret);
    cx.simulate_input("gizli şifre");
    cx.simulate_keystrokes("backspace ctrl-v");
    assert!(shown(&wb, cx).is_empty(), "{:?}", shown(&wb, cx));
    cx.simulate_keystrokes("escape");
    assert!(shown(&wb, cx).is_empty(), "the key that closes the prompt is typed into it");
    cx.simulate_keystrokes("ctrl-k");
    assert_eq!(shown(&wb, cx), [label("ctrl-k")]);
}

#[cfg(unix)]
#[gpui::test]
fn other_ssh_questions_are_not_secret(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    turn_on(&wb, cx);
    for kind in [AskKind::HostKey, AskKind::Confirm] {
        ask(&wb, cx, kind);
        cx.simulate_keystrokes("down");
        assert_eq!(shown(&wb, cx), [label("down")], "{:?}", kind as u8);
        cx.simulate_keystrokes("escape");
        wb.update(cx, |wb, cx| wb.cast.overlay.update(cx, |o, cx| o.hide(cx)));
    }
}

#[gpui::test]
fn a_hidden_input_and_an_extension_input_are_secret_but_a_name_prompt_is_not(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    mode(cx, crate::screencast::Mode::All);
    turn_on(&wb, cx);
    let hide = |wb: &Entity<Workbench>, cx: &mut VisualTestContext| wb.update(cx, |wb, cx| wb.cast.overlay.update(cx, |o, cx| o.hide(cx)));

    wb.update_in(cx, |wb, window, cx| wb.show_secret_input(InputPurpose::AddWatch, "OK", "Token", window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("x ctrl-k");
    assert!(shown(&wb, cx).is_empty(), "a hidden-input picker");

    let purpose = InputPurpose::ExtInput { extension: "a.b".into(), ticket: 1 };
    wb.update_in(cx, |wb, window, cx| wb.show_input(purpose, "OK", "Name", "", window, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("x ctrl-k");
    assert!(shown(&wb, cx).is_empty(), "an extension may ask for a token");

    wb.update_in(cx, |wb, window, cx| wb.show_input(InputPurpose::Scratch, "OK", "Name", "", window, cx));
    cx.run_until_parked();
    hide(&wb, cx);
    cx.simulate_keystrokes("x");
    assert_eq!(shown(&wb, cx), [label("x")], "a file name is not secret");
}

#[gpui::test]
fn a_terminal_in_all_mode_shows_only_shortcuts(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    mode(cx, crate::screencast::Mode::All);
    wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, _| wb.terminals.len()) == 1);
    turn_on(&wb, cx);
    wb.update_in(cx, |wb, window, cx| wb.terminals[wb.active_terminal].focus_handle(cx).focus(window));
    cx.simulate_keystrokes("a b enter backspace");
    assert!(shown(&wb, cx).is_empty(), "{:?}", shown(&wb, cx));
    cx.simulate_keystrokes("ctrl-c");
    assert_eq!(shown(&wb, cx), [label("ctrl-c")]);
}

#[test]
fn only_hidden_overlays_are_secret() {
    use crate::workbench::{AskKind, OverlayKind};
    let (reply, _) = std::sync::mpsc::channel();
    assert!(OverlayKind::Ask { kind: AskKind::Secret, reply: reply.clone() }.takes_secret());
    for kind in [AskKind::Text, AskKind::HostKey, AskKind::Confirm] {
        assert!(!OverlayKind::Ask { kind, reply: reply.clone() }.takes_secret());
    }
    assert!(!OverlayKind::DataDecode.takes_secret());
}
