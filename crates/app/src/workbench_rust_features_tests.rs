//! *Rust: Select Features…* end to end: the real `cargo metadata` of a project, the picker, the settings file and the
//! status bar.

use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::json;

use super::super::*;
use super::tests::{Fixture, fixture};
use crate::qa_integration_tests::{qa_dir, wait_ticking};
use crate::rust_toolchain::features::RowKind;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const MANIFEST: &str = "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\ndefault = [\"cli\"]\ncli = []\ntls = [\"cli\"]\n";

/// The picker lists the default set and the package's features, Tab checks one, Enter writes `rust.features` (and keeps the
/// default set on), and the status bar then says how many features are on.
#[gpui::test]
fn the_feature_picker_writes_the_checked_features(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = fixture(cx, "features", json!({}), json!({})) else { return };
    if std::process::Command::new("cargo").arg("--version").output().is_err() {
        return;
    }
    std::fs::write(f.root.join("Cargo.toml"), MANIFEST).unwrap();

    f.run("Rust: Select Features…");
    let wb = f.wb.clone();
    wait_ticking(f.cx, "the list", |cx| wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).is_some());
    assert_eq!(f.wb.read_with(f.cx, |wb, cx| wb.overlay_labels(cx)).unwrap(), ["Default features", "cli", "tls"]);
    assert_eq!(f.wb.read_with(f.cx, |wb, cx| wb.overlay_details(cx)).unwrap(), ["enables: cli", "", "enables: cli"]);
    f.cx.simulate_keystrokes("down down tab enter");
    f.cx.run_until_parked();

    let build = f.cx.update(|_, cx| cx.global::<crate::settings::Settings>().rust_build.clone());
    assert_eq!((build.features, build.no_default_features), (vec!["tls".to_string()], false));
    let written = std::fs::read_to_string(f.root.parent().unwrap().join("config/settings.jsonc")).unwrap();
    assert!(written.contains("rust.features"), "{written}");
    assert!(!written.contains("rust-analyzer.cargo.features"), "no analyzer setup was applied, so none appears: {written}");

    // rust-analyzer follows the choice on its own: the notice has nothing to add or offer.
    let notice = f.wb.read_with(f.cx, |wb, _| wb.notice_text()).unwrap_or_default();
    assert_eq!(notice, "Cargo features: 1 feature");

    // Once features are on, the status bar says how many.
    let label = f.cx.update(|_, cx| {
        let chosen = super::features::current_selection(cx);
        crate::rust_toolchain::features::status_label(&chosen.features, chosen.no_default_features)
    });
    assert_eq!(label.as_deref(), Some("1 feature"));
}

/// A project without a manifest says so instead of showing an empty list.
#[gpui::test]
fn a_folder_that_is_not_a_cargo_project_gets_a_notice(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = fixture(cx, "features-none", json!({}), json!({})) else { return };
    if std::process::Command::new("cargo").arg("--version").output().is_err() {
        return;
    }
    std::fs::remove_file(f.root.join("Cargo.toml")).unwrap();
    f.run("Rust: Select Features…");
    let wb = f.wb.clone();
    wait_ticking(f.cx, "the failure", |cx| crate::qa_integration_tests::notice(&wb, cx).starts_with("Could not read the Cargo features"));
    assert!(f.wb.read_with(f.cx, |wb, cx| wb.overlay_labels(cx)).is_none());
}

/// In a workspace of several packages the features are those of the package the active file belongs to; a file of none of
/// them asks for one.
#[gpui::test]
fn the_features_are_those_of_the_active_files_package(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = fixture(cx, "features-members", json!({}), json!({})) else { return };
    if std::process::Command::new("cargo").arg("--version").output().is_err() {
        return;
    }
    let package = |name: &str, features: &str| format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\n{features}");
    std::fs::write(f.root.join("Cargo.toml"), "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n").unwrap();
    for (name, features) in [("a", "alpha = []\n"), ("b", "beta = []\ngamma = [\"beta\"]\n")] {
        std::fs::create_dir_all(f.root.join(name).join("src")).unwrap();
        std::fs::write(f.root.join(name).join("Cargo.toml"), package(name, features)).unwrap();
        std::fs::write(f.root.join(name).join("src/lib.rs"), "").unwrap();
    }
    // The file the fixture opened belongs to no member.
    f.run("Rust: Select Features…");
    f.wait_notice("Could not read the Cargo features: Open a file of the Cargo package first: this workspace has several");

    let second = crate::ui::local_path(&f.root.join("b/src/lib.rs"));
    f.wb.update_in(f.cx, |wb, window, cx| wb.open_file_in_root(second.clone(), window, cx));
    let wb = f.wb.clone();
    wait_ticking(f.cx, "b/src/lib.rs", |cx| wb.read_with(cx, |wb, cx| wb.active_path(cx)).as_deref() == Some(second.as_str()));
    f.run("Rust: Select Features…");
    wait_ticking(f.cx, "the list", |cx| wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).is_some());
    assert_eq!(f.wb.read_with(f.cx, |wb, cx| wb.overlay_labels(cx)).unwrap(), ["Default features", "beta", "gamma"]);
}

