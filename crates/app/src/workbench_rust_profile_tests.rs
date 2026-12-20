//! Profiling end to end: the build, samply's recording and its viewer run on a host that answers for the tools with the output
//! they really printed (`testdata/profile`), and the profile ends up where the viewer is told to look, copied here first when the
//! project is on another machine.

use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use gpui::{TestAppContext, VisualTestContext};
use host::{Host, ProcEvent};

use super::super::super::*;
use super::*;
use crate::qa_integration_tests::{qa_dir, wait_secs, wait_ticking};

const PROFILE_BYTES: &[u8] = b"profile bytes";
const SYMBOLS_BYTES: &[u8] = b"symbols bytes";
const VIEWER_ID: u32 = 8;
const BUILD_ID: u32 = 9;

fn sample(name: &str) -> String {
    std::fs::read_to_string(format!("{}/testdata/profile/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// The local host with the tools answered for: whether `samply --version` works, what the build prints, and the profile a
/// recording leaves (the viewer keeps running until it is killed, as samply's server does).
struct ProfileHost {
    inner: host::RemoteHost,
    remote: bool,
    samply: bool,
    build: (i32, String),
    /// The build never ends on its own: only `proc_kill` ends it, as a long first release build would run on.
    hang_build: bool,
    /// Starting the build fails, as when the host cannot run anything.
    build_cannot_start: bool,
    /// Stop lands while a process is starting: the run's control is told to stop from inside `proc_spawn`.
    stop_during_spawn: Mutex<Option<Arc<Mutex<Control>>>>,
    info: proto::HostInfo,
    killed: Mutex<Vec<u32>>,
    hung: Mutex<Option<Sender<ProcEvent>>>,
    execs: Mutex<Vec<String>>,
    spawned: Mutex<Vec<String>>,
    viewer: Mutex<Option<Sender<ProcEvent>>>,
}

impl ProfileHost {
    fn new(remote: bool, samply: bool, build: (i32, String)) -> Arc<Self> {
        let inner = host::local();
        let mut info = inner.info().clone();
        // The other machine is a Unix one: profiling refuses a Windows machine over SSH.
        if remote {
            info.os = "linux".into();
        }
        Arc::new(Self {
            inner,
            info,
            remote,
            samply,
            build,
            hang_build: false,
            build_cannot_start: false,
            stop_during_spawn: Mutex::default(),
            killed: Mutex::default(),
            hung: Mutex::default(),
            execs: Mutex::default(),
            spawned: Mutex::default(),
            viewer: Mutex::default(),
        })
    }

    fn hanging() -> Arc<Self> {
        let mut host = Arc::try_unwrap(Self::ok()).ok().unwrap();
        host.hang_build = true;
        Arc::new(host)
    }

    fn with(configure: impl FnOnce(&mut Self)) -> Arc<Self> {
        let mut host = Arc::try_unwrap(Self::ok()).ok().unwrap();
        configure(&mut host);
        Arc::new(host)
    }

    fn killed(&self) -> Vec<u32> {
        self.killed.lock().unwrap().clone()
    }

    fn ok() -> Arc<Self> {
        Self::new(false, true, (0, sample("cargo-test-build-release.jsonl")))
    }

    fn execs(&self) -> Vec<String> {
        self.execs.lock().unwrap().clone()
    }

    fn spawned(&self) -> Vec<String> {
        self.spawned.lock().unwrap().clone()
    }
}

impl Host for ProfileHost {
    fn info(&self) -> &proto::HostInfo {
        &self.info
    }
    fn label(&self) -> String {
        "Build machine".into()
    }
    fn is_remote(&self) -> bool {
        self.remote
    }
    fn call(&self, req: proto::Request) -> host::Result<proto::Response> {
        if let proto::Request::Exec { program, args, .. } = &req
            && program == "samply"
        {
            self.execs.lock().unwrap().push(format!("{program} {}", args.join(" ")));
            return Ok(proto::Response::Exited { code: Some(if self.samply { 0 } else { 127 }), stdout: b"samply 0.13.1".to_vec(), stderr: Vec::new() });
        }
        self.inner.call(req)
    }
    fn proc_spawn(&self, program: &str, args: Vec<String>, cwd: Option<String>) -> host::Result<host::Proc> {
        let line = args.last().cloned().unwrap_or_default();
        // The command inside its shell: `sh -c "exec … 2>&1"`, or `cmd /C "… 2>&1"` on local Windows.
        let command = line.strip_suffix(" 2>&1").map_or(line.as_str(), |c| c.strip_prefix("exec ").unwrap_or(c)).to_string();
        if !command.starts_with("samply ") && !command.starts_with("cargo ") {
            return self.inner.proc_spawn(program, args, cwd);
        }
        if self.build_cannot_start && command.starts_with("cargo ") {
            return Err(host::HostError::Disconnected("not found: cargo: No such file or directory (os error 2)".into()));
        }
        self.spawned.lock().unwrap().push(command.clone());
        if let Some(control) = self.stop_during_spawn.lock().unwrap().as_ref() {
            lock(control).stopped = true;
        }
        let (tx, events) = mpsc::channel();
        if command.starts_with("cargo ") {
            tx.send(ProcEvent::Output(b"   Compiling t v0.1.0\n".to_vec())).unwrap();
            if self.hang_build {
                *self.hung.lock().unwrap() = Some(tx);
            } else {
                tx.send(ProcEvent::Output(self.build.1.clone().into_bytes())).unwrap();
                tx.send(ProcEvent::Exit(Some(self.build.0))).unwrap();
            }
            return Ok(host::Proc { id: BUILD_ID, events });
        }
        if command.contains("samply record") {
            let out = command.split(" -o ").nth(1).and_then(|rest| rest.split(" -- ").next()).unwrap().trim_matches('\'').to_string();
            std::fs::write(&out, PROFILE_BYTES).unwrap();
            std::fs::write(crate::rust_toolchain::profile::symbols_file(&out), SYMBOLS_BYTES).unwrap();
            tx.send(ProcEvent::Output(sample("samply-record.txt").into_bytes())).unwrap();
            tx.send(ProcEvent::Exit(Some(0))).unwrap();
            return Ok(host::Proc { id: 7, events });
        }
        tx.send(ProcEvent::Output(sample("samply-load.txt").into_bytes())).unwrap();
        *self.viewer.lock().unwrap() = Some(tx);
        Ok(host::Proc { id: VIEWER_ID, events })
    }
    fn proc_input(&self, proc: u32, data: Vec<u8>) {
        self.inner.proc_input(proc, data)
    }
    fn proc_kill(&self, proc: u32) {
        self.killed.lock().unwrap().push(proc);
        if proc == BUILD_ID {
            if let Some(tx) = self.hung.lock().unwrap().take() {
                let _ = tx.send(ProcEvent::Exit(None));
            }
        } else if proc == VIEWER_ID {
            if let Some(tx) = self.viewer.lock().unwrap().take() {
                let _ = tx.send(ProcEvent::Exit(None));
            }
        } else {
            self.inner.proc_kill(proc)
        }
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

/// A package with one test, its file open and the cursor in the test, `machine` standing in for the project's host and `viewer`
/// for this computer.
fn open<'a>(
    cx: &'a mut TestAppContext,
    name: &str,
    settings: Settings,
    machine: Arc<ProfileHost>,
    viewer: Arc<ProfileHost>,
) -> (Entity<Workbench>, std::path::PathBuf, &'a mut VisualTestContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = qa_dir(name);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"t\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
    std::fs::write(dir.join("src/lib.rs"), "#[cfg(test)]\nmod tests {\n    #[test]\n    fn one() {}\n}\n").unwrap();
    let (wb, cx) = crate::qa_integration_tests::setup_with(cx, Settings { lsp_enabled: false, ..settings });
    let (machine, viewer): (Arc<dyn Host>, Arc<dyn Host>) = (machine, viewer);
    wb.update(cx, |wb, cx| {
        wb.remote.host = machine;
        wb.remote.local_host = viewer;
        wb.set_root(crate::ui::local_path(&dir), cx);
    });
    let lib = crate::ui::local_path(&dir.join("src/lib.rs"));
    wb.update_in(cx, |wb, window, cx| wb.open_file_in_root(lib.clone(), window, cx));
    wait_ticking(cx, "lib.rs", |cx| wb.read_with(cx, |wb, cx| wb.active_path(cx)).as_deref() == Some(lib.as_str()));
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(3, 8, cx));
    (wb, dir, cx)
}

fn profile(wb: &Entity<Workbench>, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.rust_profile_runnable(&RustProfileRunnable, window, cx));
}

fn waiting_on_a_process(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    wb.read_with(cx, |wb, _| wb.lsp.rust.profile.control.lock().unwrap().running.is_some())
}

fn terminal_text(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    wb.read_with(cx, |wb, cx| wb.lsp.rust.profile.output.as_ref().map(|t| t.read(cx).screen_text()).unwrap_or_default())
}

#[gpui::test]
fn a_test_is_built_in_release_mode_recorded_and_opened_in_samply(cx: &mut TestAppContext) {
    let machine = ProfileHost::ok();
    let (wb, dir, cx) = open(cx, "profile-local", Settings::default(), machine.clone(), machine.clone());
    profile(&wb, cx);
    wait_secs(cx, 20, "the viewer", |cx| terminal_text(&wb, cx).contains("profiler.firefox.com"));
    assert_eq!(machine.execs(), ["samply --version"]);
    let file = format!("{}/target/codeyard-profile/test-tests-one.json.gz", crate::ui::local_path(&dir));
    let spawned = machine.spawned();
    assert_eq!(spawned.len(), 3, "{spawned:?}");
    let (build, record, load) = (&spawned[0], &spawned[1], &spawned[2]);
    assert!(build.starts_with("cargo test --release --config profile.release.debug=true ") && build.ends_with("--no-run --message-format=json"), "{build}");
    assert!(record.starts_with(&format!("samply record --save-only --unstable-presymbolicate -o {file} -- /work/sp/target/release/")), "{record}");
    assert!(record.ends_with("tests::one --exact --nocapture --test-threads=1"), "{record}");
    assert_eq!(load, &format!("samply load --address 127.0.0.1 {file}"));
    assert_eq!(std::fs::read(&file).unwrap(), PROFILE_BYTES);
    let shown = terminal_text(&wb, cx);
    assert!(shown.contains("Local server listening at http://127.0.0.1:3000"), "{shown}");
    // Closing the viewer's terminal ends the profile and the server with it.
    wb.update(cx, |wb, _| wb.stop_profile());
    wait_secs(cx, 20, "the viewer to end", |cx| wb.read_with(cx, |wb, _| wb.lsp.rust.profile.run.is_none()));
}

#[gpui::test]
fn a_project_on_another_machine_is_viewed_from_a_copy_with_its_symbols(cx: &mut TestAppContext) {
    let machine = ProfileHost::new(true, true, (0, sample("cargo-test-build-release.jsonl")));
    let viewer = ProfileHost::ok();
    let (wb, dir, cx) = open(cx, "profile-remote", Settings::default(), machine.clone(), viewer.clone());
    profile(&wb, cx);
    wait_secs(cx, 20, "the viewer", |_| viewer.spawned().len() == 1);
    assert_eq!(machine.spawned().len(), 2, "the build and the recording ran on the project's machine");
    let command = viewer.spawned()[0].clone();
    let copy = command.strip_prefix("samply load --address 127.0.0.1 ").unwrap();
    let remote_file = format!("{}/target/codeyard-profile/test-tests-one.json.gz", crate::ui::local_path(&dir));
    assert_ne!(copy, remote_file, "the viewer opens the copy");
    assert!(Path::new(copy).starts_with(std::env::temp_dir()), "{copy}");
    assert_eq!(std::fs::read(copy).unwrap(), PROFILE_BYTES);
    assert_eq!(std::fs::read(crate::rust_toolchain::profile::symbols_file(copy)).unwrap(), SYMBOLS_BYTES);
    wb.update(cx, |wb, _| wb.stop_profile());
}

#[gpui::test]
fn a_missing_samply_builds_and_runs_nothing_and_shows_how_to_install_it(cx: &mut TestAppContext) {
    let machine = ProfileHost::new(false, false, (0, String::new()));
    let (wb, _dir, cx) = open(cx, "profile-missing", Settings::default(), machine.clone(), ProfileHost::ok());
    profile(&wb, cx);
    wait_secs(cx, 20, "the notice", |cx| wb.read_with(cx, |wb, _| wb.notice_text()).is_some_and(|t| t.contains("samply is not installed on Build machine")));
    let text = wb.read_with(cx, |wb, _| wb.notice_text()).unwrap();
    assert!(text.contains("`cargo install --locked samply`"), "{text}");
    assert_eq!(machine.execs(), ["samply --version"]);
    assert!(machine.spawned().is_empty());
}

#[gpui::test]
fn a_failed_build_is_not_recorded(cx: &mut TestAppContext) {
    let machine = ProfileHost::new(false, true, (101, "error: could not compile `t`".into()));
    let (wb, _dir, cx) = open(cx, "profile-broken", Settings::default(), machine.clone(), ProfileHost::ok());
    profile(&wb, cx);
    wait_secs(cx, 20, "the notice", |cx| wb.read_with(cx, |wb, _| wb.notice_text()).is_some_and(|t| t.contains("The build failed")));
    assert!(machine.spawned().iter().all(|command| !command.starts_with("samply ")), "{:?}", machine.spawned());
}

#[gpui::test]
fn nothing_is_built_or_looked_for_before_the_folder_is_trusted(cx: &mut TestAppContext) {
    let machine = ProfileHost::ok();
    let (wb, _dir, cx) = open(cx, "profile-untrusted", Settings { workspace_trust: true, ..Settings::default() }, machine.clone(), ProfileHost::ok());
    profile(&wb, cx);
    wait_ticking(cx, "the trust question", |cx| cx.has_pending_prompt());
    assert!(machine.execs().is_empty() && machine.spawned().is_empty(), "{:?}", machine.execs());
}

#[gpui::test]
fn stopping_a_build_that_is_still_running_kills_it_and_frees_the_state(cx: &mut TestAppContext) {
    let machine = ProfileHost::hanging();
    let (wb, _dir, cx) = open(cx, "profile-stop-build", Settings::default(), machine.clone(), ProfileHost::ok());
    profile(&wb, cx);
    wait_secs(cx, 20, "the build", |cx| terminal_text(&wb, cx).contains("Compiling t v0.1.0"));
    assert!(waiting_on_a_process(&wb, cx), "the build is the process the profile waits on");
    wb.update(cx, |wb, _| wb.stop_profile());
    assert_eq!(machine.killed(), [BUILD_ID]);
    wb.read_with(cx, |wb, _| assert!(wb.lsp.rust.profile.run.is_none() && wb.lsp.rust.profile.control.lock().unwrap().running.is_none()));
    assert!(machine.spawned().iter().all(|command| !command.starts_with("samply ")), "nothing was recorded after the stop");
}

#[gpui::test]
fn closing_the_profile_terminal_during_the_build_kills_the_build(cx: &mut TestAppContext) {
    let machine = ProfileHost::hanging();
    let (wb, _dir, cx) = open(cx, "profile-close-build", Settings::default(), machine.clone(), ProfileHost::ok());
    profile(&wb, cx);
    wait_secs(cx, 20, "the build", |cx| terminal_text(&wb, cx).contains("Compiling t v0.1.0"));
    let term = wb.read_with(cx, |wb, _| wb.lsp.rust.profile.output.clone()).unwrap();
    wb.update(cx, |wb, _| wb.profile_terminal_closed(&term));
    assert_eq!(machine.killed(), [BUILD_ID]);
}

#[gpui::test]
fn a_build_that_cannot_start_says_so_once_and_in_cargo_terms(cx: &mut TestAppContext) {
    let machine = ProfileHost::with(|h| h.build_cannot_start = true);
    let (wb, _dir, cx) = open(cx, "profile-no-cargo", Settings::default(), machine.clone(), ProfileHost::ok());
    profile(&wb, cx);
    wait_secs(cx, 20, "the notice", |cx| wb.read_with(cx, |wb, _| wb.notice_text()).is_some_and(|t| t.contains("Cargo was not found")));
    let text = wb.read_with(cx, |wb, _| wb.notice_text()).unwrap();
    assert!(!text.contains("The build failed"), "{text}");
    let shown = terminal_text(&wb, cx);
    assert!(!shown.contains("Could not start the profiler") && !shown.contains("compiler errors"), "{shown}");
    assert!(machine.spawned().is_empty());
}

#[gpui::test]
fn the_building_notice_goes_when_the_profile_is_stopped(cx: &mut TestAppContext) {
    let machine = ProfileHost::hanging();
    let (wb, _dir, cx) = open(cx, "profile-notice-stop", Settings::default(), machine.clone(), ProfileHost::ok());
    profile(&wb, cx);
    wait_secs(cx, 20, "the build", |cx| terminal_text(&wb, cx).contains("Compiling t v0.1.0"));
    assert_eq!(wb.read_with(cx, |wb, _| wb.notice_text()).as_deref(), Some("Building for profiling…"));
    wb.update(cx, |wb, _| wb.stop_profile());
    assert_eq!(wb.read_with(cx, |wb, _| wb.notice_text()), None);
}

#[gpui::test]
fn the_building_notice_goes_when_the_terminal_is_closed(cx: &mut TestAppContext) {
    let machine = ProfileHost::hanging();
    let (wb, _dir, cx) = open(cx, "profile-notice-close", Settings::default(), machine.clone(), ProfileHost::ok());
    profile(&wb, cx);
    wait_secs(cx, 20, "the build", |cx| terminal_text(&wb, cx).contains("Compiling t v0.1.0"));
    let term = wb.read_with(cx, |wb, _| wb.lsp.rust.profile.output.clone()).unwrap();
    wb.update(cx, |wb, _| wb.profile_terminal_closed(&term));
    assert_eq!(wb.read_with(cx, |wb, _| wb.notice_text()), None);
}

#[test]
fn a_process_that_starts_after_stop_is_killed_at_once_and_one_that_starts_before_is_kept() {
    let machine = ProfileHost::with(|h| h.hang_build = true);
    let host: Arc<dyn Host> = machine.clone();
    let control = Arc::new(Mutex::new(Control::default()));
    let proc = start_process(&host, &control, "cargo build".into(), "/".into()).unwrap();
    assert_eq!(proc.map(|p| p.id), Some(BUILD_ID));
    assert!(machine.killed().is_empty() && lock(&control).running.as_ref().is_some_and(|(_, id)| *id == BUILD_ID));

    let late = ProfileHost::with(|h| h.hang_build = true);
    let late_host: Arc<dyn Host> = late.clone();
    let control = Arc::new(Mutex::new(Control::default()));
    *late.stop_during_spawn.lock().unwrap() = Some(control.clone());
    assert!(start_process(&late_host, &control, "cargo build".into(), "/".into()).unwrap().is_none(), "nothing to wait on after a stop");
    assert_eq!(late.killed(), [BUILD_ID]);
    assert!(lock(&control).running.is_none());
}

#[gpui::test]
fn a_windows_machine_over_ssh_is_not_profiled_and_the_notice_says_so(cx: &mut TestAppContext) {
    let machine = ProfileHost::with(|h| {
        h.remote = true;
        h.info.os = "windows".into();
    });
    let (wb, _dir, cx) = open(cx, "profile-remote-windows", Settings::default(), machine.clone(), ProfileHost::ok());
    profile(&wb, cx);
    wait_secs(cx, 20, "the notice", |cx| wb.read_with(cx, |wb, _| wb.notice_text()).as_deref() == Some("Profiling is not supported on a Windows host yet"));
    assert!(machine.execs().is_empty() && machine.spawned().is_empty());
}

#[gpui::test]
fn the_json_of_the_build_stays_out_of_the_terminal(cx: &mut TestAppContext) {
    let machine = ProfileHost::ok();
    let (wb, _dir, cx) = open(cx, "profile-quiet-build", Settings::default(), machine.clone(), machine.clone());
    profile(&wb, cx);
    wait_secs(cx, 20, "the viewer", |cx| terminal_text(&wb, cx).contains("profiler.firefox.com"));
    let shown = terminal_text(&wb, cx);
    assert!(shown.contains("Compiling t v0.1.0") && !shown.contains("compiler-artifact"), "{shown}");
    wb.update(cx, |wb, _| wb.stop_profile());
}

#[cfg(unix)]
#[test]
fn copies_of_earlier_runs_older_than_a_day_are_removed_and_the_rest_stay() {
    let copies = qa_dir("profile-copies");
    let day = std::time::Duration::from_secs(24 * 60 * 60);
    let make = |name: String, age: std::time::Duration| {
        let dir = copies.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.json.gz"), PROFILE_BYTES).unwrap();
        std::fs::File::open(&dir).unwrap().set_modified(std::time::SystemTime::now() - age).unwrap();
        dir
    };
    let old = make("1-old".into(), day * 3);
    let recent = make("2-recent".into(), std::time::Duration::from_secs(60));
    let own_old = make(format!("{}-mine", std::process::id()), day * 3);
    assert_eq!(remove_old_copies(&copies, day), 1);
    assert!(!old.exists() && recent.exists() && own_old.exists(), "only an earlier run's old copy goes");
    assert_eq!(remove_old_copies(&copies.join("none"), day), 0, "no folder of copies is no work");
}
