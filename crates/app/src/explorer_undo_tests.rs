//! Undo in the Explorer, driven as the user drives it: each operation from its command or key, then the undo key.

use std::path::{Path, PathBuf};

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::super::types::InputPurpose;
use super::*;
use crate::qa_integration_tests::wait_ticking;
use crate::qa_workbench_tests::{fresh, open, setup};
use crate::tree::TreeEvent;

fn s(path: &Path) -> String {
    crate::ui::local_path(path)
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn opened<'a>(dir: &Path, cx: &'a mut TestAppContext) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let (wb, cx) = setup(cx);
    open(&wb, dir, cx);
    let rows = std::fs::read_dir(dir).unwrap().count();
    wait_ticking(cx, "the Explorer", |cx| wb.read_with(cx, |wb, cx| wb.tree_names(cx)).len() == rows);
    (wb, cx)
}

fn trash_on(cx: &mut VisualTestContext) {
    cx.update(|_, cx| {
        cx.update_global::<Settings, _>(|s, _| {
            s.enable_trash = true;
            s.confirm_delete = false;
        })
    });
}

fn event(wb: &Entity<Workbench>, ev: TreeEvent, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.tree_event_for_test(ev, window, cx));
    cx.run_until_parked();
}

/// The operation has finished.
fn settle(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wait_ticking(cx, "the file operation", |cx| wb.read_with(cx, |wb, _| wb.roots.file_operation.is_none() && !wb.roots.file_undo.is_waiting()));
    cx.run_until_parked();
}

