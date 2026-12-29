//! Debug builds only: a test never starts a program with the developer's own home (see the `test-home` crate). A shell with it
//! would read their start files and rewrite their history, which no test result shows.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStringExt as _;
use std::path::Path;
use std::process::Command;

/// Set by `test_home::isolate!()`, and inherited by all that a test starts.
const MARK: &str = "CODEYARD_TEST_HOME";

/// An error for `cmd` when a test runs it and it would get the home of the user database, or when the test binary does not
/// give itself a scratch home at all.
pub(crate) fn check(cmd: &Command) -> io::Result<()> {
    check_in(cmd, std::env::var_os(MARK).is_some(), std::env::current_exe().is_ok_and(|exe| is_test_binary(&exe)))
}

fn check_in(cmd: &Command, marked: bool, test_binary: bool) -> io::Result<()> {
    if !marked {
        // A developer runs the app or the agent.
        if !test_binary {
            return Ok(());
        }
        return Err(io::Error::other(format!("a test binary without `test_home::isolate!()` would start {:?}", cmd.get_program())));
    }
    let own = cmd.get_envs().find(|(name, _)| *name == "HOME").map(|(_, home)| home.map(OsStr::to_os_string));
    let home = own.unwrap_or_else(|| std::env::var_os("HOME"));
    if is_real(home.as_deref(), real_home().as_deref()) {
        return Err(io::Error::other(format!("a test would start {:?} with the real home folder: use `test_home::isolate!()`", cmd.get_program())));
    }
    Ok(())
}

/// Cargo names test binaries `NAME-0123456789abcdef`, also this crate's dependents, which `cfg(test)` says nothing about. What
/// `cargo build` and `cargo run` make is called `NAME`.
fn is_test_binary(exe: &Path) -> bool {
    let hash = exe.file_name().and_then(OsStr::to_str).and_then(|name| name.rsplit_once('-')).map(|(_, hash)| hash);
    hash.is_some_and(|hash| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Without `HOME` a shell looks its home up in the user database.
fn is_real(home: Option<&OsStr>, real: Option<&OsStr>) -> bool {
    let canonical = |path: &OsStr| std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    match (home, real) {
        (None, _) => true,
        (Some(home), Some(real)) => canonical(home) == canonical(real),
        (Some(_), None) => false,
    }
}

fn real_home() -> Option<OsString> {
    // SAFETY: an all-zero `passwd` is a valid value (null pointers and numbers), which the call fills in.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut text = vec![0; 16 * 1024];
    let mut found = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the call and `text.len()` is the size of `text`; geteuid cannot fail.
    let rc = unsafe { libc::getpwuid_r(libc::geteuid(), &mut entry, text.as_mut_ptr(), text.len(), &mut found) };
    if rc != 0 || found.is_null() || entry.pw_dir.is_null() {
        return None;
    }
    // SAFETY: the call succeeded, so `pw_dir` is a C string inside `text`, which is still alive.
    let dir = unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) };
    Some(OsString::from_vec(dir.to_bytes().to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing is started here: `check` only looks at the command.
    #[test]
    fn a_program_with_the_real_home_is_refused() {
        let command = |home: Option<OsString>| {
            let mut c = Command::new("/bin/sh");
            match home {
                Some(home) => c.env("HOME", home),
                None => c.env_remove("HOME"),
            };
            c
        };
        assert!(check(&Command::new("/bin/sh")).is_ok(), "the tests have a scratch home");
        let real = real_home().unwrap();
        let refused = check(&command(Some(real.clone()))).unwrap_err().to_string();
        assert!(refused.contains("real home") && refused.contains("isolate"), "{refused}");
        let mut roundabout = real;
        roundabout.push("/.");
        assert!(check(&command(Some(roundabout))).is_err(), "another way to write it");
        assert!(check(&command(None)).is_err(), "a shell without HOME asks the user database");
    }

    #[test]
    fn a_test_binary_without_a_scratch_home_starts_nothing() {
        let sh = Command::new("/bin/sh");
        assert!(is_test_binary(&std::env::current_exe().unwrap()), "cargo names test binaries in another way now");
        assert!(check_in(&sh, false, true).unwrap_err().to_string().contains("isolate"));
        assert!(check_in(&sh, false, false).is_ok(), "a developer runs a debug build with their own home");
        for run_by_hand in ["target/debug/codeyard", "target/debug/codeyard-agent", "agent-v19-fdcd9c4d4814", "codeyard-agent-x86_64-unknown-linux-musl"] {
            assert!(!is_test_binary(Path::new(run_by_hand)), "{run_by_hand}");
        }
    }
}
