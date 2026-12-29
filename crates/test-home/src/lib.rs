//! Test-only: a test process and everything it starts (shells, daemons, agents, `sshd`) gets a scratch home folder.
//!
//! A login shell started by a test with the developer's own home reads their start files and, when it ends, rewrites their
//! history file. Setting the home where each process is started does not last: the next test forgets it. So
//! [`isolate!`] changes the environment of the test process itself, before its first thread, and all it starts inherit it.
//! `sshd` takes the home of a login from the user database instead: [`sshd_config`] and [`authorized_key`] put that right.
//!
//! `scripts/arch-check.sh` fails for a test binary without `isolate!` and for an `sshd` fixture without the two others;
//! the agent of a debug build refuses a terminal that would still get the real home (`agent::pty`).

use std::path::{Path, PathBuf};

/// Holds the scratch home. A process that has it keeps it (a test that runs its own binary again), and an agent takes it as
/// the sign that it was started by a test.
pub const MARK: &str = "CODEYARD_TEST_HOME";

/// What would lead a shell or a tool back to the user's own files.
const LEADS_HOME: [&str; 11] = [
    "ZDOTDIR",
    "ENV",
    "BASH_ENV",
    "INPUTRC",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "GIT_CONFIG_GLOBAL",
    "GNUPGHOME",
    "LESSHISTFILE",
];

/// Put this at the top level of every test binary: `#[cfg(test)] test_home::isolate!();` in a crate, without the `cfg` in a
/// file under `tests/`.
#[macro_export]
macro_rules! isolate {
    () => {
        /// Runs before `main`, while the process has a single thread.
        #[used]
        #[cfg_attr(target_vendor = "apple", unsafe(link_section = "__DATA,__mod_init_func"))]
        #[cfg_attr(windows, unsafe(link_section = ".CRT$XCU"))]
        #[cfg_attr(all(unix, not(target_vendor = "apple")), unsafe(link_section = ".init_array"))]
        static ISOLATE_TEST_HOME: extern "C" fn() = {
            extern "C" fn isolate() {
                $crate::isolate_now();
            }
            isolate
        };
    };
}

/// For [`isolate!`] only: it changes the environment, which is sound only while the process has a single thread.
#[doc(hidden)]
pub fn isolate_now() {
    if std::env::var_os(MARK).is_some_and(|home| Path::new(&home).is_dir()) {
        return;
    }
    let home = create().unwrap_or_else(|e| panic!("no scratch home for the tests: {e}"));
    let mut vars: Vec<(&str, PathBuf)> = vec![(MARK, home.clone()), ("HISTFILE", null_file().into())];
    // Toolchains and downloaded crates, not a user's settings: without them no test could build anything offline.
    for (var, folder) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
        if let Some(real) = home_of_environment().map(|h| h.join(folder)).filter(|d| std::env::var_os(var).is_none() && d.is_dir()) {
            vars.push((var, real));
        }
    }
    if cfg!(windows) {
        vars.push(("USERPROFILE", home.clone()));
        vars.push(("APPDATA", home.join("AppData").join("Roaming")));
        vars.push(("LOCALAPPDATA", home.join("AppData").join("Local")));
    }
    if cfg!(unix) || std::env::var_os("HOME").is_some() {
        vars.push(("HOME", home));
    }
    // SAFETY: called before `main` (see `isolate!`): no other thread exists that could read the environment.
    unsafe {
        LEADS_HOME.iter().for_each(|var| std::env::remove_var(var));
        vars.iter().for_each(|(var, value)| std::env::set_var(var, value));
    }
}

fn home_of_environment() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn null_file() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

/// `HOME`, `HISTFILE` and the mark for the sessions of a test's `sshd`, which sets the home of the user database otherwise.
/// Lines for its configuration file.
pub fn sshd_config() -> String {
    let home = home().display();
    format!("SetEnv \"HOME={home}\" \"{MARK}={home}\" HISTFILE=/dev/null\nPermitUserRC no\n")
}

