//! Editors in windows of their own: one document shared with the tabs, closing and returning, restarts.

use super::*;
use crate::qa_workbench_tests::{fresh, open, open_in, setup, setup_persistent};
use gpui::VisualTestContext;

fn window_of(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> (gpui::WindowHandle<EditorWindow>, usize) {
    wb.read_with(cx, |wb, _| {
        assert_eq!(wb.chrome.editor_windows.len(), 1, "one editor window");
        (wb.chrome.editor_windows[0].window, wb.chrome.editor_windows[0].slot)
    })
}

fn window_count(cx: &mut VisualTestContext) -> usize {
    cx.update(|_, cx| cx.windows().len())
}

/// AC3: a copy in its own window is the same document: typing there changes the tab's text and dirty state, one undo
/// in the tab takes it back, and each view keeps its own cursor.
#[gpui::test]
fn a_copied_editor_shares_text_undo_and_dirty_state_with_its_tab(cx: &mut gpui::TestAppContext) {
    let dir = fresh("edwin-shared");
    let file = dir.join("notes.txt");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    let (wb, vcx) = setup(cx);
    open(&wb, &dir, vcx);
    open_in(&wb, &file, vcx);
    let ed = wb.read_with(vcx, |wb, _| wb.active_editor().cloned()).expect("an editor");
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(true, window, cx));
    vcx.run_until_parked();
    let (handle, slot) = window_of(&wb, vcx);
    assert!(slot >= MAX_GROUPS, "a view after the groups' views");
    wb.read_with(vcx, |wb, _| {
        assert_eq!(wb.tabs.editors, vec![ed.clone()], "the tab stays");
        assert_eq!(wb.all_editors().len(), 1, "no second copy of the document");
    });
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_keystrokes("down down");
    win.simulate_input("new");
    win.run_until_parked();
    assert_eq!(ed.read_with(vcx, |e, _| e.text()), "one\ntwo\nnewthree\n");
    assert!(wb.read_with(vcx, |wb, cx| wb.any_dirty(cx)), "the workbench sees the change");
    let (tab_view, window_view) = ed.update(vcx, |e, _| (e.view_for_slot(0), e.view_for_slot(slot)));
    assert_ne!(tab_view.line, window_view.line, "each view keeps its own cursor");
    // One undo history: undoing in the tab takes back what was typed in the window.
    wb.update_in(vcx, |wb, window, cx| wb.focus_group_key(wb.tabs.current_key(), window, cx));
    vcx.simulate_keystrokes("cmd-z");
    vcx.run_until_parked();
    assert_eq!(ed.read_with(vcx, |e, _| e.text()), "one\ntwo\nthree\n");
    assert!(!ed.read_with(vcx, |e, _| e.is_dirty()));
    // ⌘W in the window closes that view only; the tab keeps the document, and no question is asked.
    let windows = window_count(vcx);
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_keystrokes("cmd-w");
    vcx.run_until_parked();
    assert!(!vcx.has_pending_prompt());
    wb.read_with(vcx, |wb, _| assert!(wb.chrome.editor_windows.is_empty() && wb.tabs.editors == vec![ed.clone()]));
    assert_eq!(window_count(vcx), windows - 1, "its window closed");
    assert!(!ed.read_with(vcx, |e, _| e.has_slot(slot)), "its view is gone");
}

/// Moving takes the tab away; closing the window brings the same editor back as a tab, unsaved changes and all.
#[gpui::test]
fn closing_a_moved_editors_window_returns_it_as_a_tab_with_its_changes(cx: &mut gpui::TestAppContext) {
    let dir = fresh("edwin-return");
    let file = dir.join("a.txt");
    std::fs::write(&file, "alpha\n").unwrap();
    let (wb, vcx) = setup(cx);
    open(&wb, &dir, vcx);
    open_in(&wb, &file, vcx);
    let ed = wb.read_with(vcx, |wb, _| wb.active_editor().cloned()).expect("an editor");
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(false, window, cx));
    vcx.run_until_parked();
    let (handle, slot) = window_of(&wb, vcx);
    wb.read_with(vcx, |wb, _| {
        assert!(wb.tabs.editors.is_empty(), "the tab moved");
        assert_eq!(wb.all_editors(), vec![ed.clone()], "the workbench still owns the document");
    });
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_input("x");
    assert!(win.simulate_close(), "the window closes");
    vcx.run_until_parked();
    wb.read_with(vcx, |wb, _| {
        assert!(wb.chrome.editor_windows.is_empty());
        assert_eq!(wb.tabs.editors, vec![ed.clone()], "back as a tab of the focused group");
        assert_eq!(wb.active_editor(), Some(&ed));
    });
    assert!(ed.read_with(vcx, |e, _| e.is_dirty() && e.text() == "xalpha\n"), "nothing was lost");
    assert!(!ed.read_with(vcx, |e, _| e.has_slot(slot)));
}

