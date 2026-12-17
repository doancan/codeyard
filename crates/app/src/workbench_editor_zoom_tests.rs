//! Editor font zoom in a real window: the palette commands, the size and line pitch the editor paints, what they leave
//! alone, and Cmd/Ctrl + mouse wheel (`editor.mouseWheelZoom`).

use super::*;
use crate::qa_workbench_tests::{fresh, open, setup};
use gpui::{Modifiers, ScrollDelta, ScrollWheelEvent, VisualTestContext, point};

fn run(wb: &Entity<Workbench>, cx: &mut VisualTestContext, command: &str) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
    cx.run_until_parked();
}

fn rig<'a>(cx: &'a mut gpui::TestAppContext, name: &str) -> (Entity<Workbench>, &'a mut VisualTestContext, Entity<EditorView>) {
    let dir = fresh(name);
    std::fs::write(dir.join("a.txt"), "über çalışan\nİstanbul ığ\nüçüncü satır\n").unwrap();
    let (wb, cx) = setup(cx);
    cx.update(|_, cx| {
        let s = cx.global_mut::<Settings>();
        s.editor_font_size = 12.;
        s.editor_line_height = 18.;
    });
    open(&wb, &dir.join("a.txt"), cx);
    let editor = wb.read_with(cx, |wb, _| wb.active_editor_entity()).expect("the file is open");
    (wb, cx, editor)
}

/// (line pitch, font size) as the editor painted them.
fn painted(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> (f32, f32) {
    let (line, font) = editor.read_with(cx, |e, _| e.painted_line_metrics()).expect("the editor painted two lines");
    (f32::from(line), f32::from(font))
}

#[gpui::test]
fn the_commands_change_only_the_editor_text_size(cx: &mut gpui::TestAppContext) {
    let (wb, cx, editor) = rig(cx, "editor-zoom-commands");
    assert_eq!(painted(&editor, cx), (18., 12.));
    let (scale, terminal) = cx.update(|_, cx| (cx.global::<Settings>().ui_scale, cx.global::<Settings>().terminal_font_size));
    for _ in 0..3 {
        run(&wb, cx, "View: Editor Font Zoom In");
    }
    assert_eq!(painted(&editor, cx), (22.5_f32.round(), 15.), "15/12 of the 18 px line, rounded");
    run(&wb, cx, "View: Editor Font Zoom Out");
    assert_eq!(painted(&editor, cx).1, 14.);
    cx.update(|_, cx| {
        let s = cx.global::<Settings>();
        assert_eq!((s.editor_font_size, s.ui_scale, s.terminal_font_size), (12., scale, terminal), "the settings and the terminal are not touched");
    });
    run(&wb, cx, "View: Editor Font Zoom Reset");
    assert_eq!(painted(&editor, cx), (18., 12.), "back to the configured size");
}

#[gpui::test]
fn the_zoom_stops_at_the_font_size_range(cx: &mut gpui::TestAppContext) {
    let (wb, cx, editor) = rig(cx, "editor-zoom-clamp");
    for _ in 0..60 {
        run(&wb, cx, "View: Editor Font Zoom In");
    }
    assert_eq!(painted(&editor, cx).1, crate::editor_zoom::MAX_FONT_SIZE);
    run(&wb, cx, "View: Editor Font Zoom Out");
    assert_eq!(painted(&editor, cx).1, crate::editor_zoom::MAX_FONT_SIZE - 1., "one step down from the top, not several");
    for _ in 0..80 {
        run(&wb, cx, "View: Editor Font Zoom Out");
    }
    assert_eq!(painted(&editor, cx).1, crate::editor_zoom::MIN_FONT_SIZE);
}

#[gpui::test]
fn a_zoomed_editor_places_the_cursor_where_it_is_clicked(cx: &mut gpui::TestAppContext) {
    let (wb, cx, editor) = rig(cx, "editor-zoom-hit");
    for _ in 0..6 {
        run(&wb, cx, "View: Editor Font Zoom In");
    }
    // "İstanbul" starts at char 13; its fifth letter is drawn where the zoomed text puts it.
    for target in [13, 17, 24] {
        let at = editor.read_with(cx, |e, _| e.point_for(target)).expect("the character is painted");
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(editor.read_with(cx, |e, _| e.cursor_char()), target, "a click on the zoomed text lands where it was drawn");
    }
}

fn wheel(cx: &mut VisualTestContext, modifiers: Modifiers, dy: f32) {
    let area = cx.debug_bounds("editor-area").expect("the editor area");
    cx.simulate_event(ScrollWheelEvent {
        position: area.center(),
        delta: ScrollDelta::Pixels(point(gpui::px(0.), gpui::px(dy))),
        modifiers,
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn the_wheel_zooms_only_when_the_setting_is_on_and_the_modifier_is_held(cx: &mut gpui::TestAppContext) {
    let (_wb, cx, editor) = rig(cx, "editor-zoom-wheel");
    let secondary = Modifiers { control: !cfg!(target_os = "macos"), platform: cfg!(target_os = "macos"), ..Modifiers::none() };
    wheel(cx, secondary, 60.);
    assert_eq!(painted(&editor, cx).1, 12., "setting off: the wheel does not zoom");
    cx.update(|_, cx| cx.global_mut::<Settings>().mouse_wheel_zoom = true);
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    wheel(cx, Modifiers::none(), 60.);
    assert_eq!(painted(&editor, cx).1, 12., "no modifier: plain scrolling");
    wheel(cx, Modifiers::shift(), 60.);
    assert_eq!(painted(&editor, cx).1, 12., "shift: horizontal scrolling");
    wheel(cx, secondary, 60.);
    assert_eq!(painted(&editor, cx).1, 14., "60 px up: two steps in");
    wheel(cx, secondary, -30.);
    assert_eq!(painted(&editor, cx).1, 13., "30 px down: one step out");
}

#[gpui::test]
fn the_setting_is_off_by_default_and_parses(cx: &mut gpui::TestAppContext) {
    let _ = cx;
    assert!(!Settings::default().mouse_wheel_zoom);
    let (s, w) = crate::settings::parse(r#"{ "editor.mouseWheelZoom": true }"#);
    assert!(s.mouse_wheel_zoom && w.is_empty(), "{w:?}");
    let (s, w) = crate::settings::parse(r#"{ "editor.mouseWheelZoom": "yes" }"#);
    assert!(!s.mouse_wheel_zoom && w.len() == 1, "a wrong type keeps the default and warns: {w:?}");
}
