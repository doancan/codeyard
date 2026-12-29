//! Find and replace in files across lines, in the window: the search field, the result rows, what opening a result selects,
//! and a Search Editor from the query to the undo; locally and over SSH.

use std::path::Path;
use std::time::Duration;

use gpui::{ClipboardItem, Entity, TestAppContext, VisualTestContext};

use crate::qa_workbench_tests::{fresh, open, setup, setup_persistent};
use crate::search::SearchPanel;
use crate::search_doc::{RunState, SearchSpec, Stale};
use crate::search_editor::{SearchEditor, SearchEditorEvent};
use crate::workbench::Workbench;

fn wait(cx: &mut VisualTestContext, what: &str, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
    let start = std::time::Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20 * crate::test_sshd::timeout_scale()), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn folder(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let dir = crate::ui::canonical_for_test(fresh(name));
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

fn read(dir: &Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap()
}

fn settle(search: &Entity<SearchPanel>, cx: &mut VisualTestContext) {
    wait(cx, "sidebar search", |cx| search.read_with(cx, |s, _| !s.is_searching() && s.summary_for_test().is_some()));
}

fn open_editor(wb: &Entity<Workbench>, pattern: &str, regex: bool, replacement: &str, cx: &mut VisualTestContext) -> Entity<SearchEditor> {
    let spec = SearchSpec { pattern: pattern.into(), regex, case_sensitive: true, replacement: replacement.into(), context: 1, ..Default::default() };
    let ed = wb.update_in(cx, |wb, window, cx| wb.open_search_editor_for_test(spec, None, window, cx)).expect("a folder is open");
    finished(&ed, cx);
    ed
}

fn finished(ed: &Entity<SearchEditor>, cx: &mut VisualTestContext) {
    wait(cx, "search editor run", |cx| ed.read_with(cx, |e, _| e.doc.state == RunState::Complete && e.doc.stale.is_none() && !e.is_running()));
}

fn send(ed: &Entity<SearchEditor>, ev: SearchEditorEvent, cx: &mut VisualTestContext) {
    ed.update(cx, |_, cx| cx.emit(ev));
    wait(cx, "search editor event", |cx| ed.read_with(cx, |e, _| e.busy.is_none()));
}

fn selected(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<String> {
    wb.read_with(cx, |wb, cx| wb.active_editor_entity().and_then(|e| e.read(cx).selected_text()))
}

/// ⇧↵ adds a line and ↵ searches; a paste keeps its line breaks and its tabs; ↑ moves in the text before it goes to the history.
#[gpui::test]
fn the_search_field_takes_several_lines(cx: &mut TestAppContext) {
    let dir = folder("ml-field", &[("a.txt", "x\r\nfoo\r\n\tbar\r\n"), ("b.txt", "foo bar\n")]);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let search = wb.read_with(cx, |wb, _| wb.search_panel());
    let query = |cx: &mut VisualTestContext| search.read_with(cx, |s, cx| s.state_for_test(cx).0);
    cx.simulate_keystrokes("cmd-shift-f");
    cx.simulate_input("x");
    cx.simulate_keystrokes("shift-enter");
    cx.simulate_input("foo");
    assert_eq!(query(cx), "x\nfoo");
    cx.simulate_keystrokes("enter");
    settle(&search, cx);
    assert_eq!(search.read_with(cx, |s, _| s.result_summary()), [("a.txt".to_string(), vec![1])]);
    assert_eq!(search.read_with(cx, |s, _| s.history_for_test()), ["x\nfoo"]);
    // Up: the first line, then the history (the search itself, selected whole).
    cx.simulate_keystrokes("up");
    cx.simulate_input("y");
    assert_eq!(query(cx), "xy\nfoo");
    cx.simulate_keystrokes("down");
    cx.simulate_input("!");
    assert_eq!(query(cx), "xy\nfo!o");
    cx.simulate_keystrokes("up up");
    assert_eq!(query(cx), "x\nfoo");
    // Copied from an indented CRLF file.
    cx.write_to_clipboard(ClipboardItem::new_string("foo\r\n\tbar".into()));
    cx.simulate_keystrokes("cmd-a cmd-v enter");
    assert_eq!(query(cx), "foo\n\tbar");
    settle(&search, cx);
    assert_eq!(search.read_with(cx, |s, _| s.result_summary()), [("a.txt".to_string(), vec![2])]);
}

/// Opening a result selects the match, all of it, also when it is longer than the preview that came with it.
#[gpui::test]
fn opening_a_result_selects_every_line_of_the_match(cx: &mut TestAppContext) {
    let long = format!("start\r\n{}end\r\n", "satır ğ\r\n".repeat(100));
    let dir = folder("ml-open", &[("a.txt", "bir\r\n  foo\r\nbar\r\nson\r\n"), ("b.txt", &long)]);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let search = wb.read_with(cx, |wb, _| wb.search_panel());
    cx.simulate_keystrokes("cmd-shift-f");
    cx.write_to_clipboard(ClipboardItem::new_string("foo\nbar".into()));
    cx.simulate_keystrokes("cmd-v enter");
    settle(&search, cx);
    search.update(cx, |s, cx| s.open_first(cx));
    wait(cx, "a.txt", |cx| selected(&wb, cx).is_some());
    assert_eq!(selected(&wb, cx).as_deref(), Some("foo\nbar"));
    let ed = open_editor(&wb, r"start\n(?s:.*)end", true, "", cx);
    ed.update(cx, |e, cx| e.step_match(1, cx));
    let whole = long.trim_end().replace("\r\n", "\n");
    wait(cx, "b.txt", |cx| selected(&wb, cx).is_some_and(|s| s == whole));
    // The file changed since: what is left of the line is selected, never text of another line.
    std::fs::write(dir.join("c.txt"), "one\ntwo\nthree\n").unwrap();
    let ed = open_editor(&wb, "one\ntwo", false, "", cx);
    std::fs::write(dir.join("c.txt"), "one\nother\n").unwrap();
    ed.update(cx, |e, cx| e.step_match(1, cx));
    wait(cx, "c.txt", |cx| wb.read_with(cx, |wb, cx| wb.active_path(cx)).is_some_and(|p| p.ends_with("c.txt")));
    assert_eq!(selected(&wb, cx).as_deref(), Some("one"));
}

/// From the sidebar's Replace All to the undo: the query keeps its lines, a row shows a break as ↵, the context starts after the
/// match, files keep their endings, and a file edited since is not undone.
#[gpui::test]
fn a_replacement_across_lines_is_reviewed_applied_and_undone(cx: &mut TestAppContext) {
    let files = [("a.txt", "bir\r\nfoo\r\nbar\r\nson\r\n"), ("b.txt", "foo\nbar\nfoo\nbar"), ("c.txt", "foo bar\n")];
    let dir = folder("ml-replace", &files);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let search = wb.read_with(cx, |wb, _| wb.search_panel());
    cx.simulate_keystrokes("cmd-shift-f");
    cx.write_to_clipboard(ClipboardItem::new_string("foo\nbar".into()));
    cx.simulate_keystrokes("cmd-v");
    settle(&search, cx);
    search.update(cx, |s, cx| {
        s.set_replacement("1\n2\n3", cx);
        s.request_replace_all(cx);
    });
    wait(cx, "review", |cx| wb.read_with(cx, |wb, cx| wb.active_search_editor_for_test().is_some_and(|e| e.read(cx).has_plan())));
    let ed = wb.read_with(cx, |wb, _| wb.active_search_editor_for_test()).unwrap();
    assert_eq!(ed.read_with(cx, |e, _| (e.doc.spec.pattern.clone(), e.doc.spec.replacement.clone())), ("foo\nbar".into(), "1\n2\n3".into()));
    assert_eq!(ed.read_with(cx, |e, _| e.apply_label_for_test()), "Apply 3 changes in 2 files");
    let rows = ed.read_with(cx, |e, _| e.rows_for_test());
    assert!(rows.contains(&"Line 2: foo↵bar → 1↵2↵3".to_string()), "{rows:?}");
    for (file, text) in files {
        assert_eq!(read(&dir, file), text, "nothing is written before Apply");
    }
    send(&ed, SearchEditorEvent::Apply, cx);
    assert_eq!(read(&dir, "a.txt"), "bir\r\n1\r\n2\r\n3\r\nson\r\n");
    assert_eq!(read(&dir, "b.txt"), "1\n2\n3\n1\n2\n3");
    std::fs::write(dir.join("b.txt"), "edited elsewhere\n").unwrap();
    send(&ed, SearchEditorEvent::Undo, cx);
    wait(cx, "undo", |cx| ed.read_with(cx, |e, _| e.report_lines_for_test().iter().any(|l| l.starts_with("Undo conflict"))));
    assert_eq!((read(&dir, "a.txt").as_str(), read(&dir, "b.txt").as_str()), (files[0].1, "edited elsewhere\n"));
    // The results: one row per match, then the line after its last line.
    send(&ed, SearchEditorEvent::Rerun, cx);
    finished(&ed, cx);
    wait(cx, "context", |cx| ed.read_with(cx, |e, _| e.rows_for_test().len() == 4));
    assert_eq!(ed.read_with(cx, |e, _| e.rows_for_test()), ["a.txt", "Line 1: bir", "Line 2: foo↵bar", "Line 4: son"]);
    assert!(ed.read_with(cx, |e, _| !e.title().contains('\n') && e.doc.as_text().contains("  2: foo↵bar\n")));
}

/// A captured line break is written with the file's first line ending: where that changes it, the row tells the two apart.
#[gpui::test]
fn a_row_says_which_line_ending_is_written(cx: &mut TestAppContext) {
    let dir = folder("ml-endings", &[("a.txt", "x\r\nfoo\nbar\r\n"), ("b.txt", "foo\r\nbar\r\n")]);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let ed = open_editor(&wb, r"foo(\n)bar", true, "bar$1foo", cx);
    send(&ed, SearchEditorEvent::Preview, cx);
    let rows = ed.read_with(cx, |e, _| e.rows_for_test());
    for row in ["Line 2: foo↵bar → bar␍↵foo", "Line 1: foo↵bar → bar↵foo"] {
        assert!(rows.contains(&row.to_string()), "{rows:?}");
    }
    send(&ed, SearchEditorEvent::Apply, cx);
    assert_eq!((read(&dir, "a.txt").as_str(), read(&dir, "b.txt").as_str()), ("x\r\nbar\r\nfoo\r\n", "bar\r\nfoo\r\n"));
}

/// The search field of the side bar with `text` pasted into it.
fn pasted<'a>(cx: &'a mut TestAppContext, name: &str, text: &str) -> (Entity<SearchPanel>, &'a mut VisualTestContext) {
    let dir = folder(name, &[("a.txt", "a\n")]);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    cx.simulate_keystrokes("cmd-shift-f");
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
    cx.simulate_keystrokes("cmd-v");
    (wb.read_with(cx, |wb, _| wb.search_panel()), cx)
}

#[gpui::test]
fn home_and_end_stay_on_the_line_of_the_caret(cx: &mut TestAppContext) {
    let (search, cx) = pasted(cx, "ml-home", "one\ntwo\nthree");
    cx.simulate_keystrokes("up end x home y");
    assert_eq!(search.read_with(cx, |s, cx| s.spec(cx).pattern), "one\nytwox\nthree");
}

/// In a field that shows its lines a click puts the caret where it lands.
#[gpui::test]
fn a_click_moves_the_caret_to_its_line_and_character(cx: &mut TestAppContext) {
    let (search, cx) = pasted(cx, "ml-click", "one\n\tçift\nthree");
    let text = |cx: &mut VisualTestContext| search.read_with(cx, |s, cx| s.spec(cx).pattern);
    let field = cx.debug_bounds("text-field-lines").expect("the lines are painted");
    let click = |x: f32, line: f32, cx: &mut VisualTestContext| {
        cx.simulate_click(field.origin + gpui::point(gpui::px(x), gpui::px(line * 18. + 9.)), gpui::Modifiers::none());
    };
    // Past the end of a line, at its start, and below the last line (inside the box).
    click(40., 0., cx);
    cx.simulate_keystrokes("1");
    click(0., 1., cx);
    cx.simulate_keystrokes("2");
    click(40., 2., cx);
    cx.simulate_keystrokes("3");
    assert_eq!(text(cx), "one1\n2\tçift\nthree3");
    // All of it selected: a click ends the selection.
    cx.simulate_keystrokes("cmd-a");
    click(0., 0., cx);
    cx.simulate_keystrokes("4");
    assert_eq!(text(cx), "4one1\n2\tçift\nthree3");
    // With more lines than are shown, the line under the pointer is not the one with that number.
    cx.simulate_keystrokes("cmd-a");
    cx.write_to_clipboard(ClipboardItem::new_string("0\n1\n2\n3\n4\n5\n6\n7".into()));
    cx.simulate_keystrokes("cmd-v");
    click(0., 1., cx);
    cx.simulate_keystrokes("a");
    assert_eq!(text(cx), "0\n1\n2\na3\n4\n5\n6\n7");
    // The caret was in view, so the lines stayed where they were.
    click(0., 5., cx);
    cx.simulate_keystrokes("b");
    assert_eq!(text(cx), "0\n1\n2\na3\n4\n5\n6\nb7");
}

/// The row of a change that others join lines to starts on an earlier line; it still opens at its own match.
#[gpui::test]
fn a_change_on_joined_lines_opens_at_its_own_match(cx: &mut TestAppContext) {
    let dir = folder("ml-joined", &[("a.txt", "a,\n  b,\n    c\n")]);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let ed = open_editor(&wb, r",\n\s*", true, "; ", cx);
    send(&ed, SearchEditorEvent::Preview, cx);
    let row = ed.read_with(cx, |e, _| e.rows_for_test().iter().position(|r| r.starts_with("Line 2:"))).expect("the second change");
    ed.update(cx, |e, cx| e.activate_row(row, cx));
    wait(cx, "a.txt", |cx| wb.read_with(cx, |wb, cx| wb.active_path(cx)).is_some_and(|p| p.ends_with("a.txt")));
    assert_eq!(selected(&wb, cx).as_deref(), Some(",\n    "));
}

/// Stop ends a preview that is being made; the results stay and can be previewed again.
#[gpui::test]
fn a_preview_can_be_stopped(cx: &mut TestAppContext) {
    let dir = folder("ml-stop", &[("a.txt", "foo\nbar\n")]);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let ed = open_editor(&wb, "foo\nbar", false, "x", cx);
    ed.update(cx, |_, cx| {
        cx.emit(SearchEditorEvent::Preview);
        cx.emit(SearchEditorEvent::Cancel);
    });
    wait(cx, "stopped", |cx| ed.read_with(cx, |e, _| e.busy.is_none() && e.message.is_some()));
    assert!(ed.read_with(cx, |e, _| !e.has_plan() && e.message.as_ref().is_some_and(|(m, error)| m.as_str() == "Preview stopped." && !error)));
    send(&ed, SearchEditorEvent::Preview, cx);
    assert!(ed.read_with(cx, |e, _| e.has_plan()));
}

/// The field shows its lines: the box grows with them, and stays as high as the other boxes for one line.
#[gpui::test]
fn the_query_box_grows_with_its_lines_up_to_a_limit(cx: &mut TestAppContext) {
    let dir = folder("ml-box", &[("a.txt", "a\n")]);
    let (wb, cx) = setup(cx);
    open(&wb, &dir, cx);
    let ed = open_editor(&wb, "a", false, "", cx);
    let mut height = |pattern: &str| {
        ed.update(cx, |e, cx| e.set_fields_for_test(pattern, "", false, cx));
        cx.run_until_parked();
        let at = ed.update_in(cx, |e, window, cx| e.access_view(10, window, cx).bounds.query).expect("the query is painted");
        ((at.y1 - at.y0) / f64::from(cx.update(|window, _| window.scale_factor()))).round()
    };
    let one = height("a");
    assert_eq!(one, f64::from(crate::ui::INPUT_H) - 2., "as high as every other box, inside its border");
    let (two, six, many) = (height("a\nb"), height(&["a"; 6].join("\n")), height(&["a"; 400].join("\n")));
    assert!(one < two && two < six && six == many, "{one} {two} {six} {many}");
}

/// A restart brings the query and the results back as they were, stale; a rerun finds them again.
#[gpui::test]
fn a_restored_search_editor_keeps_a_query_that_spans_lines(cx: &mut TestAppContext) {
    let home = crate::ui::canonical_for_test(fresh("ml-restart-home"));
    let dir = folder("ml-restart", &[("a.txt", "x\r\nfoo\r\nbar\r\n")]);
    let (wb, cx) = setup_persistent(cx, &home);
    open(&wb, &dir, cx);
    let ed = open_editor(&wb, "foo\nbar", false, "1\n2", cx);
    let (spec, files) = ed.read_with(cx, |e, _| (e.doc.spec.clone(), e.doc.files.clone()));
    let wb = crate::qa_workbench_tests::restart_with(wb, cx, &home, crate::settings::Startup::Continue);
    wait(cx, "restored", |cx| wb.read_with(cx, |wb, _| !wb.search_editors_for_test().is_empty()));
    let ed = wb.read_with(cx, |wb, _| wb.search_editors_for_test()[0].clone());
    assert_eq!(ed.read_with(cx, |e, cx| (e.doc.spec.clone(), e.edited_spec(cx))), (spec.clone(), spec));
    let was = &files[0].matches[0];
    ed.read_with(cx, |e, _| {
        let is = &e.doc.files[0].matches[0];
        assert_eq!((is.line, &is.preview, &is.ranges, e.doc.stale), (was.line, &was.preview, &was.ranges, Some(Stale::Restored)));
    });
    send(&ed, SearchEditorEvent::Rerun, cx);
    finished(&ed, cx);
    assert_eq!(ed.read_with(cx, |e, _| e.doc.match_count()), 1);
}

/// The agent on the other side finds the same matches; files keep their bytes through apply and undo.
#[gpui::test]
fn a_replacement_across_lines_works_over_ssh(cx: &mut TestAppContext) {
    let Some(_sshd) = crate::test_sshd::start("search-multiline-remote") else { return };
    let text = "bir\r\nfoo\r\nbar\r\nfoo bar\n";
    let dir = folder("ml-remote", &[("a.txt", text)]);
    let (wb, cx) = crate::qa_integration_tests::ssh_workbench(cx, &dir);
    let ed = open_editor(&wb, r"foo\n(\w+)", true, r"$1\nfoo", cx);
    assert_ne!(ed.read_with(cx, |e, _| e.doc.provenance.host.clone()), "Local");
    assert_eq!(ed.read_with(cx, |e, _| e.doc.match_count()), 1);
    send(&ed, SearchEditorEvent::Preview, cx);
    send(&ed, SearchEditorEvent::Apply, cx);
    assert_eq!(read(&dir, "a.txt"), "bir\r\nbar\r\nfoo\r\nfoo bar\n");
    send(&ed, SearchEditorEvent::Undo, cx);
    wait(cx, "undo", |cx| ed.read_with(cx, |e, _| e.report_lines_for_test().iter().any(|l| l.contains("Restored"))));
    assert_eq!(read(&dir, "a.txt"), text);
}
