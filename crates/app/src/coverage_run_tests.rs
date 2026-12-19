//! Commands and output of the coverage tools, captured from cargo-llvm-cov 0.9.4 (nightly rustc, cargo-nextest 0.9.154),
//! Go 1.27, Jest 29 and Vitest 2.1 on small projects (`testdata/coverage/run`, see `testdata/README.md`).

use super::*;
use crate::coverage;
use crate::testexp::{self, Kind, Outcome, TestFile};

fn sample(name: &str) -> String {
    std::fs::read_to_string(format!("{}/testdata/coverage/run/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn job(kind: Kind, command: &str) -> Job {
    Job { kind, command: command.into(), scope: vec![("f".into(), "t".into())] }
}

fn coverage_jobs(jobs: Vec<Job>, nextest: bool) -> Vec<Job> {
    jobs.iter().filter_map(|job| coverage_job(job, nextest)).collect()
}

fn commands(jobs: Vec<Job>, nextest: bool) -> Vec<String> {
    coverage_jobs(jobs, nextest).into_iter().map(|j| j.command).collect()
}

#[test]
fn rust_goes_through_llvm_cov_and_keeps_going_after_a_failing_test() {
    // `--ignore-run-fail` is what makes the report exist when a test fails (and it cannot be combined with `--no-fail-fast`).
    assert_eq!(llvm_cov_command(false), "cargo llvm-cov --workspace --ignore-run-fail --lcov --output-path lcov.info");
    assert_eq!(llvm_cov_command(true), "cargo llvm-cov nextest --workspace --ignore-run-fail --status-level skip --lcov --output-path lcov.info");
    let got = commands(vec![job(Kind::Rust, "cargo test --workspace --no-fail-fast")], false);
    assert_eq!(got, [llvm_cov_command(false)]);
}

#[test]
fn go_and_the_javascript_runners_write_reports_where_the_reader_looks() {
    let go = commands(vec![job(Kind::Go, "go test -v ./...")], false);
    assert_eq!(go, ["go test -v -coverprofile=coverage.out ./..."]);
    let jest = commands(vec![job(Kind::Js, "npx jest")], false);
    assert_eq!(jest, ["npx jest --coverage --coverageReporters=lcov --coverageReporters=text --coverageDirectory=coverage"]);
    // Vitest writes no LCOV unless asked, and none at all when a test fails.
    let vitest = commands(vec![job(Kind::Js, "npx vitest run")], false);
    assert_eq!(
        vitest,
        ["npx vitest run --coverage --coverage.reporter=lcov --coverage.reporter=text --coverage.reportsDirectory=coverage --coverage.reportOnFailure=true"]
    );
}

#[test]
fn a_runner_with_no_known_coverage_flags_is_left_out() {
    let jobs = vec![job(Kind::Python, "python3 -m pytest -rA"), job(Kind::Js, "npm test --"), job(Kind::Go, "go test -v ./...")];
    assert_eq!(commands(jobs, false), ["go test -v -coverprofile=coverage.out ./..."]);
}

#[test]
fn a_coverage_job_keeps_its_kind_and_scope() {
    let got = coverage_jobs(vec![job(Kind::Rust, "cargo test")], false);
    assert_eq!((got[0].kind, got[0].scope.clone()), (Kind::Rust, vec![("f".to_string(), "t".to_string())]));
}

#[test]
fn reports_are_where_each_tool_writes_them() {
    let jobs = coverage_jobs(vec![job(Kind::Rust, "cargo test"), job(Kind::Go, "go test -v ./..."), job(Kind::Js, "npx jest")], false);
    assert_eq!(reports(&jobs), ["lcov.info", "coverage.out", "coverage/lcov.info"]);
    let nextest = coverage_jobs(vec![job(Kind::Rust, "cargo test")], true);
    assert_eq!(reports(&nextest), ["lcov.info"]);
}

#[test]
fn a_report_the_setting_does_not_list_is_named() {
    let default: Vec<String> = coverage::DEFAULT_FILES.iter().map(|s| s.to_string()).collect();
    assert!(unlisted(&default, &["lcov.info", "coverage.out", "coverage/lcov.info"]).is_empty());
    let mine = vec!["reports/*.info".to_string(), "coverage/**".to_string()];
    assert_eq!(unlisted(&mine, &["lcov.info", "coverage/lcov.info", "coverage.out"]), ["lcov.info", "coverage.out"]);
    assert_eq!(unlisted(&[], &["lcov.info"]), ["lcov.info"]);
}

#[test]
fn what_the_tools_print_when_a_part_is_missing_is_recognised() {
    assert_eq!(missing_in(&sample("llvm-cov-missing-tools.txt")), Some(Missing::LlvmTools));
    assert_eq!(missing_in(&sample("vitest-missing-coverage.txt")), Some(Missing::VitestProvider));
    for fine in ["llvm-cov-libtest.txt", "llvm-cov-nextest.txt", "go-cover.txt", "jest-coverage.txt"] {
        assert_eq!(missing_in(&sample(fine)), None, "{fine}");
    }
}

fn rust_file() -> TestFile {
    let test = |name: &str| testexp::TestItem { name: name.into(), id: format!("tests::{name}"), line: 0, command: String::new() };
    TestFile { rel: "src/lib.rs".into(), kind: Kind::Rust, tests: vec![test("adds"), test("fails_on_purpose"), test("ignored_one")], command: None }
}

fn verdicts(command: &str, output: &str) -> Vec<Outcome> {
    let file = rust_file();
    let job = Job { kind: Kind::Rust, command: command.into(), scope: testexp::scope_of([&file]) };
    testexp::outcomes(&job, output, Some(0)).into_iter().map(|(_, r)| r.outcome).collect()
}

#[test]
fn a_run_through_llvm_cov_reports_every_test_as_a_plain_run_does() {
    let want = [Outcome::Passed, Outcome::Failed, Outcome::Skipped];
    assert_eq!(verdicts(&llvm_cov_command(false), &sample("llvm-cov-libtest-failing.txt")), want);
    assert_eq!(verdicts(&llvm_cov_command(true), &sample("llvm-cov-nextest-failing.txt")), want);
}

#[test]
fn the_reports_the_tools_wrote_are_read_by_the_existing_reader() {
    let rust = coverage::parse(&sample("llvm-cov-failing.lcov"), "/work/fx", None);
    assert_eq!(rust["src/lib.rs"].line(0), Some(coverage::LineCoverage::Covered));
    let go = coverage::parse(&sample("go-cover.profile"), "/work/fx", Some("fx"));
    assert_eq!(go["a.go"].counts(), (1, 2));
}
