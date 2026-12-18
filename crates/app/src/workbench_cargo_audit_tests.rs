//! *Rust: Audit Dependencies* in the workbench. The tool's output is real (`testdata/cargo_audit/`); the end-to-end test runs
//! the installed `cargo audit` against the local advisory database and is skipped where either is missing.

use gpui::{BorrowAppContext, TestAppContext};

use super::*;
use crate::lsp::Diagnostic;
use crate::workbench::rust_glue::cargo::AuditDependencies;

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
