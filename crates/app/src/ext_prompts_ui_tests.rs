//! Run-time guards of code extensions in a window, end to end with the probe extension (a real component in
//! codeyard-exthost): the first clipboard read and the first remote process per session ask (§6.3), the resident-memory
//! cap stops an exthost that grows past it (macOS and Linux), and 100 installed code extensions start nothing at
//! startup. Tests that run guest code need codeyard-exthost (`cargo build -p ext-host`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ext_api::value::Why;
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::ui::ActiveTheme;
use crate::workbench::Workbench;

/// The probe with `clipboard`, `run` and `hold` (scripts/build-exthost-fixtures.sh).
const PROBE: &[u8] = include_bytes!("../../ext-host/testdata/probe-guards.wasm");

const MANIFEST: &str = r#"[extension]
id = "you.probe"
version = "1.0.0"
name = "Probe"
license = "MIT"

[code]
entry = "Cargo.toml"

[permissions]
read = ["a.txt"]
net = ["api.example.com"]
auth = ["github", "acme"]
secrets = true
clipboard = "read"
run = ["echo"]
why = "Tests the run-time prompts."

[[commands]]
id = "clipboard"
title = "Probe: Clipboard"

[[commands]]
id = "run"
title = "Probe: Run"

[[commands]]
id = "echo"
title = "Probe: Echo"

[[commands]]
id = "hold"
title = "Probe: Hold"

[[oauth]]
id = "acme"
name = "Acme"
authorize-url = "https://acme.example.com/oauth/authorize"
token-url = "https://acme.example.com/oauth/token"
client-id = "cy-123"
scopes = ["read"]
hosts = ["api.acme.example.com"]
"#;

fn config_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("codeyard-extprompts-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The package of the probe with this manifest (the import check of the component takes a while in a debug build).
fn package(manifest: &str) -> Vec<u8> {
    let entries = vec![
        ext_pkg::Entry { path: ext_manifest::FILE_NAME.into(), data: manifest.as_bytes().to_vec(), executable: false },
        ext_pkg::Entry { path: "Cargo.toml".into(), data: Vec::new(), executable: false },
        ext_pkg::Entry { path: ext_pkg::COMPONENT.into(), data: PROBE.to_vec(), executable: false },
    ];
    ext_pkg::write(entries).expect("the probe passes the import check").0
}

fn install_package(cfg: &Path, bytes: &[u8]) {
    crate::ext::store(cfg).install(bytes, ext_core::Source::File { path: "/downloads/probe.cyx".into() }).expect("installs");
}

fn install(cfg: &Path, manifest: &str) {
    install_package(cfg, &package(manifest));
}

fn setup<'a>(cx: &'a mut TestAppContext, cfg: &Path) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    setup_with_transport(cx, cfg, None)
}

fn setup_with_transport<'a>(
    cx: &'a mut TestAppContext,
    cfg: &Path,
    transport: Option<Arc<dyn crate::ext_fetch::Transport>>,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        crate::bind_keys(cx);
        cx.set_global(ActiveTheme(theme::DARK));
        cx.set_global(crate::settings::Settings { lsp_enabled: false, ..Default::default() });
    });
    let dir = cfg.to_path_buf();
    let (wb, cx) = cx.add_window_view(move |window, cx| {
        let mut wb = Workbench::with_state(state::State::in_memory().ok(), Some(dir), window, cx);
        if let Some(t) = transport {
            wb.set_ext_transport_for_test(t);
        }
        wb
    });
    wb.update_in(cx, |wb, window, cx| wb.reload_config_for_test(window, cx));
    cx.run_until_parked();
    (wb, cx)
}