/// A workbench that asks before it trusts a folder, with a project of one dependency.
fn untrusted<'a>(cx: &'a mut TestAppContext, name: &str) -> (Entity<Workbench>, &'a mut VisualTestContext, std::path::PathBuf) {
    let config = qa_dir(&format!("{name}-config"));
    std::fs::write(config.join("settings.jsonc"), r#"{ "security.workspaceTrust.enabled": true }"#).unwrap();
    cx.update(|cx| {
        crate::bind_keys(cx);
        cx.set_global(ActiveTheme(theme::DARK));
        cx.set_global(Settings { workspace_trust: true, ..Settings::default() });
    });
    let (wb, cx) = cx.add_window_view(move |window, cx| Workbench::with_state(state::State::in_memory().ok(), Some(config), window, cx));
    wb.update_in(cx, |wb, window, cx| window.focus(&wb.focus_handle(cx)));
    let dir = qa_dir(&format!("{name}-project"));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"t\"\nversion = \"0.1.0\"\n\n[dependencies]\nlocal = { path = \"local\" }\n").unwrap();
    std::fs::write(dir.join("src/lib.rs"), "").unwrap();
    crate::qa_workbench_tests::open(&wb, &dir, cx);
    let manifest = crate::ui::local_path(&dir.join("Cargo.toml"));
    wb.update_in(cx, |wb, window, cx| wb.open_file_in_root(manifest.clone(), window, cx));
    wait_ticking(cx, "Cargo.toml", |cx| wb.read_with(cx, |wb, cx| wb.active_path(cx)).as_deref() == Some(manifest.as_str()));
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    ed.update(cx, |e, cx| e.set_cursor_line_col_for_test(5, 1, cx));
    (wb, cx, dir)
}

/// Cargo reads the folder's configuration and may fetch its toolchain, so none of the new Cargo commands starts it before the
/// folder is trusted: each asks first, and nothing opens or says it is working.
#[gpui::test]
fn the_cargo_commands_ask_before_they_run_in_a_folder_that_is_not_trusted(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let (wb, cx, _dir) = untrusted(cx, "rust-tools-untrusted");
    for command in ["Rust: Select Features…", "Cargo: Show Duplicate Dependencies", "Cargo: Show Why a Dependency Is Here", "Rust: Audit Dependencies"] {
        wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
        wait_ticking(cx, command, |cx| cx.has_pending_prompt());
        assert!(wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).is_none(), "{command}");
        crate::question::cancel_keeps_focus(&wb, cx, "Cancel");
        cx.run_until_parked();
        let said = crate::qa_integration_tests::notice(&wb, cx);
        assert!(!said.contains("Reading the Cargo features") && !said.contains("Asking Cargo") && !said.contains("Auditing"), "{command}: {said}");
    }
}

