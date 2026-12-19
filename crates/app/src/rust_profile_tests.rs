//! samply 0.13.1 and cargo 1.100.1 (`testdata/profile`): the build with `--release --config profile.release.debug=true` reports
//! the executable, and `samply record --save-only --unstable-presymbolicate -o prof/fib.json.gz` wrote `fib.json.gz` and
//! `fib.json.syms.json`.

use super::*;
use crate::lsp::parse_runnables;
use crate::rust_toolchain::runnables::{Options, built_executables};

fn words(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

fn sample(name: &str) -> String {
    std::fs::read_to_string(format!("{}/testdata/profile/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn a_build_becomes_the_release_build_with_debug_information() {
    assert_eq!(
        release_args(&words(&["build", "--package", "demo", "--bin", "demo"])),
        ["build", "--release", "--config", "profile.release.debug=true", "--package", "demo", "--bin", "demo"]
    );
    assert_eq!(
        release_args(&words(&["test", "--package", "demo", "--lib", "--no-run"])),
        ["test", "--release", "--config", "profile.release.debug=true", "--package", "demo", "--lib", "--no-run"]
    );
    // A build that picked its profile keeps it.
    assert_eq!(release_args(&words(&["build", "--profile", "profiling"])), ["build", "--profile", "profiling"]);
    assert_eq!(release_args(&words(&["build", "--release"])), ["build", "--release"]);
}

#[test]
fn the_real_plans_of_a_test_and_a_program_build_the_executable_cargo_reports() {
    let text = std::fs::read_to_string(format!("{}/testdata/rust-analyzer/runnables-lib.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let all = crate::rust_toolchain::runnables::items(&parse_runnables(&serde_json::from_str(&text).unwrap()), &Options::default());
    let plan = all[1].debug.as_ref().unwrap();
    assert!(release_args(&plan.build_args).contains(&"--release".to_string()));
    let built = built_executables(&sample("cargo-test-build-release.jsonl"), true);
    assert_eq!(built.len(), 1);
    assert!(built[0].path.starts_with("/work/sp/target/release/") && built[0].path.contains("sp-"), "{}", built[0].path);
    let bins = built_executables(&sample("cargo-build-release.jsonl"), false);
    assert_eq!((bins[0].name.as_str(), bins[0].path.as_str()), ("sp", "/work/sp/target/release/sp"));
}

#[test]
fn the_profile_file_is_named_after_the_runnable() {
    assert_eq!(file_stem("test tests::adds_up"), "test-tests-adds_up");
    assert_eq!(file_stem("run demo"), "run-demo");
    assert_eq!(file_stem("test şehir::kalıcı  testi"), "test-şehir-kalıcı-testi");
    assert_eq!(file_stem("../../etc/passwd"), "etc-passwd");
    assert_eq!(file_stem("   "), "profile");
    assert_eq!(file_stem(&"x".repeat(200)).chars().count(), 60);
}

#[test]
fn record_and_load_command_lines_quote_what_a_shell_reads() {
    let record =
        record_command("/work/sp/target/release/sp", &words(&["tests::adds_up", "--exact", "--test-threads=1"]), "target/codeyard-profile/a.json.gz", false);
    assert_eq!(
        record.as_deref(),
        Some(
            "samply record --save-only --unstable-presymbolicate -o target/codeyard-profile/a.json.gz -- /work/sp/target/release/sp tests::adds_up --exact --test-threads=1"
        )
    );
    let spaced = record_command("/work/my app/sp", &[], "target/codeyard-profile/a b.json.gz", false).unwrap();
    assert!(spaced.contains("-o 'target/codeyard-profile/a b.json.gz' -- '/work/my app/sp'"), "{spaced}");
    assert_eq!(load_command("target/codeyard-profile/a.json.gz", false).as_deref(), Some("samply load --address 127.0.0.1 target/codeyard-profile/a.json.gz"));
    // Windows: double quotes, and a word cmd and PowerShell read differently is refused.
    let win = record_command(r"C:\work\my app\sp.exe", &[], r"target\codeyard-profile\a.json.gz", true).unwrap();
    assert!(win.contains(r#"-- "C:\work\my app\sp.exe""#), "{win}");
    assert_eq!(record_command("sp", &words(&["50%"]), "a.json.gz", true), None);
}

#[test]
fn the_symbols_sidecar_sits_beside_the_profile() {
    assert_eq!(symbols_file("target/codeyard-profile/a.json.gz"), "target/codeyard-profile/a.json.syms.json");
    assert_eq!(symbols_file("a.json"), "a.json.syms.json");
}

#[test]
fn the_build_command_is_cargo_with_its_words_quoted() {
    let args = words(&["test", "--release", "--config", "profile.release.debug=true", "--message-format=json"]);
    assert_eq!(build_command(&args, false).as_deref(), Some("cargo test --release --config profile.release.debug=true --message-format=json"));
    assert_eq!(
        build_command(&words(&["build", "--manifest-path", "/work/my app/Cargo.toml"]), false).as_deref(),
        Some("cargo build --manifest-path '/work/my app/Cargo.toml'")
    );
    assert_eq!(build_command(&words(&["build", "50%"]), true), None);
}

#[test]
fn the_build_output_keeps_cargos_json_lines_apart_from_the_lines_people_read() {
    let mut output = BuildOutput::default();
    let mut shown = Vec::new();
    // Chunks end anywhere: a line is told apart only when it is whole.
    for chunk in ["   Compil", "ing t v0.1.0\n{\"reason\":\"compiler-art", "ifact\"}\nwarning: x\n{\"reason\":\"build-fin", "ished\"}"] {
        shown.extend(output.push(chunk.as_bytes()));
    }
    shown.extend(output.finish());
    assert_eq!(String::from_utf8(shown).unwrap(), "   Compiling t v0.1.0\nwarning: x\n");
    assert_eq!(output.json(), "{\"reason\":\"compiler-artifact\"}\n{\"reason\":\"build-finished\"}\n");
}
