//! User-visible group behavior. Layout-model checks alone do not establish editing support.

use gpui::TestAppContext;

use crate::qa_workbench_tests::{fresh, open, setup};

#[gpui::test]
fn editor_grid_repeated_split_creates_three_independent_views_of_one_document(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-three-views");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "alpha\nbravo\ncharlie\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &file, cx);
    cx.simulate_keystrokes("cmd-\\");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-\\");
    cx.run_until_parked();
    let editor = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    let views = editor.read_with(cx, |e, _| e.painted_lines());
    assert_eq!(views.len(), 3, "each split adds a group with its own view");
    assert!(views.iter().all(|lines| *lines > 0));
}

use super::*;
use crate::qa_workbench_tests::{open_in, restart_with, setup_persistent};
use gpui::{Pixels, VisualTestContext, point, size};

fn run(wb: &Entity<Workbench>, command: &str, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn editor_grid_open_to_the_side_can_close_the_empty_source_pane(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-open-beside");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "hello").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let menu = crate::tree::TreeEvent::ContextMenu { path: crate::ui::local_path(&file), is_dir: false, position: point(px(100.), px(100.)) };
    wb.update_in(cx, |wb, window, cx| wb.tree_event_for_test(menu, window, cx));
    wb.update_in(cx, |wb, _, cx| wb.select_menu_for_test("Open to the Side", cx));
    cx.run_until_parked();
    let editor = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    let close = cx.debug_bounds("close-empty-group-0").expect("the empty group has a close button");
    cx.simulate_click(close.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.groups()), [1]);
    cx.simulate_input("x");
    assert!(editor.read_with(cx, |e, _| e.text()).starts_with('x'));
}

#[gpui::test]
fn editor_grid_close_shortcut_removes_only_the_focused_empty_split(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    cx.run_until_parked();
    let full = cx.debug_bounds("editor-group-0").unwrap();
    assert!(cx.debug_bounds("close-empty-group-0").is_none());
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Split Editor Down", cx);
    assert!(cx.debug_bounds("editor-group-0").unwrap().size.width < full.size.width);
    for expected in [2, 1, 1] {
        cx.simulate_keystrokes("secondary-w");
        cx.run_until_parked();
        assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.groups().len()), expected);
    }
    assert_eq!(cx.debug_bounds("editor-group-0").unwrap(), full);
}

#[gpui::test]
fn editor_grid_closing_a_side_preview_or_failed_open_returns_to_the_document(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-close-preview");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "hello").unwrap();
    std::fs::write(dir.join("broken.pdf"), b"broken").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &file, cx);
    let editor = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    for name in ["broken.pdf", "missing.txt"] {
        wb.update_in(cx, |wb, window, cx| wb.open_editor_beside(crate::ui::local_path(&dir.join(name)), window, cx));
        cx.run_until_parked();
        assert!(wb.read_with(cx, |wb, _| if name.ends_with(".pdf") { wb.large_view().is_some() } else { wb.open_error_text().is_some() }));
        cx.simulate_keystrokes("secondary-w");
        cx.run_until_parked();
        assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.groups()), [0], "{name}");
        assert_eq!(wb.read_with(cx, |wb, _| wb.active_editor_entity()), Some(editor.clone()));
    }

    // Closing a text tab on the right must not replace the left preview with the editor underneath.
    open_in(&wb, &dir.join("broken.pdf"), cx);
    let preview = wb.read_with(cx, |wb, _| wb.large_view()).unwrap();
    wb.update_in(cx, |wb, window, cx| wb.open_editor_beside(crate::ui::local_path(&file), window, cx));
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.groups()), [0, 1]);
    cx.simulate_keystrokes("secondary-w");
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.groups()), [0]);
    assert_eq!(wb.read_with(cx, |wb, _| wb.large_view()), Some(preview));
}