/// AC5: ⌘W on the last view of a changed file asks like closing its last tab; Cancel keeps it, Don't Save closes it.
#[gpui::test]
fn closing_the_last_view_of_a_changed_file_in_its_window_asks_first(cx: &mut gpui::TestAppContext) {
    let dir = fresh("edwin-ask");
    let file = dir.join("b.txt");
    std::fs::write(&file, "beta\n").unwrap();
    let (wb, vcx) = setup(cx);
    open(&wb, &dir, vcx);
    open_in(&wb, &file, vcx);
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(false, window, cx));
    vcx.run_until_parked();
    let (handle, _) = window_of(&wb, vcx);
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_input("y");
    win.simulate_keystrokes("cmd-w");
    win.run_until_parked();
    assert!(vcx.has_pending_prompt(), "asks to save");
    crate::question::cancel_keeps_focus(&wb, vcx, "Cancel");
    vcx.run_until_parked();
    assert_eq!(wb.read_with(vcx, |wb, _| wb.chrome.editor_windows.len()), 1, "Cancel keeps it");
    let windows = window_count(vcx);
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_keystrokes("cmd-w");
    win.run_until_parked();
    vcx.simulate_prompt_answer("Don't Save");
    vcx.run_until_parked();
    wb.read_with(vcx, |wb, _| {
        assert!(wb.chrome.editor_windows.is_empty() && wb.all_editors().is_empty(), "closed");
        assert!(wb.nav.closed.iter().any(|c| c.0.ends_with("b.txt")), "offered by Reopen Closed Editor");
    });
    assert_eq!(window_count(vcx), windows - 1);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "beta\n", "nothing was written");
}

/// Opening the file again while it is only in its window shows the same document in a tab (no second copy); closing
/// the folder closes the window with the tabs.
#[gpui::test]
fn reopening_shares_the_windowed_document_and_closing_the_folder_closes_its_window(cx: &mut gpui::TestAppContext) {
    let dir = fresh("edwin-reopen");
    let file = dir.join("c.txt");
    std::fs::write(&file, "gamma\n").unwrap();
    let (wb, vcx) = setup(cx);
    open(&wb, &dir, vcx);
    open_in(&wb, &file, vcx);
    let ed = wb.read_with(vcx, |wb, _| wb.active_editor().cloned()).expect("an editor");
    let windows = window_count(vcx);
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(false, window, cx));
    vcx.run_until_parked();
    open_in(&wb, &file, vcx);
    wb.read_with(vcx, |wb, _| {
        assert_eq!(wb.tabs.editors, vec![ed.clone()], "the same editor is the tab");
        assert_eq!(wb.chrome.editor_windows.len(), 1, "and still in its window");
    });
    wb.update(vcx, |wb, cx| wb.close_folder(cx));
    vcx.run_until_parked();
    assert!(wb.read_with(vcx, |wb, _| wb.chrome.editor_windows.is_empty()));
    assert_eq!(window_count(vcx), windows, "its window closed with the folder");
}

/// Go to definition inside the same file, asked in the editor's window, moves that window's view (not the tab's).
#[gpui::test]
fn a_location_in_the_same_file_is_revealed_in_the_editors_own_window(cx: &mut gpui::TestAppContext) {
    let dir = fresh("edwin-reveal");
    let file = dir.join("d.txt");
    std::fs::write(&file, "1\n2\n3\n4\n5\n").unwrap();
    let (wb, vcx) = setup(cx);
    open(&wb, &dir, vcx);
    open_in(&wb, &file, vcx);
    let ed = wb.read_with(vcx, |wb, _| wb.active_editor().cloned()).expect("an editor");
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(true, window, cx));
    vcx.run_until_parked();
    let (handle, slot) = window_of(&wb, vcx);
    let _ = handle;
    wb.update(vcx, |wb, cx| wb.use_editor_window(slot, cx));
    vcx.run_until_parked();
    let path = ed.read_with(vcx, |e, _| e.path.clone());
    assert!(wb.update(vcx, |wb, cx| wb.reveal_in_editor_window(&ed, &path, 3, 0, cx)));
    vcx.run_until_parked();
    let (tab_view, window_view) = ed.update(vcx, |e, _| (e.view_for_slot(0), e.view_for_slot(slot)));
    assert_eq!((tab_view.line, window_view.line), (0, 3), "only the window's view moved");
    assert!(!wb.update(vcx, |wb, cx| wb.reveal_in_editor_window(&ed, "/elsewhere.txt", 0, 0, cx)), "another file opens in a tab");
}

