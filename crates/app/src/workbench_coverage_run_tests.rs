//! *Run All Tests with Coverage*: the tools' commands are started on the host (here a host that answers for them, writing the
//! report the way the real tool does), and the Testing view shows the result without anyone turning coverage on.

use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};

use gpui::{Entity, TestAppContext, VisualTestContext};
use host::{Host, ProcEvent};

use super::super::tool_probe_glue::PROBED;
use super::*;
use crate::qa_integration_tests::{qa_dir, wait_secs};

const LIB: &str = "pub fn add(a: i32, b: i32) -> i32 { a + b }\npub fn unused() -> i32 { 42 }\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {\n        assert_eq!(super::add(1, 2), 3);\n    }\n}\n";
const REPORT: &str = "SF:src/lib.rs\nDA:1,2\nDA:2,0\nend_of_record\n";
const COVERAGE_RUN: &str = "cargo llvm-cov --workspace --ignore-run-fail --lcov --output-path lcov.info";

fn sample(name: &str) -> String {
    std::fs::read_to_string(format!("{}/testdata/coverage/run/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// The local host with the coverage tool answered for: whether `cargo llvm-cov --version` succeeds, what a run prints, and the
/// report it leaves in the folder.
struct ToolHost {
    inner: host::RemoteHost,
    installed: bool,
    output: String,
    report: Option<&'static str>,
    exit: i32,
    started: Mutex<Vec<String>>,
}

impl ToolHost {
    fn new(installed: bool, output: &str, report: Option<&'static str>, exit: i32) -> Arc<Self> {
        Arc::new(Self { inner: host::local(), installed, output: output.into(), report, exit, started: Mutex::default() })
    }

    fn started(&self) -> Vec<String> {
        self.started.lock().unwrap().clone()
    }
}

impl Host for ToolHost {
    fn info(&self) -> &proto::HostInfo {
        self.inner.info()
    }
    fn label(&self) -> String {
        "Build machine".into()
    }
    fn is_remote(&self) -> bool {
        self.inner.is_remote()
    }
    fn call(&self, req: proto::Request) -> host::Result<proto::Response> {
        if let proto::Request::Exec { program, args, .. } = &req
            && program == "cargo"
            && args.first().is_some_and(|a| a == "llvm-cov")
        {
            let (code, stderr) = if self.installed { (Some(0), "") } else { (Some(101), "error: no such command: `llvm-cov`") };
            return Ok(proto::Response::Exited { code, stdout: b"cargo-llvm-cov 0.9.4".to_vec(), stderr: stderr.as_bytes().to_vec() });
        }
        self.inner.call(req)
    }
    fn proc_spawn(&self, program: &str, args: Vec<String>, cwd: Option<String>) -> host::Result<host::Proc> {
        let command = args.last().cloned().unwrap_or_default();
        self.started.lock().unwrap().push(command.clone());
        if !command.contains("llvm-cov") {
            return self.inner.proc_spawn(program, args, cwd);
        }
        if let (Some(report), Some(cwd)) = (self.report, cwd) {
            std::fs::write(Path::new(&cwd).join("lcov.info"), report).unwrap();
        }
        let (tx, events) = mpsc::channel();
        tx.send(ProcEvent::Output(self.output.clone().into_bytes())).unwrap();
        tx.send(ProcEvent::Exit(Some(self.exit))).unwrap();
        Ok(host::Proc { id: 7, events })
    }
    fn proc_input(&self, proc: u32, data: Vec<u8>) {
        self.inner.proc_input(proc, data)
    }
    fn proc_kill(&self, proc: u32) {
        self.inner.proc_kill(proc)
    }
    fn search(&self, query: proto::SearchQuery) -> host::Result<host::SearchStream> {
        self.inner.search(query)
    }
    fn hash_tree(&self, a: &str, b: Vec<String>, c: bool, d: u32, e: Option<Vec<String>>) -> host::Result<host::HashStream> {
        self.inner.hash_tree(a, b, c, d, e)
    }
    fn cancel(&self, id: u32) {
        self.inner.cancel(id)
    }
    fn pty_spawn(&self, cols: u16, rows: u16, shell: Option<String>, cwd: Option<String>) -> host::Result<host::Pty> {
        self.inner.pty_spawn(cols, rows, shell, cwd)
    }
    fn pty_input(&self, pty: u32, data: Vec<u8>) {
        self.inner.pty_input(pty, data)
    }
    fn pty_resize(&self, pty: u32, cols: u16, rows: u16) {
        self.inner.pty_resize(pty, cols, rows)
    }
    fn pty_kill(&self, pty: u32) {
        self.inner.pty_kill(pty)
    }
    fn watch(&self, paths: Vec<String>) {
        self.inner.watch(paths)
    }
    fn fs_events(&self) -> mpsc::Receiver<host::FsChanges> {
        self.inner.fs_events()
    }
    fn status_events(&self) -> mpsc::Receiver<host::ConnStatus> {
        self.inner.status_events()
    }
}

struct Fixture {
    wb: Entity<Workbench>,
    host: Arc<ToolHost>,
}

/// A Cargo package with one test, opened as the folder, its tests found, and `host` standing in for the machine.
fn open<'a>(cx: &'a mut TestAppContext, name: &str, settings: Settings, host: Arc<ToolHost>) -> (Fixture, &'a mut VisualTestContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = qa_dir(name);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"t\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
    std::fs::write(dir.join("src/lib.rs"), LIB).unwrap();
    let (wb, cx) = crate::qa_integration_tests::setup_with(cx, Settings { lsp_enabled: false, ..settings });
    let machine: Arc<dyn Host> = host.clone();
    wb.update(cx, |wb, cx| {
        wb.remote.host = machine;
        wb.set_root(crate::ui::local_path(&dir), cx);
        wb.refresh_tests(cx);
    });
    wait_secs(cx, 20, "the tests are found", |cx| wb.read_with(cx, |wb, _| !wb.jobs.tests.files.is_empty()));
    (Fixture { wb, host }, cx)
}

fn run(f: &Fixture, cx: &mut VisualTestContext) {
    f.wb.update_in(cx, |wb, window, cx| wb.run_all_tests_with_coverage(window, cx));
}

fn wait_finished(f: &Fixture, cx: &mut VisualTestContext) {
    wait_secs(cx, 20, "the run to finish", |cx| f.wb.read_with(cx, |wb, _| wb.jobs.tests.run.is_none()));
}

fn rows(f: &Fixture, cx: &mut VisualTestContext) -> Vec<String> {
    f.wb.read_with(cx, |wb, _| wb.coverage_rows_for_test())
}

#[gpui::test]
fn the_run_leaves_a_report_and_the_view_shows_it_without_toggling(cx: &mut TestAppContext) {
    let host = ToolHost::new(true, &sample("llvm-cov-libtest.txt"), Some(REPORT), 0);
    let (f, cx) = open(cx, "kapsama-şğü", Settings::default(), host);
    assert!(rows(&f, cx).is_empty());
    run(&f, cx);
    wait_secs(cx, 20, "the coverage rows", |cx| rows(&f, cx) == ["coverage:Some(50)", "src/lib.rs:Some(50)"]);
    // Through the local shell: `cmd /C` on Windows, `sh -c` (which `exec`s the tool) everywhere else.
    let command = if cfg!(windows) { format!("{COVERAGE_RUN} 2>&1") } else { format!("exec {COVERAGE_RUN} 2>&1") };
    assert_eq!(f.host.started(), [command]);
    assert!(f.wb.read_with(cx, |wb, _| wb.jobs.coverage.shown), "the display is on");
}

#[gpui::test]
fn a_missing_cargo_llvm_cov_runs_nothing_and_names_the_install_command(cx: &mut TestAppContext) {
    let host = ToolHost::new(false, "", None, 0);
    let (f, cx) = open(cx, "coverage-absent", Settings::default(), host);
    run(&f, cx);
    wait_finished(&f, cx);
    assert!(f.host.started().is_empty(), "{:?}", f.host.started());
    let notice = f.wb.read_with(cx, |wb, _| wb.notice_text()).unwrap();
    assert!(notice.contains("cargo-llvm-cov is not installed on Build machine"), "{notice}");
    assert!(notice.contains("`cargo install cargo-llvm-cov`"), "{notice}");
    let (test, results) = f.wb.read_with(cx, |wb, _| (wb.jobs.tests.files[0].tests[0].id.clone(), wb.jobs.tests.results.len()));
    assert_eq!((test.as_str(), results), ("tests::adds", 0), "the tests the run did not reach are not left marked as running");
}

#[gpui::test]
fn the_missing_llvm_tools_component_is_named_from_the_tools_own_words(cx: &mut TestAppContext) {
    let host = ToolHost::new(true, &sample("llvm-cov-missing-tools.txt"), None, 1);
    let (f, cx) = open(cx, "coverage-components", Settings::default(), host);
    run(&f, cx);
    wait_finished(&f, cx);
    wait_secs(cx, 20, "the hint", |cx| f.wb.read_with(cx, |wb, _| wb.notice_text().is_some_and(|t| t.contains("rustup component add llvm-tools-preview"))));
    // The tests never ran: they are not reported as failed because the tool could not start.
    assert_eq!(f.wb.read_with(cx, |wb, _| wb.jobs.tests.results.len()), 0);
}

#[gpui::test]
fn a_report_the_coverage_files_setting_does_not_list_is_said_so(cx: &mut TestAppContext) {
    let host = ToolHost::new(true, &sample("llvm-cov-libtest.txt"), Some(REPORT), 0);
    let settings = Settings { testing_coverage_files: vec!["reports/*.info".into()], ..Settings::default() };
    let (f, cx) = open(cx, "coverage-unlisted", settings, host);
    run(&f, cx);
    wait_finished(&f, cx);
    let notice = f.wb.read_with(cx, |wb, _| wb.notice_text()).unwrap();
    assert!(notice.contains("lcov.info") && notice.contains("testing.coverageFiles"), "{notice}");
}

#[gpui::test]
fn a_folder_that_is_not_trusted_starts_and_probes_nothing(cx: &mut TestAppContext) {
    let host = ToolHost::new(true, "", None, 0);
    let settings = Settings { workspace_trust: true, ..Settings::default() };
    let (f, cx) = open(cx, "coverage-untrusted", settings, host);
    run(&f, cx);
    wait_secs(cx, 20, "the trust question", |cx| cx.has_pending_prompt());
    assert!(f.host.started().is_empty());
    assert!(PROBED.lock().unwrap().iter().all(|p| !p.contains("coverage-untrusted")), "{:?}", PROBED.lock().unwrap());
}