#[gpui::test]
fn editor_grid_three_views_share_edits_and_keep_independent_cursors(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-cursors");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &file, cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor().cloned()).unwrap();
    cx.simulate_keystrokes("down cmd-\\ down cmd-\\ down");
    cx.run_until_parked();
    cx.simulate_input("C");
    run(&wb, "View: Focus Left Editor Group", cx);
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_position()), (3, 1));
    cx.simulate_input("B");
    run(&wb, "View: Focus Left Editor Group", cx);
    assert_eq!(ed.read_with(cx, |e, _| e.cursor_position()), (2, 1));
    cx.simulate_input("A");
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "one\nAtwo\nBthree\nC");
    assert_eq!(wb.read_with(cx, |wb, _| wb.all_editors().len()), 1);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "one\ntwo\nBthree\nC");
}

#[gpui::test]
fn editor_grid_mixed_axes_paint_nonoverlapping_panes_at_narrow_and_wide_sizes(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-geometry");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &file, cx);
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Split Editor Down", cx);
    for width in [800., 1280.] {
        cx.simulate_resize(size(px(width), px(800.)));
        cx.run_until_parked();
        let ids = wb.read_with(cx, |wb, _| wb.tabs.layout.groups());
        assert_eq!(ids.len(), 3);
        let panes: Vec<_> = ["editor-group-0", "editor-group-1", "editor-group-2"].map(|name| cx.debug_bounds(name).unwrap()).into_iter().collect();
        assert!(panes.iter().all(|b| b.size.width > px(0.) && b.size.height > px(0.)));
        assert_eq!(panes[1].left(), panes[2].left());
        assert!(panes[0].right() <= panes[1].left());
        assert!(panes[1].bottom() <= panes[2].top());
        run(&wb, "View: Focus Upper Editor Group", cx);
        assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.focused()), 1);
        run(&wb, "View: Focus Lower Editor Group", cx);
        assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.focused()), 2);
    }
}

#[gpui::test]
fn editor_grid_drag_targets_stable_groups_and_stale_events_cannot_hit_reused_slots(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-stale-drag");
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("a.txt"), cx);
    open_in(&wb, &dir.join("b.txt"), cx);
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Split Editor Down", cx);
    let (old, target, editor) = wb.read_with(cx, |wb, _| (wb.tabs.current_key(), wb.tabs.key(0).unwrap(), wb.active_editor().cloned().unwrap()));
    wb.update_in(cx, |wb, window, cx| wb.drop_tab(editor.clone(), old, target, None, window, cx));
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.groups().len()), 2);
    run(&wb, "View: Split Editor Down", cx);
    let replacement = wb.read_with(cx, |wb, _| wb.tabs.current_key());
    assert_eq!(replacement.id, old.id);
    assert_ne!(replacement.epoch, old.epoch);
    let before = wb.read_with(cx, |wb, _| wb.editor_grid_snapshot());
    wb.update_in(cx, |wb, window, cx| wb.drop_tab(editor, old, target, None, window, cx));
    assert_eq!(wb.read_with(cx, |wb, _| wb.editor_grid_snapshot()), before);
}

#[gpui::test]
fn editor_grid_nested_divider_uses_its_own_bounds_and_persists_ratio(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-resize");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &file, cx);
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Split Editor Down", cx);
    let sash = cx.debug_bounds("group-sash-1").unwrap();
    let first = cx.debug_bounds("editor-group-1").unwrap();
    let second = cx.debug_bounds("editor-group-2").unwrap();
    let target = point(sash.center().x, first.top() + (second.bottom() - first.top()) * 0.7);
    cx.simulate_mouse_down(sash.center(), MouseButton::Left, gpui::Modifiers::none());
    cx.simulate_mouse_move(target, Some(MouseButton::Left), gpui::Modifiers::none());
    cx.simulate_mouse_up(target, MouseButton::Left, gpui::Modifiers::none());
    cx.run_until_parked();
    let ratio = wb.read_with(cx, |wb, _| wb.tabs.layout.rects().into_iter().find(|(id, _)| *id == 1).unwrap().1.height);
    assert!((ratio - 0.7).abs() < 0.02, "nested split ratio {ratio}");
    assert!(wb.read_with(cx, |wb, _| wb.tabs.resizing.is_none()));
}

