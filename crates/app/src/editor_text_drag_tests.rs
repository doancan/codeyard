//! Dragging selected text with the mouse, through the window's own events: where it lands, what a copy, a cancel or an edit in
//! between does, and that a plain click still places the caret.

use gpui::{Modifiers, TestAppContext, VisualTestContext};

use super::*;
use crate::qa_workbench_tests::{fresh, open, open_in, setup};
use crate::workbench::Workbench;

type Fixture<'a> = (Entity<Workbench>, Vec<Entity<EditorView>>, &'a mut VisualTestContext);

/// A window with one editor group per text, side by side.
fn side_by_side<'a>(cx: &'a mut TestAppContext, name: &str, texts: &[&str]) -> Fixture<'a> {
    let dir = fresh(name);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let mut editors = Vec::new();
    for (i, text) in texts.iter().enumerate() {
        let file = dir.join(format!("dosya{i}.txt"));
        std::fs::write(&file, text).unwrap();
        if i > 0 {
            split(&wb, cx);
        }
        open_in(&wb, &file, cx);
        editors.push(wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap());
    }
    draw(cx);
    (wb, editors, cx)
}

fn split(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("View: Split Editor", window, cx));
    cx.run_until_parked();
}

/// The test platform draws a frame only when asked: a pointer move over the window does.
fn draw(cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(point(px(2.), px(2.)), None, Modifiers::none());
    cx.run_until_parked();
}

/// Runs `f` in the view `slot` of the editor.
fn within<R>(
    ed: &Entity<EditorView>,
    slot: usize,
    cx: &mut VisualTestContext,
    f: impl FnOnce(&mut EditorView, &mut Window, &mut Context<EditorView>) -> R,
) -> R {
    ed.update_in(cx, |e, window, cx| {
        let before = e.slot;
        e.enter(slot);
        let result = f(e, window, cx);
        e.enter(before);
        result
    })
}

/// On the character `ix` as the view `slot` shows it.
fn at_in(ed: &Entity<EditorView>, slot: usize, ix: usize, cx: &mut VisualTestContext) -> Point<Pixels> {
    let place = within(ed, slot, cx, |e, _, _| e.screen_pos(ix).map(|(line, x)| point(x + px(1.), line.bounds.center().y)));
    place.expect("the character is on screen")
}

/// The same in the first group's view.
fn at(ed: &Entity<EditorView>, ix: usize, cx: &mut VisualTestContext) -> Point<Pixels> {
    at_in(ed, 0, ix, cx)
}

fn select(ed: &Entity<EditorView>, ranges: &[Range<usize>], cx: &mut VisualTestContext) {
    within(ed, 0, cx, |e, _, cx| {
        e.buffer.set_selections(ranges);
        cx.notify();
    });
    draw(cx);
}

fn press(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
}

fn move_to(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
    cx.run_until_parked();
}

fn release(at: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
    cx.simulate_mouse_up(at, MouseButton::Left, modifiers);
    cx.run_until_parked();
}

/// From `from` to `to` with the button down, and let go.
fn drag(from: Point<Pixels>, to: Point<Pixels>, modifiers: Modifiers, cx: &mut VisualTestContext) {
    press(from, cx);
    move_to(from + point(px(8.), px(0.)), cx);
    move_to(to, cx);
    release(to, modifiers, cx);
    assert!(!cx.update(|_, cx| current(cx).is_some()), "the drag is over");
}

