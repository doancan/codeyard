use super::*;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn tab(rank: usize) -> LimitTab {
    LimitTab { rank, dirty: false, pinned: false, preview: false }
}

#[test]
fn the_least_recently_used_tabs_close_first() {
    let tabs = [tab(2), tab(0), tab(3), tab(1)];
    assert_eq!(tabs_over_limit(&tabs, Some(1), 3), [2]);
    assert_eq!(tabs_over_limit(&tabs, Some(1), 2), [2, 0]);
    assert_eq!(tabs_over_limit(&tabs, Some(1), 4), Vec::<usize>::new());
    assert_eq!(tabs_over_limit(&tabs, Some(1), 10), Vec::<usize>::new());
}

#[test]
fn a_tab_that_is_not_in_the_recent_list_is_the_oldest() {
    let tabs = [tab(1), tab(usize::MAX), tab(0)];
    assert_eq!(tabs_over_limit(&tabs, Some(2), 2), [1]);
}

#[test]
fn the_front_dirty_and_pinned_tabs_stay_even_over_the_limit() {
    let tabs = [LimitTab { dirty: true, ..tab(9) }, LimitTab { pinned: true, ..tab(8) }, tab(0), tab(1)];
    assert_eq!(tabs_over_limit(&tabs, Some(2), 1), [3], "only the saved, unpinned tab that is not in front can go");
    assert_eq!(tabs_over_limit(&tabs, Some(3), 1), [2]);
}

#[test]
fn a_preview_tab_goes_before_older_tabs() {
    let tabs = [tab(5), LimitTab { preview: true, ..tab(1) }, tab(0)];
    assert_eq!(tabs_over_limit(&tabs, Some(2), 2), [1]);
    assert_eq!(tabs_over_limit(&tabs, Some(2), 1), [1, 0]);
}

fn names(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    wb.read_with(cx, |wb, cx| wb.tab_flags(cx).into_iter().map(|(name, ..)| name).collect())
}

fn open(wb: &Entity<Workbench>, root: &std::path::Path, file: &str, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.open_file(crate::ui::local_path(&root.join(file)), window, cx));
    cx.run_until_parked();
}

fn setup<'a>(cx: &'a mut TestAppContext, name: &str, files: &[&str]) -> (Entity<Workbench>, &'a mut VisualTestContext, std::path::PathBuf) {
    let root = crate::qa_workbench_tests::fresh(name);
    for file in files {
        std::fs::write(root.join(file), file).unwrap();
    }
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    wb.update(cx, |wb, cx| wb.replace_root(crate::ui::local_path(&root), cx));
    (wb, cx, root)
}

fn set_limit(cx: &mut VisualTestContext, enabled: bool, limit: usize) {
    cx.update(|_, cx| {
        let s = cx.global_mut::<Settings>();
        (s.editor_limit_enabled, s.editor_limit) = (enabled, limit);
    });
}

#[gpui::test]
fn opening_past_the_limit_closes_the_least_recently_used_saved_tab(cx: &mut TestAppContext) {
    let (wb, cx, root) = setup(cx, "tab-limit", &["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt", "g.txt"]);
    for file in ["a.txt", "b.txt", "c.txt"] {
        open(&wb, &root, file, cx);
    }
    assert_eq!(names(&wb, cx), ["a.txt", "b.txt", "c.txt"], "no limit by default");
    set_limit(cx, true, 3);
    open(&wb, &root, "d.txt", cx);
    assert_eq!(names(&wb, cx), ["b.txt", "c.txt", "d.txt"]);

    // Using b makes c the least recently used one.
    wb.update_in(cx, |wb, window, cx| wb.activate(0, window, cx));
    open(&wb, &root, "e.txt", cx);
    assert_eq!(names(&wb, cx), ["b.txt", "d.txt", "e.txt"]);

    // A tab with unsaved changes stays: the next least recently used one goes.
    wb.update_in(cx, |wb, window, cx| wb.activate(1, window, cx));
    let dirty = wb.read_with(cx, |wb, _| wb.tabs.editors[1].clone());
    dirty.update(cx, |e, cx| e.insert_at_for_test(0, "x", cx));
    open(&wb, &root, "f.txt", cx);
    assert_eq!(names(&wb, cx), ["d.txt", "e.txt", "f.txt"]);

    // Dirty and pinned tabs are never closed, so the group may stay over the limit.
    set_limit(cx, true, 2);
    wb.update(cx, |wb, cx| wb.toggle_pin(1, cx));
    assert_eq!(names(&wb, cx), ["e.txt", "d.txt", "f.txt"], "the pinned tab moves to the left");
    open(&wb, &root, "g.txt", cx);
    assert_eq!(names(&wb, cx), ["e.txt", "d.txt", "g.txt"]);
    assert!(wb.read_with(cx, |wb, cx| wb.tabs.editors[1].read(cx).is_dirty()));
}

#[gpui::test]
fn the_limit_does_nothing_while_the_setting_is_off(cx: &mut TestAppContext) {
    let (wb, cx, root) = setup(cx, "tab-limit-off", &["a.txt", "b.txt", "c.txt"]);
    set_limit(cx, false, 1);
    for file in ["a.txt", "b.txt", "c.txt"] {
        open(&wb, &root, file, cx);
    }
    assert_eq!(names(&wb, cx).len(), 3);
}