#[gpui::test]
fn editor_grid_restart_restores_topology_focus_shared_documents_and_per_group_views(cx: &mut TestAppContext) {
    let home = fresh("editor-grid-restore-home");
    let dir = fresh("editor-grid-restore-project");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &file, cx);
    cx.simulate_keystrokes("down");
    run(&wb, "View: Split Editor", cx);
    cx.simulate_keystrokes("down");
    run(&wb, "View: Split Editor Down", cx);
    cx.simulate_keystrokes("down");
    let grid = wb.read_with(cx, |wb, _| wb.tabs.layout.clone());
    let wb = restart_with(wb, cx, &home, crate::settings::Startup::Continue);
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.clone()), grid);
    assert_eq!(wb.read_with(cx, |wb, _| wb.all_editors().len()), 1);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor().cloned()).unwrap();
    for (id, expected) in [(0, 1), (1, 2), (2, 3)] {
        let view = ed.update(cx, |e, _| e.view_for_slot(id));
        assert_eq!(view.line, expected, "slot {id}");
    }
}

#[gpui::test]
fn editor_grid_empty_groups_restore_and_special_tabs_stay_with_their_group(cx: &mut TestAppContext) {
    let home = fresh("editor-grid-empty-home");
    let dir = fresh("editor-grid-empty-project");
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Split Editor Down", cx);
    let grid = wb.read_with(cx, |wb, _| wb.tabs.layout.clone());
    let wb = restart_with(wb, cx, &home, crate::settings::Startup::Continue);
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.clone()), grid);
    run(&wb, "View: Close Empty Editor Group", cx);
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.groups().len()), 2);
    run(&wb, "Preferences: Open Settings", cx);
    let owner = wb.read_with(cx, |wb, _| wb.tabs.current_key());
    let page = wb.read_with(cx, |wb, _| wb.tabs.page.is_some());
    assert!(page, "settings UI opens a group-local page");
    wb.update_in(cx, |wb, window, cx| {
        let other = wb.tabs.layout.groups().into_iter().find(|id| *id != owner.id).unwrap();
        wb.focus_group_key(wb.tabs.key(other).unwrap(), window, cx);
    });
    assert!(wb.read_with(cx, |wb, _| wb.tabs.page.is_none()));
    assert!(wb.read_with(cx, |wb, _| wb.tabs.group(owner.id).unwrap().page.is_some()));
}

#[gpui::test]
fn editor_grid_many_groups_remain_usable_and_focus_scrolls_the_destination_into_view(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    cx.simulate_resize(size(px(480.), px(480.)));
    for _ in 1..crate::editor_layout::MAX_GROUPS {
        run(&wb, "View: Split Editor", cx);
    }
    let before = wb.read_with(cx, |wb, _| wb.tabs.layout.clone());
    run(&wb, "View: Split Editor", cx);
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.clone()), before);
    let last = cx.debug_bounds("editor-group-31").unwrap();
    let viewport = wb.read_with(cx, |wb, _| wb.tabs.grid_scroll.bounds());
    assert!(last.size.width >= px(159.) && last.size.height >= px(95.), "{last:?}");
    assert!(last.left() >= viewport.left() && last.right() <= viewport.right() + px(1.), "destination {last:?}, viewport {viewport:?}");
    wb.update_in(cx, |wb, window, cx| wb.focus_group_key(wb.tabs.key(0).unwrap(), window, cx));
    cx.run_until_parked();
    let first = cx.debug_bounds("editor-group-0").unwrap();
    assert!(
        first.left() >= viewport.left() && first.right() <= viewport.right() + px(1.),
        "first {first:?}, viewport {viewport:?}, scroll {:?}, pending {:?}",
        wb.read_with(cx, |wb, _| wb.tabs.grid_scroll.offset()),
        wb.read_with(cx, |wb, _| wb.tabs.reveal_group.get())
    );
}

