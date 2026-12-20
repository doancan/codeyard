//! Continuous test run: which tests the files saved during one wait run. A test file runs its own tests; any other source
//! file runs the tests of its package: the crate around a Rust file, the folder of a Go file (one package), and for Python
//! and JavaScript the test files in the same folder.

use std::collections::HashSet;
use std::time::Duration;

use crate::shell_quote::word;
use crate::task_run::Family;
use crate::testexp::{Job, Kind, TestFile, job_for, parsable, scope_of};

/// Saves this close together start one run.
pub const DEBOUNCE: Duration = Duration::from_millis(800);

/// The jobs for the files `saved` (relative to the folder), without a job another one already covers. `family`: the shell
/// that runs the commands.
pub fn jobs_for_saved(files: &[TestFile], manifests: &HashSet<String>, saved: &[String], family: Family) -> Vec<Job> {
    let mut jobs: Vec<Job> = Vec::new();
    for rel in saved {
        for job in jobs_for_file(files, manifests, rel, family) {
            if !jobs.iter().any(|j| j.command == job.command) {
                jobs.push(job);
            }
        }
    }
    // A file's tests are left out when its package runs anyway.
    let covered = |i: usize, job: &Job| {
        jobs.iter()
            .enumerate()
            .any(|(k, other)| k != i && other.kind == job.kind && other.scope.len() > job.scope.len() && job.scope.iter().all(|s| other.scope.contains(s)))
    };
    let keep: Vec<bool> = jobs.iter().enumerate().map(|(i, job)| !covered(i, job)).collect();
    jobs.into_iter().zip(keep).filter_map(|(job, keep)| keep.then_some(job)).collect()
}

fn jobs_for_file(files: &[TestFile], manifests: &HashSet<String>, rel: &str, family: Family) -> Vec<Job> {
    if let Some(file) = files.iter().find(|f| f.rel == rel) {
        return job_for(file, None).into_iter().collect();
    }
    let dir = parent(rel);
    match rel.rsplit_once('.').map(|(_, ext)| ext) {
        Some("rs") => crate_job(files, manifests, rel).into_iter().collect(),
        Some("go") => {
            let package: Vec<&TestFile> = files.iter().filter(|f| f.kind == Kind::Go && parent(&f.rel) == dir).collect();
            if package.is_empty() {
                return Vec::new();
            }
            let target = if dir.is_empty() { "./.".to_string() } else { crate::task_run::shell_word(&format!("./{dir}"), family) };
            vec![Job { kind: Kind::Go, command: parsable(Kind::Go, &format!("go test {target}")), scope: scope_of(package) }]
        }
        Some(_) => {
            let Some(kind) = crate::testexp::kind_of(rel) else { return Vec::new() };
            files.iter().filter(|f| f.kind == kind && parent(&f.rel) == dir).filter_map(|f| job_for(f, None)).collect()
        }
        None => Vec::new(),
    }
}

/// All the tests of the crate whose manifest is nearest to `rel`.
fn crate_job(files: &[TestFile], manifests: &HashSet<String>, rel: &str) -> Option<Job> {
    let manifest = crate::cargo_project::context_from_files(rel, manifests)?.manifest;
    let members: Vec<&TestFile> = files
        .iter()
        .filter(|f| f.kind == Kind::Rust)
        .filter(|f| crate::cargo_project::context_from_files(&f.rel, manifests).is_some_and(|c| c.manifest == manifest))
        .collect();
    if members.is_empty() {
        return None;
    }
    Some(Job { kind: Kind::Rust, command: format!("cargo test --manifest-path {}", word(&manifest)), scope: scope_of(members) })
}

fn parent(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(d, _)| d)
}

#[cfg(test)]
#[path = "continuous_run_tests.rs"]
mod tests;
