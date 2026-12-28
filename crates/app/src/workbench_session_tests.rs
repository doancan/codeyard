//! A saved editor layout that cannot be used must not stop the window from starting.

use gpui::TestAppContext;

use crate::workbench::notifications_glue::model::Severity;

use crate::qa_workbench_tests::{fresh, open, open_in, project, restart_after_kill, setup_persistent};

/// Layouts a damaged database or a newer/older version could leave behind.
const BROKEN_LAYOUTS: &[&str] = &[
    "",
    "not json at all",
    "{}",
    "null",
    r#"{"version":9,"grid":{},"views":[]}"#,
    // Valid shape, but the focused group is not in the tree and a view names a group that does not exist.
    r#"{"version":1,"grid":{"version":1,"root":{"Group":{"id":0}},"focused":7},"views":[{"group":3,"path":"src/main.rs","line":0,"column":0,"scroll_line":0}]}"#,
    "\u{0}\u{1}\u{2}",
];

#[gpui::test]
fn a_broken_saved_layout_falls_back_to_one_group_and_warns(cx: &mut TestAppContext) {
    let home = fresh("home-broken-layout");
    let dir = project("broken-layout");
    let (mut wb, cx) = {
        let (wb, cx) = setup_persistent(cx, &home);
        (wb, cx)
    };
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    open_in(&wb, &dir.join("README.md"), cx);
    for (n, broken) in BROKEN_LAYOUTS.iter().enumerate() {
        super::fallback::forget_announcements();
        assert!(wb.update(cx, |wb, cx| wb.prepare_quit(cx)));
        let ws = wb.read_with(cx, |wb, _| wb.persist.workspace_id).unwrap_or_else(|| panic!("a workspace before layout {n}"));
        state::State::open(&home.join("state.db")).unwrap().set(&format!("editor_layout:{ws}"), broken).unwrap();
        wb = restart_after_kill(wb, cx, &home);
        let names: Vec<String> = wb.read_with(cx, |w, cx| w.open_paths(cx)).iter().map(|p| crate::ui::file_name(p).to_string()).collect();
        assert!(names.contains(&"main.rs".to_string()) && names.contains(&"README.md".to_string()), "layout {n} ({broken:?}): the tabs come back: {names:?}");
        assert_eq!(wb.read_with(cx, |w, _| w.tabs.layout.groups().len()), 1, "layout {n}: one group");
        let warned = wb.read_with(cx, |w, _| {
            w.notice_history().iter().any(|(severity, message)| *severity == Severity::Warning && message.contains("editor layout could not be read"))
        });
        assert!(warned, "layout {n} ({broken:?}): the warning");
        // The unreadable text is kept, in one place, before the next save overwrites the layout.
        let kept = state::State::open(&home.join("state.db")).unwrap().get(&super::fallback::corrupt_key(ws));
        assert_eq!(kept.as_deref(), Some(*broken), "layout {n}: a copy of what could not be read");
    }
}

#[gpui::test]
fn a_good_layout_does_not_warn(cx: &mut TestAppContext) {
    let home = fresh("home-good-layout");
    let dir = project("good-layout");
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    assert!(wb.update(cx, |wb, cx| wb.prepare_quit(cx)));
    let wb = restart_after_kill(wb, cx, &home);
    assert!(!wb.read_with(cx, |w, _| w.notice_history().iter().any(|(_, m)| m.contains("editor layout"))));
}

