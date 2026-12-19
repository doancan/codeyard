//! *Rust: Audit Dependencies* in the workbench. The tool's output is real (`testdata/cargo_audit/`); the end-to-end test runs
//! the installed `cargo audit` against the local advisory database and is skipped where either is missing.

use gpui::{BorrowAppContext, TestAppContext};

use super::*;
use crate::lsp::Diagnostic;
use crate::workbench::rust_glue::cargo::AuditDependencies;
use crate::workbench::rust_glue::cargo::audit::{Outcome, database_fetched_ms, locate, manifests, marked};

const LOCK: &str = include_str!("../testdata/cargo_audit/Cargo.lock");
const MANIFEST: &str =
    "[package]\nname = \"audit-demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\natty = \"0.2\"\nchrono = \"0.4\"\nsmallvec = \"1\"\n";

fn problem(line: u32, message: &str) -> Diagnostic {
    Diagnostic { start: (line, 0), end: (line, 4), severity: 1, message: message.into(), source: Some("cargo audit".into()), ..Default::default() }
}

fn audit_tool_and_database_present() -> bool {
    let tool = std::process::Command::new("cargo").args(["audit", "--version"]).output().is_ok_and(|o| o.status.success());
    let database = std::env::var_os("HOME").is_some_and(|home| std::path::Path::new(&home).join(".cargo/advisory-db/crates").is_dir());
    tool && database
}

fn messages(f: &mut Fixture<'_>, path: &str) -> Vec<String> {
    f.wb.read_with(f.cx, |wb, _| wb.diagnostics_for(path)).into_iter().map(|d| d.message).collect()
}

/// Offline the tool cannot ask crates.io which versions were yanked (it only complains on stderr, once per crate), so it is told
/// not to try, and the network stays untouched.
#[test]
fn the_tool_runs_offline_and_does_not_check_for_yanked_crates() {
    for flag in ["--no-fetch", "--no-yanked", "--stale", "--json"] {
        assert!(crate::workbench::rust_glue::cargo::audit::AUDIT_ARGS.contains(&flag), "{flag}");
    }
}

#[gpui::test]
fn the_findings_are_their_own_bucket_that_a_task_run_keeps_and_a_new_audit_replaces(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "audit-bucket", MANIFEST, "{}", fake_registry(), false);
    let path = f.path.clone();
    f.wb.update(f.cx, |wb, cx| wb.set_audit_problems(vec![(path.clone(), problem(7, "first"))], cx));
    assert_eq!(messages(&mut f, &path), ["first"]);
    assert!(f.wb.read_with(f.cx, |wb, _| wb.all_problems()).get(&path).is_some_and(|d| d.iter().any(|d| d.message == "first")));
    // A task starting (or finishing) replaces the task problems, not the audit's.
    f.wb.update(f.cx, |wb, cx| wb.set_task_problems(vec![(path.clone(), problem(1, "task"))], cx));
    f.wb.update(f.cx, |wb, cx| wb.set_task_problems(Vec::new(), cx));
    assert_eq!(messages(&mut f, &path), ["first"]);
    f.wb.update(f.cx, |wb, cx| wb.set_audit_problems(vec![(path.clone(), problem(6, "second"))], cx));
    assert_eq!(messages(&mut f, &path), ["second"]);
    f.wb.update(f.cx, |wb, cx| wb.set_audit_problems(Vec::new(), cx));
    assert!(messages(&mut f, &path).is_empty());
}

#[gpui::test]
fn the_squiggles_follow_the_bucket_into_the_open_editor(cx: &mut TestAppContext) {
    let f = fixture(cx, "audit-squiggle", MANIFEST, "{}", fake_registry(), false);
    let path = f.path.clone();
    f.wb.update(f.cx, |wb, cx| wb.set_audit_problems(vec![(path, problem(7, "marked"))], cx));
    assert_eq!(f.ed.read_with(f.cx, |e, _| e.diagnostics().len()), 1);
}