/// Run the window until `done`, or fail after 20 s. Each round moves the test clock on a little, for timers.
fn until(cx: &mut VisualTestContext, done: impl Fn(&mut VisualTestContext) -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        cx.executor().advance_clock(Duration::from_millis(100));
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

fn answer(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> String {
    wb.read_with(cx, |wb, _| wb.extension_answer_for_test("you.probe")).unwrap_or_default()
}

/// Run a palette command and wait for the probe's answer to it, or for a dialog.
fn run(wb: &Entity<Workbench>, cx: &mut VisualTestContext, label: &str) -> String {
    let before = answer(wb, cx);
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(label, window, cx));
    let wb2 = wb.clone();
    until(cx, move |cx| answer(&wb2, cx) != before || cx.has_pending_prompt(), label);
    answer(wb, cx)
}

/// Answer the open dialog and wait for the probe's answer.
fn reply(wb: &Entity<Workbench>, cx: &mut VisualTestContext, button: &str) -> String {
    let before = answer(wb, cx);
    if button == "Deny" {
        // Deny is the question's Cancel button: nothing is allowed and the keyboard stays where it was.
        crate::question::cancel_keeps_focus(wb, cx, button);
    } else {
        cx.simulate_prompt_answer(button);
    }
    let wb2 = wb.clone();
    until(cx, move |cx| answer(&wb2, cx) != before, button);
    answer(wb, cx)
}

fn skip() -> bool {
    !crate::ext_runtime::code_runs_for_test()
}

#[gpui::test]
fn the_first_clipboard_read_asks_once_per_session(cx: &mut TestAppContext) {
    if skip() {
        return;
    }
    let cfg = config_dir("clipboard");
    install(&cfg, MANIFEST);
    let (wb, cx) = setup(cx, &cfg);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("copied text".into()));

    // The first read waits for the dialog, which names the extension, its publisher and what it wants.
    assert_eq!(run(&wb, cx, "Probe: Clipboard"), "");
    let (title, detail) = cx.pending_prompt().expect("a dialog");
    assert!(title.contains("Probe") && title.contains("clipboard"), "{title}");
    assert!(detail.contains("you.probe") && detail.contains("you, installed from /downloads/probe.cyx"), "{detail}");
    assert_eq!(reply(&wb, cx, "Allow for this session"), r#"text Some("copied text")"#);
    assert_eq!(wb.read_with(cx, |wb, _| wb.clipboard_answer_for_test("you.probe")), Some(true));

    // The second read in the session does not ask.
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("second".into()));
    assert_eq!(run(&wb, cx, "Probe: Clipboard"), r#"text Some("second")"#);
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn denying_the_clipboard_says_revoked_by_user_and_is_listed(cx: &mut TestAppContext) {
    if skip() {
        return;
    }
    let cfg = config_dir("clipboard-deny");
    install(&cfg, MANIFEST);
    let (wb, cx) = setup(cx, &cfg);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("private".into()));

    run(&wb, cx, "Probe: Clipboard");
    assert!(cx.has_pending_prompt());
    assert_eq!(reply(&wb, cx, "Deny"), "denied clipboard Why::RevokedByUser");
    let denials = wb.read_with(cx, |wb, _| wb.denials_for_test("you.probe"));
    assert!(denials.iter().any(|d| d.1 == "clipboard" && d.2 == Why::RevokedByUser), "{denials:?}");

    // The answer holds for the session: refused again without asking.
    let n = denials.len();
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Probe: Echo", window, cx));
    let wb2 = wb.clone();
    until(cx, move |cx| answer(&wb2, cx) == "null", "the echo");
    assert_eq!(run(&wb, cx, "Probe: Clipboard"), "denied clipboard Why::RevokedByUser");
    assert!(!cx.has_pending_prompt());
    assert_eq!(wb.read_with(cx, |wb, _| wb.denials_for_test("you.probe")).len(), n + 1);
}

/// The local host, presented as a remote one. While `.1` is set, the connection is gone: what needs the machine fails the
/// way an SSH connection that dropped does.
struct Remote(Arc<dyn host::Host>, Arc<std::sync::atomic::AtomicBool>);

impl Remote {
    fn away(&self) -> host::Result<()> {
        if self.1.load(std::sync::atomic::Ordering::SeqCst) { Err(host::HostError::Disconnected("the agent closed the connection".into())) } else { Ok(()) }
    }
}

impl host::Host for Remote {
    fn info(&self) -> &proto::HostInfo {
        self.0.info()
    }
    fn label(&self) -> String {
        "ssh://fixture".into()
    }
    fn is_remote(&self) -> bool {
        true
    }
    fn call(&self, request: proto::Request) -> host::Result<proto::Response> {
        self.away()?;
        self.0.call(request)
    }
    fn search(&self, q: proto::SearchQuery) -> host::Result<host::SearchStream> {
        self.away()?;
        self.0.search(q)
    }
    fn hash_tree(&self, r: &str, i: Vec<String>, g: bool, l: u32, o: Option<Vec<String>>) -> host::Result<host::HashStream> {
        self.0.hash_tree(r, i, g, l, o)
    }
    fn cancel(&self, id: u32) {
        self.0.cancel(id)
    }
    fn pty_spawn(&self, c: u16, r: u16, d: Option<String>, s: Option<String>) -> host::Result<host::Pty> {
        self.0.pty_spawn(c, r, d, s)
    }
    fn pty_input(&self, id: u32, data: Vec<u8>) {
        self.0.pty_input(id, data)
    }
    fn pty_resize(&self, id: u32, c: u16, r: u16) {
        self.0.pty_resize(id, c, r)
    }
    fn pty_kill(&self, id: u32) {
        self.0.pty_kill(id)
    }
    fn watch(&self, roots: Vec<String>) {
        self.0.watch(roots)
    }
    fn fs_events(&self) -> std::sync::mpsc::Receiver<host::FsChanges> {
        self.0.fs_events()
    }
    fn status_events(&self) -> std::sync::mpsc::Receiver<host::ConnStatus> {
        self.0.status_events()
    }
    fn proc_spawn(&self, p: &str, a: Vec<String>, c: Option<String>) -> host::Result<host::Proc> {
        self.away()?;
        self.0.proc_spawn(p, a, c)
    }
    fn proc_input(&self, id: u32, data: Vec<u8>) {
        self.0.proc_input(id, data)
    }
    fn proc_kill(&self, id: u32) {
        self.0.proc_kill(id)
    }
    fn exec(&self, program: &str, args: &[&str], cwd: Option<&str>, stdin: Option<Vec<u8>>) -> host::Result<host::ExecOutput> {
        self.away()?;
        self.0.exec(program, args, cwd, stdin)
    }
}

#[gpui::test]
fn the_first_process_on_a_remote_host_asks_once_per_session(cx: &mut TestAppContext) {
    if skip() || cfg!(windows) {
        return;
    }
    let cfg = config_dir("remote");
    install(&cfg, MANIFEST);
    let (wb, cx) = setup(cx, &cfg);

    // On the local host a declared program runs without asking.
    assert!(run(&wb, cx, "Probe: Run").contains("Exit(Some(0))"), "{}", answer(&wb, cx));
    assert!(!cx.has_pending_prompt());

    wb.update(cx, |wb, _| wb.set_host_for_test(Arc::new(Remote(Arc::new(host::local()), Arc::default()))));
    assert_eq!(run(&wb, cx, "Probe: Echo"), "null");
    run(&wb, cx, "Probe: Run");
    let (title, detail) = cx.pending_prompt().expect("a dialog");
    assert!(title.contains("ssh://fixture"), "{title}");
    assert!(detail.contains("echo") && detail.contains("you, installed from /downloads/probe.cyx"), "{detail}");
    assert!(reply(&wb, cx, "Allow for this session").contains("Exit(Some(0))"), "{}", answer(&wb, cx));

    // Once allowed, the next process on that host does not ask.
    assert_eq!(run(&wb, cx, "Probe: Echo"), "null");
    assert!(run(&wb, cx, "Probe: Run").contains("Exit(Some(0))"));
    assert!(!cx.has_pending_prompt());
}

/// The frames sent since `start` to the exthost with process id `pid`. Other tests run their own exthosts at the same time and
/// their frames land in the same record, so only this test's process is read.
fn sent_extension_frames_from(start: usize, pid: u32) -> Vec<ext_proto::ToHost> {
    crate::ext_runtime::SENT_FOR_TEST.lock().unwrap()[start..]
        .iter()
        .filter(|(to, _)| *to == pid)
        .map(|(_, frame)| ext_proto::Reader::new(frame.as_slice()).read(Instant::now()).expect("a recorded host frame"))
        .collect()
}

fn latest_extension_workspace(start: usize, pid: u32) -> (ext_api::value::EnvInfo, Vec<String>) {
    sent_extension_frames_from(start, pid)
        .into_iter()
        .rev()
        .find_map(|frame| match frame {
            ext_proto::ToHost::Workspace { env, folders } => Some((env, folders)),
            _ => None,
        })
        .expect("the updated extension workspace frame")
}

#[gpui::test]
fn a_running_extension_receives_environment_when_switching_hosts(cx: &mut TestAppContext) {
    if skip() {
        return;
    }
    let cfg = config_dir("extension-environment");
    install(&cfg, MANIFEST);
    let (wb, cx) = setup(cx, &cfg);
    let root = cfg.to_string_lossy();
    wb.update(cx, |wb, cx| wb.set_root(root.to_string(), cx));
    assert_eq!(run(&wb, cx, "Probe: Echo"), "null");
    let process = wb.read_with(cx, |wb, _| wb.extension_pid_for_test("you.probe"));
    let pid = process.expect("the probe's exthost runs");
    let attach = |cx: &mut VisualTestContext, alias| {
        let start = crate::ext_runtime::SENT_FOR_TEST.lock().unwrap().len();
        let remote = Arc::new(Remote(Arc::new(host::local()), Arc::default()));
        wb.update_in(cx, |wb, window, cx| wb.change_extension_test_host(Some((remote, alias)), &root, window, cx));
        let (env, folders) = latest_extension_workspace(start, pid);
        assert!(env.remote);
        assert_eq!(folders, [crate::ext_broker::uri(&root)]);
        assert_eq!(wb.read_with(cx, |wb, _| wb.extension_pid_for_test("you.probe")), process);
        env.workspace_host_id
    };
    let first = attach(cx, "ssh-one").expect("first SSH scope");
    let second = attach(cx, "ssh-two").expect("second SSH scope");
    assert_ne!(first, second);
    assert_eq!(attach(cx, "ssh-one").as_deref(), Some(first.as_str()));

    let other = cfg.join("another-root");
    std::fs::create_dir(&other).unwrap();
    let start = crate::ext_runtime::SENT_FOR_TEST.lock().unwrap().len();
    wb.update(cx, |wb, cx| wb.set_root(other.to_string_lossy().into_owned(), cx));
    let (env, folders) = latest_extension_workspace(start, pid);
    assert_eq!(env.workspace_host_id.as_deref(), Some(first.as_str()));
    assert_eq!(folders, [crate::ext_broker::uri(&other.to_string_lossy())]);

    let start = crate::ext_runtime::SENT_FOR_TEST.lock().unwrap().len();
    wb.update_in(cx, |wb, window, cx| wb.change_extension_test_host(None, &root, window, cx));
    let (env, folders) = latest_extension_workspace(start, pid);
    assert!(!env.remote);
    assert_eq!(env.workspace_host_id, None);
    assert!(folders.is_empty());
    assert_eq!(wb.read_with(cx, |wb, _| wb.extension_pid_for_test("you.probe")), process);
}

#[gpui::test]
fn an_extension_starting_during_host_change_receives_environment_before_queued_work(cx: &mut TestAppContext) {
    if skip() {
        return;
    }
    let cfg = config_dir("extension-pending-environment");
    install(&cfg, MANIFEST);
    let (wb, cx) = setup(cx, &cfg);
    let remote = Arc::new(Remote(Arc::new(host::local()), Arc::default()));
    let root = cfg.to_string_lossy();
    let start = crate::ext_runtime::SENT_FOR_TEST.lock().unwrap().len();
    // Both actions run before the cold starter can publish its process.
    wb.update_in(cx, |wb, window, cx| {
        wb.run_command_for_test("Probe: Echo", window, cx);
        wb.change_extension_test_host(Some((remote, "ssh-cold-start")), &root, window, cx);
    });
    until(cx, |cx| answer(&wb, cx) == "null", "the queued command to complete");
    let pid = wb.read_with(cx, |wb, _| wb.extension_pid_for_test("you.probe")).expect("the probe's exthost runs");
    let frames = sent_extension_frames_from(start, pid);
    let command = frames
        .iter()
        .position(|frame| matches!(frame, ext_proto::ToHost::Handle { request: ext_api::value::Request::Command { command, .. }, .. } if command == "echo"))
        .expect("the queued extension command frame");
    let uri = crate::ext_broker::uri(&root);
    assert!(
        frames[..command].iter().any(|frame| matches!(frame,
            ext_proto::ToHost::Workspace { env, folders } if env.remote && env.workspace_host_id.is_some() && folders.as_slice() == [uri.as_str()]
        )),
        "the SSH scope and folders must precede the queued command"
    );
}

/// #338: the connection to the workspace's machine drops while the extension runs. The instance stays alive and answers
/// its other commands, a call that needs the machine fails as `host unavailable` (not as a bare `other` or a trap), and the
/// same call works again once the connection is back. The same through a real SSH connection and the broker:
/// ext_broker_tests (`a_host_call_while_ssh_is_away_is_host_unavailable_and_works_again_after_the_reconnect`).
#[gpui::test]
fn an_extension_keeps_running_while_the_remote_host_is_away(cx: &mut TestAppContext) {
    if skip() || cfg!(windows) {
        return;
    }
    let cfg = config_dir("remote-away");
    install(&cfg, MANIFEST);
    let (wb, cx) = setup(cx, &cfg);
    let remote = Remote(Arc::new(host::local()), Arc::default());
    let away = remote.1.clone();
    wb.update(cx, |wb, _| wb.set_host_for_test(Arc::new(remote)));

    run(&wb, cx, "Probe: Run");
    assert!(cx.has_pending_prompt(), "the first process on a remote host asks");
    assert!(reply(&wb, cx, "Allow for this session").contains("Exit(Some(0))"), "{}", answer(&wb, cx));

    away.store(true, std::sync::atomic::Ordering::SeqCst);
    let gone = run(&wb, cx, "Probe: Run");
    assert!(gone.contains("host unavailable: "), "the call says the host is away: {gone}");
    assert!(!gone.contains("Exit("), "{gone}");
    assert!(wb.read_with(cx, |wb, _| wb.extension_running_for_test("you.probe")), "the instance is still alive");
    assert_eq!(run(&wb, cx, "Probe: Echo"), "null", "and answers what does not need the machine");

    away.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(run(&wb, cx, "Probe: Run").contains("Exit(Some(0))"), "the same call, once the connection is back");
    assert!(!cx.has_pending_prompt(), "the user was not asked again");
}

#[gpui::test]
fn denying_a_remote_process_refuses_it(cx: &mut TestAppContext) {
    if skip() || cfg!(windows) {
        return;
    }
    let cfg = config_dir("remote-deny");
    install(&cfg, MANIFEST);
    let (wb, cx) = setup(cx, &cfg);
    wb.update(cx, |wb, _| wb.set_host_for_test(Arc::new(Remote(Arc::new(host::local()), Arc::default()))));
    run(&wb, cx, "Probe: Run");
    assert!(cx.has_pending_prompt());
    assert_eq!(reply(&wb, cx, "Deny"), "denied run Why::RevokedByUser");
    let denials = wb.read_with(cx, |wb, _| wb.denials_for_test("you.probe"));
    assert!(denials.iter().any(|d| d.1 == "run" && d.2 == Why::RevokedByUser), "{denials:?}");
}

#[gpui::test]
fn an_exthost_over_its_memory_cap_is_stopped_as_a_crash(cx: &mut TestAppContext) {
    if skip() || !crate::ext_memory::CHECKED_HERE {
        return;
    }
    let cfg = config_dir("memory");
    install(&cfg, MANIFEST);
    let (wb, cx) = setup(cx, &cfg);
    wb.update(cx, |wb, _| wb.set_extension_memory_cap_for_test(ext_manifest::limits::EXTHOST_MEMORY_BYTES, Duration::from_millis(100)));
    for round in 1..=3 {
        // The cap: what the idle exthost holds, plus 32 MB. `hold` keeps 64 MB more, well under the guest's own limit.
        assert_eq!(run(&wb, cx, "Probe: Echo"), "null");
        let pid = wb.read_with(cx, |wb, _| wb.extension_pid_for_test("you.probe")).expect("running");
        let idle = crate::ext_memory::resident_bytes(pid).expect("readable");
        wb.update(cx, |wb, _| wb.set_extension_memory_cap_for_test(idle + (32 << 20), Duration::from_millis(100)));
        // The answer may not arrive: the check can stop it between growing and answering.
        wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Probe: Hold", window, cx));
        let wb2 = wb.clone();
        until(cx, move |cx| wb2.read_with(cx, |wb, _| wb.extension_pid_for_test("you.probe").is_none()), "the exthost to be stopped");
        let notice = wb.read_with(cx, |wb, _| wb.notice_for_test()).map(|n| n.1).unwrap_or_default();
        if round < 3 {
            assert!(notice.contains("you.probe") && notice.contains("MB of memory, over the limit"), "{notice}");
            // The next round's echo must change the answer.
            wb.update(cx, |wb, _| wb.clear_extension_answer_for_test("you.probe"));
        } else {
            // Three crashes within a minute turn it off.
            assert!(notice.contains("crashed three times"), "{notice}");
        }
        let log = wb.read_with(cx, |wb, _| wb.extension_log_for_test("you.probe"));
        assert!(log.iter().any(|l| l.contains("memory:") && l.contains("over the cap")), "{log:?}");
    }
    assert!(wb.read_with(cx, |wb, _| wb.extension_disabled_for_test("you.probe")));
}

#[derive(Default)]
struct RequestCount(std::sync::atomic::AtomicUsize);

impl crate::ext_fetch::Transport for RequestCount {
    fn send(
        &self,
        _hosts: &[String],
        _req: &ext_api::value::HttpRequest,
        _authorization: Option<&str>,
        _sink: &dyn crate::ext_broker::Sink,
        _cancel: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(), ext_api::value::Error> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Err(ext_api::value::Error::Other("unexpected extension request during startup".into()))
    }
}

/// §10: installed, inactive code extensions start no process and send nothing at startup. Every install rewrites the
/// store's index, so the setup grows with the square of the count: the default is a handful, enough to show that the
/// number does not matter (the same few lines run for each); `CODEYARD_QA_EXTENSIONS=100` runs the full case.
#[gpui::test]
fn many_installed_code_extensions_start_nothing(cx: &mut TestAppContext) {
    // Loading the manifests needs no guest execution, including on Windows test runners.
    let _offline = skip().then(crate::ext_runtime::load_without_exthost_for_test);
    let count: usize = std::env::var("CODEYARD_QA_EXTENSIONS").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
    let cfg = config_dir("many");
    let registry = ext_core::testing::TestRegistry::new(&cfg.join("yard"), "inactive-startup", crate::ext_registry::now());
    let fetch = Arc::new(ext_core::testing::DirFetch::new(&registry));
    crate::ext_registry::add_fetch_for_test(fetch.clone());
    std::fs::write(cfg.join("settings.jsonc"), serde_json::json!({ "extensions.registries": [registry.setting()] }).to_string()).unwrap();
    // Making the packages is independent work; installing them (one index file) is not.
    let packages: Vec<Vec<u8>> = std::thread::scope(|scope| {
        let makers: Vec<_> =
            (0..count).map(|i| scope.spawn(move || package(&MANIFEST.replace("id = \"you.probe\"", &format!("id = \"you.probe{i}\""))))).collect();
        makers.into_iter().map(|m| m.join().unwrap()).collect()
    });
    for bytes in &packages {
        install_package(&cfg, bytes);
    }
    let requests = Arc::new(RequestCount::default());
    let (wb, cx) = setup_with_transport(cx, &cfg, Some(requests.clone()));
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    let active = crate::ext::current().active.iter().filter(|e| e.manifest.code.is_some()).count();
    assert_eq!(active, count);
    assert_eq!(fetch.count(), 0, "registry requests: {:?}", fetch.requests.lock().unwrap());
    assert_eq!(requests.0.load(std::sync::atomic::Ordering::Relaxed), 0, "extension HTTP requests");
    assert_eq!(wb.read_with(cx, |wb, _| wb.extension_processes_for_test()), 0);
    // Nothing was compiled either: compiling is the first step of a start.
    assert!(!crate::ext::data_root(&cfg).join("compiled").exists());
}