#[gpui::test]
fn the_unreadable_layout_is_announced_once_per_session_and_one_copy_is_kept(cx: &mut TestAppContext) {
    let home = fresh("home-once-layout");
    let dir = project("once-layout");
    let (mut wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    super::fallback::forget_announcements();
    let mut warnings = 0;
    for round in 0..3 {
        assert!(wb.update(cx, |wb, cx| wb.prepare_quit(cx)));
        let ws = wb.read_with(cx, |wb, _| wb.persist.workspace_id).expect("a workspace");
        state::State::open(&home.join("state.db")).unwrap().set(&format!("editor_layout:{ws}"), &format!("broken {round}")).unwrap();
        wb = restart_after_kill(wb, cx, &home);
        warnings += wb.read_with(cx, |w, _| w.notice_history().iter().filter(|(_, m)| m.contains("editor layout could not be read")).count());
        let kept = state::State::open(&home.join("state.db")).unwrap().get(&super::fallback::corrupt_key(ws));
        assert_eq!(kept, Some(format!("broken {round}")), "round {round}: the newest unreadable layout is the one copy");
    }
    assert_eq!(warnings, 1, "told once for this workspace in this session");
}

/// Type into the active editor and let the 1 s backup timer write the backup.
fn type_and_back_up(cx: &mut gpui::VisualTestContext, text: &str) {
    cx.simulate_input(text);
    cx.executor().advance_clock(std::time::Duration::from_secs(2));
    cx.run_until_parked();
}

/// A file with a backup that exists but cannot be opened as text (here: it became binary) is not taken for a deleted one:
/// no editor that would write the backup over it opens, the backup stays and the reason is shown.
#[gpui::test]
fn a_backed_up_file_that_cannot_be_read_is_not_restored_as_deleted(cx: &mut TestAppContext) {
    let home = fresh("home-backup-unreadable");
    let dir = project("backup-unreadable");
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    type_and_back_up(cx, "// unsaved\n");
    assert!(wb.update(cx, |wb, cx| wb.prepare_quit(cx)));
    let ws = wb.read_with(cx, |wb, _| wb.persist.workspace_id).expect("a workspace");
    let binary: &[u8] = b"\x00\x01binary now\x00";
    std::fs::write(dir.join("src/main.rs"), binary).unwrap();
    let wb = restart_after_kill(wb, cx, &home);
    let open_paths = wb.read_with(cx, |w, cx| w.open_paths(cx));
    assert!(!open_paths.iter().any(|p| p.ends_with("main.rs")), "no editor for the unreadable file: {open_paths:?}");
    let backups = state::State::open(&home.join("state.db")).unwrap().backups(ws).unwrap();
    assert!(backups.iter().any(|b| b.rel_path == "src/main.rs"), "the backup is kept: {backups:?}");
    let told = wb.read_with(cx, |w, _| w.notice_history().iter().any(|(severity, m)| *severity == Severity::Error && m.contains("main.rs")));
    assert!(told, "the reason is shown: {:?}", wb.read_with(cx, |w, _| w.notice_history()));
    assert_eq!(std::fs::read(dir.join("src/main.rs")).unwrap(), binary);
}

/// A file with a backup that was deleted comes back with its unsaved text, marked deleted so saving creates it again.
#[gpui::test]
fn a_backed_up_file_that_was_deleted_comes_back_with_its_text(cx: &mut TestAppContext) {
    let home = fresh("home-backup-deleted");
    let dir = project("backup-deleted");
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    type_and_back_up(cx, "// unsaved\n");
    assert!(wb.update(cx, |wb, cx| wb.prepare_quit(cx)));
    std::fs::remove_file(dir.join("src/main.rs")).unwrap();
    let wb = restart_after_kill(wb, cx, &home);
    let ed = wb.read_with(cx, |w, cx| w.all_editors().into_iter().find(|e| e.read(cx).path.ends_with("main.rs"))).expect("the editor comes back");
    assert_eq!(ed.read_with(cx, |e, _| e.text()), "// unsaved\nfn main() {}\n");
}

/// The backup timer's write can still be under way when the tab is closed with Don't Save: when it ends it must not
/// record the backup again, or the discarded changes come back at the next start.
#[gpui::test]
fn a_backup_that_finishes_after_its_tab_was_closed_without_saving_is_not_kept(cx: &mut TestAppContext) {
    let home = fresh("home-backup-discarded");
    let dir = project("backup-discarded");
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    cx.simulate_input("// discard me\n");
    let plan = wb.read_with(cx, |wb, cx| wb.plan_backups(cx)).expect("a backup to write");
    let written = super::write_blobs(&plan.dir, plan.writes, &plan.order, plan.generation);
    cx.simulate_keystrokes("cmd-w");
    cx.simulate_prompt_answer("Don't Save");
    cx.run_until_parked();
    assert!(wb.read_with(cx, |w, cx| w.open_paths(cx)).is_empty(), "the tab is closed");
    wb.update(cx, |wb, cx| wb.finish_backups(plan.ws, written, plan.removals, plan.generation, cx));
    let backups = state::State::open(&home.join("state.db")).unwrap().backups(plan.ws).unwrap();
    assert!(backups.is_empty(), "no backup is recorded: {backups:?}");
    let blobs: Vec<_> = std::fs::read_dir(&plan.dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    assert!(blobs.is_empty(), "no backup file is left: {blobs:?}");
}

/// Quitting or closing the folder writes the backups at once while the timer's write of older text may still be running:
/// whichever ends last, the backup holds the newer text.
#[gpui::test]
fn an_older_backup_write_that_ends_last_does_not_replace_a_newer_one(cx: &mut TestAppContext) {
    let home = fresh("home-backup-order");
    let dir = project("backup-order");
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    cx.simulate_input("// older\n");
    let older = wb.read_with(cx, |wb, cx| wb.plan_backups(cx)).expect("a backup to write");
    cx.simulate_input("// newer\n");
    wb.update(cx, |wb, cx| wb.flush_backups(cx));
    let blob = older.writes[0].blob.clone();
    let _ = super::write_blobs(&older.dir, older.writes, &older.order, older.generation);
    let text = wb.read_with(cx, |w, cx| w.active_editor_entity().map(|e| e.read(cx).text())).expect("the editor");
    assert_eq!(std::fs::read_to_string(&blob).unwrap(), text, "the backup holds the newer text");
}

/// The timer's write can end after the folder was switched (the switch writes its own, newer backup first): it must not
/// delete that backup because no editor of the new folder has the file.
#[gpui::test]
fn a_late_backup_from_the_previous_folder_keeps_its_newer_backup(cx: &mut TestAppContext) {
    use crate::test_paths::AppPath;
    let home = fresh("home-backup-switch");
    let (dir, other) = (project("backup-switch"), project("backup-switch-other"));
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    cx.simulate_input("// older\n");
    let older = wb.read_with(cx, |wb, cx| wb.plan_backups(cx)).expect("a backup to write");
    let written = super::write_blobs(&older.dir, older.writes, &older.order, older.generation);
    cx.simulate_input("// newer\n");
    wb.update(cx, |wb, cx| wb.set_root(other.app(), cx));
    cx.run_until_parked();
    assert_eq!(wb.read_with(cx, |wb, cx| wb.root_for_test(cx)).as_deref(), Some(other.app().as_str()), "the folder switched");
    wb.update(cx, |wb, cx| wb.finish_backups(older.ws, written, older.removals, older.generation, cx));
    let backups = state::State::open(&home.join("state.db")).unwrap().backups(older.ws).unwrap();
    let backup = backups.iter().find(|b| b.rel_path == "src/main.rs").expect("the newer backup is still recorded");
    assert_eq!(std::fs::read_to_string(&backup.blob_path).unwrap(), "// older\n// newer\nfn main() {}\n");
}

/// A document read again from the disk counts its versions from the start: an edit in it is not the edit backed up before.
#[gpui::test]
fn an_edit_after_a_reload_is_not_taken_for_the_one_backed_up_before(cx: &mut TestAppContext) {
    let home = fresh("home-backup-epoch");
    let dir = project("backup-epoch");
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    type_and_back_up(cx, "a");
    let ed = wb.read_with(cx, |w, _| w.active_editor_entity()).expect("the editor");
    std::fs::write(dir.join("src/main.rs"), "from outside\n").unwrap();
    ed.update(cx, |e, cx| e.reload(cx));
    cx.run_until_parked();
    cx.simulate_input("b");
    let text = ed.read_with(cx, |e, _| e.text());
    assert!(text.contains("from outside"), "{text}");
    assert!(wb.read_with(cx, |wb, cx| wb.has_unbacked_dirty(cx)), "the new edit has no backup yet");
    assert!(wb.update(cx, |wb, cx| wb.prepare_quit(cx)));
    let ws = wb.read_with(cx, |wb, _| wb.persist.workspace_id).expect("a workspace");
    let backups = state::State::open(&home.join("state.db")).unwrap().backups(ws).unwrap();
    assert_eq!(std::fs::read_to_string(&backups[0].blob_path).unwrap(), text, "quitting backed up the new text");
}

/// `window.restoreSession` is about tabs; unsaved text is kept by `files.hotExit` alone. A quit that did not ask brings it back.
#[gpui::test]
fn unsaved_edits_come_back_without_session_restore_and_the_other_tabs_do_not(cx: &mut TestAppContext) {
    for (n, killed) in [("quit", false), ("killed", true)] {
        let home = fresh(&format!("home-no-restore-{n}"));
        let dir = project(&format!("no-restore-{n}"));
        let (wb, cx) = setup_persistent(cx, &home);
        cx.update(|_, cx| cx.global_mut::<crate::settings::Settings>().restore_session = false);
        open(&wb, &dir, cx);
        open_in(&wb, &dir.join("README.md"), cx);
        open_in(&wb, &dir.join("src/main.rs"), cx);
        type_and_back_up(cx, "// unsaved\n");
        let wb =
            if killed { restart_after_kill(wb, cx, &home) } else { crate::qa_workbench_tests::restart_with(wb, cx, &home, crate::settings::Startup::Continue) };
        let paths = wb.read_with(cx, |w, cx| w.open_paths(cx));
        assert!(paths.len() == 1 && paths[0].ends_with("src/main.rs"), "{n}: only the file with unsaved text: {paths:?}");
        let ed = wb.read_with(cx, |w, _| w.active_editor_entity()).expect("the editor");
        assert_eq!(ed.read_with(cx, |e, _| (e.text(), e.is_dirty())), ("// unsaved\nfn main() {}\n".to_string(), true), "{n}");
    }
}

/// With nothing reopened at the start, the start says where unsaved text waits.
#[gpui::test]
fn a_start_on_the_welcome_page_names_the_folders_with_unsaved_edits(cx: &mut TestAppContext) {
    let home = fresh("home-kept-edits");
    let dir = project("kept-edits");
    let (wb, cx) = setup_persistent(cx, &home);
    cx.update(|_, cx| cx.global_mut::<crate::settings::Settings>().restore_session = false);
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    let told = |wb: &gpui::Entity<super::Workbench>, cx: &mut gpui::VisualTestContext| {
        wb.read_with(cx, |w, _| w.notice_history().iter().any(|(_, m)| m.contains("Unsaved changes are kept") && m.contains("kept-edits")))
    };
    let wb = crate::qa_workbench_tests::restart_with(wb, cx, &home, crate::settings::Startup::Welcome);
    assert!(!told(&wb, cx), "nothing unsaved, nothing said");
    open(&wb, &dir, cx);
    open_in(&wb, &dir.join("src/main.rs"), cx);
    type_and_back_up(cx, "// unsaved\n");
    let wb = crate::qa_workbench_tests::restart_with(wb, cx, &home, crate::settings::Startup::Welcome);
    assert_eq!(wb.read_with(cx, |wb, cx| wb.root_for_test(cx)), None, "the start stays on the Welcome page");
    assert!(told(&wb, cx), "{:?}", wb.read_with(cx, |w, _| w.notice_history()));
}

/// The UI thread takes a generation for every backup plan: that must not wait while a background write holds the
/// lock that orders the renames.
#[test]
fn taking_a_backup_generation_does_not_wait_for_a_write_in_progress() {
    let order = super::BlobOrder::default();
    let held = order.0.written.lock().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let taker = order.clone();
    std::thread::spawn(move || tx.send(taker.next_generation()).unwrap());
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(1), "a generation while a write holds the lock");
    drop(held);
}
