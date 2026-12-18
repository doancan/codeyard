//! `editor.multiCursorModifier` in a real editor: which click adds a cursor and which goes to the definition, and that the
//! column (box) selection with Alt+Shift stays the same for both values.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, TestAppContext, VisualTestContext};

use crate::editor::{EditorEvent, EditorView};
use crate::multi_cursor::MultiCursorModifier;
use crate::qa_editor_tests::{file, open, setup};
use crate::settings::Settings;

const TEXT: &[u8] = "über çalışan\nİstanbul ığ\nabcdef\nabcdef\n".as_bytes();

fn mods(secondary: bool, alt: bool, shift: bool) -> Modifiers {
    Modifiers { control: secondary && !cfg!(target_os = "macos"), platform: secondary && cfg!(target_os = "macos"), alt, shift, ..Modifiers::none() }
}

fn rig<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    setting: MultiCursorModifier,
) -> (gpui::Entity<EditorView>, &'a mut VisualTestContext, Rc<RefCell<Vec<String>>>) {
    let f = file(name, "a.txt", TEXT);
    let (wb, cx) = setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().multi_cursor_modifier = setting);
    let ed = open(&wb, &f, cx);
    // Go to definition without a language server says so: that is how a definition request shows here.
    let messages = Rc::new(RefCell::new(Vec::new()));
    let sink = messages.clone();
    cx.update(|_, cx| {
        cx.subscribe(&ed, move |_, ev: &EditorEvent, _| {
            if let EditorEvent::Message(m) = ev {
                sink.borrow_mut().push(m.to_string());
            }
        })
        .detach();
    });
    (ed, cx, messages)
}

fn click(cx: &mut VisualTestContext, ed: &gpui::Entity<EditorView>, at: usize, modifiers: Modifiers) {
    let p = ed.read_with(cx, |e, _| e.point_for(at)).expect("the character is painted");
    cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: p, modifiers, click_count: 1, first_mouse: false });
    cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: p, modifiers, click_count: 1 });
    cx.run_until_parked();
}

fn cursors(cx: &mut VisualTestContext, ed: &gpui::Entity<EditorView>) -> usize {
    ed.read_with(cx, |e, _| e.cursor_count())
}

fn went_to_definition(messages: &Rc<RefCell<Vec<String>>>) -> bool {
    messages.borrow().iter().any(|m| m.contains("No language server"))
}

#[gpui::test]
fn alt_mode_adds_a_cursor_with_alt_and_goes_to_the_definition_with_cmd_ctrl(cx: &mut TestAppContext) {
    let (ed, cx, messages) = rig(cx, "mc-alt", MultiCursorModifier::Alt);
    click(cx, &ed, 3, mods(false, true, false));
    assert_eq!(cursors(cx, &ed), 2, "Alt-click adds a cursor");
    assert!(!went_to_definition(&messages));
    click(cx, &ed, 3, mods(false, true, false));
    assert_eq!(cursors(cx, &ed), 1, "Alt-click on a cursor removes it");
    click(cx, &ed, 20, mods(true, false, false));
    assert_eq!(cursors(cx, &ed), 1, "Cmd/Ctrl-click adds nothing");
    assert!(went_to_definition(&messages), "Cmd/Ctrl-click asks for the definition");
}

#[gpui::test]
fn ctrl_cmd_mode_adds_a_cursor_with_cmd_ctrl_and_goes_to_the_definition_with_alt(cx: &mut TestAppContext) {
    let (ed, cx, messages) = rig(cx, "mc-ctrlcmd", MultiCursorModifier::CtrlCmd);
    click(cx, &ed, 3, mods(true, false, false));
    assert_eq!(cursors(cx, &ed), 2, "Cmd/Ctrl-click adds a cursor");
    assert!(!went_to_definition(&messages));
    click(cx, &ed, 20, mods(false, true, false));
    assert_eq!((cursors(cx, &ed), ed.read_with(cx, |e, _| e.cursor_char())), (1, 20), "Alt-click adds nothing: the cursor goes where it was clicked");
    assert!(went_to_definition(&messages), "Alt-click asks for the definition");
}

#[gpui::test]
fn a_plain_click_and_shift_click_are_the_same_for_both_values(cx: &mut TestAppContext) {
    for (name, setting) in [("mc-plain-alt", MultiCursorModifier::Alt), ("mc-plain-ctrlcmd", MultiCursorModifier::CtrlCmd)] {
        let (ed, cx, messages) = rig(cx, name, setting);
        click(cx, &ed, 3, mods(false, false, false));
        click(cx, &ed, 20, mods(false, false, true));
        assert_eq!(cursors(cx, &ed), 1, "{setting:?}");
        let want: String = String::from_utf8_lossy(TEXT).chars().skip(3).take(17).collect();
        assert_eq!(ed.read_with(cx, |e, _| e.selected_text()).as_deref(), Some(want.as_str()), "{setting:?}");
        assert!(!went_to_definition(&messages), "{setting:?}");
    }
}

#[gpui::test]
fn alt_shift_drag_selects_a_column_for_both_values(cx: &mut TestAppContext) {
    for (name, setting) in [("mc-column-alt", MultiCursorModifier::Alt), ("mc-column-ctrlcmd", MultiCursorModifier::CtrlCmd)] {
        let (ed, cx, messages) = rig(cx, name, setting);
        let from = ed.read_with(cx, |e, _| e.point_for(27)).unwrap(); // third line "abcdef", column 2
        let to = ed.read_with(cx, |e, _| e.point_for(36)).unwrap(); // fourth line, column 4
        let m = mods(false, true, true);
        cx.simulate_event(MouseDownEvent { button: MouseButton::Left, position: from, modifiers: m, click_count: 1, first_mouse: false });
        cx.simulate_event(MouseMoveEvent { position: to, pressed_button: Some(MouseButton::Left), modifiers: m });
        cx.simulate_event(MouseUpEvent { button: MouseButton::Left, position: to, modifiers: m, click_count: 1 });
        cx.run_until_parked();
        assert_eq!(cursors(cx, &ed), 2, "{setting:?}: one range per line of the box");
        assert_eq!(ed.read_with(cx, |e, _| e.selected_text_all()), ["cd", "cd"], "{setting:?}");
        assert!(!went_to_definition(&messages), "{setting:?}");
    }
}

#[gpui::test]
fn the_setting_is_alt_by_default_and_parses(cx: &mut TestAppContext) {
    let _ = cx;
    assert_eq!(Settings::default().multi_cursor_modifier, MultiCursorModifier::Alt);
    for (text, want) in [("alt", MultiCursorModifier::Alt), ("ctrlCmd", MultiCursorModifier::CtrlCmd)] {
        let (s, w) = crate::settings::parse(&format!(r#"{{ "editor.multiCursorModifier": "{text}" }}"#));
        assert!(s.multi_cursor_modifier == want && w.is_empty(), "{text}: {w:?}");
    }
    let (s, w) = crate::settings::parse(r#"{ "editor.multiCursorModifier": "meta" }"#);
    assert_eq!(s.multi_cursor_modifier, MultiCursorModifier::Alt, "an unknown value keeps the default");
    assert_eq!(w.len(), 1, "and warns: {w:?}");
}
