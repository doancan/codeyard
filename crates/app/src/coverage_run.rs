//! Running the project's coverage tools (`testing.runAllWithCoverage`): the commands that make `go test`, Jest, Vitest and
//! cargo-llvm-cov write the reports `coverage.rs` reads, where those reports end up, and what their output says when a tool
//! or one of its parts is missing. Nothing here starts a process.

use crate::coverage::Pattern;
use crate::testexp::{Job, Kind, parsable};

/// What a coverage run found missing on the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// cargo-llvm-cov is there, rustc's `llvm-tools` component is not.
    LlvmTools,
    /// Vitest has no coverage provider package.
    VitestProvider,
}

/// Where cargo-llvm-cov, `go test` and the JavaScript runners are told to write (all among `coverage::DEFAULT_FILES`).
const LLVM_COV_REPORT: &str = "lcov.info";
const GO_REPORT: &str = "coverage.out";
const JS_REPORT: &str = "coverage/lcov.info";
const JEST_FLAGS: &str = "--coverage --coverageReporters=lcov --coverageReporters=text --coverageDirectory=coverage";
/// Vitest writes no LCOV unless asked, and no report at all when a test fails unless `reportOnFailure` is on.
const VITEST_FLAGS: &str = "--coverage --coverage.reporter=lcov --coverage.reporter=text --coverage.reportsDirectory=coverage --coverage.reportOnFailure=true";

/// `cargo llvm-cov` for the whole workspace. `--ignore-run-fail` keeps the report coming when a test fails (it stands in for
/// `--no-fail-fast`, which it cannot be combined with).
pub fn llvm_cov_command(nextest: bool) -> String {
    let runner = if nextest { "nextest " } else { "" };
    // The Testing view needs the skipped tests reported as such, as it does for a plain nextest run.
    let skips = if nextest { " --status-level skip" } else { "" };
    format!("cargo llvm-cov {runner}--workspace --ignore-run-fail{skips} --lcov --output-path {LLVM_COV_REPORT}")
}

/// The coverage variant of a job; `None` for a runner whose coverage flags are not known (Python, a plain `npm test`).
pub fn coverage_job(job: &Job, nextest: bool) -> Option<Job> {
    let command = match job.kind {
        Kind::Rust => llvm_cov_command(nextest),
        Kind::Go => parsable(Kind::Go, &format!("go test -coverprofile={GO_REPORT} ./...")),
        Kind::Js if job.command.starts_with("npx vitest ") => format!("{} {VITEST_FLAGS}", job.command),
        Kind::Js if job.command.starts_with("npx jest") => format!("{} {JEST_FLAGS}", job.command),
        Kind::Js | Kind::Python => return None,
    };
    Some(Job { kind: job.kind, command, scope: job.scope.clone() })
}

/// Where the jobs write their reports (relative to the folder).
pub fn reports(jobs: &[Job]) -> Vec<&'static str> {
    jobs.iter()
        .filter_map(|job| match job.kind {
            Kind::Rust => Some(LLVM_COV_REPORT),
            Kind::Go => Some(GO_REPORT),
            Kind::Js => Some(JS_REPORT),
            Kind::Python => None,
        })
        .collect()
}

/// The reports among `written` that no entry of `testing.coverageFiles` finds.
pub fn unlisted<'a>(entries: &[String], written: &[&'a str]) -> Vec<&'a str> {
    let patterns: Vec<Pattern> = entries.iter().filter_map(|e| Pattern::parse(e)).collect();
    written.iter().copied().filter(|rel| !patterns.iter().any(|p| p.matches(rel))).collect()
}

/// What the output of a job says is missing.
pub fn missing_in(output: &str) -> Option<Missing> {
    if output.contains("failed to find llvm-tools-preview") {
        Some(Missing::LlvmTools)
    } else if output.contains("Cannot find dependency '@vitest/coverage") {
        Some(Missing::VitestProvider)
    } else {
        None
    }
}

#[cfg(test)]
#[path = "coverage_run_tests.rs"]
mod tests;