fn text(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> String {
    ed.read_with(cx, |e, _| e.buffer_text())
}

fn selections(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<Range<usize>> {
    within(ed, 0, cx, |e, _, _| e.buffer.selections())
}

fn undo(ed: &Entity<EditorView>, cx: &mut VisualTestContext) {
    let slot = if ed.read_with(cx, |e, _| e.has_slot(0)) { 0 } else { 1 };
    within(ed, slot, cx, |e, window, cx| e.undo(&Undo, window, cx));
    cx.run_until_parked();
}

fn copy_key() -> Modifiers {
    if cfg!(target_os = "macos") { Modifiers { alt: true, ..Default::default() } } else { Modifiers { control: true, ..Default::default() } }
}

const LINES: &str = "bir iki üç\ndört beş\naltı\n";

#[gpui::test]
fn selected_text_moves_to_where_it_is_dropped_in_one_undo_step(cx: &mut TestAppContext) {
    let (_, eds, cx) = side_by_side(cx, "text-drag-move", &[LINES]);
    let ed = &eds[0];
    select(ed, &[4..8], cx);
    let (from, to) = (at(ed, 5, cx), at(ed, 16, cx));
    drag(from, to, Modifiers::none(), cx);
    assert_eq!(text(ed, cx), "bir üç\ndört iki beş\naltı\n");
    assert_eq!(selections(ed, cx), [12..16], "the moved text is selected");
    undo(ed, cx);
    assert_eq!((text(ed, cx).as_str(), selections(ed, cx)), (LINES, vec![4..8]));
}

#[gpui::test]
fn the_copy_key_at_the_drop_leaves_the_text_where_it_was(cx: &mut TestAppContext) {
    let (_, eds, cx) = side_by_side(cx, "text-drag-copy", &[LINES]);
    let ed = &eds[0];
    select(ed, &[4..8], cx);
    let (from, to) = (at(ed, 5, cx), at(ed, 0, cx));
    drag(from, to, copy_key(), cx);
    assert_eq!(text(ed, cx), "iki bir iki üç\ndört beş\naltı\n");
    assert_eq!(selections(ed, cx), [0..4]);
}

#[gpui::test]
fn a_click_in_a_selection_places_the_caret_when_it_is_released(cx: &mut TestAppContext) {
    let (_, eds, cx) = side_by_side(cx, "text-drag-click", &[LINES]);
    let ed = &eds[0];
    select(ed, &[0..8], cx);
    let place = at(ed, 5, cx);
    press(place, cx);
    assert_eq!(selections(ed, cx), [0..8], "the press alone keeps the selection");
    // A shaking hand is no drag.
    move_to(place + point(px(2.), px(1.)), cx);
    release(place + point(px(2.), px(1.)), Modifiers::none(), cx);
    assert_eq!(selections(ed, cx), [5..5]);
    assert_eq!(text(ed, cx), LINES);
    // Two clicks still select the word.
    select(ed, &[0..8], cx);
    cx.simulate_event(MouseDownEvent { position: place, modifiers: Modifiers::none(), button: MouseButton::Left, click_count: 2, first_mouse: false });
    release(place, Modifiers::none(), cx);
    assert_eq!(selections(ed, cx), [4..7]);
}

#[gpui::test]
fn a_drop_on_the_selection_or_outside_an_editor_changes_nothing(cx: &mut TestAppContext) {
    let (_, eds, cx) = side_by_side(cx, "text-drag-nowhere", &[LINES]);
    let ed = &eds[0];
    select(ed, &[4..15], cx);
    let from = at(ed, 5, cx);
    for to in [at(ed, 4, cx), at(ed, 12, cx), at(ed, 15, cx), point(px(3.), px(3.))] {
        drag(from, to, Modifiers::none(), cx);
        assert_eq!((text(ed, cx).as_str(), selections(ed, cx)), (LINES, vec![4..15]), "{to:?}");
    }
    let middle = at(ed, 12, cx);
    drag(from, middle, copy_key(), cx);
    assert_eq!(text(ed, cx), LINES, "a copy does not go into the text it is made of");
    assert!(!ed.read_with(cx, |e, _| e.is_dirty()));
}

#[gpui::test]
fn escape_ends_the_drag(cx: &mut TestAppContext) {
    let (_, eds, cx) = side_by_side(cx, "text-drag-escape", &[LINES]);
    let ed = &eds[0];
    select(ed, &[4..8], cx);
    let (from, to) = (at(ed, 5, cx), at(ed, 16, cx));
    press(from, cx);
    move_to(to, cx);
    move_to(to, cx);
    assert!(cx.update(|_, cx| current(cx).is_some_and(|d| d.over.is_some())));
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| current(cx).is_none()));
    move_to(from, cx);
    release(to, Modifiers::none(), cx);
    assert_eq!((text(ed, cx).as_str(), selections(ed, cx)), (LINES, vec![4..8]));
}

#[gpui::test]
fn text_moves_to_another_file_with_an_undo_step_in_each(cx: &mut TestAppContext) {
    let (_, eds, cx) = side_by_side(cx, "text-drag-files", &[LINES, "ğ\n"]);
    let (a, b) = (&eds[0], &eds[1]);
    select(a, &[4..8], cx);
    let (from, to) = (at(a, 5, cx), at_in(b, 1, 1, cx));
    drag(from, to, Modifiers::none(), cx);
    assert_eq!((text(a, cx).as_str(), text(b, cx).as_str()), ("bir üç\ndört beş\naltı\n", "ğiki \n"));
    assert_eq!(within(b, 1, cx, |e, _, _| e.buffer.selections()), [1..5]);
    assert!(cx.update(|window, cx| b.read(cx).focus_handle.is_focused(window)), "the text is worked on where it went");
    undo(b, cx);
    assert_eq!((text(a, cx).as_str(), text(b, cx).as_str()), ("bir üç\ndört beş\naltı\n", "ğ\n"));
    undo(a, cx);
    assert_eq!((text(a, cx).as_str(), selections(a, cx)), (LINES, vec![4..8]));

    drag(from, to, copy_key(), cx);
    assert_eq!((text(a, cx).as_str(), text(b, cx).as_str()), (LINES, "ğiki \n"), "a copy leaves the source alone");
}