/// The undo key with the keyboard in the Explorer; returns the notice.
fn undo(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> (bool, String) {
    settle(wb, cx);
    wb.update_in(cx, |wb, window, cx| wb.focus_tree(window, cx));
    cx.simulate_keystrokes("secondary-z");
    settle(wb, cx);
    wb.read_with(cx, |wb, _| wb.notice_for_test()).unwrap_or_default()
}

/// The notice of an undone create or copy: it was moved, not deleted, whatever `files.enableTrash` says.
fn removed(name: &str) -> String {
    let kept = crate::test_tmp::root().join("deleted");
    assert!(std::fs::read_dir(&kept).unwrap().flatten().any(|place| place.path().join(name).exists()), "{name} is kept");
    format!("Removed “{name}” again.\nWhat was removed is kept in {} for up to 7 days.", s(&kept))
}

fn create(wb: &Entity<Workbench>, dir: &Path, name: &str, is_dir: bool, cx: &mut VisualTestContext) {
    let dir = s(dir);
    wb.update_in(cx, |wb, window, cx| wb.finish_input(InputPurpose::Create { dir, is_dir }, name.into(), window, cx));
    settle(wb, cx);
}

#[gpui::test]
fn each_operation_is_taken_back_in_turn(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("explorer-undo-each");
    std::fs::create_dir(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    std::fs::write(dir.join("sil.txt"), "sil").unwrap();
    let (wb, cx) = opened(&dir, cx);
    trash_on(cx);
    let tree = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, cx| wb.tree_names(cx));

    create(&wb, &dir, "klasör/yeni.txt", false, cx);
    wb.update_in(cx, |wb, window, cx| wb.finish_input(InputPurpose::Rename { path: s(&dir.join("a.txt")) }, "ğ.txt".into(), window, cx));
    settle(&wb, cx);
    event(&wb, TreeEvent::Copy(s(&dir.join("ğ.txt"))), cx);
    event(&wb, TreeEvent::Paste { dir: s(&dir.join("sub")) }, cx);
    settle(&wb, cx);
    event(&wb, TreeEvent::Delete(s(&dir.join("sil.txt")), false), cx);
    settle(&wb, cx);
    assert!(!dir.join("sil.txt").exists() && dir.join("sub/ğ.txt").exists() && dir.join("klasör/yeni.txt").exists());

    if cfg!(windows) {
        assert_eq!(undo(&wb, cx), (false, "Undo can't bring items back from the Recycle Bin. Restore them there.".into()));
    } else {
        assert_eq!(undo(&wb, cx), (false, "Restored “sil.txt”.".into()));
        assert_eq!(read(dir.join("sil.txt")), "sil");
        wait_ticking(cx, "the restored file in the Explorer", |cx| tree(cx).contains(&"sil.txt".to_string()));
    }
    assert_eq!(undo(&wb, cx), (false, removed("ğ.txt")));
    assert!(!dir.join("sub/ğ.txt").exists());
    assert_eq!(undo(&wb, cx), (false, "Renamed “ğ.txt” back to “a.txt”.".into()));
    assert_eq!(read(dir.join("a.txt")), "a");
    assert_eq!(undo(&wb, cx), (false, removed("klasör")));
    assert!(!dir.join("klasör").exists());
    assert_eq!(undo(&wb, cx), (false, "There is no file operation to undo.".into()));
    wait_ticking(cx, "the Explorer as it was", |cx| tree(cx) == if cfg!(windows) { vec!["sub", "a.txt"] } else { vec!["sub", "a.txt", "sil.txt"] });
}

/// A delete with the Trash off cannot be undone. The undo says so, and only the next one takes back what came before.
#[gpui::test]
fn a_permanent_delete_is_named_instead_of_undoing_the_step_before(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("explorer-undo-permanent");
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    ["b", "c"].iter().for_each(|name| std::fs::write(dir.join(name), "").unwrap());
    let (wb, cx) = opened(&dir, cx);
    assert!(!cx.update(|_, cx| cx.global::<Settings>().enable_trash), "off unless asked for");
    create(&wb, &dir, "new", true, cx);
    event(&wb, TreeEvent::Delete(s(&dir.join("a.txt")), false), cx);
    let (_, detail) = cx.pending_prompt().unwrap();
    assert_eq!(detail, "This can't be undone. Turn on files.enableTrash to make deletes undoable.");
    cx.simulate_prompt_answer("Delete");
    wait_ticking(cx, "the delete", |_| !dir.join("a.txt").exists());
    assert_eq!(undo(&wb, cx), (false, "The last delete was permanent and can't be undone. Turn on files.enableTrash to make deletes undoable.".into()));
    assert!(dir.join("new").exists());
    assert_eq!(undo(&wb, cx).1, removed("new"));
    event(&wb, TreeEvent::DeleteMany(vec![s(&dir.join("b")), s(&dir.join("c"))]), cx);
    let (_, detail) = cx.pending_prompt().unwrap();
    assert!(detail.starts_with("This can't be undone. Turn on files.enableTrash to make deletes undoable.\n"), "{detail}");
    cx.simulate_prompt_answer("Cancel");
}

/// A batch is one step. What cannot go back is named and can be tried again; the rest goes back.
#[gpui::test]
fn a_batch_goes_back_together_and_reports_what_did_not(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("explorer-undo-batch");
    let dest = dir.join("dest");
    std::fs::create_dir(&dest).unwrap();
    let paths: Vec<_> = ["a", "b", "c"].map(|name| dir.join(name)).to_vec();
    paths.iter().for_each(|p| std::fs::write(p, "text").unwrap());
    let (wb, cx) = opened(&dir, cx);
    event(&wb, TreeEvent::CutMany(paths.iter().map(|p| s(p)).collect()), cx);
    event(&wb, TreeEvent::Paste { dir: s(&dest) }, cx);
    cx.simulate_prompt_answer("Move");
    settle(&wb, cx);
    assert!(paths.iter().all(|p| !p.exists()));
    std::fs::write(&paths[1], "in the way").unwrap();
    let (error, text) = undo(&wb, cx);
    assert!(error && text.starts_with("Undid the last file operation for 2 items.\n“"), "{text}");
    assert!(text.contains("is taken by something else now, which is never overwritten."), "{text}");
    assert_eq!((read(paths[0].clone()), read(paths[1].clone()), read(dest.join("b"))), ("text".into(), "in the way".into(), "text".into()));
    std::fs::remove_file(&paths[1]).unwrap();
    assert_eq!(undo(&wb, cx).1, format!("Moved “b” back to {}.", s(&dir)));
    assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 0);
}

