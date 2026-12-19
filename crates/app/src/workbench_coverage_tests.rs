//! Coverage in the workbench: reports found, shown in the gutter and the Testing view, read again when they change,
//! dimmed when older than the file, refused when too large, and the same over a remote host.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::coverage::LineCoverage;
use crate::qa_integration_tests::{qa_dir, setup_with, wait_secs_describing};

const SOURCE: &str = "fn a() {}\nfn b() {}\nfn c() {}\n";
const HALF: &str = "SF:src/lib.rs\nDA:1,1\nDA:2,0\nend_of_record\n";
const FULL: &str = "SF:src/lib.rs\nDA:1,1\nDA:2,3\nend_of_record\n";

fn project(name: &str, report: Option<&str>) -> PathBuf {
    let dir = qa_dir(name);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), SOURCE).unwrap();
    if let Some(report) = report {
        std::fs::write(dir.join("lcov.info"), report).unwrap();
    }
    dir
}

fn setup(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    setup_with(cx, crate::settings::Settings { lsp_enabled: false, ..Default::default() })
}

/// Opens `dir` as the folder and `rel` in an editor.
fn open(wb: &Entity<Workbench>, dir: &Path, rel: &str, cx: &mut VisualTestContext) -> Entity<EditorView> {
    let root = ui::local_path(dir);
    wb.update(cx, |wb, cx| wb.set_root(root.clone(), cx));
    cx.run_until_parked();
    let file = ui::local_path(&dir.join(rel));
    wb.update_in(cx, |wb, window, cx| wb.open_file_in_root(file, window, cx));
    cx.run_until_parked();
    wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap()
}

fn toggle(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.toggle_coverage(&ToggleCoverage, window, cx));
}

fn rows(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    wb.read_with(cx, |wb, _| wb.coverage_rows_for_test())
}

/// Waits for `want` rows, letting the file watcher (real time) and the reload delay (the test clock) pass.
fn wait_rows(wb: &Entity<Workbench>, cx: &mut VisualTestContext, want: &[&str]) {
    let what = format!("coverage rows {want:?}");
    wait_secs_describing(
        cx,
        20,
        &what,
        |cx| format!("rows now {:?}", rows(wb, cx)),
        |cx| {
            cx.executor().advance_clock(RELOAD_DELAY);
            rows(wb, cx) == want
        },
    );
}

fn marks(ed: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<Option<(LineCoverage, bool)>> {
    ed.read_with(cx, |e, _| (0..3).map(|ix| e.coverage_mark_for_test(ix)).collect())
}

#[gpui::test]
fn coverage_shows_in_the_gutter_and_the_testing_view_and_follows_the_report(cx: &mut TestAppContext) {
    let dir = project("coverage-follow", Some(HALF));
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &dir, "src/lib.rs", cx);
    assert!(rows(&wb, cx).is_empty(), "nothing is read before coverage is turned on");
    toggle(&wb, cx);
    wait_rows(&wb, cx, &["coverage:Some(50)", "src/lib.rs:Some(50)"]);
    assert_eq!(marks(&ed, cx), [Some((LineCoverage::Covered, false)), Some((LineCoverage::Uncovered, false)), None]);
    // The tool writes the report again: it is read again.
    std::fs::write(dir.join("lcov.info"), FULL).unwrap();
    wait_rows(&wb, cx, &["coverage:Some(100)", "src/lib.rs:Some(100)"]);
    assert_eq!(marks(&ed, cx)[1], Some((LineCoverage::Covered, false)));
    // Hidden: no rows, no marks, and the report is no longer watched.
    toggle(&wb, cx);
    assert!(rows(&wb, cx).is_empty());
    assert_eq!(marks(&ed, cx), [None, None, None]);
    assert_eq!(wb.read_with(cx, |wb, _| wb.coverage_watch_paths().count()), 0);
}

#[gpui::test]
fn a_report_written_after_coverage_was_turned_on_is_picked_up(cx: &mut TestAppContext) {
    let dir = project("coverage-later", None);
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &dir, "src/lib.rs", cx);
    toggle(&wb, cx);
    cx.run_until_parked();
    assert!(rows(&wb, cx).is_empty());
    std::fs::create_dir_all(dir.join("coverage")).unwrap();
    std::fs::write(dir.join("coverage/lcov.info"), HALF).unwrap();
    wait_rows(&wb, cx, &["coverage:Some(50)", "src/lib.rs:Some(50)"]);
    assert_eq!(marks(&ed, cx)[0], Some((LineCoverage::Covered, false)));
}