/// The line of `authorized_keys` for `public_key`. `sshd` starts every command in the home of the user database, whatever
/// `HOME` says; this goes to the scratch home first, runs `before` (shell commands without double quotes, may be empty) and
/// then the command that was asked for, with the user's shell as `sshd` would.
pub fn authorized_key(public_key: &str, before: &str) -> String {
    let before = if before.is_empty() { String::new() } else { format!("{before}; ") };
    // In `command="…"` only `\"` is an escape.
    format!(r#"command="cd \"$HOME\" && {before}exec \"${{SHELL:-/bin/sh}}\" -c \"$SSH_ORIGINAL_COMMAND\"" {}"#, public_key.trim_end()) + "\n"
}

/// The scratch home of this test process.
pub fn home() -> &'static Path {
    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    HOME.get_or_init(|| std::env::var_os(MARK).map(PathBuf::from).unwrap_or_else(|| panic!("this test binary has no `test_home::isolate!()`")))
}

#[cfg(windows)]
fn create() -> std::io::Result<PathBuf> {
    let home = std::env::temp_dir().join(format!("codeyard-test-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("AppData").join("Roaming"))?;
    std::fs::create_dir_all(home.join("AppData").join("Local"))?;
    Ok(home)
}

#[cfg(unix)]
use unix::create;

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
    use std::path::{Path, PathBuf};

    /// In `/tmp`: `ssh` keeps its control sockets in the home, and their path has to stay short (macOS's `$TMPDIR` is not).
    const BASE: &str = "/tmp";
    const PREFIX: &str = "cy-test-home-";

    static CREATED_BY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    /// A new folder of this process, for this user only. It is removed when the process exits, and those of runs that were
    /// killed by a later one.
    pub(super) fn create() -> std::io::Result<PathBuf> {
        let base = std::fs::canonicalize(BASE)?;
        remove_abandoned(&base);
        let pid = std::process::id();
        let home = path_of(&base, pid);
        let _ = std::fs::remove_dir_all(&home);
        // Fails for a folder that is there: another user's would not be ours to use.
        std::fs::DirBuilder::new().mode(0o700).create(&home)?;
        CREATED_BY.store(pid, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: `remove_own` is a plain function without arguments that lives as long as the process.
        unsafe { libc::atexit(remove_own) };
        Ok(home)
    }

    fn path_of(base: &Path, pid: u32) -> PathBuf {
        base.join(format!("{PREFIX}{pid}"))
    }

    extern "C" fn remove_own() {
        let pid = std::process::id();
        // A process forked from this one has the handler too, and exits first.
        if CREATED_BY.load(std::sync::atomic::Ordering::Relaxed) != pid {
            return;
        }
        if let Ok(base) = std::fs::canonicalize(BASE) {
            let _ = std::fs::remove_dir_all(path_of(&base, pid));
        }
    }

    fn remove_abandoned(base: &Path) {
        // SAFETY: geteuid has no preconditions and cannot fail.
        let user = unsafe { libc::geteuid() };
        for entry in std::fs::read_dir(base).into_iter().flatten().flatten() {
            let pid = entry.file_name().to_str().and_then(|n| n.strip_prefix(PREFIX)).and_then(|p| p.parse::<i32>().ok()).filter(|p| *p > 0);
            let Some(pid) = pid else { continue };
            // SAFETY: signal 0 sends nothing, it only asks whether the process exists.
            let gone = unsafe { libc::kill(pid, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
            if gone && entry.metadata().is_ok_and(|m| m.is_dir() && m.uid() == user) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

#[cfg(test)]
isolate!();

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_login_shell_reads_and_writes_in_the_scratch_home() {
        std::fs::write(home().join(".profile"), "echo started in $HOME\n").unwrap();
        let out = std::process::Command::new("/bin/sh").args(["-l", "-c", "echo history in $HISTFILE"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), format!("started in {}\nhistory in /dev/null\n", home().display()));
    }

    /// A test that runs its own binary again gives it the same home, which stays when that one exits.
    #[test]
    fn a_test_process_started_by_another_keeps_its_home() {
        let again = std::process::Command::new(std::env::current_exe().unwrap()).arg("--list").output().unwrap();
        assert!(again.status.success() && home().is_dir());
    }

    #[test]
    fn a_public_key_gets_a_command_that_leaves_the_real_home() {
        let line = authorized_key("ssh-ed25519 AAAA me\n", "echo hello");
        assert_eq!(line, "command=\"cd \\\"$HOME\\\" && echo hello; exec \\\"${SHELL:-/bin/sh}\\\" -c \\\"$SSH_ORIGINAL_COMMAND\\\"\" ssh-ed25519 AAAA me\n");
    }
}
