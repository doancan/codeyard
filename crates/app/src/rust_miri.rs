//! Running a test or the program under Miri: the `cargo miri` form of a runnable's command, and the toolchain it needs. Miri
//! ships only with a nightly toolchain, so the command asks rustup for `+nightly` unless the folder already pins one.

/// `cargo miri …` for a `cargo test …` or `cargo run …` command line; `None` for anything else (benchmarks, documentation tests,
/// `cargo nextest`).
pub fn command(plain: &str) -> Option<String> {
    let rest = ["cargo test", "cargo run"]
        .into_iter()
        .find_map(|head| plain.strip_prefix(head).filter(|rest| rest.is_empty() || rest.starts_with(' ')).map(|rest| (head, rest)))?;
    let (head, args) = rest;
    // Rustdoc compiles and runs documentation tests itself: Miri has no way into them from here.
    if args.split(' ').any(|word| word == "--doc") {
        return None;
    }
    Some(format!("cargo miri {}{args}", &head["cargo ".len()..]))
}

/// Whether a `rust-toolchain.toml` (or the older one-line `rust-toolchain`) pins a nightly toolchain.
pub fn pins_nightly(toolchain_file: &str) -> bool {
    let channel = toolchain_file.lines().map(str::trim).find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "channel").then(|| value.trim().trim_matches(['"', '\'']).to_string())
    });
    // The legacy file is the channel alone.
    let channel = channel.unwrap_or_else(|| toolchain_file.trim().to_string());
    channel.starts_with("nightly")
}

/// The command with the toolchain Miri runs on: `cargo +nightly miri …`, or as it is when the folder pins a nightly.
pub fn on_toolchain(command: &str, pinned: bool) -> String {
    match command.strip_prefix("cargo ") {
        Some(rest) if !pinned => format!("cargo +nightly {rest}"),
        _ => command.to_string(),
    }
}

#[cfg(test)]
#[path = "rust_miri_tests.rs"]
mod tests;
