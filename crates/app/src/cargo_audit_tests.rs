//! The report, the lock file and the missing-tool outputs in `testdata/cargo_audit/` are real `cargo audit` 0.23.0 output; see
//! `testdata/README.md`. Manifests are written by hand.

use super::*;

const VULNERABLE: &str = include_str!("../testdata/cargo_audit/vulnerable.json");
const EMPTY: &str = include_str!("../testdata/cargo_audit/empty.json");
const LOCK: &str = include_str!("../testdata/cargo_audit/Cargo.lock");
const NOT_INSTALLED: &str = include_str!("../testdata/cargo_audit/not-installed.txt");
const NO_DATABASE: &str = include_str!("../testdata/cargo_audit/no-database.txt");

const MANIFEST: &str = "[package]\nname = \"audit-demo\"\nversion = \"0.1.0\"\n\n[dependencies]\natty = \"0.2\"\nchrono = \"0.4\"\nsmallvec = \"1\"\n";

fn findings() -> Vec<Finding> {
    interpret(VULNERABLE, "").expect("the captured report parses")
}

fn finding(package: &str) -> Finding {
    findings().into_iter().find(|f| f.package == package && f.kind == FindingKind::Vulnerability).expect("a vulnerability of that crate")
}

fn manifest(path: &str, text: &str) -> ManifestFile {
    ManifestFile { path: path.into(), text: text.into() }
}

fn placed(findings: &[Finding], lock: &str, manifests: &[ManifestFile]) -> Vec<(String, Diagnostic)> {
    place(findings, "/p/Cargo.lock", lock, manifests)
}

#[test]
fn the_report_lists_vulnerabilities_and_warnings_with_their_ids() {
    let mut found: Vec<(String, FindingKind, String)> = findings().into_iter().map(|f| (f.id.expect("every advisory has an id"), f.kind, f.package)).collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        found,
        vec![
            ("RUSTSEC-2020-0071".into(), FindingKind::Vulnerability, "time".into()),
            ("RUSTSEC-2020-0159".into(), FindingKind::Vulnerability, "chrono".into()),
            ("RUSTSEC-2021-0003".into(), FindingKind::Vulnerability, "smallvec".into()),
            ("RUSTSEC-2021-0145".into(), FindingKind::Unsound, "atty".into()),
            ("RUSTSEC-2024-0375".into(), FindingKind::Unmaintained, "atty".into()),
            ("RUSTSEC-2026-0543".into(), FindingKind::Unmaintained, "chrono".into()),
        ]
    );
}

#[test]
fn a_finding_carries_the_version_and_the_fixed_versions() {
    let f = finding("smallvec");
    assert_eq!((f.version.as_str(), f.title.as_str()), ("1.6.0", "Buffer overflow in SmallVec::insert_many"));
    assert_eq!(f.patched, [">=0.6.14, <1.0.0", ">=1.6.1"]);
}

#[test]
fn a_clean_report_has_no_findings() {
    assert_eq!(interpret(EMPTY, ""), Ok(Vec::new()));
}

#[test]
fn a_report_without_the_optional_sections_still_reads() {
    assert_eq!(interpret(r#"{"vulnerabilities":{"found":false,"count":0,"list":[]}}"#, ""), Ok(Vec::new()));
    assert_eq!(interpret("{}", ""), Ok(Vec::new()));
}

#[test]
fn a_warning_kind_the_tool_adds_later_is_a_warning() {
    let report = r#"{"vulnerabilities":{"list":[]},"warnings":{
        "future":[{"kind":"future","package":{"name":"x","version":"2.0.0"},"advisory":{"id":"RUSTSEC-2030-0001","title":"New"}}]}}"#;
    let found = interpret(report, "").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].kind, found[0].id.as_deref()), (FindingKind::Other, Some("RUSTSEC-2030-0001")));
}

#[test]
fn malformed_json_is_a_failure_that_says_what_came_back() {
    assert!(matches!(interpret("{not json", ""), Err(AuditError::Failed(why)) if !why.is_empty()));
    assert!(matches!(interpret("", "error: boom\nmore"), Err(AuditError::Failed(why)) if why == "error: boom"));
}