#[gpui::test]
fn editor_grid_late_file_load_cannot_populate_a_reused_group(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-late-load");
    let file = dir.join("late.txt");
    std::fs::write(&file, "old group only").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    wb.update_in(cx, |wb, window, cx| {
        wb.split_editor(&SplitEditor, window, cx);
        let old = wb.tabs.current_key();
        wb.open_file(crate::ui::local_path(&file), window, cx);
        assert!(wb.tabs.opening.is_some());
        wb.close_empty_editor_group(&CloseEmptyEditorGroup, window, cx);
        wb.split_editor(&SplitEditor, window, cx);
        assert_eq!(wb.tabs.current_key().id, old.id);
        assert_ne!(wb.tabs.current_key().epoch, old.epoch);
    });
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, _| wb.all_editors().is_empty()));
    assert!(wb.read_with(cx, |wb, _| wb.tabs.open_error.is_none()));
}

#[gpui::test]
fn editor_grid_background_file_completion_preserves_user_focus(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-background-load");
    let file = dir.join("background.txt");
    std::fs::write(&file, "background document").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let destination = wb.update_in(cx, |wb, window, cx| {
        let source = wb.tabs.current_key();
        wb.split_editor(&SplitEditor, window, cx);
        let destination = wb.tabs.current_key();
        wb.open_file(crate::ui::local_path(&file), window, cx);
        wb.focus_group_key(source, window, cx);
        destination
    });
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.focused()), 0);
    assert!(wb.read_with(cx, |wb, _| wb.tabs.editors.is_empty()));
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.group(destination.id).unwrap().editors.len()), 1);
}

#[gpui::test]
fn editor_grid_concurrent_opens_share_one_buffer_and_undo_history(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-concurrent-opens");
    let file = dir.join("shared.txt");
    std::fs::write(&file, "shared content").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    wb.update_in(cx, |wb, window, cx| {
        wb.open_file(crate::ui::local_path(&file), window, cx);
        wb.split_editor(&SplitEditor, window, cx);
        wb.open_file(crate::ui::local_path(&file), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.all_editors().len()), 1);
    wb.read_with(cx, |wb, _| assert_eq!(wb.tabs.editors[0], wb.tabs.groups[&0].editors[0]));
}

/// Nested splits of the highlighted file: enough that the first view is clipped away and each focus change spans several.
const DEEP_VIEWS: usize = 5;

#[gpui::test]
fn editor_grid_deep_highlighted_views_have_bounded_layout_work(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-deep-highlighted");
    let file = dir.join("big.rs");
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/big.rs"), &file).unwrap();
    let (wb, cx) = setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().lsp_enabled = false);
    open(&wb, &file, cx);
    cx.simulate_resize(size(px(480.), px(600.)));
    // The text a frame hands to the shaper is the work of its layout: one split's frame is the measure, and a deeper nesting must
    // not cost more per view (a duration would depend on how busy the machine is). The views halve the width, so the
    // first is clipped to nothing long before the last.
    let shaped_at_start = editor::shaped_text();
    run(&wb, "View: Split Editor", cx);
    let one_frame = editor::shaped_text().0 - shaped_at_start.0;
    assert!(one_frame > 0);
    for _ in 2..DEEP_VIEWS {
        run(&wb, "View: Split Editor", cx);
    }
    let editor = wb.read_with(cx, |wb, _| wb.active_editor().cloned()).unwrap();
    let hidden_before = editor::slot_paint_count(&editor, 0);
    let visible_before = editor::slot_paint_count(&editor, DEEP_VIEWS - 1);
    wb.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(editor::slot_paint_count(&editor, 0), hidden_before, "a fully clipped view must not be painted");
    assert!(editor::slot_paint_count(&editor, DEEP_VIEWS - 1) > visible_before, "the visible view must repaint");
    for _ in 1..DEEP_VIEWS {
        let before = editor::shaped_text().0;
        run(&wb, "View: Focus Left Editor Group", cx);
        let shaped = editor::shaped_text().0 - before;
        assert!(shaped <= 2 * one_frame, "a focus change shaped {shaped} lines, a frame of two views {one_frame}");
    }
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.focused()), 0);
    assert_eq!(wb.read_with(cx, |wb, _| wb.all_editors().len()), 1);
}