/// AC6: after a restart the window comes back on its file (the tab it was moved out of does not), on a display.
#[gpui::test]
fn a_restart_brings_editor_windows_back_on_a_display(cx: &mut gpui::TestAppContext) {
    let home = fresh("edwin-restart-home");
    let dir = fresh("edwin-restart-project");
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    let (wb, vcx) = setup_persistent(cx, &home);
    open(&wb, &dir, vcx);
    open_in(&wb, &dir.join("a.txt"), vcx);
    open_in(&wb, &dir.join("b.txt"), vcx);
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(false, window, cx));
    vcx.run_until_parked();
    let wb = crate::qa_workbench_tests::restart_with(wb, vcx, &home, crate::settings::Startup::Continue);
    let start = std::time::Instant::now();
    while wb.read_with(vcx, |wb, _| wb.chrome.editor_windows.is_empty()) && start.elapsed() < std::time::Duration::from_secs(10) {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let (handle, _) = window_of(&wb, vcx);
    wb.read_with(vcx, |wb, cx| {
        let name = |e: &Entity<EditorView>| ui::file_name(&e.read(cx).path).to_string();
        assert_eq!(name(&wb.chrome.editor_windows[0].editor), "b.txt");
        assert_eq!(wb.tabs.editors.iter().map(name).collect::<Vec<_>>(), vec!["a.txt"], "b.txt is only in its window");
    });
    let display = vcx.update(|_, cx| cx.primary_display().unwrap().bounds());
    let at = vcx.update(|_, cx| handle.update(cx, |_, window, _| window.bounds()).unwrap());
    assert!(display.contains(&at.origin) && at.size.width <= display.size.width, "{at:?} on {display:?}");
}

/// A file moved into its own window stays only there across restarts, also when the app is killed: the tab loaded to
/// show it at a restart is not saved as a tab, so the next start does not bring it back in the main window too.
#[gpui::test]
fn a_moved_editor_stays_only_in_its_window_across_two_kills(cx: &mut gpui::TestAppContext) {
    let home = fresh("edwin-twice-home");
    let dir = fresh("edwin-twice-project");
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    let (wb, vcx) = setup_persistent(cx, &home);
    open(&wb, &dir, vcx);
    open_in(&wb, &dir.join("a.txt"), vcx);
    open_in(&wb, &dir.join("b.txt"), vcx);
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(false, window, cx));
    vcx.run_until_parked();
    let mut wb = wb;
    for restart in 1..=2 {
        // Killed, as a crash would: what the restore saved is all the next start has.
        wb = crate::qa_workbench_tests::restart_after_kill(wb, vcx, &home);
        let start = std::time::Instant::now();
        while wb.read_with(vcx, |wb, _| wb.chrome.editor_windows.is_empty()) && start.elapsed() < std::time::Duration::from_secs(10) {
            vcx.run_until_parked();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        wb.read_with(vcx, |wb, cx| {
            let name = |e: &Entity<EditorView>| ui::file_name(&e.read(cx).path).to_string();
            assert_eq!(wb.chrome.editor_windows.iter().map(|d| name(&d.editor)).collect::<Vec<_>>(), vec!["b.txt"], "restart {restart}");
            assert_eq!(wb.tabs.editors.iter().map(name).collect::<Vec<_>>(), vec!["a.txt"], "b.txt is only in its window after restart {restart}");
        });
    }
}

fn moved_into_window<'a>(
    name: &str,
    file_name: &str,
    text: &str,
    cx: &'a mut gpui::TestAppContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext, Entity<EditorView>, std::path::PathBuf) {
    let dir = fresh(name);
    let file = dir.join(file_name);
    std::fs::write(&file, text).unwrap();
    let (wb, vcx) = setup(cx);
    open(&wb, &dir, vcx);
    open_in(&wb, &file, vcx);
    let ed = wb.read_with(vcx, |wb, _| wb.active_editor().cloned()).expect("an editor");
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(true, window, cx));
    vcx.run_until_parked();
    (wb, vcx, ed, file)
}