/// Tabs follow a move back with their unsaved text; a file made here is not removed from under text that was never saved.
#[gpui::test]
fn open_tabs_keep_their_unsaved_text(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("explorer-undo-tabs");
    std::fs::write(dir.join("a.txt"), "disk\n").unwrap();
    let (wb, cx) = opened(&dir, cx);
    wb.update_in(cx, |wb, window, cx| wb.move_path_for_test(s(&dir.join("a.txt")), s(&dir.join("b.txt")), window, cx));
    settle(&wb, cx);
    open(&wb, &dir.join("b.txt"), cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("x");
    assert_eq!(undo(&wb, cx).1, "Renamed “b.txt” back to “a.txt”.");
    let editor = wb.read_with(cx, |wb, _| wb.active_editor().cloned()).unwrap();
    editor.read_with(cx, |e, _| {
        assert_eq!(e.path, s(&dir.join("a.txt")));
        assert!(e.is_dirty() && e.text().starts_with('x'), "{:?}", e.text());
    });
    assert_eq!(read(dir.join("a.txt")), "disk\n");

    create(&wb, &dir, "new.txt", false, cx);
    wait_ticking(cx, "the new file's tab", |cx| wb.read_with(cx, |wb, cx| wb.active_path(cx)) == Some(s(&dir.join("new.txt"))));
    cx.run_until_parked();
    cx.simulate_keystrokes("y");
    assert_eq!(undo(&wb, cx), (true, "“new.txt” has unsaved changes in a tab.".into()));
    assert!(dir.join("new.txt").exists());
}

/// Saving puts a new file in the place of the old one; to the user it is the file that was moved.
#[gpui::test]
fn a_moved_file_that_was_saved_since_goes_back(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("explorer-undo-saved");
    std::fs::write(dir.join("a.txt"), "disk\n").unwrap();
    let (wb, cx) = opened(&dir, cx);
    wb.update_in(cx, |wb, window, cx| wb.move_path_for_test(s(&dir.join("a.txt")), s(&dir.join("b.txt")), window, cx));
    settle(&wb, cx);
    open(&wb, &dir.join("b.txt"), cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("x secondary-s");
    wait_ticking(cx, "the save", |_| read(dir.join("b.txt")).starts_with('x'));
    cx.run_until_parked();
    assert_eq!(undo(&wb, cx).1, "Renamed “b.txt” back to “a.txt”.");
    assert_eq!(read(dir.join("a.txt")), "xdisk\n");
}

/// The key belongs to the text while the filter box or an editor has it, and another folder has steps of its own.
#[gpui::test]
fn the_key_acts_on_files_only_in_the_explorer_and_only_on_this_folder(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("explorer-undo-focus");
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    let (wb, cx) = opened(&dir, cx);
    create(&wb, &dir, "new", true, cx);
    wb.update_in(cx, |wb, window, cx| wb.focus_tree(window, cx));
    cx.simulate_keystrokes("secondary-f n secondary-z");
    settle(&wb, cx);
    assert!(dir.join("new").exists(), "the filter box had the keyboard");
    wb.update_in(cx, |wb, window, cx| wb.focus_tree(window, cx));
    cx.simulate_keystrokes("escape");
    open(&wb, &dir.join("a.txt"), cx);
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-z");
    settle(&wb, cx);
    assert!(dir.join("new").exists(), "the editor had the keyboard");

    let other = fresh("explorer-undo-focus-other");
    open(&wb, &other, cx);
    cx.run_until_parked();
    assert_eq!(undo(&wb, cx).1, "There is no file operation to undo.");
    assert!(dir.join("new").exists());
}