#[gpui::test]
fn editor_grid_window_resize_keeps_the_focused_document_visible(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-resize-focus");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &file, cx);
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Split Editor", cx);
    let editor = wb.read_with(cx, |wb, _| wb.active_editor().cloned()).unwrap();
    let before = editor::slot_paint_count(&editor, 2);
    cx.simulate_resize(size(px(480.), px(600.)));
    cx.run_until_parked();
    assert!(editor::slot_paint_count(&editor, 2) > before, "the focused view must remain painted after shrinking the window");
}

#[gpui::test]
fn editor_grid_narrow_views_reserve_text_space_and_restore_the_minimap_when_widened(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-minimap-space");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "A document with enough text to fill the available width.\n").unwrap();
    let (wb, cx) = setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().minimap = true);
    open(&wb, &file, cx);
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Split Editor", cx);
    cx.simulate_resize(size(px(480.), px(600.)));
    cx.run_until_parked();
    let ed = wb.read_with(cx, |wb, _| wb.active_editor().cloned()).unwrap();
    let text = cx.update(|_, cx| editor::slot_text_width(&ed, 2, cx));
    assert!(text >= px(80.), "narrow pane left only {text:?} for the document");
    cx.simulate_resize(size(px(2400.), px(800.)));
    cx.run_until_parked();
    let surface = cx.debug_bounds("editor-group-2").unwrap().size.width;
    let text = cx.update(|_, cx| editor::slot_text_width(&ed, 2, cx));
    assert!(surface - text >= px(130.), "a wide pane must restore its minimap");
}

#[gpui::test]
fn editor_grid_command_line_file_open_preserves_the_saved_groups(cx: &mut TestAppContext) {
    let home = fresh("editor-grid-cli-home");
    let dir = fresh("editor-grid-cli-project");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &file, cx);
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Split Editor Down", cx);
    let saved = wb.read_with(cx, |wb, _| wb.tabs.layout.clone());
    cx.simulate_input("unsaved ");
    assert!(wb.update(cx, |wb, cx| wb.prepare_quit(cx)));
    drop(wb);
    let new = cx.update(|window, cx| {
        window.replace_root(cx, |window, cx| {
            let mut wb = Workbench::with_state(state::State::open(&home.join("state.db")).ok(), None, window, cx);
            wb.set_data_dir(home.clone());
            wb
        })
    });
    open(&new, &file, cx);
    assert_eq!(new.read_with(cx, |wb, _| wb.tabs.layout.clone()), saved);
    assert_eq!(new.read_with(cx, |wb, _| wb.all_editors().len()), 1);
    assert_eq!(new.read_with(cx, |wb, cx| wb.active_editor().unwrap().read(cx).text()), "unsaved hello\n");
    assert!(new.read_with(cx, |wb, cx| wb.active_editor().unwrap().read(cx).is_dirty()));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "hello\n");
}