#[gpui::test]
fn marks_of_a_file_newer_than_the_report_are_dimmed(cx: &mut TestAppContext) {
    let report = "SF:src/lib.rs\nDA:1,1\nend_of_record\nSF:src/new.rs\nDA:1,0\nend_of_record\n";
    let dir = project("coverage-stale", Some(report));
    std::fs::write(dir.join("src/new.rs"), "fn n() {}\n").unwrap();
    let later = SystemTime::now() + Duration::from_secs(60);
    std::fs::File::options().write(true).open(dir.join("src/new.rs")).unwrap().set_modified(later).unwrap();
    let (wb, cx) = setup(cx);
    let ed = open(&wb, &dir, "src/lib.rs", cx);
    toggle(&wb, cx);
    wait_rows(&wb, cx, &["coverage:Some(50)", "src/lib.rs:Some(100)", "src/new.rs:Some(0):stale"]);
    assert_eq!(marks(&ed, cx)[0], Some((LineCoverage::Covered, false)));
    // An unsaved edit dims the marks at once (the lines may have moved); saving makes the file newer than the report.
    ed.update(cx, |e, cx| e.insert_at_for_test(0, "// şimdi\n", cx));
    assert_eq!(marks(&ed, cx)[0], Some((LineCoverage::Covered, true)));
    ed.update(cx, |e, cx| e.save_now(cx));
    cx.run_until_parked();
    assert_eq!(rows(&wb, cx)[1], "src/lib.rs:Some(100):stale");
    assert_eq!(marks(&ed, cx)[0], Some((LineCoverage::Covered, true)));
}

#[gpui::test]
fn coverage_over_a_remote_host(cx: &mut TestAppContext) {
    let dir = project("coverage-remote", None);
    let root = ui::local_path(&dir);
    // Absolute paths of the remote machine, as a tool there writes them.
    std::fs::write(dir.join("lcov.info"), format!("SF:{root}/src/lib.rs\r\nDA:2,1\r\nDA:3,0\r\nend_of_record\r\n")).unwrap();
    let (wb, cx) = setup(cx);
    let started = Arc::new(std::sync::Mutex::new(Vec::new()));
    let remote = Arc::new(crate::ext_scm_tests::Remote(Arc::new(host::local()), started));
    wb.update(cx, |wb, _| wb.set_host_for_test(remote));
    let ed = open(&wb, &dir, "src/lib.rs", cx);
    toggle(&wb, cx);
    wait_rows(&wb, cx, &["coverage:Some(50)", "src/lib.rs:Some(50)"]);
    // Marks reach only editors of the folder's host: these are the remote host's.
    assert_eq!(marks(&ed, cx), [None, Some((LineCoverage::Covered, false)), Some((LineCoverage::Uncovered, false))]);
}

