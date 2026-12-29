//! Undo in the Explorer of a folder on an SSH host, against the throwaway `sshd` (`test_sshd`): the agent on the server keeps
//! what is deleted, and gives it back.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::qa_integration_tests::wait_secs;
use crate::qa_workbench_tests::{fresh, setup};
use crate::test_sshd::{ALIAS, Sshd};
use crate::tree::TreeEvent;

fn s(path: &Path) -> String {
    crate::ui::local_path(path)
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn wait(cx: &mut VisualTestContext, what: &str, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
    wait_secs(cx, 60, what, |cx| {
        cx.executor().advance_clock(Duration::from_millis(300));
        done(cx)
    });
}

/// A window on the server with `dir` open and deletes kept.
fn connected<'a>(dir: &Path, cx: &'a mut TestAppContext) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let (wb, cx) = setup(cx);
    cx.update(|_, cx| cx.update_global::<Settings, _>(|s, _| s.enable_trash = true));
    wb.update_in(cx, |wb, window, cx| wb.connect(ALIAS.into(), window, cx));
    wait(cx, "connected", |cx| wb.read_with(cx, |wb, _| wb.ports_ready()));
    let path = s(dir);
    wb.update_in(cx, |wb, window, cx| wb.open_path(&path, window, cx));
    let rows = std::fs::read_dir(dir).unwrap().count();
    wait(cx, "the folder over SSH", |cx| wb.read_with(cx, |wb, cx| wb.tree_names(cx)).len() == rows);
    (wb, cx)
}

fn event(wb: &Entity<Workbench>, ev: TreeEvent, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.tree_event_for_test(ev, window, cx));
    cx.run_until_parked();
}

fn settle(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wait(cx, "the file operation", |cx| wb.read_with(cx, |wb, _| wb.roots.file_operation.is_none() && !wb.roots.file_undo.is_waiting()));
}

fn undo(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> (bool, String) {
    settle(wb, cx);
    wb.update_in(cx, |wb, window, cx| wb.focus_tree(window, cx));
    cx.simulate_keystrokes("secondary-z");
    settle(wb, cx);
    wb.read_with(cx, |wb, _| wb.notice_for_test()).unwrap_or_default()
}

/// The entries the server keeps, by the names they had.
fn kept(sshd: &Sshd) -> Vec<String> {
    let Ok(places) = std::fs::read_dir(sshd.deleted_dir()) else { return Vec::new() };
    let mut names: Vec<_> = places.flat_map(|p| std::fs::read_dir(p.unwrap().path()).unwrap()).map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[gpui::test]
fn deletes_on_the_server_come_back(cx: &mut TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("undo-delete-ssh") else { return };
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("undo-ssh-delete");
    std::fs::create_dir_all(dir.join("klasör/iç")).unwrap();
    std::fs::write(dir.join("klasör/iç/ğ.txt"), "inside").unwrap();
    std::fs::write(dir.join("a.txt"), "a").unwrap();
    std::fs::write(dir.join("b.txt"), "b").unwrap();
    // Kept by an earlier connection for longer than a week: cleaned up on connect. The folder is another window's as well.
    let old = sshd.deleted_dir().join("1000-1-1");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("old"), "").unwrap();
    let (wb, cx) = connected(&dir, cx);
    wait(cx, "the old entry to go", |_| !old.exists());

    event(&wb, TreeEvent::Delete(s(&dir.join("klasör")), true), cx);
    let (title, detail) = cx.pending_prompt().unwrap();
    assert_eq!(title, format!("Delete “klasör” on {ALIAS}?"));
    assert_eq!(
        detail,
        format!("Undo in the Explorer brings it back while this window is open. {ALIAS} keeps deleted files for up to 7 days, at most 1 GB in all.")
    );
    cx.simulate_prompt_answer("Delete");
    settle(&wb, cx);
    assert!(!dir.join("klasör").exists());
    assert_eq!(kept(&sshd), ["klasör"]);
    assert_eq!(std::fs::metadata(sshd.deleted_dir()).unwrap().permissions().mode() & 0o777, 0o700);

    event(&wb, TreeEvent::DeleteMany(vec![s(&dir.join("a.txt")), s(&dir.join("b.txt"))]), cx);
    assert_eq!(cx.pending_prompt().unwrap().0, format!("Delete 2 items on {ALIAS}?"));
    cx.simulate_prompt_answer("Delete");
    settle(&wb, cx);
    assert_eq!(kept(&sshd), ["a.txt", "b.txt", "klasör"]);

    assert_eq!(undo(&wb, cx), (false, "Undid the last file operation for 2 items.".into()));
    assert_eq!((read(dir.join("a.txt")), read(dir.join("b.txt"))), ("a".into(), "b".into()));
    assert_eq!(undo(&wb, cx), (false, "Restored “klasör”.".into()));
    assert_eq!(read(dir.join("klasör/iç/ğ.txt")), "inside");
    assert_eq!(kept(&sshd), Vec::<String>::new());
    wait(cx, "the Explorer as it was", |cx| wb.read_with(cx, |wb, cx| wb.tree_names(cx)).len() == 3);
}

/// The server cannot keep it (here its folder is a link, which is refused): the permanent question comes, and nothing is
/// deleted before it is answered.
#[gpui::test]
fn what_cannot_be_kept_is_deleted_only_after_the_permanent_question(cx: &mut TestAppContext) {
    let Some(sshd) = crate::test_sshd::start("undo-refused-ssh") else { return };
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("undo-ssh-refused");
    ["a.txt", "b.txt", "c.txt"].iter().for_each(|name| std::fs::write(dir.join(name), name).unwrap());
    let elsewhere = sshd.dir.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, sshd.deleted_dir()).unwrap();
    let (wb, cx) = connected(&dir, cx);
    event(&wb, TreeEvent::Delete(s(&dir.join("a.txt")), false), cx);
    cx.simulate_prompt_answer("Delete");
    wait(cx, "the permanent question", |cx| cx.has_pending_prompt());
    let (title, detail) = cx.pending_prompt().unwrap();
    assert_eq!(title, "Delete “a.txt” permanently?");
    assert!(detail.contains("can't be kept for undo"), "{detail}");
    assert!(dir.join("a.txt").exists());
    cx.simulate_prompt_answer("Delete Permanently");
    wait(cx, "the delete", |_| !dir.join("a.txt").exists());
    assert_eq!(undo(&wb, cx).1, "The last delete was permanent and can't be undone.");

    event(&wb, TreeEvent::DeleteMany(vec![s(&dir.join("b.txt")), s(&dir.join("c.txt"))]), cx);
    cx.simulate_prompt_answer("Delete");
    wait(cx, "the permanent question", |cx| cx.has_pending_prompt());
    assert_eq!(cx.pending_prompt().unwrap().0, format!("Permanently delete 2 items on {ALIAS}?"));
    cx.simulate_prompt_answer("Cancel");
    settle(&wb, cx);
    assert!(dir.join("b.txt").exists() && dir.join("c.txt").exists());

    // Undoing a copy is no silent delete either.
    event(&wb, TreeEvent::Copy(s(&dir.join("b.txt"))), cx);
    event(&wb, TreeEvent::Paste { dir: s(&dir) }, cx);
    settle(&wb, cx);
    let copy = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).find(|p| !p.ends_with("b.txt") && !p.ends_with("c.txt")).unwrap();
    for answer in ["Cancel", "Delete Permanently"] {
        undo(&wb, cx);
        let (title, detail) = cx.pending_prompt().expect("a question");
        assert_eq!(title, format!("Delete “{}” permanently?", copy.file_name().unwrap().to_str().unwrap()));
        assert!(copy.exists() && detail.contains("can't be brought back"), "{detail}");
        cx.simulate_prompt_answer(answer);
        settle(&wb, cx);
        assert_eq!(copy.exists(), answer == "Cancel");
    }
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0, "the link is not followed");
}

