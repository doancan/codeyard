//! The gutter marks of Go, Python and JavaScript tests, from an opened file to the run they start.

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

use super::*;
use crate::qa_workbench_tests::{fresh, open, open_in, setup};
use crate::testexp::Outcome;

const PY: &str = "import os\n\ndef test_top():\n    pass\n\nclass TestUser:\n    def helper(self):\n        pass\n\n    def test_ad_ğ(self):\n        pass\n";
const GO: &str = "package x\n\nfunc TestA(t *testing.T) {}\nfunc helper() {}\nfunc TestB(t *testing.T) {}\n";
const TS: &str = "describe('math', () => {\n  it('adds (1 + 1)', () => {});\n  test('subtracts', () => {});\n});\n";
const JEST: &str = r#"{ "devDependencies": { "jest": "29" } }"#;

/// A project with `files`, open in a window that trusts every folder.
fn project<'a>(cx: &'a mut TestAppContext, name: &str, files: &[(&str, &str)]) -> (Entity<Workbench>, std::path::PathBuf, &'a mut VisualTestContext) {
    let dir = fresh(name);
    write(&dir, files);
    let (wb, cx) = setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().workspace_trust = false);
    open(&wb, &dir, cx);
    (wb, dir, cx)
}

fn write(dir: &std::path::Path, files: &[(&str, &str)]) {
    for (rel, text) in files {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn edit(wb: &Entity<Workbench>, file: &std::path::Path, cx: &mut VisualTestContext) -> Entity<EditorView> {
    open_in(wb, file, cx);
    cx.run_until_parked();
    wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap()
}

fn marks(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<u32> {
    ed.read_with(cx, |e, _| e.run_mark_lines())
}

fn press(wb: &Entity<Workbench>, ed: &Entity<EditorView>, line: usize, cx: &mut VisualTestContext) -> Option<Vec<String>> {
    ed.update(cx, |e, cx| e.press_run_mark(line, cx));
    cx.run_until_parked();
    wb.read_with(cx, |wb, cx| wb.overlay_labels(cx))
}

fn running(wb: &Workbench) -> Vec<(String, String)> {
    let mut keys: Vec<_> = wb.jobs.tests.results.iter().filter(|(_, r)| r.outcome == Outcome::Running).map(|(k, _)| k.clone()).collect();
    keys.sort();
    keys
}

/// Answers the open list with `row` and says which tests that started, stopping before the runner itself does.
fn choose(wb: &Entity<Workbench>, row: usize, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    wb.update_in(cx, |wb, window, cx| {
        let Some(Overlay { kind: OverlayKind::TestMark(mark), .. }) = wb.close_overlay(window, cx) else { panic!("no list is open") };
        wb.chose_test_action(mark, row, window, cx);
        let started = running(wb);
        assert!(wb.jobs.tests.run.is_some(), "a run started");
        wb.stop_tests(cx);
        started
    })
}

#[gpui::test]
fn the_tests_of_every_language_the_testing_view_knows_get_marks(cx: &mut TestAppContext) {
    let files =
        [("t/test_u.py", PY), ("t/helper.py", PY), ("pkg/a_test.go", GO), ("pkg/a.go", GO), ("src/m.test.ts", TS), ("src/m.ts", TS), ("package.json", JEST)];
    let (wb, dir, cx) = project(cx, "test-marks-languages", &files);
    for (rel, lines) in [
        ("t/test_u.py", vec![2, 9]),
        ("t/helper.py", vec![]),
        ("pkg/a_test.go", vec![2, 4]),
        ("pkg/a.go", vec![]),
        ("src/m.test.ts", vec![1, 2]),
        ("src/m.ts", vec![]),
    ] {
        let ed = edit(&wb, &dir.join(rel), cx);
        assert_eq!(marks(&ed, cx), lines, "{rel}");
    }
}

#[test]
fn only_the_files_the_testing_view_reads_get_marks_and_rust_keeps_its_own() {
    for rel in ["pkg/a_test.go", "t/test_u.py", "t/u_test.py", "src/m.test.ts", "src/m.spec.jsx", "__tests__/m.js"] {
        assert!(has_marks(rel), "{rel}");
    }
    for rel in ["src/lib.rs", "pkg/a.go", "t/u.py", "src/m.ts", "node_modules/x/a.test.js", "README.md", "Makefile"] {
        assert!(!has_marks(rel), "{rel}");
    }
}

/// Without a known runner there is no mark; the marks appear once `package.json` names one.
#[gpui::test]
fn javascript_marks_follow_the_runner_in_package_json(cx: &mut TestAppContext) {
    let (wb, dir, cx) = project(cx, "test-marks-runner", &[("m.test.ts", TS), ("package.json", "{}")]);
    let ed = edit(&wb, &dir.join("m.test.ts"), cx);
    assert_eq!(marks(&ed, cx), Vec::<u32>::new());
    std::fs::write(dir.join("package.json"), JEST).unwrap();
    let changed = crate::ui::local_path(&dir.join("package.json"));
    wb.update(cx, |wb, cx| wb.test_runner_files_changed(&[changed], cx));
    cx.run_until_parked();
    assert_eq!(marks(&ed, cx), [1, 2]);
}

/// Typing moves the marks with their lines at once and reads the file only after a pause.
#[gpui::test]
fn marks_move_with_the_text_and_new_tests_get_theirs_after_a_pause(cx: &mut TestAppContext) {
    let (wb, dir, cx) = project(cx, "test-marks-edit", &[("test_u.py", PY)]);
    let ed = edit(&wb, &dir.join("test_u.py"), cx);
    ed.update(cx, |e, cx| {
        e.apply_buffer_edits(|_| vec![(0..0, "def test_new():\n    pass\n\n".into())], cx);
        cx.emit(EditorEvent::Changed);
    });
    cx.run_until_parked();
    assert_eq!(marks(&ed, cx), [5, 12], "only moved so far");
    cx.executor().advance_clock(Duration::from_millis(700));
    cx.run_until_parked();
    assert_eq!(marks(&ed, cx), [0, 5, 12]);
}

#[gpui::test]
fn a_very_long_file_is_not_searched(cx: &mut TestAppContext) {
    let long = format!("{PY}{}", "x = 1\n".repeat(20_001));
    let (wb, dir, cx) = project(cx, "test-marks-long", &[("test_u.py", &long)]);
    let ed = edit(&wb, &dir.join("test_u.py"), cx);
    assert_eq!(marks(&ed, cx), Vec::<u32>::new());
}

#[gpui::test]
fn a_mark_offers_what_the_language_can_do_and_starts_it_through_the_testing_view(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, dir, cx) = project(cx, "test-marks-run", &[("t/test_u.py", PY), ("m.test.ts", TS), ("package.json", JEST)]);
    let ed = edit(&wb, &dir.join("t/test_u.py"), cx);
    assert_eq!(press(&wb, &ed, 9, cx).unwrap(), ["Run test_ad_ğ", "Debug test_ad_ğ", "Run Tests in File"]);
    let id = |test: &str| ("t/test_u.py".to_string(), format!("t/test_u.py::{test}"));
    assert_eq!(choose(&wb, 0, cx), [id("TestUser::test_ad_ğ")]);
    press(&wb, &ed, 2, cx);
    assert_eq!(choose(&wb, 2, cx), [id("TestUser::test_ad_ğ"), id("test_top")]);
    assert!(wb.read_with(cx, |wb, _| wb.jobs.tests.files.iter().any(|f| f.rel == "t/test_u.py")), "the Testing view has the file");

    let ed = edit(&wb, &dir.join("m.test.ts"), cx);
    assert_eq!(press(&wb, &ed, 1, cx).unwrap(), ["Run adds (1 + 1)", "Run Tests in File"], "no debugger starts these");
    assert_eq!(choose(&wb, 0, cx), [("m.test.ts".to_string(), "adds (1 + 1)".to_string())]);
    // Nothing of a language that is not Rust reaches the Rust runnables.
    assert!(wb.read_with(cx, |wb, _| wb.lsp.rust.ran.is_empty()));
}

/// The first press in a folder nobody has trusted asks; an answer of no starts nothing.
#[gpui::test]
fn an_untrusted_folder_is_asked_about_before_a_test_starts(cx: &mut TestAppContext) {
    let (wb, dir, cx) = project(cx, "test-marks-untrusted", &[("test_u.py", PY)]);
    cx.update(|_, cx| cx.global_mut::<Settings>().workspace_trust = true);
    let ed = edit(&wb, &dir.join("test_u.py"), cx);
    assert_eq!(marks(&ed, cx), [2, 9], "reading the file is no risk");
    for row in 0..3 {
        press(&wb, &ed, 2, cx);
        wb.update_in(cx, |wb, window, cx| {
            let Some(Overlay { kind: OverlayKind::TestMark(mark), .. }) = wb.close_overlay(window, cx) else { panic!("no list is open") };
            wb.chose_test_action(mark, row, window, cx);
        });
        cx.run_until_parked();
        assert!(cx.has_pending_prompt(), "row {row}");
        crate::question::cancel_keeps_focus(&wb, cx, "Cancel");
        cx.run_until_parked();
        assert!(wb.read_with(cx, |wb, _| wb.jobs.tests.run.is_none() && running(wb).is_empty()), "row {row}");
    }
}

/// A file of an added folder runs in that folder; its results are not mixed with the first folder's file of the same path.
#[gpui::test]
fn a_test_of_an_added_folder_runs_there(cx: &mut TestAppContext) {
    let (wb, _, cx) = project(cx, "test-marks-first", &[("test_u.py", PY)]);
    let extra = fresh("test-marks-added");
    write(&extra, &[("test_u.py", PY)]);
    let path = crate::ui::local_path(&extra);
    wb.update_in(cx, |wb, window, cx| wb.add_workspace_folder_now(path, window, cx));
    cx.run_until_parked();
    let ed = edit(&wb, &extra.join("test_u.py"), cx);
    assert_eq!(marks(&ed, cx), [2, 9]);
    press(&wb, &ed, 2, cx);
    assert_eq!(choose(&wb, 0, cx), []);
    assert!(wb.read_with(cx, |wb, _| wb.jobs.tests.files.is_empty()));
}

/// The gutter of a file with tests keeps room for the marks before there are any, so its text does not move.
#[gpui::test]
fn the_text_does_not_move_when_marks_appear(cx: &mut TestAppContext) {
    let (wb, dir, cx) = project(cx, "test-marks-gutter", &[("m.test.ts", TS), ("package.json", "{}")]);
    let ed = edit(&wb, &dir.join("m.test.ts"), cx);
    let left = |cx: &mut VisualTestContext| {
        cx.simulate_mouse_move(gpui::point(px(2.), px(2.)), None, Modifiers::none());
        cx.run_until_parked();
        ed.read_with(cx, |e, _| e.text_left_for_test())
    };
    let before = left(cx);
    std::fs::write(dir.join("package.json"), JEST).unwrap();
    let changed = crate::ui::local_path(&dir.join("package.json"));
    wb.update(cx, |wb, cx| wb.test_runner_files_changed(&[changed], cx));
    cx.run_until_parked();
    assert_eq!((marks(&ed, cx).len(), left(cx)), (2, before));
}