/// *View: Reset Editor Group Sizes* evens out groups whose dividers were dragged.
#[gpui::test]
fn editor_grid_reset_sizes_evens_out_dragged_groups(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-reset-sizes");
    let file = dir.join("notları.txt");
    std::fs::write(&file, "bir\niki\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &file, cx);
    cx.simulate_keystrokes("cmd-\\");
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-\\");
    cx.run_until_parked();
    let widths = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.tabs.layout.rects().into_iter().map(|(_, r)| r.width).collect::<Vec<_>>());
    wb.update(cx, |wb, _| {
        for id in 0..2 {
            wb.tabs.layout.set_ratio(id, 0.85);
        }
    });
    assert!(widths(cx).iter().any(|w| (w - 1. / 3.).abs() > 0.05), "dragged: {:?}", widths(cx));
    run(&wb, "View: Reset Editor Group Sizes", cx);
    let even = widths(cx);
    assert_eq!(even.len(), 3);
    assert!(even.iter().all(|w| (w - 1. / 3.).abs() < 0.0001), "{even:?}");
}

/// The group shown alone, if any.
fn maximized(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<u8> {
    wb.read_with(cx, |wb, _| wb.tabs.maximized())
}

/// Bounds of a group as last painted (`debug_bounds` keeps groups no longer painted, so only the shown ones are asked).
fn group_bounds(id: u8, cx: &mut VisualTestContext) -> gpui::Bounds<gpui::Pixels> {
    let selector = ["editor-group-0", "editor-group-1", "editor-group-2", "editor-group-3"][usize::from(id)];
    cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} painted"))
}

/// *View: Toggle Maximize Editor Group* shows only the focused group; running it again brings back the others at the
/// sizes they had, and the saved layout never changes.
#[gpui::test]
fn editor_grid_maximize_hides_the_other_groups_and_restores_their_sizes(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-maximize");
    let file = dir.join("ağaç.txt");
    std::fs::write(&file, "bir\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &file, cx);
    let full = group_bounds(0, cx);
    run(&wb, "View: Toggle Maximize Editor Group", cx);
    assert_eq!(maximized(&wb, cx), None, "a single group has nothing to hide");
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Split Editor Down", cx);
    wb.update(cx, |wb, cx| {
        wb.tabs.layout.set_ratio(0, 0.7);
        cx.notify();
    });
    cx.run_until_parked();
    let before: Vec<_> = (0..3).map(|id| group_bounds(id, cx)).collect();
    assert!(before.iter().all(|b| b.size.width < full.size.width || b.size.height < full.size.height));
    let layout = wb.read_with(cx, |wb, _| wb.tabs.layout.clone());
    let focused = wb.read_with(cx, |wb, _| wb.tabs.layout.focused());
    run(&wb, "View: Toggle Maximize Editor Group", cx);
    assert_eq!(maximized(&wb, cx), Some(focused));
    assert_eq!(group_bounds(focused, cx), full, "the focused group is painted over the whole area, so no other group shows");
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.clone()), layout, "the layout itself is untouched");
    cx.simulate_input("x");
    assert_eq!(wb.read_with(cx, |wb, cx| wb.active_editor().unwrap().read(cx).text()), "xbir\n", "typing goes to the shown group");
    cx.simulate_keystrokes("secondary-k secondary-m");
    cx.run_until_parked();
    assert_eq!(maximized(&wb, cx), None);
    assert_eq!((0..3).map(|id| group_bounds(id, cx)).collect::<Vec<_>>(), before, "the key brings the grid back at the earlier sizes");
}