#[gpui::test]
fn closing_the_folder_clears_the_findings(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "audit-close", MANIFEST, "{}", fake_registry(), false);
    let path = f.path.clone();
    f.wb.update(f.cx, |wb, cx| wb.set_audit_problems(vec![(path.clone(), problem(7, "marked"))], cx));
    f.wb.update(f.cx, |wb, cx| wb.close_folder(cx));
    assert!(messages(&mut f, &path).is_empty());
}

fn project(name: &str, lock: Option<&str>) -> std::path::PathBuf {
    let dir = crate::qa_integration_tests::qa_dir(name);
    std::fs::write(dir.join("Cargo.toml"), MANIFEST).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "").unwrap();
    if let Some(lock) = lock {
        std::fs::write(dir.join("Cargo.lock"), lock).unwrap();
    }
    dir
}

fn open_project<'a>(cx: &'a mut TestAppContext, dir: &std::path::Path, trust: bool) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let config = crate::qa_integration_tests::qa_dir("audit-config");
    std::fs::write(config.join("settings.jsonc"), format!(r#"{{ "security.workspaceTrust.enabled": {trust} }}"#)).unwrap();
    let (wb, cx) = setup_with_config(cx, &config);
    cx.update(|_, cx| cx.update_global::<crate::settings::Settings, _>(|s, _| s.workspace_trust = trust));
    crate::qa_workbench_tests::open(&wb, dir, cx);
    (wb, cx)
}

/// In a folder that is not trusted the command asks first, and nothing runs and nothing is marked before the answer.
#[gpui::test]
fn an_untrusted_folder_is_asked_before_anything_runs(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = project("audit-untrusted", Some(LOCK));
    let (wb, cx) = open_project(cx, &dir, true);
    wb.update_in(cx, |wb, window, cx| wb.cargo_audit_dependencies(&AuditDependencies, window, cx));
    wait_ticking(cx, "the trust question", |cx| cx.has_pending_prompt());
    assert!(wb.read_with(cx, |wb, _| wb.jobs.audit.is_empty()));
    crate::question::cancel_keeps_focus(&wb, cx, "Cancel");
    cx.run_until_parked();
    assert!(wb.read_with(cx, |wb, _| wb.jobs.audit.is_empty()));
}

#[gpui::test]
fn without_a_lock_file_it_says_so_and_does_not_make_one(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let dir = project("audit-no-lock", None);
    let (wb, cx) = open_project(cx, &dir, false);
    wb.update_in(cx, |wb, window, cx| wb.cargo_audit_dependencies(&AuditDependencies, window, cx));
    wait_ticking(cx, "the notice", |cx| notice(&wb, cx) == "No Cargo.lock: run a build first");
    assert!(!dir.join("Cargo.lock").exists(), "the tool must not be allowed to generate a lock file");
}

/// The captured lock file pins vulnerable versions: the audit marks the dependency lines and a second run replaces the marks.
#[gpui::test]
fn the_installed_tool_marks_the_manifest_lines_and_a_rerun_replaces_them(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    if !audit_tool_and_database_present() {
        return;
    }
    let dir = project("audit-run", Some(LOCK));
    let (wb, cx) = open_project(cx, &dir, false);
    let manifest = crate::ui::local_path(&dir.join("Cargo.toml"));
    wb.update_in(cx, |wb, window, cx| wb.cargo_audit_dependencies(&AuditDependencies, window, cx));
    wait_ticking(cx, "the findings", |cx| wb.read_with(cx, |wb, _| !wb.jobs.audit.is_empty()));
    let found = wb.read_with(cx, |wb, _| wb.jobs.audit.clone());
    assert!(found.iter().all(|(p, _)| *p == manifest), "{found:?}");
    let smallvec: Vec<_> = found.iter().filter(|(_, d)| d.code.as_deref() == Some("RUSTSEC-2021-0003")).collect();
    assert_eq!((smallvec.len(), smallvec[0].1.start.0, smallvec[0].1.severity), (1, 8, 1));
    let time: Vec<_> = found.iter().filter(|(_, d)| d.code.as_deref() == Some("RUSTSEC-2020-0071")).collect();
    assert_eq!(time[0].1.start.0, 7);
    assert!(time[0].1.message.contains("via chrono → time"), "{}", time[0].1.message);
    // A fixed lock file: the second run finds nothing and the marks go.
    std::fs::write(dir.join("Cargo.lock"), "version = 3\n\n[[package]]\nname = \"audit-demo\"\nversion = \"0.1.0\"\n").unwrap();
    wb.update_in(cx, |wb, window, cx| wb.cargo_audit_dependencies(&AuditDependencies, window, cx));
    wait_ticking(cx, "the marks gone", |cx| wb.read_with(cx, |wb, _| wb.jobs.audit.is_empty()));
}

fn unplaced_findings(count: usize) -> Vec<crate::cargo_project::audit::Finding> {
    use crate::cargo_project::audit::{Finding, FindingKind};
    (0..count)
        .map(|n| Finding {
            id: Some(format!("RUSTSEC-2021-000{n}")),
            title: "Buffer overflow".into(),
            package: "smallvec".into(),
            version: "1.6.0".into(),
            kind: FindingKind::Vulnerability,
            patched: vec![">=1.6.1".into()],
        })
        .collect()
}

/// One advisory marked on three manifests is one finding, and one that cannot be marked on a manifest still reaches Problems.
#[test]
fn the_notice_counts_advisories_not_marked_lines() {
    use crate::cargo_project::audit::ManifestFile;
    let manifest = |name: &str| ManifestFile { path: format!("/w/{name}/Cargo.toml"), text: MANIFEST.replace("audit-demo", name) };
    let manifests = [manifest("a"), manifest("b"), manifest("c")];
    let member = |name: &str| format!("[[package]]\nname = \"{name}\"\nversion = \"0.1.0\"\ndependencies = [\n \"smallvec\",\n]\n\n");
    let smallvec = "[[package]]\nname = \"smallvec\"\nversion = \"1.6.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
    let lock = format!("version = 3\n\n{}{}{}{smallvec}", member("a"), member("b"), member("c"));
    let Outcome::Marked { problems, advisories, .. } = marked(&unplaced_findings(1), "/w/Cargo.lock", &lock, &manifests, None) else { panic!("marked") };
    assert_eq!((advisories, problems.len()), (1, 3), "one advisory, marked in each of the three manifests");
    assert!(problems.iter().all(|(path, _)| path.ends_with("/Cargo.toml")), "{problems:?}");
    let Outcome::Marked { problems, advisories, .. } = marked(&unplaced_findings(2), "/w/Cargo.lock", LOCK, &[], None) else { panic!("marked") };
    assert_eq!((advisories, problems.len()), (2, 2), "no manifest to read: the lock file carries them");
    assert!(problems.iter().all(|(path, _)| path == "/w/Cargo.lock"));
}

#[gpui::test]
fn an_unreadable_manifest_still_tells_the_user_what_was_found(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let f = fixture(cx, "audit-count", MANIFEST, "{}", fake_registry(), false);
    let outcome = marked(&unplaced_findings(2), "/w/Cargo.lock", LOCK, &[], None);
    f.wb.update(f.cx, |wb, cx| wb.finish_cargo_audit(outcome, cx));
    assert_eq!(notice(&f.wb, f.cx), "2 audit findings in Problems");
    assert_eq!(f.wb.read_with(f.cx, |wb, _| wb.jobs.audit.len()), 2);
}

/// The folder opened is a member, or the workspace is in a subfolder: the lock file and the manifests are the workspace's.
#[test]
fn the_workspace_root_is_found_from_a_member_folder_and_from_a_parent_of_the_workspace() {
    let dir = crate::qa_integration_tests::qa_dir("audit-workspace");
    let ws = dir.join("rust");
    for member in ["a", "b"] {
        std::fs::create_dir_all(ws.join(member).join("src")).unwrap();
        std::fs::write(ws.join(member).join("Cargo.toml"), format!("[package]\nname = \"{member}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")).unwrap();
        std::fs::write(ws.join(member).join("src/lib.rs"), "").unwrap();
    }
    std::fs::write(ws.join("Cargo.toml"), "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n").unwrap();
    let host = host::local();
    let expected = crate::ui::local_path(&std::fs::canonicalize(&ws).unwrap());
    let (found, metadata) = locate(&host, &crate::ui::local_path(&ws.join("a")), &Default::default());
    assert_eq!(std::fs::canonicalize(&found).unwrap(), std::fs::canonicalize(&expected).unwrap());
    let paths: Vec<String> = manifests(&host, &found, metadata.as_deref()).into_iter().map(|m| m.path).collect();
    assert_eq!(paths.len(), 3, "{paths:?}");
    // A folder that is no Cargo project stands for itself.
    let plain = crate::ui::local_path(&dir);
    assert_eq!(locate(&host, &plain, &Default::default()), (plain, None));
}

/// With `--stale` an old database still answers "no vulnerabilities": the notice says how old it is.
#[gpui::test]
fn an_old_database_is_named_in_the_notice(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let f = fixture(cx, "audit-old-db", MANIFEST, "{}", fake_registry(), false);
    f.wb.update(f.cx, |wb, cx| wb.finish_cargo_audit(marked(&[], "/w/Cargo.lock", LOCK, &[], Some(45)), cx));
    assert_eq!(notice(&f.wb, f.cx), "No known vulnerabilities or warnings in Cargo.lock. The advisory database is 45 days old: run `cargo audit update-db`");
    f.wb.update(f.cx, |wb, cx| wb.finish_cargo_audit(marked(&unplaced_findings(1), "/w/Cargo.lock", LOCK, &[], None), cx));
    assert_eq!(notice(&f.wb, f.cx), "1 audit finding in Problems");
}

/// The age comes from the checkout's `FETCH_HEAD` on the host; a folder without one says nothing about the age.
#[test]
fn the_database_age_is_the_time_of_its_last_fetch() {
    let dir = crate::qa_integration_tests::qa_dir("audit-db-age");
    let database = crate::ui::local_path(&dir);
    let host = host::local();
    assert_eq!(database_fetched_ms(&host, &database), None);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    let fetch_head = std::fs::File::create(dir.join(".git/FETCH_HEAD")).unwrap();
    let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    fetch_head.set_modified(long_ago).unwrap();
    assert_eq!(database_fetched_ms(&host, &database), Some(1_700_000_000_000));
}

/// The marks stand on the manifest they are on and on the lock file they were read from: when one changes on disk they are
/// out of date and go (a rerun marks again); an unrelated file changing leaves them alone.
#[gpui::test]
fn marks_go_when_their_manifest_or_the_lock_file_changes_on_disk(cx: &mut TestAppContext) {
    let mut f = fixture(cx, "audit-stale", MANIFEST, "{}", fake_registry(), false);
    let (path, other, lock) = (f.path.clone(), "/w/other/Cargo.toml".to_string(), "/w/Cargo.lock".to_string());
    let outcome = Outcome::Marked {
        problems: vec![(path.clone(), problem(7, "first")), (other.clone(), problem(5, "second"))],
        lock_path: lock.clone(),
        advisories: 2,
        stale_database_days: None,
    };
    f.wb.update(f.cx, |wb, cx| wb.finish_cargo_audit(outcome, cx));
    let watched: Vec<String> = f.wb.read_with(f.cx, |wb, _| wb.audit_watch_paths().cloned().collect());
    assert!(watched.contains(&lock) && watched.contains(&path) && watched.contains(&other), "{watched:?}");
    let changed = |f: &mut Fixture<'_>, paths: &[&str]| {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        f.wb.update(f.cx, |wb, cx| wb.audit_inputs_changed(&paths, cx));
    };
    changed(&mut f, &["/w/README.md", "/w/other/Cargo.lock"]);
    assert_eq!(f.wb.read_with(f.cx, |wb, _| wb.jobs.audit.len()), 2);
    changed(&mut f, &[&path]);
    assert_eq!(f.wb.read_with(f.cx, |wb, _| wb.jobs.audit.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>()), std::slice::from_ref(&other));
    assert!(f.ed.read_with(f.cx, |e, _| e.diagnostics().is_empty()), "the editor of the changed manifest lost its squiggle");
    changed(&mut f, &[&lock]);
    assert!(f.wb.read_with(f.cx, |wb, _| wb.jobs.audit.is_empty()));
    assert_eq!(f.wb.read_with(f.cx, |wb, _| wb.audit_watch_paths().count()), 0, "nothing marked, nothing to watch");
}
