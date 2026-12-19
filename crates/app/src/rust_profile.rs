//! Profiling a test or the program with samply: the release build with debug information the profile needs, the `samply record`
//! and `samply load` command lines, and where the profile is saved. Plain logic: nothing here starts a process.

/// Where profiles are saved, relative to the folder (inside `target`, which Git already ignores).
pub const DIR: &str = "target/codeyard-profile";

/// Longest profile file name stem.
const MAX_STEM: usize = 60;

/// Arguments of the build a debug plan makes, turned into the optimised build a profile is worth taking of: `--release` with
/// debug information, so the profile names functions and lines. Left alone when the command already picks a profile.
pub fn release_args(build_args: &[String]) -> Vec<String> {
    let picked = build_args.iter().any(|a| a == "--release" || a == "-r" || a == "--profile" || a.starts_with("--profile="));
    let Some((subcommand, rest)) = build_args.split_first().filter(|_| !picked) else { return build_args.to_vec() };
    let mut out = vec![subcommand.clone(), "--release".into(), "--config".into(), "profile.release.debug=true".into()];
    out.extend(rest.iter().cloned());
    out
}

/// A file name for the profile of a runnable (`test tests::adds_up` -> `test-tests-adds_up`).
pub fn file_stem(label: &str) -> String {
    let mapped: String = label.chars().map(|c| if c.is_alphanumeric() || c == '_' { c } else { '-' }).collect();
    let stem: Vec<&str> = mapped.split('-').filter(|part| !part.is_empty()).collect();
    let stem: String = stem.join("-").chars().take(MAX_STEM).collect();
    let stem = stem.trim_end_matches('-');
    if stem.is_empty() { "profile".into() } else { stem.into() }
}

/// `samply record` for `program` with `args`, saving to `out` without starting the viewer. `--unstable-presymbolicate` writes
/// a sidecar next to the profile, so a copy of it on another machine still shows function names. `None` when a word cannot
/// be written for the shell.
pub fn record_command(program: &str, args: &[String], out: &str, windows: bool) -> Option<String> {
    let quote = |word: &str| super::runnables::word_for(word, windows);
    let mut words = vec![
        "samply".to_string(),
        "record".into(),
        "--save-only".into(),
        "--unstable-presymbolicate".into(),
        "-o".into(),
        quote(out)?,
        "--".into(),
        quote(program)?,
    ];
    for arg in args {
        words.push(quote(arg)?);
    }
    Some(words.join(" "))
}

/// `samply load` for a saved profile: it serves the profile on 127.0.0.1 and opens the profiler in the browser.
pub fn load_command(file: &str, windows: bool) -> Option<String> {
    Some(format!("samply load {}", super::runnables::word_for(file, windows)?))
}

/// The file beside a profile that holds its symbols (`--unstable-presymbolicate`).
pub fn symbols_file(profile: &str) -> String {
    format!("{}.syms.json", profile.strip_suffix(".gz").unwrap_or(profile))
}

#[cfg(test)]
#[path = "rust_profile_tests.rs"]
mod tests;