#[test]
fn a_missing_subcommand_means_cargo_audit_is_not_installed() {
    assert_eq!(interpret("", NOT_INSTALLED), Err(AuditError::NotInstalled));
}

#[test]
fn a_missing_advisory_database_is_told_apart() {
    assert_eq!(interpret("", NO_DATABASE), Err(AuditError::NoDatabase));
}

fn diagnostics(placed: &[(String, Diagnostic)], path: &str) -> Vec<Diagnostic> {
    placed.iter().filter(|(p, _)| p == path).map(|(_, d)| d.clone()).collect()
}

#[test]
fn a_direct_dependency_is_marked_on_its_own_line_as_an_error() {
    let out = placed(&[finding("smallvec")], LOCK, &[manifest("/p/Cargo.toml", MANIFEST)]);
    assert_eq!(out.len(), 1);
    let (path, d) = &out[0];
    assert_eq!(path, "/p/Cargo.toml");
    assert_eq!((d.start.0, d.severity, d.code.as_deref()), (7, 1, Some("RUSTSEC-2021-0003")));
    assert!(d.message.contains("Buffer overflow in SmallVec::insert_many"), "{}", d.message);
    assert!(d.message.contains("smallvec 1.6.0") && d.message.contains(">=1.6.1"), "{}", d.message);
    assert!(!d.message.contains("via"), "{}", d.message);
}

#[test]
fn warnings_are_warnings() {
    let atty = findings().into_iter().filter(|f| f.package == "atty").collect::<Vec<_>>();
    let out = placed(&atty, LOCK, &[manifest("/p/Cargo.toml", MANIFEST)]);
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|(_, d)| d.severity == 2 && d.start.0 == 5));
}

#[test]
fn a_transitive_vulnerability_is_marked_where_the_chain_starts_with_the_chain() {
    let out = placed(&[finding("time")], LOCK, &[manifest("/p/Cargo.toml", MANIFEST)]);
    assert_eq!(out.len(), 1);
    let d = &out[0].1;
    assert_eq!((d.start.0, d.severity), (6, 1));
    assert!(d.message.contains("via chrono → time"), "{}", d.message);
}

#[test]
fn every_direct_dependency_that_pulls_the_crate_in_is_marked() {
    let lock = LOCK.replace(
        "[[package]]\nname = \"smallvec\"",
        "[[package]]\nname = \"other\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\ndependencies = [\n \"time\",\n]\n\n[[package]]\nname = \"smallvec\"",
    );
    let lock = lock.replace(" \"smallvec\",\n]", " \"other\",\n \"smallvec\",\n]");
    let text = format!("{MANIFEST}other = \"1\"\n");
    let out = placed(&[finding("time")], &lock, &[manifest("/p/Cargo.toml", &text)]);
    let mut lines: Vec<u32> = out.iter().map(|(_, d)| d.start.0).collect();
    lines.sort();
    assert_eq!(lines, [6, 8]);
}

#[test]
fn a_workspace_table_and_each_member_that_names_the_crate_are_marked() {
    let root = "[workspace]\nmembers = [\"a\", \"b\"]\n\n[workspace.dependencies]\nsmallvec = \"1\"\n";
    let a = "[package]\nname = \"a\"\nversion = \"0.1.0\"\n\n[dependencies]\nsmallvec.workspace = true\n";
    let b = "[package]\nname = \"b\"\nversion = \"0.1.0\"\n\n[dev-dependencies]\nsmallvec = \"1\"\n";
    let lock = "version = 3\n\n[[package]]\nname = \"a\"\nversion = \"0.1.0\"\ndependencies = [\n \"smallvec\",\n]\n\n[[package]]\nname = \"b\"\nversion = \"0.1.0\"\ndependencies = [\n \"smallvec\",\n]\n\n[[package]]\nname = \"smallvec\"\nversion = \"1.6.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";
    let files = [manifest("/w/Cargo.toml", root), manifest("/w/a/Cargo.toml", a), manifest("/w/b/Cargo.toml", b)];
    let out = placed(&[finding("smallvec")], lock, &files);
    assert_eq!(diagnostics(&out, "/w/Cargo.toml").iter().map(|d| d.start.0).collect::<Vec<_>>(), [4]);
    assert_eq!(diagnostics(&out, "/w/a/Cargo.toml").iter().map(|d| d.start.0).collect::<Vec<_>>(), [5]);
    let in_b = diagnostics(&out, "/w/b/Cargo.toml");
    assert_eq!(in_b.iter().map(|d| d.start.0).collect::<Vec<_>>(), [5]);
    assert!(in_b[0].message.contains("dev dependency"), "{}", in_b[0].message);
}

