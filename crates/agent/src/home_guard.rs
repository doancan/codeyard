//! Debug builds only: a test never starts a program with the developer's own home (see the `test-home` crate). A shell with it
//! would read their start files and rewrite their history, which no test result shows.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStringExt as _;
use std::process::Command;

/// An error for `cmd` when a test started this process (`CODEYARD_TEST_HOME`) and `cmd` would run with the home of the
/// user database.
pub(crate) fn check(cmd: &Command) -> io::Result<()> {
    if std::env::var_os("CODEYARD_TEST_HOME").is_none() {
        return Ok(());
    }
    let own = cmd.get_envs().find(|(name, _)| *name == "HOME").map(|(_, home)| home.map(OsStr::to_os_string));
    let home = own.unwrap_or_else(|| std::env::var_os("HOME"));
    if is_real(home.as_deref(), real_home().as_deref()) {
        return Err(io::Error::other(format!("a test would start {:?} with the real home folder: use `test_home::isolate!()`", cmd.get_program())));
    }
    Ok(())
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
}
