//! Continuous test run in the workbench: saves close together make one run, a save during a run stops it and starts
//! another, and a folder that is not trusted runs nothing and is not asked about on save.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{Entity, TestAppContext, VisualTestContext};

use super::*;
use crate::qa_integration_tests::{qa_dir, setup_with, wait_secs};
use crate::ui::ActiveTheme;

fn python_project(name: &str) -> PathBuf {
    let dir = qa_dir(name);
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(dir.join("tests/test_şehir.py"), "def test_one():\n    assert True\n").unwrap();
    dir
}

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
    wb.update_in(cx, |wb, window, cx| wb.toggle_continuous_run(&ToggleContinuousRun, window, cx));
}

/// Adds a comment line (`comment` is the language's marker) and saves.
fn save(ed: &Entity<EditorView>, comment: &str, round: usize, cx: &mut VisualTestContext) {
    ed.update(cx, |e, cx| e.insert_at_for_test(0, &format!("{comment} {round}\n"), cx));
    ed.update(cx, |e, cx| e.save_now(cx));
    cx.run_until_parked();
}

fn runs(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> usize {
    wb.read_with(cx, |wb, _| wb.continuous_runs_for_test())
}

/// The folder open, continuous run on and its tests found.
fn start(wb: &Entity<Workbench>, dir: &Path, rel: &str, cx: &mut VisualTestContext) -> Entity<EditorView> {
    let ed = open(wb, dir, rel, cx);
    toggle(wb, cx);
    assert!(wb.read_with(cx, |wb, cx| wb.continuous_on_for_test(cx)));
    wait_secs(cx, 30, "tests found", |cx| wb.read_with(cx, |wb, _| !wb.testing_rows_for_test().is_empty()));
    ed
}

#[gpui::test]
fn five_quick_saves_make_one_run(cx: &mut TestAppContext) {
    let dir = python_project("continuous-debounce");
    let (wb, cx) = setup_with(cx, crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    let ed = start(&wb, &dir, "tests/test_şehir.py", cx);
    for round in 0..5 {
        cx.executor().advance_clock(DEBOUNCE / 4);
        save(&ed, "#", round, cx);
    }
    assert_eq!(runs(&wb, cx), 0, "still saving");
    cx.executor().advance_clock(DEBOUNCE - Duration::from_millis(10));
    cx.run_until_parked();
    assert_eq!(runs(&wb, cx), 0, "the wait starts again at each save");
    cx.executor().advance_clock(Duration::from_millis(20));
    wait_secs(cx, 10, "one run", |cx| runs(&wb, cx) == 1);
    cx.executor().advance_clock(DEBOUNCE * 4);
    cx.run_until_parked();
    assert_eq!(runs(&wb, cx), 1);
    wb.update(cx, |wb, cx| wb.stop_tests(cx));
    // Turned off, a save runs nothing.
    toggle(&wb, cx);
    assert!(!wb.read_with(cx, |wb, cx| wb.continuous_on_for_test(cx)));
    save(&ed, "#", 5, cx);
    cx.executor().advance_clock(DEBOUNCE * 2);
    cx.run_until_parked();
    assert!(!wb.read_with(cx, |wb, _| wb.testing_busy_for_test()), "no run started");
    assert_eq!(runs(&wb, cx), 0, "the count is of this time it was on");
}

/// Is the process with this id running? On Unix a stopped run that is not yet reaped (a zombie) does not count.
#[cfg(unix)]
fn alive(pid: &str) -> bool {
    let out = std::process::Command::new("ps").args(["-o", "stat=", "-p", pid]).output().unwrap();
    let stat = String::from_utf8_lossy(&out.stdout).trim().to_string();
    !stat.is_empty() && !stat.starts_with('Z')
}

/// Is the process with this id running? Windows has no `ps` of its own (Git's prints other process ids).
#[cfg(windows)]
fn alive(pid: &str) -> bool {
    crate::crash::session::process_alive_for_test(pid.parse().unwrap())
}

/// The test notes its process id and sleeps, so the first run is still going when the second save comes. It sleeps longer
/// than any wait here, even scaled for a slow machine, so only the stop can end it.
#[gpui::test]
fn a_save_during_a_run_stops_it_and_runs_again(cx: &mut TestAppContext) {
    if std::process::Command::new("go").arg("version").output().is_err() {
        return;
    }
    let dir = qa_dir("continuous-restart");
    std::fs::create_dir_all(dir.join("slow")).unwrap();
    std::fs::write(dir.join("go.mod"), "module example.com/slow\n\ngo 1.21\n").unwrap();
    let test = "package slow\n\nimport (\n\t\"fmt\"\n\t\"os\"\n\t\"testing\"\n\t\"time\"\n)\n\n\
                func TestSlow(t *testing.T) {\n\tf, _ := os.OpenFile(\"pids.txt\", os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644)\n\
                \tfmt.Fprintln(f, os.Getpid())\n\tf.Close()\n\ttime.Sleep(300 * time.Second)\n}\n";
    std::fs::write(dir.join("slow/slow_test.go"), test).unwrap();
    std::fs::write(dir.join("slow/slow.go"), "package slow\n").unwrap();
    std::fs::write(dir.join("slow/other.go"), "package slow\n").unwrap();
    let (wb, cx) = setup_with(cx, crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    let ed = start(&wb, &dir, "slow/slow.go", cx);
    let pids_file = dir.join("slow/pids.txt");
    let pids = move || std::fs::read_to_string(&pids_file).unwrap_or_default().lines().map(|l| l.trim().to_string()).collect::<Vec<_>>();
    // A source file runs its package.
    save(&ed, "//", 0, cx);
    cx.executor().advance_clock(DEBOUNCE + Duration::from_millis(10));
    wait_secs(cx, 60, "the first run's test started", |_| pids().len() == 1);
    let first = pids()[0].clone();
    assert!(alive(&first));
    // Another file saved during the run: the run stopped is run again with it, so slow.go's change is still tested.
    let other = ui::local_path(&dir.join("slow/other.go"));
    wb.update_in(cx, |wb, window, cx| wb.open_file_in_root(other, window, cx));
    cx.run_until_parked();
    let other = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    save(&other, "//", 1, cx);
    cx.executor().advance_clock(DEBOUNCE + Duration::from_millis(10));
    wait_secs(cx, 60, "the second run's test started", |_| pids().len() == 2);
    assert_eq!(runs(&wb, cx), 2);
    assert_eq!(wb.read_with(cx, |wb, _| wb.continuous_in_flight_for_test()), ["slow/other.go", "slow/slow.go"]);
    wait_secs(cx, 10, "the first run stopped", |_| !alive(&first));
    let second = pids()[1].clone();
    wb.update(cx, |wb, cx| wb.stop_tests(cx));
    wait_secs(cx, 10, "the second run stopped", |_| !alive(&second));
}

#[gpui::test]
fn a_folder_that_is_not_trusted_runs_nothing_and_asks_nothing_on_save(cx: &mut TestAppContext) {
    let config = qa_dir("continuous-trust-config");
    std::fs::write(config.join("settings.jsonc"), r#"{ "security.workspaceTrust.enabled": true }"#).unwrap();
    cx.update(|cx| {
        crate::bind_keys(cx);
        cx.set_global(ActiveTheme(theme::DARK));
        cx.set_global(crate::settings::Settings { workspace_trust: true, lsp_enabled: false, ..Default::default() });
    });
    let (wb, cx) = cx.add_window_view(move |window, cx| Workbench::with_state(state::State::in_memory().ok(), Some(config), window, cx));
    let dir = python_project("continuous-trust");
    let ed = open(&wb, &dir, "tests/test_şehir.py", cx);
    // Turning it on asks; declining leaves it off.
    toggle(&wb, cx);
    assert!(cx.has_pending_prompt(), "turning it on asks to trust the folder");
    crate::question::cancel_keeps_focus(&wb, cx, "Cancel");
    cx.run_until_parked();
    assert!(!wb.read_with(cx, |wb, cx| wb.continuous_on_for_test(cx)));
    save(&ed, "#", 0, cx);
    cx.executor().advance_clock(DEBOUNCE * 2);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt(), "a save never asks");
    assert_eq!(runs(&wb, cx), 0);
    assert!(!wb.read_with(cx, |wb, _| wb.testing_busy_for_test()));
}
