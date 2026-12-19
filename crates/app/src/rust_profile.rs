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

/// The address samply's viewer serves a profile on: this machine only, whatever samply would pick by default.
const VIEWER_ADDRESS: &str = "127.0.0.1";

/// `samply load` for a saved profile: it serves the profile on 127.0.0.1 and opens the profiler in the browser.
pub fn load_command(file: &str, windows: bool) -> Option<String> {
    Some(format!("samply load --address {VIEWER_ADDRESS} {}", super::runnables::word_for(file, windows)?))
}

/// `cargo` with `args` as one command line for the shell. `None` when a word cannot be written for it.
pub fn build_command(args: &[String], windows: bool) -> Option<String> {
    let words: Option<Vec<String>> = args.iter().map(|arg| super::runnables::word_for(arg, windows)).collect();
    Some(format!("cargo {}", words?.join(" ")))
}

/// What a build prints, told apart line by line: cargo's JSON messages (kept, for the program it built and its compiler errors)
/// and everything else (what people read while it runs).
#[derive(Default)]
pub struct BuildOutput {
    partial: Vec<u8>,
    json: String,
}

impl BuildOutput {
    /// Takes the next chunk of output; the whole lines of it that are for people, ready to show.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.partial.extend_from_slice(chunk);
        let mut shown = Vec::new();
        while let Some(end) = self.partial.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=end).collect();
            self.sort(line, &mut shown);
        }
        shown
    }

    /// The last line, when the output ended without a newline.
    pub fn finish(&mut self) -> Vec<u8> {
        let mut shown = Vec::new();
        let line = std::mem::take(&mut self.partial);
        if !line.is_empty() {
            self.sort(line, &mut shown);
        }
        shown
    }

    /// Cargo's JSON messages, one per line.
    pub fn json(&self) -> &str {
        &self.json
    }

    fn sort(&mut self, line: Vec<u8>, shown: &mut Vec<u8>) {
        if line.starts_with(b"{") {
            self.json.push_str(String::from_utf8_lossy(&line).trim_end());
            self.json.push('\n');
        } else {
            shown.extend(line);
        }
    }
}

/// The file beside a profile that holds its symbols (`--unstable-presymbolicate`).
pub fn symbols_file(profile: &str) -> String {
    format!("{}.syms.json", profile.strip_suffix(".gz").unwrap_or(profile))
}

#[cfg(test)]
#[path = "rust_profile_tests.rs"]
mod tests;