/// Going to another group, splitting, or closing groups while one is maximized shows the whole grid again, so focus
/// never lands in a hidden group.
#[gpui::test]
fn editor_grid_maximize_ends_when_focus_or_the_grid_changes(cx: &mut TestAppContext) {
    let (wb, cx) = setup(cx);
    cx.run_until_parked();
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Toggle Maximize Editor Group", cx);
    assert_eq!(maximized(&wb, cx), Some(1));
    run(&wb, "View: Focus Left Editor Group", cx);
    assert_eq!(maximized(&wb, cx), None, "focusing the hidden group shows the grid");
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.focused()), 0);
    assert!(group_bounds(0, cx).size.width < group_bounds(1, cx).size.width * 1.5, "both groups are painted side by side");
    run(&wb, "View: Toggle Maximize Editor Group", cx);
    run(&wb, "View: Focus Right Editor Group", cx);
    run(&wb, "View: Focus Left Editor Group", cx);
    assert_eq!(maximized(&wb, cx), None, "coming back to the group does not maximize it again");
    run(&wb, "View: Toggle Maximize Editor Group", cx);
    run(&wb, "View: Split Editor", cx);
    assert_eq!(maximized(&wb, cx), None, "a new split shows every group");
    run(&wb, "View: Toggle Maximize Editor Group", cx);
    cx.simulate_keystrokes("secondary-w");
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.groups().len()), 2);
    assert_eq!(maximized(&wb, cx), None, "closing the maximized group shows the rest");
    run(&wb, "View: Toggle Maximize Editor Group", cx);
    run(&wb, "View: Reset Editor Group Sizes", cx);
    assert_eq!(maximized(&wb, cx), None, "resetting sizes shows every group");
}

/// A double click on the empty part of a group's tab strip maximizes that group and a second one restores the grid; a
/// double click on a tab still only keeps its preview open.
#[gpui::test]
fn editor_grid_double_click_on_the_tab_strip_toggles_maximize(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-maximize-click");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "hello\n").unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    open(&wb, &file, cx);
    run(&wb, "View: Split Editor", cx);
    let double_click = |selector: &'static str, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector}")).center();
        for count in [1, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: gpui::Modifiers::none(),
                click_count: count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent { button: MouseButton::Left, position: at, modifiers: gpui::Modifiers::none(), click_count: count });
        }
        cx.run_until_parked();
    };
    double_click("tab-1-0", cx);
    assert_eq!(maximized(&wb, cx), None, "a double click on a tab does not maximize");
    double_click("tab-strip-empty-0", cx);
    assert_eq!(maximized(&wb, cx), Some(0), "the clicked group is the one maximized");
    assert_eq!(wb.read_with(cx, |wb, _| wb.tabs.layout.focused()), 0);
    double_click("tab-strip-empty-0", cx);
    assert_eq!(maximized(&wb, cx), None);
}

fn focused_group_bounds(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> gpui::Bounds<Pixels> {
    let id = wb.read_with(cx, |wb, _| wb.tabs.layout.focused());
    cx.debug_bounds(Box::leak(format!("editor-group-{id}").into_boxed_str())).expect("the focused group is drawn")
}

fn inside(inner: gpui::Bounds<Pixels>, outer: gpui::Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() && inner.right() <= outer.right() && inner.top() >= outer.top() && inner.bottom() <= outer.bottom()
}

/// The signature popup of the left group, near its right edge, moves left to stay inside the group; a signature wider
/// than the group is cut to the group's width. Far from the edge it starts at the caret.
#[gpui::test]
fn the_signature_popup_stays_inside_its_group(cx: &mut TestAppContext) {
    let dir = fresh("editor-grid-signature-edge");
    let file = dir.join("calls.rs");
    std::fs::write(&file, format!("{}pick(1);\n", " ".repeat(36))).unwrap();
    let (wb, cx) = setup(cx);
    cx.simulate_resize(size(px(1280.), px(800.)));
    open(&wb, &dir, cx);
    open(&wb, &file, cx);
    run(&wb, "View: Split Editor", cx);
    run(&wb, "View: Focus Left Editor Group", cx);
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    let group = focused_group_bounds(&wb, cx);
    let popup = |label: &str, col: usize, cx: &mut VisualTestContext| {
        ed.update(cx, |e, cx| {
            e.set_cursor_line_col_for_test(0, col, cx);
            e.set_signature_for_test(label, None, cx);
        });
        cx.run_until_parked();
        cx.debug_bounds("signature-help").expect("the signature popup is drawn")
    };
    let near_edge = popup("pick(const std::string &s, double d, bool exact, int depth)", 41, cx);
    assert!(inside(near_edge, group), "{near_edge:?} inside {group:?}");
    assert!(group.right() - near_edge.right() < px(40.), "moved left only as far as needed: {near_edge:?} in {group:?}");
    let wide = popup(&format!("pick({})", "argument: u32, ".repeat(40)), 41, cx);
    assert!(inside(wide, group), "{wide:?} inside {group:?}");
    let short = popup("pick(int a)", 0, cx);
    assert!(inside(short, group) && short.left() < group.left() + px(120.), "at the caret: {short:?} in {group:?}");
}

/// A window debugging a paused program with `main.rs` open in one group.
fn debugging<'a>(name: &str, width: f32, cx: &'a mut TestAppContext) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let dir = fresh(name);
    let file = dir.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let (wb, cx) = setup(cx);
    cx.simulate_resize(size(px(width), px(800.)));
    open(&wb, &dir, cx);
    open(&wb, &file, cx);
    wb.update(cx, |wb, cx| {
        wb.push_paused_session_for_test("fixture", cx);
        cx.notify();
    });
    (wb, cx)
}