/// A `Cargo.toml` that changes on disk (a checkout, another program) makes the known packages out of date: they are read again,
/// once, after the changes settled; other files do not.
#[gpui::test]
fn the_packages_are_read_again_when_a_manifest_changes_on_disk(cx: &mut TestAppContext) {
    let Some(mut f) = fixture(cx, "members-watch", json!({}), json!({})) else { return };
    if std::process::Command::new("cargo").arg("--version").output().is_err() {
        return;
    }
    let root = crate::ui::local_path(&f.root);
    let manifest = crate::ui::local_path(&f.root.join("Cargo.toml"));
    let known = |f: &mut Fixture<'_>| f.wb.read_with(f.cx, |wb, _| wb.rust_members(&root).map(|members| members.len()));
    let before: std::sync::Arc<[crate::cargo_project::PackageFeatures]> = std::sync::Arc::new([]);
    f.wb.update(f.cx, |wb, cx| wb.rust_members_read(&root, before.clone(), cx));
    assert_eq!(known(&mut f), Some(0));
    std::fs::write(f.root.join("Cargo.toml"), "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n").unwrap();
    for name in ["a", "b"] {
        std::fs::create_dir_all(f.root.join(name).join("src")).unwrap();
        std::fs::write(f.root.join(name).join("Cargo.toml"), format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")).unwrap();
        std::fs::write(f.root.join(name).join("src/lib.rs"), "").unwrap();
    }
    let changes = |path: &str| vec![(path.to_string(), proto::ChangeKind::Modified)];
    // A file that is no manifest changed: nothing is read.
    f.wb.update(f.cx, |wb, cx| wb.on_fs_changes(changes(&format!("{root}/README.md")), cx));
    f.cx.executor().advance_clock(std::time::Duration::from_secs(2));
    f.cx.run_until_parked();
    assert_eq!(known(&mut f), Some(0));
    // Two changes in a burst: the workspace is read, and by then it has both members.
    f.wb.update(f.cx, |wb, cx| wb.on_fs_changes(changes(&manifest), cx));
    f.wb.update(f.cx, |wb, cx| wb.on_fs_changes(changes(&format!("{root}/a/Cargo.toml")), cx));
    let wb = f.wb.clone();
    wait_ticking(f.cx, "the packages read again", |cx| wb.read_with(cx, |wb, _| wb.rust_members(&root).is_some_and(|members| members.len() == 2)));
    let watched = f.wb.read_with(f.cx, |wb, _| [wb.rust_root_paths(), wb.rust_member_paths(10)].concat());
    assert!(
        watched.contains(&manifest) && watched.contains(&format!("{root}/Cargo.lock")) && watched.iter().any(|p| p.ends_with("/b/Cargo.toml")),
        "{watched:?}"
    );
}

fn member(root: &str, index: usize) -> crate::cargo_project::PackageFeatures {
    crate::cargo_project::PackageFeatures {
        name: format!("m{index}"),
        manifest: format!("{root}/m{index}/Cargo.toml"),
        default: Vec::new(),
        features: Vec::new(),
    }
}

/// No folder's manifests can take a watch from an open file: the whole set stays within the watcher's cap, and the file that
/// sorts after every manifest is still in it.
#[gpui::test]
fn the_member_manifests_never_push_an_open_file_out_of_the_watch_set(cx: &mut TestAppContext) {
    let Some(f) = fixture(cx, "members-budget", json!({}), json!({})) else { return };
    f.wb.update(f.cx, |wb, _| {
        for folder in 0..12 {
            let root = format!("/aaa/folder{folder}");
            let members: Vec<_> = (0..200).map(|index| member(&root, index)).collect();
            wb.lsp.rust.members.insert(root, members.into());
        }
    });
    f.wb.update(f.cx, |wb, cx| wb.sync_watches(cx));
    let watched = f.wb.read_with(f.cx, |wb, _| wb.watched.clone());
    assert!(watched.len() <= agent::watch::MAX_PATHS, "{} paths", watched.len());
    assert!(watched.contains(&f.file), "the open file is watched");
    assert!(watched.iter().any(|path| path.ends_with("/folder11/m0/Cargo.toml")), "the last folder is not starved");
}

/// The budget is shared out round-robin: small workspaces keep all their members however large another one is.
#[test]
fn a_budget_is_shared_between_the_lists_in_turn() {
    let list = |prefix: &str, count: usize| (0..count).map(|index| format!("{prefix}{index}")).collect::<Vec<_>>();
    let (big, a, b) = (list("big", 1000), list("a", 5), list("b", 5));
    let lists = [big.as_slice(), a.as_slice(), b.as_slice()];
    let kept = super::members::share_budget(&lists, 100);
    assert_eq!(kept.len(), 100);
    assert_eq!(kept.iter().filter(|path| !path.starts_with("big")).count(), 10);
    assert_eq!(kept.iter().filter(|path| path.starts_with("big")).count(), 90);
    assert!(super::members::share_budget(&lists, 0).is_empty());
    assert_eq!(super::members::share_budget(&lists, 5000).len(), 1010);
}

/// A burst of manifest changes restarts the settle timer: the workspace is not read while changes keep coming, and once after
/// they stop. Time is driven by the test, and no Cargo is needed.
#[gpui::test]
fn a_burst_of_manifest_changes_is_read_once_after_it_settles(cx: &mut TestAppContext) {
    let Some(mut f) = fixture(cx, "members-settle", json!({}), json!({})) else { return };
    let root = crate::ui::local_path(&f.root);
    let manifest = crate::ui::local_path(&f.root.join("Cargo.toml"));
    let none: std::sync::Arc<[crate::cargo_project::PackageFeatures]> = std::sync::Arc::new([]);
    f.wb.update(f.cx, |wb, cx| wb.rust_members_read(&root, none.clone(), cx));
    let reads = || super::members::READ_ROOTS.lock().unwrap().iter().filter(|read| **read == root).count();
    let change = |f: &mut Fixture<'_>| f.wb.update(f.cx, |wb, cx| wb.on_fs_changes(vec![(manifest.clone(), proto::ChangeKind::Modified)], cx));
    let pass = |f: &mut Fixture<'_>, millis| {
        f.cx.executor().advance_clock(std::time::Duration::from_millis(millis));
        f.cx.run_until_parked();
    };
    change(&mut f);
    pass(&mut f, 400);
    change(&mut f);
    pass(&mut f, 400);
    assert_eq!(reads(), 0, "the second change restarted the timer");
    pass(&mut f, 200);
    assert_eq!(reads(), 1, "the burst is read once, after it settled");
}