#[gpui::test]
fn one_file_in_two_groups_is_one_text(cx: &mut TestAppContext) {
    let (wb, eds, cx) = side_by_side(cx, "text-drag-two-views", &[LINES]);
    let ed = &eds[0];
    split(&wb, cx);
    draw(cx);
    select(ed, &[4..8], cx);
    let (from, to) = (at(ed, 5, cx), at_in(ed, 1, 16, cx));
    drag(from, to, Modifiers::none(), cx);
    assert_eq!(text(ed, cx), "bir üç\ndört iki beş\naltı\n");
    undo(ed, cx);
    assert_eq!(text(ed, cx), LINES);
    // A click places the caret of the view it was made in.
    select(ed, &[4..8], cx);
    let other = within(ed, 1, cx, |e, _, _| e.buffer.selections());
    press(from, cx);
    release(from, Modifiers::none(), cx);
    assert_eq!(selections(ed, cx), [5..5]);
    assert_eq!(within(ed, 1, cx, |e, _, _| e.buffer.selections()), other);
}

#[gpui::test]
fn a_source_that_changed_during_the_drag_keeps_its_text(cx: &mut TestAppContext) {
    let (_, eds, cx) = side_by_side(cx, "text-drag-changed", &[LINES, "x\n"]);
    let (a, b) = (&eds[0], &eds[1]);
    select(a, &[4..8], cx);
    let (from, to) = (at(a, 5, cx), at_in(b, 1, 0, cx));
    press(from, cx);
    move_to(from + point(px(8.), px(0.)), cx);
    a.update(cx, |e, cx| e.apply_buffer_edits(|_| vec![(0..0, "yeni ".into())], cx));
    move_to(to, cx);
    assert!(cx.update(|_, cx| current(cx).is_some_and(|d| d.over.is_some())), "it is over the other file");
    release(to, Modifiers::none(), cx);
    assert_eq!((text(a, cx), text(b, cx).as_str()), (format!("yeni {LINES}"), "x\n"));
}

#[gpui::test]
fn only_the_selection_under_the_pointer_is_dragged(cx: &mut TestAppContext) {
    let (_, eds, cx) = side_by_side(cx, "text-drag-many", &[LINES]);
    let ed = &eds[0];
    select(ed, &[0..4, 11..16], cx);
    let (from, to) = (at(ed, 12, cx), at(ed, 20, cx));
    drag(from, to, Modifiers::none(), cx);
    assert_eq!(text(ed, cx), "bir iki üç\nbeş\ndört altı\n");
    assert_eq!(selections(ed, cx), [15..20]);
}

/// Beside the selected text and with the setting off, a press selects as it always did.
#[gpui::test]
fn a_press_that_is_not_on_selected_text_selects(cx: &mut TestAppContext) {
    let (_, eds, cx) = side_by_side(cx, "text-drag-select", &[LINES]);
    let ed = &eds[0];
    select(ed, &[0..15], cx);
    let (beside, to) = (at(ed, 10, cx) + point(px(60.), px(0.)), at(ed, 19, cx));
    drag(beside, to, Modifiers::none(), cx);
    assert_eq!((text(ed, cx).as_str(), selections(ed, cx)), (LINES, vec![10..19]));

    cx.update(|_, cx| cx.global_mut::<Settings>().drag_and_drop = false);
    select(ed, &[4..8], cx);
    let from = at(ed, 5, cx);
    drag(from, to, Modifiers::none(), cx);
    assert_eq!((text(ed, cx).as_str(), selections(ed, cx)), (LINES, vec![5..19]));
}

#[gpui::test]
fn the_view_scrolls_while_the_pointer_rests_at_its_edge(cx: &mut TestAppContext) {
    let long: String = (0..200).map(|i| format!("satır {i}\n")).collect();
    let (_, eds, cx) = side_by_side(cx, "text-drag-scroll", &[&long]);
    let ed = &eds[0];
    select(ed, &[0..5], cx);
    let from = at(ed, 2, cx);
    let (bottom, x) = ed.read_with(cx, |e, _| (e.surface_origin.y + e.surface_h - px(3.), from.x));
    press(from, cx);
    move_to(from + point(px(8.), px(0.)), cx);
    move_to(point(x, bottom), cx);
    let first = |cx: &mut VisualTestContext| ed.read_with(cx, |e, _| e.first_visible_line()).unwrap();
    for _ in 0..5 {
        cx.executor().advance_clock(SCROLL_EVERY);
        cx.run_until_parked();
    }
    move_to(point(x, bottom), cx);
    let scrolled = first(cx);
    assert!(scrolled >= 4, "scrolled to {scrolled}");
    assert_eq!(selections(ed, cx), [0..5], "scrolling does not touch the selection");
    let middle = point(x, from.y + px(60.));
    move_to(middle, cx);
    cx.executor().advance_clock(SCROLL_EVERY * 3);
    move_to(middle, cx);
    let rest = first(cx);
    cx.executor().advance_clock(SCROLL_EVERY * 5);
    move_to(middle, cx);
    assert_eq!(first(cx), rest, "away from the edge it stands still");
    cx.simulate_keystrokes("escape");
    release(middle, Modifiers::none(), cx);
}