/// The connection drops before the undo: it says so, keeps the step, and does it once the connection is back.
#[gpui::test]
fn an_undo_without_a_connection_is_done_after_the_reconnect(cx: &mut TestAppContext) {
    let Some(mut sshd) = crate::test_sshd::start("undo-dropped-ssh") else { return };
    let _en = crate::i18n::LangGuard::set("en");
    let dir = fresh("undo-ssh-dropped");
    let dest = dir.join("dest");
    std::fs::create_dir(&dest).unwrap();
    let paths: Vec<_> = ["a", "b"].map(|name| dir.join(name)).to_vec();
    paths.iter().for_each(|p| std::fs::write(p, "text").unwrap());
    let (wb, cx) = connected(&dir, cx);
    event(&wb, TreeEvent::CutMany(paths.iter().map(|p| s(p)).collect()), cx);
    event(&wb, TreeEvent::Paste { dir: s(&dest) }, cx);
    cx.simulate_prompt_answer("Move");
    settle(&wb, cx);
    assert!(paths.iter().all(|p| !p.exists()));
    // Held back: refused attempts take milliseconds on the tests' clock, so a slow start of the server would outlast them all.
    let host = wb.read_with(cx, |wb, _| wb.remote.host.clone());
    let hold = host.hold_reconnect();
    sshd.stop_server();
    wait(cx, "the drop", |_| matches!(host.stat("/"), Err(host::HostError::Disconnected(_))));
    let (error, text) = undo(&wb, cx);
    assert!(error && text.ends_with("The rest was not reached; undo again to go on."), "{text}");
    assert!(paths.iter().all(|p| !p.exists()));
    sshd.restart_server();
    drop(hold);
    wait(cx, "the connection", |_| host.stat("/").is_ok());
    assert_eq!(undo(&wb, cx), (false, "Undid the last file operation for 2 items.".into()));
    assert!(paths.iter().all(|p| read(p.clone()) == "text"));
}