/// The local host as a Windows machine: `cargo metadata` names the manifests with backslashes, as Cargo does there.
struct WindowsCargo {
    inner: Arc<dyn host::Host>,
    info: proto::HostInfo,
    metadata: String,
}

impl host::Host for WindowsCargo {
    fn info(&self) -> &proto::HostInfo {
        &self.info
    }
    fn label(&self) -> String {
        "Windows fixture".into()
    }
    fn is_remote(&self) -> bool {
        true
    }
    fn call(&self, request: proto::Request) -> host::Result<proto::Response> {
        if let proto::Request::Exec { program, args, .. } = &request
            && program == "cargo"
            && args.first().is_some_and(|a| a == "metadata")
        {
            return Ok(proto::Response::Exited { code: Some(0), stdout: self.metadata.clone().into_bytes(), stderr: Vec::new() });
        }
        self.inner.call(request)
    }
    fn search(&self, q: proto::SearchQuery) -> host::Result<host::SearchStream> {
        self.inner.search(q)
    }
    fn hash_tree(&self, r: &str, i: Vec<String>, g: bool, l: u32, o: Option<Vec<String>>) -> host::Result<host::HashStream> {
        self.inner.hash_tree(r, i, g, l, o)
    }
    fn cancel(&self, id: u32) {
        self.inner.cancel(id)
    }
    fn pty_spawn(&self, c: u16, r: u16, d: Option<String>, s: Option<String>) -> host::Result<host::Pty> {
        self.inner.pty_spawn(c, r, d, s)
    }
    fn pty_input(&self, id: u32, data: Vec<u8>) {
        self.inner.pty_input(id, data)
    }
    fn pty_resize(&self, id: u32, c: u16, r: u16) {
        self.inner.pty_resize(id, c, r)
    }
    fn pty_kill(&self, id: u32) {
        self.inner.pty_kill(id)
    }
    fn watch(&self, roots: Vec<String>) {
        self.inner.watch(roots)
    }
    fn fs_events(&self) -> std::sync::mpsc::Receiver<host::FsChanges> {
        self.inner.fs_events()
    }
    fn status_events(&self) -> std::sync::mpsc::Receiver<host::ConnStatus> {
        self.inner.status_events()
    }
    fn proc_spawn(&self, p: &str, a: Vec<String>, c: Option<String>) -> host::Result<host::Proc> {
        self.inner.proc_spawn(p, a, c)
    }
    fn proc_input(&self, id: u32, data: Vec<u8>) {
        self.inner.proc_input(id, data)
    }
    fn proc_kill(&self, id: u32) {
        self.inner.proc_kill(id)
    }
}

/// On a Windows host Cargo names the members' manifests with backslashes; the active file's package is still found.
#[test]
fn on_a_windows_host_the_active_files_package_is_found_from_cargos_backslashed_paths() {
    let root_dir = qa_dir("features-windows-paths");
    let root = crate::ui::local_path(&root_dir);
    for name in ["a", "b"] {
        std::fs::create_dir_all(root_dir.join(name).join("src")).unwrap();
        std::fs::write(root_dir.join(name).join("Cargo.toml"), format!("[package]\nname = \"{name}\"\n")).unwrap();
        std::fs::write(root_dir.join(name).join("src/lib.rs"), "").unwrap();
    }
    let backslashed = |member: &str| format!("{}\\{member}\\Cargo.toml", root.replace('/', "\\"));
    let package = |name: &str, feature: &str| json!({"id": name, "name": name, "manifest_path": backslashed(name), "features": {feature: []}});
    let metadata = json!({"workspace_members": ["a", "b"], "packages": [package("a", "alpha"), package("b", "beta")]}).to_string();
    let inner: Arc<dyn host::Host> = Arc::new(host::local());
    let mut info = inner.info().clone();
    info.os = "windows".into();
    let host = WindowsCargo { inner, info, metadata };

    let file = crate::ui::join(&root, "b/src/lib.rs");
    let (rows, _) = super::features::list_features(&host, &root, Some(&file), &Default::default(), &AtomicBool::new(false)).unwrap();
    let features: Vec<_> = rows
        .iter()
        .filter_map(|r| match &r.kind {
            RowKind::Feature(name) => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(features, ["beta"]);
}
