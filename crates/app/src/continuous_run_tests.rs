use super::*;
use crate::testexp::TestItem;

/// A test file as the Testing view finds it (`discover`): its tests and its own command, read from `text`.
fn found(rel: &str, text: &str, manifests: &HashSet<String>) -> TestFile {
    let context = crate::cargo_project::context_from_files(rel, manifests);
    let tests = crate::testrun::cases_in_crate(rel, text, None, context.as_ref(), crate::task_run::Family::Posix)
        .into_iter()
        .map(|c| TestItem { name: c.name, id: c.run.id, line: c.line, command: c.run.command })
        .collect();
    let command = crate::testrun::plan_in_crate(rel, text, 0, true, None, context.as_ref(), crate::task_run::Family::Posix).map(|r| r.command);
    TestFile { rel: rel.into(), kind: crate::testexp::kind_of(rel).unwrap(), tests, command }
}

const RUST: &str = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n}\n";
const GO: &str = "package cart\n\nimport \"testing\"\n\nfunc TestTotal(t *testing.T) {}\n\nfunc TestEmpty(t *testing.T) {}\n";
const GO_MORE: &str = "package cart\n\nimport \"testing\"\n\nfunc TestŞehir(t *testing.T) {}\n";
const PY: &str = "def test_one():\n    assert True\n";

fn manifests() -> HashSet<String> {
    ["Cargo.toml".to_string(), "crates/core/Cargo.toml".to_string()].into()
}

fn commands(jobs: &[Job]) -> Vec<&str> {
    jobs.iter().map(|j| j.command.as_str()).collect()
}

fn fixture() -> Vec<TestFile> {
    let m = manifests();
    vec![
        found("src/lib.rs", RUST, &m),
        found("crates/core/src/lib.rs", RUST, &m),
        found("crates/core/src/parse.rs", RUST, &m),
        found("cart/cart_test.go", GO, &m),
        found("cart/more_test.go", GO_MORE, &m),
        found("tests/test_api.py", PY, &m),
    ]
}

#[test]
fn a_saved_test_file_runs_its_own_tests() {
    let files = fixture();
    let jobs = jobs_for_saved(&files, &manifests(), &["crates/core/src/parse.rs".into()], crate::task_run::Family::Posix);
    assert_eq!(commands(&jobs), ["cargo test --manifest-path crates/core/Cargo.toml parse::"]);
    assert_eq!(jobs[0].scope, [("crates/core/src/parse.rs".to_string(), "parse::tests::adds".to_string())]);
}

#[test]
fn a_rust_source_file_runs_its_crate_only() {
    let files = fixture();
    let jobs = jobs_for_saved(&files, &manifests(), &["crates/core/src/no_tests.rs".into()], crate::task_run::Family::Posix);
    assert_eq!(commands(&jobs), ["cargo test --manifest-path crates/core/Cargo.toml"]);
    // The root crate's tests are another crate's: they are neither run nor marked.
    let files_in_scope: HashSet<&str> = jobs[0].scope.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!(files_in_scope, ["crates/core/src/lib.rs", "crates/core/src/parse.rs"].into());
}

#[test]
fn a_go_source_file_runs_its_package() {
    let files = fixture();
    let jobs = jobs_for_saved(&files, &manifests(), &["cart/cart.go".into()], crate::task_run::Family::Posix);
    assert_eq!(commands(&jobs), ["go test -v ./cart"]);
    assert_eq!(jobs[0].scope.len(), 3, "both test files of the package: {:?}", jobs[0].scope);
}

/// On a Windows host the package runs under `cmd`: a folder with a space is double-quoted, never single-quoted.
#[test]
fn a_go_package_in_a_folder_with_a_space_is_quoted_for_cmd() {
    let files = vec![found("my cart/cart_test.go", GO, &manifests())];
    let jobs = jobs_for_saved(&files, &manifests(), &["my cart/cart.go".into()], crate::task_run::Family::Cmd);
    assert_eq!(commands(&jobs), [r#"go test -v "./my cart""#]);
}

#[test]
fn a_package_run_covers_its_files_saved_with_it() {
    let files = fixture();
    let saved = ["cart/cart_test.go".to_string(), "cart/cart.go".to_string(), "cart/cart_test.go".to_string()];
    assert_eq!(commands(&jobs_for_saved(&files, &manifests(), &saved, crate::task_run::Family::Posix)), ["go test -v ./cart"]);
}

#[test]
fn python_and_javascript_sources_run_the_tests_beside_them() {
    let files = fixture();
    let jobs = jobs_for_saved(&files, &manifests(), &["tests/helpers.py".into()], crate::task_run::Family::Posix);
    assert_eq!(commands(&jobs), ["python3 -m pytest 'tests/test_api.py' -rA"]);
    assert!(jobs_for_saved(&files, &manifests(), &["lib/api.py".into()], crate::task_run::Family::Posix).is_empty(), "no test file in its folder");
}

#[test]
fn files_without_tests_or_a_runner_run_nothing() {
    let files = fixture();
    for rel in ["README.md", "Makefile", "docs/şema.md", "other/x.go"] {
        assert!(jobs_for_saved(&files, &manifests(), &[rel.into()], crate::task_run::Family::Posix).is_empty(), "{rel}");
    }
    assert!(jobs_for_saved(&files, &HashSet::new(), &["src/main.rs".into()], crate::task_run::Family::Posix).is_empty(), "no Cargo.toml");
    assert!(jobs_for_saved(&[], &manifests(), &["src/lib.rs".into()], crate::task_run::Family::Posix).is_empty());
    assert!(jobs_for_saved(&files, &manifests(), &[], crate::task_run::Family::Posix).is_empty());
}

#[test]
fn several_saves_make_one_job_per_command() {
    let files = fixture();
    let saved: Vec<String> = std::iter::repeat_n("src/lib.rs".to_string(), 5).collect();
    assert_eq!(jobs_for_saved(&files, &manifests(), &saved, crate::task_run::Family::Posix).len(), 1);
}