/// Right-click in the editor's window opens the editor's context menu there, and its commands act on that window's
/// view.
#[gpui::test]
fn the_context_menu_opens_in_the_editors_window_and_acts_on_it(cx: &mut gpui::TestAppContext) {
    let (wb, vcx, ed, _) = moved_into_window("edwin-menu", "e.rs", "one\ntwo\n", cx);
    let (handle, slot) = window_of(&wb, vcx);
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_keystrokes("down");
    let at = gpui::point(px(200.), px(8.));
    win.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    win.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    win.run_until_parked();
    wb.read_with(vcx, |wb, _| {
        assert!(wb.menu.is_some(), "the editor's menu is open");
        assert_eq!(wb.chrome.editor_host, Some(slot), "for this window");
        assert_eq!(wb.hosted_editor(), Some(&ed));
    });
    wb.update(vcx, |wb, cx| wb.select_menu_for_test(crate::i18n::t("Toggle Line Comment"), cx));
    vcx.run_until_parked();
    let text = ed.read_with(vcx, |e, _| e.text());
    assert!(text.contains("// "), "a line of this window was commented: {text:?}");
}

/// The command palette and Go to Line open in the editor's window and act on its view; ⌘F opens that view's find bar
/// and ⌘S saves the shared document.
#[gpui::test]
fn workbench_commands_work_in_the_editors_window(cx: &mut gpui::TestAppContext) {
    let (wb, vcx, ed, file) = moved_into_window("edwin-commands", "e.txt", "1\n2\n3\n4\n", cx);
    let (handle, slot) = window_of(&wb, vcx);
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_keystrokes("cmd-shift-p");
    win.run_until_parked();
    let picker = wb.read_with(vcx, |wb, _| wb.overlay.as_ref().map(|o| o.picker.clone())).expect("the palette is open");
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    assert!(win.update(|window, cx| picker.focus_handle(cx).is_focused(window)), "with the keyboard in this window");
    assert_eq!(wb.read_with(vcx, |wb, _| wb.hosted_editor().cloned()), Some(ed.clone()), "drawn in this window");
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_keystrokes("escape");
    win.run_until_parked();
    win.simulate_keystrokes("ctrl-g");
    win.simulate_input("3");
    win.simulate_keystrokes("enter");
    win.run_until_parked();
    let (tab_view, window_view) = ed.update(vcx, |e, _| (e.view_for_slot(0), e.view_for_slot(slot)));
    assert_eq!((tab_view.line, window_view.line), (0, 2), "Go to Line moved this window's view");
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_keystrokes("cmd-f");
    win.run_until_parked();
    assert!(ed.update(vcx, |e, _| e.in_slot(slot, |e| e.find_open())), "the find bar of this window's view");
    assert!(!ed.update(vcx, |e, _| e.in_slot(0, |e| e.find_open())));
    let mut win = VisualTestContext::from_window(handle.into(), vcx);
    win.simulate_keystrokes("escape");
    win.simulate_input("x");
    win.simulate_keystrokes("cmd-s");
    win.run_until_parked();
    assert!(!ed.read_with(vcx, |e, _| e.is_dirty()));
    assert!(std::fs::read_to_string(&file).unwrap().contains('x'), "saved from the window");
}