#[test]
fn a_crate_named_in_several_tables_of_one_manifest_is_marked_in_each() {
    let text = format!("{MANIFEST}\n[target.'cfg(unix)'.dependencies]\nsmallvec = \"1\"\n\n[build-dependencies]\nsmallvec = \"1\"\n");
    let out = placed(&[finding("smallvec")], LOCK, &[manifest("/p/Cargo.toml", &text)]);
    let mut lines: Vec<u32> = out.iter().map(|(_, d)| d.start.0).collect();
    lines.sort();
    assert_eq!(lines, [7, 10, 13]);
    // The fallback that goes by name alone (a lock file that cannot be read) marks them all too.
    let by_name = placed(&[finding("smallvec")], "not toml [[", &[manifest("/p/Cargo.toml", &text)]);
    assert_eq!(by_name.len(), 3);
}

#[test]
fn a_renamed_dependency_is_found_by_the_crate_it_names() {
    let text = "[package]\nname = \"audit-demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nsv = { package = \"smallvec\", version = \"1\" }\n";
    let out = placed(&[finding("smallvec")], LOCK, &[manifest("/p/Cargo.toml", text)]);
    assert_eq!(out.iter().map(|(_, d)| d.start.0).collect::<Vec<_>>(), [5]);
}

#[test]
fn a_finding_that_matches_no_line_goes_to_the_first_line_of_the_root_manifest() {
    let text = "[package]\nname = \"audit-demo\"\nversion = \"0.1.0\"\n";
    let out = placed(&[finding("smallvec")], LOCK, &[manifest("/p/Cargo.toml", text)]);
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].0.as_str(), out[0].1.start, out[0].1.end.0), ("/p/Cargo.toml", (0, 0), 0));
}

#[test]
fn a_lock_file_that_cannot_be_read_still_marks_direct_dependencies_by_name() {
    let out = placed(&[finding("smallvec")], "not toml [[", &[manifest("/p/Cargo.toml", MANIFEST)]);
    assert_eq!(out.iter().map(|(_, d)| d.start.0).collect::<Vec<_>>(), [7]);
}

#[test]
fn a_finding_no_manifest_can_place_is_marked_on_the_first_line_of_the_lock_file() {
    let out = placed(&[finding("smallvec"), finding("chrono")], LOCK, &[]);
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|(path, d)| path == "/p/Cargo.lock" && d.start == (0, 0) && d.end.0 == 0), "{out:?}");
    assert!(out[0].1.message.contains("smallvec 1.6.0") && out[0].1.code.as_deref() == Some("RUSTSEC-2021-0003"), "{}", out[0].1.message);
    // A manifest that is not TOML places nothing either.
    let broken = placed(&[finding("smallvec")], LOCK, &[manifest("/p/Cargo.toml", "[package")]);
    assert_eq!(broken.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(), ["/p/Cargo.lock"]);
}

#[test]
fn a_database_is_called_out_only_when_it_is_older_than_the_limit() {
    let day = 24 * 60 * 60 * 1000;
    let now = 1_800_000_000_000;
    assert_eq!(stale_database_days(now - STALE_DATABASE_DAYS as i64 * day, now), None);
    assert_eq!(stale_database_days(now - 45 * day - day / 2, now), Some(45));
    assert_eq!(stale_database_days(now - 2 * day, now), None);
    // No time known, or one in the future (a skewed clock): nothing to say.
    assert_eq!(stale_database_days(0, now), None);
    assert_eq!(stale_database_days(now + 90 * day, now), None);
}
