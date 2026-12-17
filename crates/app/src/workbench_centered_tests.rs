//! The centered editor layout in a real window: the column's place and width, the split, narrow windows, the saved choice.

use super::*;
use crate::qa_workbench_tests::{fresh, open, restart_after_kill, setup, setup_persistent};
use gpui::VisualTestContext;

fn toggle(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.toggle_centered_layout(&ToggleCenteredLayout, window, cx));
    cx.run_until_parked();
}

fn project_file(name: &str) -> std::path::PathBuf {
    let dir = fresh(name);
    std::fs::write(dir.join("a.txt"), "über çalışan İstanbul ığ\n").unwrap();
    dir.join("a.txt")
}

fn window_of(width: f32, cx: &mut VisualTestContext) {
    cx.simulate_resize(gpui::size(px(width), px(800.)));
    cx.run_until_parked();
}

#[gpui::test]
fn the_editor_is_centered_at_the_configured_width_and_follows_the_toggle(cx: &mut gpui::TestAppContext) {
    let file = project_file("centered-basic");
    let (wb, vcx) = setup(cx);
    window_of(1600., vcx);
    open(&wb, &file, vcx);
    assert!(wb.read_with(vcx, |wb, cx| wb.centered_width(cx)).is_none(), "off by default: the editor fills the area");
    toggle(&wb, vcx);
    let area = vcx.debug_bounds("editor-area").unwrap();
    let column = vcx.debug_bounds("centered-column").expect("the column is drawn");
    assert_eq!(column.size.width, px(crate::centered_layout::DEFAULT_WIDTH));
    assert!(((column.left() - area.left()) - (area.right() - column.right())).abs() < px(1.), "equal side margins: {column:?} in {area:?}");
    vcx.update(|_, cx| cx.global_mut::<Settings>().centered_layout_width = 600.);
    wb.update(vcx, |_, cx| cx.notify());
    vcx.run_until_parked();
    assert_eq!(vcx.debug_bounds("centered-column").unwrap().size.width, px(600.), "the setting sets the width");
    toggle(&wb, vcx);
    assert!(wb.read_with(vcx, |wb, cx| wb.centered_width(cx)).is_none(), "toggled off");
}

#[gpui::test]
fn a_window_narrower_than_the_column_gives_the_editor_the_whole_area(cx: &mut gpui::TestAppContext) {
    let file = project_file("centered-narrow");
    let (wb, vcx) = setup(cx);
    window_of(800., vcx);
    open(&wb, &file, vcx);
    toggle(&wb, vcx);
    let area = vcx.debug_bounds("editor-area").unwrap();
    let column = vcx.debug_bounds("centered-column").unwrap();
    assert!(area.size.width < px(crate::centered_layout::DEFAULT_WIDTH));
    assert_eq!((column.left(), column.right()), (area.left(), area.right()), "no margins when it does not fit");
}

#[gpui::test]
fn a_split_turns_it_off_and_closing_the_split_brings_it_back(cx: &mut gpui::TestAppContext) {
    let file = project_file("centered-split");
    let (wb, vcx) = setup(cx);
    window_of(1600., vcx);
    open(&wb, &file, vcx);
    toggle(&wb, vcx);
    assert!(vcx.debug_bounds("centered-column").is_some());
    wb.update_in(vcx, |wb, window, cx| wb.split_editor(&SplitEditor, window, cx));
    vcx.run_until_parked();
    assert!(wb.read_with(vcx, |wb, cx| wb.centered_width(cx)).is_none(), "two groups: no centering");
    // Debug bounds of a column that is no longer drawn stay behind, so the width is changed to see the next draw.
    vcx.update(|_, cx| cx.global_mut::<Settings>().centered_layout_width = 700.);
    assert!(wb.read_with(vcx, |wb, _| wb.chrome.centered_layout), "the choice is kept");
    wb.update_in(vcx, |wb, window, cx| wb.move_editor_to_other_group(&MoveEditorToOtherGroup, window, cx));
    assert_eq!(wb.read_with(vcx, |wb, _| wb.tabs.layout.groups().len()), 1, "the split is closed");
    vcx.run_until_parked();
    assert_eq!(vcx.debug_bounds("centered-column").map(|b| b.size.width), Some(px(700.)), "one group again: centered again");
}

#[gpui::test]
fn the_choice_is_saved_per_window_and_read_at_the_next_start(cx: &mut gpui::TestAppContext) {
    let home = fresh("centered-home");
    let (wb, vcx) = setup_persistent(cx, &home);
    assert!(!wb.read_with(vcx, |wb, _| wb.chrome.centered_layout));
    toggle(&wb, vcx);
    assert_eq!(state::State::open(&home.join("state.db")).unwrap().get(centered_layout::STATE_KEY).as_deref(), Some("1"));
    let wb = restart_after_kill(wb, vcx, &home);
    assert!(wb.read_with(vcx, |wb, _| wb.chrome.centered_layout), "on again after a restart");
    toggle(&wb, vcx);
    let wb = restart_after_kill(wb, vcx, &home);
    assert!(!wb.read_with(vcx, |wb, _| wb.chrome.centered_layout), "a saved off beats the setting");
}

#[gpui::test]
fn the_setting_is_the_start_of_a_window_without_a_saved_choice(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    cx.update(|cx| cx.global_mut::<Settings>().centered_layout = true);
    let (wb, vcx) = cx.add_window_view(|window, cx| Workbench::with_state(state::State::in_memory().ok(), None, window, cx));
    assert!(wb.read_with(vcx, |wb, _| wb.chrome.centered_layout));
}