/// A file restored into its window and also opened from the command line keeps its tab: both show one document.
#[gpui::test]
fn a_restored_window_never_takes_the_tab_of_a_file_opened_from_the_command_line(cx: &mut gpui::TestAppContext) {
    let home = fresh("edwin-cli-home");
    let dir = fresh("edwin-cli-project");
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    let (wb, vcx) = setup_persistent(cx, &home);
    open(&wb, &dir, vcx);
    open_in(&wb, &dir.join("a.txt"), vcx);
    open_in(&wb, &dir.join("b.txt"), vcx);
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(false, window, cx));
    vcx.run_until_parked();
    assert!(wb.update(vcx, |wb, cx| wb.prepare_quit(cx)));
    drop(wb);
    let db = home.join("state.db");
    let data = home.to_path_buf();
    let wb = vcx.update(|window, cx| {
        window.replace_root(cx, |window, cx| {
            let mut w = Workbench::with_state(state::State::open(&db).ok(), None, window, cx);
            w.set_data_dir(data);
            w
        })
    });
    vcx.update(|_, cx| cx.global_mut::<crate::settings::Settings>().startup = crate::settings::Startup::Continue);
    let b = dir.join("b.txt").to_string_lossy().into_owned();
    wb.update_in(vcx, |wb, window, cx| wb.open_path(&b, window, cx));
    let start = std::time::Instant::now();
    while wb.read_with(vcx, |wb, _| wb.chrome.editor_windows.is_empty()) && start.elapsed() < std::time::Duration::from_secs(10) {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    vcx.run_until_parked();
    wb.read_with(vcx, |wb, cx| {
        let name = |e: &Entity<EditorView>| ui::file_name(&e.read(cx).path).to_string();
        assert_eq!(wb.chrome.editor_windows.len(), 1, "the window is back");
        assert_eq!(name(&wb.chrome.editor_windows[0].editor), "b.txt");
        assert!(wb.tabs.editors.iter().any(|e| name(e) == "b.txt"), "and the file asked for is a tab");
        assert_eq!(wb.all_editors().iter().filter(|e| name(e) == "b.txt").count(), 1, "one document");
    });
    // Restoring again over a file that is already a tab (it was open before the restore) attaches a window to it.
    wb.update_in(vcx, |wb, window, cx| wb.return_editor_windows(window, cx));
    vcx.run_until_parked();
    let saved = SavedEditorWindows::parse(r#"{"version":1,"windows":[{"path":"b.txt","only_here":true}]}"#);
    wb.update_in(vcx, |wb, window, cx| wb.restore_editor_windows(saved, &[], window, cx));
    vcx.run_until_parked();
    wb.read_with(vcx, |wb, cx| {
        let name = |e: &Entity<EditorView>| ui::file_name(&e.read(cx).path).to_string();
        assert_eq!(wb.chrome.editor_windows.len(), 1);
        assert!(wb.tabs.editors.iter().any(|e| name(e) == "b.txt"), "the tab stays");
    });
}

/// A file open, and whether closing it (as the close dialog's Save does) went through.
fn open_to_close(cx: &mut gpui::TestAppContext, name: &str) -> (Entity<Workbench>, Entity<EditorView>, std::path::PathBuf, std::rc::Rc<std::cell::Cell<bool>>) {
    let dir = fresh(name);
    let file = dir.join("notes.txt");
    std::fs::write(&file, "text\n").unwrap();
    let (wb, vcx) = setup(cx);
    open(&wb, &dir, vcx);
    open_in(&wb, &file, vcx);
    let ed = wb.read_with(vcx, |wb, _| wb.active_editor().cloned()).expect("an editor");
    (wb, ed, file, Default::default())
}

/// The autosave of an older text is still on its way (a slow host) when Save is chosen in the close dialog.
#[gpui::test]
fn saving_before_closing_writes_what_was_typed_during_an_older_save(cx: &mut gpui::TestAppContext) {
    let (wb, ed, file, closed) = open_to_close(cx, "edwin-close-newer");
    let seen = closed.clone();
    let vcx = &mut VisualTestContext::from_window(cx.windows()[0], cx);
    wb.update_in(vcx, |wb, window, cx| {
        ed.update(cx, |e, cx| {
            e.insert_at_for_test(0, "older ", cx);
            e.autosave_now(cx);
            assert!(e.is_saving());
            e.insert_at_for_test(0, "newer ", cx);
        });
        wb.save_then_close(&ed, std::rc::Rc::new(move |_: &mut Workbench, _: &_, _: &mut _, _: &mut Context<Workbench>| seen.set(true)), window, cx);
    });
    vcx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "newer older text\n", "the newest text is on disk");
    assert!(closed.get(), "and the file closes");
}

#[gpui::test]
fn typing_on_while_the_close_dialog_saves_keeps_the_file_open(cx: &mut gpui::TestAppContext) {
    let (wb, ed, file, closed) = open_to_close(cx, "edwin-close-late");
    let seen = closed.clone();
    let vcx = &mut VisualTestContext::from_window(cx.windows()[0], cx);
    wb.update_in(vcx, |wb, window, cx| {
        ed.update(cx, |e, cx| e.insert_at_for_test(0, "saved ", cx));
        wb.save_then_close(&ed, std::rc::Rc::new(move |_: &mut Workbench, _: &_, _: &mut _, _: &mut Context<Workbench>| seen.set(true)), window, cx);
        ed.update(cx, |e, cx| e.insert_at_for_test(0, "late ", cx));
    });
    vcx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "saved text\n");
    assert!(!closed.get(), "the late text is not on disk, so the file stays");
    assert!(ed.read_with(vcx, |e, _| e.is_dirty() && e.text() == "late saved text\n"));
}