/// From the left group, `split` and even out the sizes; then the toolbar lies inside exactly one group, below its tabs.
fn split_and_check_the_toolbar(wb: &Entity<Workbench>, split: &str, groups: usize, cx: &mut VisualTestContext) {
    run(wb, "View: Focus Left Editor Group", cx);
    run(wb, split, cx);
    run(wb, "View: Reset Editor Group Sizes", cx);
    let ids = wb.read_with(cx, |wb, _| wb.tabs.layout.groups());
    assert_eq!(ids.len(), groups);
    let bar = cx.debug_bounds("debug-toolbar").expect("the toolbar is drawn");
    // A group scrolled out of view is not drawn and keeps the bounds it was last drawn at, which may be another's.
    let mut panes = Vec::new();
    for bounds in ids.iter().filter_map(|id| cx.debug_bounds(Box::leak(format!("editor-group-{id}").into_boxed_str()))) {
        if !panes.contains(&bounds) {
            panes.push(bounds);
        }
    }
    let hosts: Vec<_> = panes.iter().copied().filter(|g| inside(bar, *g)).collect();
    assert_eq!(hosts.len(), 1, "{groups} groups: {bar:?} lies inside exactly one of {panes:?}");
    assert!(bar.top() >= hosts[0].top() + px(crate::ui::layout::TABBAR_H), "{groups} groups: below the tab strip");
}

/// While debugging, the floating toolbar sits inside one group, below its tab strip, with two groups, three, and grids
/// where a group of the top row is narrow: it never covers a divider between groups.
#[gpui::test]
fn the_debug_toolbar_stays_inside_one_group(cx: &mut TestAppContext) {
    let (wb, cx) = debugging("editor-grid-debug-toolbar", 1280., cx);
    for (split, groups) in [("View: Split Editor", 2), ("View: Split Editor", 3), ("View: Split Editor Down", 4), ("View: Split Editor", 5)] {
        split_and_check_the_toolbar(&wb, split, groups, cx);
    }
}

/// Columns narrower than the toolbar (the grid scrolls sideways): its buttons wrap inside one column instead of
/// spilling over the dividers.
#[gpui::test]
fn the_debug_toolbar_wraps_in_a_narrow_column(cx: &mut TestAppContext) {
    let (wb, cx) = debugging("editor-grid-debug-toolbar-narrow", 900., cx);
    for groups in 2..=5 {
        split_and_check_the_toolbar(&wb, "View: Split Editor", groups, cx);
    }
    let bar = cx.debug_bounds("debug-toolbar").unwrap();
    assert!(bar.size.width <= px(160.) && bar.size.height > px(40.), "two rows of buttons: {bar:?}");
}