#[test]
fn reports_over_50_mb_are_refused_and_globs_find_reports_in_subfolders() {
    let dir = qa_dir("coverage-load");
    let root = ui::local_path(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a.go"), "package a\n").unwrap();
    std::fs::write(dir.join("go.mod"), "module example.com/a\n").unwrap();
    for sub in ["coverage/unit", "coverage/e2e", "node_modules/x/coverage/unit"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    std::fs::write(dir.join("coverage/unit/cover.out"), "mode: set\nexample.com/a/src/a.go:1.1,1.9 1 1\n").unwrap();
    std::fs::write(dir.join("node_modules/x/coverage/unit/cover.out"), "mode: set\nexample.com/a/src/a.go:2.1,2.9 1 0\n").unwrap();
    let big = std::fs::File::create(dir.join("coverage/e2e/cover.out")).unwrap();
    big.set_len(coverage::MAX_REPORT_BYTES + 1).unwrap();
    let host = host::local();
    let entries = ["**/cover.out".to_string(), "missing/lcov.info".to_string(), "/etc/passwd".to_string()];
    let loaded = load(&host, &root, &entries);
    assert_eq!(loaded.too_large, ["coverage/e2e/cover.out"]);
    assert_eq!(loaded.read, 1, "node_modules is not searched");
    let files: Vec<_> = loaded.report.files.iter().map(|e| (e.rel.as_str(), e.lines.percent(), e.stale)).collect();
    assert_eq!(files, [("src/a.go", Some(100), false)]);
    // The folder the glob starts in, every report it found, and a plain entry that does not exist yet are watched.
    for watched in [root.clone(), format!("{root}/coverage/unit/cover.out"), format!("{root}/missing/lcov.info")] {
        assert!(loaded.watch.contains(&watched), "{watched} in {:?}", loaded.watch);
    }
    assert!(!loaded.watch.iter().any(|w| w.contains("passwd")), "entries outside the folder are not read or watched");
}

#[test]
fn a_report_read_past_the_limit_is_refused_however_it_grew() {
    let too_large = host::HostError::Op(proto::Error::TooLarge { path: "r".into(), size: coverage::MAX_REPORT_BYTES + 1, limit: coverage::MAX_REPORT_BYTES });
    assert_eq!(report_read(Err(too_large)), ReportRead::TooLarge, "the host refused a file that grew after it was measured");
    let grown = vec![0u8; coverage::MAX_REPORT_BYTES as usize + 1];
    assert_eq!(report_read(Ok((grown, 0))), ReportRead::TooLarge, "more bytes came back than the size said");
    assert_eq!(report_read(Ok((b"SF:a\n".to_vec(), 0))), ReportRead::Bytes(b"SF:a\n".to_vec()));
    assert_eq!(report_read(Err(host::HostError::Disconnected("gone".into()))), ReportRead::Unreadable);
}

/// A remote folder checks only the first files of a report against the report's time; the others are marked as they are.
#[test]
fn only_the_first_files_of_a_report_are_checked_for_being_newer() {
    let dir = qa_dir("coverage-checked");
    let root = ui::local_path(&dir);
    std::fs::write(dir.join("lcov.info"), "SF:a.rs\nDA:1,1\nend_of_record\nSF:b.rs\nDA:1,1\nend_of_record\n").unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    for name in ["a.rs", "b.rs"] {
        std::fs::write(dir.join(name), "fn x() {}\n").unwrap();
    }
    let host = host::local();
    let entries = ["lcov.info".to_string()];
    let stale = |max| load_checking(&host, &root, &entries, max).report.files.iter().map(|e| e.stale).collect::<Vec<_>>();
    assert_eq!(stale(usize::MAX), [true, true]);
    assert_eq!(stale(1), [true, false], "the second file was not asked about");
    assert_eq!(stale(0), [false, false]);
}

/// The Explorer of the report's folder gets each file's percentage, stale when the file changed after the report, and
/// loses them when coverage is hidden; a folder added to the workspace shows none, even when it lies inside the first one.
#[gpui::test]
fn the_explorer_shows_the_percentages_of_its_own_folder(cx: &mut TestAppContext) {
    let report = "SF:src/lib.rs\nDA:1,1\nDA:2,0\nend_of_record\nSF:src/şube/ünye.rs\nDA:1,1\nend_of_record\n";
    let dir = project("coverage-explorer", None);
    std::fs::create_dir_all(dir.join("src/şube")).unwrap();
    std::fs::write(dir.join("src/şube/ünye.rs"), "fn ü() {}\n").unwrap();
    // The report is written after every file it covers, as a coverage run does; written first, a file whose time stamp
    // lands in a later tick would rightly count as changed after the report (stale).
    std::fs::write(dir.join("lcov.info"), report).unwrap();
    let (wb, cx) = setup(cx);
    open(&wb, &dir, "src/lib.rs", cx);
    let root = ui::local_path(&dir);
    let inner = ui::local_path(&dir.join("src"));
    wb.update_in(cx, |wb, window, cx| assert!(wb.add_workspace_folder_now(inner.clone(), window, cx)));
    cx.run_until_parked();
    let of = |cx: &mut VisualTestContext, tree: usize, rel: &str| {
        let path = ui::join(&root, rel);
        wb.read_with(cx, |wb, cx| wb.all_trees()[tree].read(cx).coverage_of(&path))
    };
    let mark = |percent, stale| Some(crate::tree::CoverageMark { percent, stale });
    toggle(&wb, cx);
    wait_rows(&wb, cx, &["coverage:Some(66)", "src/lib.rs:Some(50)", "src/şube/ünye.rs:Some(100)"]);
    assert_eq!(of(cx, 0, "src/lib.rs"), mark(50, false));
    assert_eq!(of(cx, 0, "src/şube/ünye.rs"), mark(100, false), "a Turkish path is keyed like the tree's rows");
    assert_eq!(of(cx, 0, "lcov.info"), None, "a file absent from the report has none");
    assert_eq!(of(cx, 1, "src/lib.rs"), None, "the added folder shows none");
    wb.update(cx, |wb, cx| wb.mark_coverage_stale(&[ui::join(&root, "src/lib.rs")], cx));
    assert_eq!(of(cx, 0, "src/lib.rs"), mark(50, true), "changed after the report");
    toggle(&wb, cx);
    assert_eq!(of(cx, 0, "src/lib.rs"), None, "hidden: no percentages");
}

/// Dimming a stale row left its text below the contrast needed to read it, so it is italic at full colour.
#[test]
fn a_stale_row_is_italic_and_not_dimmed() {
    use gpui::{FontStyle, Styled, div};
    let mut stale = stale_style(div(), true);
    assert_eq!(stale.text_style().as_ref().and_then(|text| text.font_style), Some(FontStyle::Italic));
    assert_eq!(stale.style().opacity, None);
    let mut fresh = stale_style(div(), false);
    assert_eq!((fresh.text_style().as_ref().and_then(|text| text.font_style), fresh.style().opacity), (None, None));
}