/// Save in the close dialog that fails keeps the file; a save later on is an ordinary save.
#[cfg(unix)]
#[gpui::test]
fn a_save_after_a_failed_save_and_close_does_not_close_the_file(cx: &mut gpui::TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let (wb, ed, file, _) = open_to_close(cx, "edwin-close-failed");
    let vcx = &mut VisualTestContext::from_window(cx.windows()[0], cx);
    let folder_mode = |mode| std::fs::set_permissions(file.parent().unwrap(), std::fs::Permissions::from_mode(mode)).unwrap();
    vcx.simulate_input("typed ");
    folder_mode(0o500);
    vcx.simulate_keystrokes("cmd-w");
    vcx.run_until_parked();
    vcx.simulate_prompt_answer("Save");
    vcx.run_until_parked();
    folder_mode(0o700);
    assert!(ed.read_with(vcx, |e, _| e.is_dirty()), "the save failed");
    assert_eq!(wb.read_with(vcx, |wb, _| wb.tabs.editors.len()), 1, "so the file stays open");
    vcx.simulate_keystrokes("cmd-s");
    vcx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "typed text\n");
    assert_eq!(wb.read_with(vcx, |wb, _| wb.tabs.editors.len()), 1, "saving does not close it");
}

/// The watcher has every open file, not only the tabs of the group in use.
#[gpui::test]
fn files_in_other_groups_and_in_windows_of_their_own_are_watched(cx: &mut gpui::TestAppContext) {
    let dir = fresh("edwin-watched");
    let files = ["front.txt", "beside.txt", "window.txt"].map(|n| dir.join(n));
    for f in &files {
        std::fs::write(f, "x\n").unwrap();
    }
    let (wb, vcx) = setup(cx);
    open(&wb, &dir, vcx);
    open_in(&wb, &files[2], vcx);
    wb.update_in(vcx, |wb, window, cx| wb.editor_into_new_window(false, window, cx));
    vcx.run_until_parked();
    open_in(&wb, &files[0], vcx);
    let first = wb.read_with(vcx, |wb, _| wb.tabs.current_key());
    wb.update_in(vcx, |wb, window, cx| wb.run_command_for_test("View: Split Editor", window, cx));
    vcx.run_until_parked();
    open_in(&wb, &files[1], vcx);
    wb.update_in(vcx, |wb, window, cx| wb.focus_group_key(first, window, cx));
    vcx.run_until_parked();
    wb.update(vcx, |wb, cx| wb.sync_watches(cx));
    wb.read_with(vcx, |wb, cx| {
        assert!(!wb.tabs.editors.iter().any(|e| e.read(cx).path.ends_with("beside.txt")), "only in the other group");
        for f in &files {
            assert!(wb.watched.contains(&ui::local_path(f)), "{} is watched: {:?}", f.display(), wb.watched);
        }
    });
}

#[test]
fn saved_editor_windows_are_versioned_and_bounded() {
    let ok = r#"{"version":1,"windows":[{"path":"src/a.rs","only_here":true,"view":[3,1,0],"at":[10,20,800,600]},{"path":"b.txt"}]}"#;
    let saved = SavedEditorWindows::parse(ok).expect("valid");
    assert_eq!(saved.only_here().collect::<Vec<_>>(), vec!["src/a.rs"]);
    let many = format!(r#"{{"version":1,"windows":[{}]}}"#, [r#"{"path":"a"}"#; MAX_DETACHED + 1].join(","));
    for bad in ["", "{", r#"{"version":2,"windows":[]}"#, r#"{"version":1,"windows":[{"path":""}]}"#, r#"{"version":1,"windows":[{"path":"a","x":1}]}"#, &many]
    {
        assert!(SavedEditorWindows::parse(bad).is_none(), "{bad}");
    }
    assert!(SavedEditorWindows::parse(&" ".repeat(MAX_TEXT + 1)).is_none());
}
