//! Debug: Jump to Cursor with the scripted adapter (`dap::tests::write_fake_adapter`): the paused program moves to the
//! cursor's line without running the lines between (`gotoTargets`, then `goto`), only with an adapter that offers it.
//! Skipped without python3.

use std::path::{Path, PathBuf};

use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::qa_integration_tests::wait_secs;
use crate::qa_workbench_tests::{open, project, setup};
use crate::workbench::Workbench;

/// A project with a 12-line `main.c` and a launch configuration running the scripted adapter with `extra` arguments.
pub(crate) fn fake_project(name: &str, extra: &str) -> (PathBuf, PathBuf) {
    let dir = project(name);
    let log = dir.join("dap.log");
    let script = crate::dap::tests::write_fake_adapter(&dir);
    std::fs::write(dir.join("main.c"), (1..=12).map(|i| format!("int line{i};\n")).collect::<String>()).unwrap();
    std::fs::create_dir_all(dir.join(".codeyard")).unwrap();
    std::fs::write(
        dir.join(".codeyard/launch.jsonc"),
        format!(
            r#"{{ "configurations": [ {{ "name": "Fake", "type": "custom", "request": "launch", "program": "/bin/true",
                "source": "${{workspaceFolder}}/main.c", "debugAdapter": {{ "command": "{}", "args": ["{}", "{}"{extra}] }} }} ] }}"#,
            crate::test_lsp::python(),
            crate::ui::local_path(&script),
            crate::ui::local_path(&log)
        ),
    )
    .unwrap();
    (dir, log)
}

fn run(wb: &Entity<Workbench>, cx: &mut VisualTestContext, label: &str) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(label, window, cx));
    cx.run_until_parked();
}

pub(crate) fn log_lines(log: &Path, prefix: &str) -> Vec<String> {
    std::fs::read_to_string(log).unwrap_or_default().lines().filter(|l| l.starts_with(prefix)).map(str::to_string).collect()
}

fn notice(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    wb.read_with(cx, |wb, _| wb.notice_for_test()).unwrap_or_default().1
}

/// Starts the program, paused on line 3; returns main.c's path and editor.
pub(crate) fn paused(wb: &Entity<Workbench>, dir: &Path, cx: &mut VisualTestContext) -> (String, Entity<crate::editor::EditorView>) {
    open(wb, dir, cx);
    let main = crate::ui::local_path(&dir.join("main.c"));
    wb.update_in(cx, |wb, window, cx| wb.open_file_in_root(main.clone(), window, cx));
    cx.run_until_parked();
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    ed.update(cx, |e, cx| e.toggle_breakpoint_at(2, cx));
    run(wb, cx, "Debug: Start Debugging");
    let at = main.clone();
    wait_secs(cx, 10, "paused on line 3", |cx| {
        wb.read_with(cx, |wb, _| wb.debug_snapshot()).is_some_and(|s| s.0 == "stopped:breakpoint" && s.2 == Some((at.clone(), 2)))
    });
    (main, ed)
}

/// Line 8: the program is there, stopped by the jump, and nothing ran on the way (no `continue` or step was sent). A
/// line with no code says so and leaves the program where it is.
#[gpui::test]
fn jump_to_cursor_moves_the_paused_program_without_running_it(cx: &mut TestAppContext) {
    if !crate::test_lsp::have_python() {
        return;
    }
    let _en = crate::i18n::LangGuard::set("en");
    let (dir, log) = fake_project("dbg-jump", "");
    let (wb, cx) = setup(cx);
    let (main, ed) = paused(&wb, &dir, cx);
    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(7, 0, cx));
    run(&wb, cx, "Debug: Jump to Cursor");
    let snap = |cx: &mut VisualTestContext| wb.read_with(cx, |wb, _| wb.debug_snapshot());
    wait_secs(cx, 10, "stopped on line 8", |cx| snap(cx).is_some_and(|s| s.0 == "stopped:goto" && s.2 == Some((main.clone(), 7))));
    let targets = log_lines(&log, "gotoTargets");
    assert_eq!(targets.len(), 1, "{targets:?}");
    assert!(targets[0].contains("\"line\": 8") && targets[0].contains(&main.replace('\\', "\\\\")), "{targets:?}");
    assert_eq!(log_lines(&log, "goto "), [r#"goto {"targetId": 8, "threadId": 1}"#]);
    assert!(log_lines(&log, "continue").is_empty() && log_lines(&log, "next").is_empty(), "nothing ran");

    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(11, 0, cx));
    run(&wb, cx, "Debug: Jump to Cursor");
    wait_secs(cx, 10, "the answer", |cx| !notice(&wb, cx).is_empty());
    assert_eq!(notice(&wb, cx), "Line 12 has no code to jump to.");
    assert_eq!(log_lines(&log, "goto ").len(), 1, "no second jump");
    assert_eq!(snap(cx).map(|s| (s.0, s.2)), Some(("stopped:goto".to_string(), Some((main.clone(), 7)))));
    run(&wb, cx, "Debug: Stop");
}

/// An adapter that does not offer jumping: the command says so and asks it nothing.
#[gpui::test]
fn jump_to_cursor_needs_an_adapter_that_offers_it(cx: &mut TestAppContext) {
    if !crate::test_lsp::have_python() {
        return;
    }
    let _en = crate::i18n::LangGuard::set("en");
    let (dir, log) = fake_project("dbg-jump-none", r#", "--no-goto""#);
    let (wb, cx) = setup(cx);
    let (_, ed) = paused(&wb, &dir, cx);
    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(7, 0, cx));
    run(&wb, cx, "Debug: Jump to Cursor");
    assert_eq!(notice(&wb, cx), "This debugger cannot jump to another line.");
    assert!(log_lines(&log, "gotoTargets").is_empty());
    run(&wb, cx, "Debug: Stop");
}

/// Without a paused program there is nothing to move.
#[gpui::test]
fn jump_to_cursor_without_a_paused_program_explains(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx) = setup(cx);
    run(&wb, cx, "Debug: Jump to Cursor");
    assert_eq!(notice(&wb, cx), "Jump to Cursor moves a paused program: start debugging and pause it first.");
}
