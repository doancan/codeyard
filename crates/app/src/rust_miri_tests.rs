//! Miri was run (nightly 2026-12-18, `miri 0.1.0 (f80689d74e)`) on a small crate with one sound and one undefined test
//! (`testdata/miri`); the commands here are the ones that gave that output.

use super::*;

#[test]
fn tests_and_programs_run_under_miri_and_nothing_else_does() {
    assert_eq!(
        command("cargo test --package demo --lib -- tests::adds_up --exact --nocapture").as_deref(),
        Some("cargo miri test --package demo --lib -- tests::adds_up --exact --nocapture")
    );
    assert_eq!(command("cargo test").as_deref(), Some("cargo miri test"));
    assert_eq!(
        command("cargo run --package demo --bin demo --target x86_64-unknown-linux-gnu").as_deref(),
        Some("cargo miri run --package demo --bin demo --target x86_64-unknown-linux-gnu")
    );
    assert_eq!(command("cargo bench"), None);
    assert_eq!(command("cargo test --doc"), None);
    assert_eq!(command("cargo nextest run --no-fail-fast"), None);
    assert_eq!(command("cargo check --all-targets"), None);
    assert_eq!(command("cargo testify"), None);
    assert_eq!(command("npm test"), None);
}

#[test]
fn the_toolchain_is_asked_for_unless_the_folder_pins_a_nightly() {
    assert_eq!(on_toolchain("cargo miri test x", false), "cargo +nightly miri test x");
    assert_eq!(on_toolchain("cargo miri test x", true), "cargo miri test x");
}

#[test]
fn a_pinned_nightly_is_read_from_either_toolchain_file() {
    assert!(pins_nightly("[toolchain]\nchannel = \"nightly-2026-12-01\"\ncomponents = [\"miri\"]\n"));
    assert!(pins_nightly("[toolchain]\nchannel = 'nightly'\n"));
    assert!(pins_nightly("nightly-2026-12-01\n"));
    assert!(!pins_nightly("[toolchain]\nchannel = \"1.99.1\"\n"));
    assert!(!pins_nightly("[toolchain]\nchannel = \"stable\"\ncomponents = [\"nightly-tools\"]\n"));
    assert!(!pins_nightly("stable\n"));
    assert!(!pins_nightly(""));
}

/// Miri's own report of undefined behaviour is a compiler-style error with a place: the Problems view gets it.
#[test]
fn the_undefined_behaviour_miri_reports_is_a_problem_at_its_place() {
    let output = std::fs::read_to_string(format!("{}/testdata/miri/miri-ub.out", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let found = crate::problems::parse_output(&output, "/work/mi");
    let at: Vec<(&str, u32, &str)> = found.iter().map(|(path, d)| (path.as_str(), d.start.0, d.message.as_str())).collect();
    assert!(at.iter().any(|(path, line, message)| *path == "/work/mi/src/lib.rs" && *line == 1 && message.contains("Undefined Behavior")), "{at:?}");
}
