//! "Debug: Attach to Process…" and `${command:pickProcess}` with the scripted adapter, against this machine's real
//! `ps`, locally and over the test SSH server. Skipped without python3, a POSIX `ps` and (over SSH) sshd.

use std::path::{Path, PathBuf};

use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::qa_integration_tests::wait_secs;
use crate::qa_workbench_tests::{project, setup_persistent};
use crate::workbench::Workbench;

/// A program that sleeps, so that there is a process to pick; it is killed when the test ends.
struct Sleeper(std::process::Child);

impl Sleeper {
    /// The seconds make its command line (`sleep 31337000`) one that no other process has. They are above the highest process
    /// ID a system gives (4194304 on Linux), so a search for them never finds a process by its ID.
    fn start(seconds: u32) -> Option<Self> {
        std::process::Command::new("sleep").arg(seconds.to_string()).spawn().ok().map(Sleeper)
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A project whose only configuration attaches the scripted adapter to `${command:pickProcess}`; returns it and the log.
fn attach_project(name: &str) -> (PathBuf, PathBuf) {
    let dir = project(name);
    let log = dir.join("dap.log");
    let script = crate::dap::tests::write_fake_adapter(&dir);
    std::fs::write(dir.join("main.c"), "int main() { return 0; }\n").unwrap();
    std::fs::create_dir_all(dir.join(".codeyard")).unwrap();
    std::fs::write(
        dir.join(".codeyard/launch.jsonc"),
        format!(
            r#"{{ "configurations": [ {{ "name": "Attach", "type": "custom", "request": "attach", "pid": "${{command:pickProcess}}",
                "program": "/bin/true", "source": "${{workspaceFolder}}/main.c",
                "debugAdapter": {{ "command": "{}", "args": ["{}", "{}"] }} }} ] }}"#,
            crate::test_lsp::python(),
            crate::ui::local_path(&script),
            crate::ui::local_path(&log)
        ),
    )
    .unwrap();
    (dir, log)
}

fn attach_requests(log: &Path) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    text.lines().filter_map(|line| line.strip_prefix("attach ")).map(|json| serde_json::from_str(json).unwrap()).collect()
}

/// F5 on the configuration, then the picker: the row of `sleeper` is the one whose command line says so.
fn start_and_find_row(wb: &Entity<Workbench>, cx: &mut VisualTestContext, seconds: u32) -> usize {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Debug: Start Debugging", window, cx));
    wait_secs(cx, 20, "the process picker", |cx| wb.read_with(cx, |wb, cx| wb.overlay_details(cx)).is_some_and(|rows| !rows.is_empty()));
    let rows = wb.read_with(cx, |wb, cx| wb.overlay_details(cx)).unwrap();
    rows.iter().position(|row| row.ends_with(&format!(" · sleep {seconds}"))).unwrap_or_else(|| panic!("no row for the sleeper in {} rows", rows.len()))
}

#[gpui::test]
fn the_picked_process_is_attached_with_its_pid_as_a_number(cx: &mut TestAppContext) {
    if !crate::test_lsp::have_python() || cfg!(windows) {
        return;
    }
    let Some(sleeper) = Sleeper::start(31_337_000) else { return };
    let home = project("dbg-attach-home");
    let (dir, log) = attach_project("dbg-attach");
    let (wb, cx) = setup_persistent(cx, &home);
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    let index = start_and_find_row(&wb, cx, 31_337_000);
    let detail = wb.read_with(cx, |wb, cx| wb.overlay_details(cx)).unwrap()[index].clone();
    assert!(detail.starts_with(&format!("{} · ", sleeper.0.id())), "{detail}");
    wb.update_in(cx, |wb, window, cx| wb.confirm_overlay_item_for_test(index, window, cx));
    wait_secs(cx, 20, "the attach request", |_| !attach_requests(&log).is_empty());
    let request = &attach_requests(&log)[0];
    assert_eq!(request["pid"].as_u64(), Some(u64::from(sleeper.0.id())), "a number, not a string: {request}");
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Debug: Stop All", window, cx));
}

#[gpui::test]
fn typing_filters_by_name_pid_and_command_and_a_cancelled_pick_starts_nothing(cx: &mut TestAppContext) {
    if !crate::test_lsp::have_python() || cfg!(windows) {
        return;
    }
    let Some(sleeper) = Sleeper::start(31_338_000) else { return };
    let home = project("dbg-attach-cancel-home");
    let (dir, log) = attach_project("dbg-attach-cancel");
    let (wb, cx) = setup_persistent(cx, &home);
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    start_and_find_row(&wb, cx, 31_338_000);
    for query in ["31338000", &sleeper.0.id().to_string()] {
        wb.update(cx, |wb, cx| wb.set_overlay_query_for_test(query.to_string(), cx));
        let rows = wb.read_with(cx, |wb, cx| wb.overlay_details(cx)).unwrap();
        assert!(rows.first().is_some_and(|row| row.ends_with(" · sleep 31338000")), "{query}: the best match is first, not {:?}", rows.first());
    }
    wb.update(cx, |wb, cx| wb.set_overlay_query_for_test("§§§ωω".into(), cx));
    assert!(wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).unwrap().is_empty());
    wb.update_in(cx, |wb, window, cx| wb.dismiss_overlay_for_test(window, cx));
    cx.run_until_parked();
    assert!(!wb.read_with(cx, |wb, _| wb.has_overlay_for_test()));
    assert!(wb.read_with(cx, |wb, _| wb.debug_snapshot()).is_none(), "a cancelled pick starts no session");
    assert!(attach_requests(&log).is_empty());
}

#[gpui::test]
fn the_processes_of_an_ssh_server_are_listed_and_attached(cx: &mut TestAppContext) {
    if !crate::test_lsp::have_python() || !crate::test_sshd::posix_shell() {
        return;
    }
    let Some(_sshd) = crate::test_sshd::start("dbg-attach-ssh") else { return };
    let Some(sleeper) = Sleeper::start(31_339_000) else { return };
    let (dir, log) = attach_project("dbg-attach-ssh");
    let (wb, cx) = crate::qa_integration_tests::ssh_workbench(cx, &dir);
    let index = start_and_find_row(&wb, cx, 31_339_000);
    wb.update_in(cx, |wb, window, cx| wb.confirm_overlay_item_for_test(index, window, cx));
    wait_secs(cx, 30, "the attach request over ssh", |_| !attach_requests(&log).is_empty());
    assert_eq!(attach_requests(&log)[0]["pid"].as_u64(), Some(u64::from(sleeper.0.id())));
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Debug: Stop All", window, cx));
}
