//! Test-only: a test process and everything it starts (shells, daemons, agents, `sshd`) gets a scratch home folder.
//!
//! A login shell started by a test with the developer's own home reads their start files and, when it ends, rewrites their
//! history file. Setting the home where each process is started does not last: the next test forgets it. So
//! [`isolate!`] changes the environment of the test process itself, before its first thread, and all it starts inherit it.
//! `sshd` takes the home of a login from the user database instead: [`sshd_config`] and [`authorized_key`] put that right.
//!
//! `scripts/arch-check.sh` fails for a test binary without `isolate!` and for an `sshd` fixture without the two others;
//! the agent of a debug build refuses to start a program for a test that would still get the real home (`agent::home_guard`).

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Holds the scratch home. A test binary started by a test shares the home of that one, and an agent takes it as the sign that
/// it was started by a test.
pub const MARK: &str = "CODEYARD_TEST_HOME";

/// Toolchains and downloaded crates, not a user's settings: without them no test could build anything offline.
const TOOLCHAIN_FOLDERS: [(&str, &str); 2] = [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")];

/// Codeyard's own settings and state. The system looks their folders up without asking the environment on Windows.
const OWN_FOLDERS: [&str; 2] = ["CODEYARD_CONFIG_DIR", "CODEYARD_STATE_DIR"];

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
    // The mark alone proves nothing: it may name any folder, and `HOME` may have been changed since.
    let given = std::env::var_os(MARK).map(PathBuf::from).filter(|home| is_scratch_home(home));
    let home = given.map_or_else(create, Ok).unwrap_or_else(|e| panic!("no scratch home for the tests: {e}"));
    let mut vars: Vec<(&str, PathBuf)> = vec![(MARK, home.clone()), ("HISTFILE", null_file().into())];
    for (var, folder) in TOOLCHAIN_FOLDERS {
        if let Some(real) = home_of_environment().map(|h| h.join(folder)).filter(|d| std::env::var_os(var).is_none() && d.is_dir()) {
            vars.push((var, real));
        }
    }
    if cfg!(windows) {
        vars.push(("USERPROFILE", home.clone()));
        vars.push(("APPDATA", home.join("AppData").join("Roaming")));
        vars.push(("LOCALAPPDATA", home.join("AppData").join("Local")));
        // An opt-in test asks for empty ones by name (`windows_project_tests`).
        vars.extend(OWN_FOLDERS.iter().filter(|var| std::env::var_os(var).is_none()).map(|var| (*var, home.join(var))));
    }
    if cfg!(unix) || std::env::var_os("HOME").is_some() {
        vars.push(("HOME", home));
    }
    // SAFETY: called before `main` (see `isolate!`): no other thread exists that could read the environment.
    unsafe {
        LEADS_HOME.iter().for_each(|var| std::env::remove_var(var));
        if !cfg!(windows) {
            OWN_FOLDERS.iter().for_each(|var| std::env::remove_var(var));
        }
        vars.iter().for_each(|(var, value)| std::env::set_var(var, value));
    }
}

fn home_of_environment() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn null_file() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

/// `HOME`, `HISTFILE`, the mark and the toolchain folders for the sessions of a test's `sshd`, which sets the home of the user
/// database otherwise. Lines for its configuration file.
pub fn sshd_config() -> String {
    let home = home().display();
    let toolchain: String =
        TOOLCHAIN_FOLDERS.iter().filter_map(|(var, _)| std::env::var_os(var).map(|folder| format!(" \"{var}={}\"", Path::new(&folder).display()))).collect();
    format!("SetEnv \"HOME={home}\" \"{MARK}={home}\" HISTFILE=/dev/null{toolchain}\nPermitUserRC no\n")
}

/// The line of `authorized_keys` for `public_key`. `sshd` starts every command in the home of the user database, whatever
/// `HOME` says; this goes to the scratch home first, runs `before` (shell commands without double quotes, may be empty) and
/// then the command that was asked for, with the user's shell as `sshd` would. The user's start files are not read, which is
/// where `PATH` gets the toolchain: its folders come last here, so nothing of the system is replaced.
pub fn authorized_key(public_key: &str, before: &str) -> String {
    let before = if before.is_empty() { String::new() } else { format!("{before}; ") };
    let toolchain: String = toolchain_programs(std::env::var_os("PATH").as_deref()).iter().map(|dir| format!(":{}", dir.display())).collect();
    // In `command="…"` only `\"` is an escape.
    format!(
        r#"command="cd \"$HOME\" && PATH=\"$PATH{toolchain}\"; {before}exec \"${{SHELL:-/bin/sh}}\" -c \"$SSH_ORIGINAL_COMMAND\"" {}"#,
        public_key.trim_end()
    ) + "\n"
}

/// The folders of `path` that have Cargo and rustup: `~/.cargo/bin`, or a package manager's.
fn toolchain_programs(path: Option<&OsStr>) -> Vec<PathBuf> {
    let folders: Vec<PathBuf> = path.map(|path| std::env::split_paths(path).collect()).unwrap_or_default();
    let mut found: Vec<PathBuf> = ["rustup", "cargo", "rustc"].iter().filter_map(|name| folders.iter().find(|dir| dir.join(name).is_file()).cloned()).collect();
    found.sort();
    found.dedup();
    found
}

/// The scratch home of this test process.
pub fn home() -> &'static Path {
    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    HOME.get_or_init(|| std::env::var_os(MARK).map(PathBuf::from).unwrap_or_else(|| panic!("this test binary has no `test_home::isolate!()`")))
}

/// For a test whose zsh has `home` as its home: Ubuntu's own zshrc sets completion up, and asks a question first where others can
/// write to its folders, as on GitHub's runners. The shell would wait for the answer.
pub fn keep_zsh_from_asking(home: &Path) -> io::Result<()> {
    std::fs::write(home.join(".zshenv"), "skip_global_compinit=1\n")
}

const PREFIX: &str = "cy-test-home-";

static CREATED_BY: AtomicU32 = AtomicU32::new(0);

/// A new folder of this process, for this user only. It is removed when the process exits, or by a later run.
fn create() -> io::Result<PathBuf> {
    let base = os::base()?;
    remove_abandoned(&base);
    let pid = std::process::id();
    let home = path_of(&base, pid);
    let _ = std::fs::remove_dir_all(&home);
    // Fails for a folder that is there: another user's would not be ours to use.
    os::make_private(&home)?;
    CREATED_BY.store(pid, Ordering::Relaxed);
    // SAFETY: `remove_own` is a plain function without arguments that lives as long as the process.
    unsafe { libc::atexit(remove_own) };
    Ok(home)
}

fn path_of(base: &Path, pid: u32) -> PathBuf {
    base.join(format!("{PREFIX}{pid}"))
}

/// Whether `create` made `home`, in the process that started this one. By its name and owner: where it is says nothing, a program in
/// a Windows terminal has another `TEMP` than its test.
fn is_scratch_home(home: &Path) -> bool {
    let named = home.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(PREFIX));
    named && std::fs::symlink_metadata(home).is_ok_and(|m| m.is_dir() && os::is_ours(&m))
}

extern "C" fn remove_own() {
    let pid = std::process::id();
    // A process forked from this one has the handler too, and exits first.
    if CREATED_BY.load(Ordering::Relaxed) != pid {
        return;
    }
    if let Ok(base) = os::base() {
        let _ = std::fs::remove_dir_all(path_of(&base, pid));
    }
}

/// Those of runs that were killed.
fn remove_abandoned(base: &Path) {
    for entry in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let pid = entry.file_name().to_str().and_then(|n| n.strip_prefix(PREFIX)).and_then(|p| p.parse::<i32>().ok()).filter(|p| *p > 0);
        let Some(pid) = pid else { continue };
        if entry.metadata().is_ok_and(|m| m.is_dir() && os::is_ours(&m) && os::is_abandoned(pid, &m)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(unix)]
mod os {
    use std::fs::Metadata;
    use std::io;
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _};
    use std::path::{Path, PathBuf};

    /// `/tmp`: `ssh` keeps its control sockets in the home, and their path has to stay short (macOS's `$TMPDIR` is not).
    pub(super) fn base() -> io::Result<PathBuf> {
        std::fs::canonicalize("/tmp")
    }

    pub(super) fn make_private(home: &Path) -> io::Result<()> {
        std::fs::DirBuilder::new().mode(0o700).create(home)
    }

    pub(super) fn is_ours(folder: &Metadata) -> bool {
        // SAFETY: geteuid has no preconditions and cannot fail.
        folder.uid() == unsafe { libc::geteuid() }
    }

    pub(super) fn is_abandoned(pid: i32, _: &Metadata) -> bool {
        // SAFETY: signal 0 sends nothing, it only asks whether the process exists.
        unsafe { libc::kill(pid, 0) != 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) }
    }
}

#[cfg(windows)]
mod os {
    use std::fs::Metadata;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    /// No test run takes this long.
    const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

    /// The user's own temporary folder, which other users cannot write to.
    pub(super) fn base() -> io::Result<PathBuf> {
        Ok(std::env::temp_dir())
    }

    pub(super) fn make_private(home: &Path) -> io::Result<()> {
        std::fs::create_dir(home)?;
        std::fs::create_dir_all(home.join("AppData").join("Roaming"))?;
        // `TEMP` of the programs in a terminal: the registry has it relative to `USERPROFILE`.
        std::fs::create_dir_all(home.join("AppData").join("Local").join("Temp"))
    }

    pub(super) fn is_ours(_: &Metadata) -> bool {
        true
    }

    /// By age: a test run that fails ends with `ExitProcess`, which runs no `atexit` handler.
    pub(super) fn is_abandoned(_: i32, folder: &Metadata) -> bool {
        folder.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age > ABANDONED_AFTER))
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

    /// What this binary has for `HOME`, `HISTFILE` and the mark when it is started again with these for `HOME` and the mark.
    fn homes_of_another(started_with: &Path, mark: &Path) -> Vec<String> {
        let mut again = std::process::Command::new(std::env::current_exe().unwrap());
        again.args(["--exact", "tests::shows_its_home", "--ignored", "--nocapture"]);
        let out = again.env("HOME", started_with).env("HISTFILE", started_with.join("history")).env(MARK, mark).output().unwrap();
        assert!(out.status.success());
        let out = String::from_utf8(out.stdout).unwrap();
        out.lines().filter_map(|l| l.split_once("home: ")).map(|(_, home)| home.to_string()).collect()
    }

    #[test]
    #[ignore = "run by the tests below, in a process of its own"]
    fn shows_its_home() {
        for var in ["HOME", "HISTFILE", MARK] {
            println!("\nhome: {}", std::env::var(var).unwrap());
        }
    }

    /// A test that runs its own binary again gives it the same home, which stays when that one exits.
    #[test]
    fn a_test_process_started_by_another_keeps_its_home() {
        let own = home().to_str().unwrap();
        assert_eq!(homes_of_another(home(), home()), [own, "/dev/null", own]);
        assert!(home().is_dir());
    }

    #[test]
    fn a_mark_does_not_vouch_for_another_home() {
        let users = home().join("a-user");
        std::fs::create_dir_all(&users).unwrap();
        let own = home().to_str().unwrap();
        assert_eq!(homes_of_another(&users, home()), [own, "/dev/null", own], "the mark is right, the home is not");
        let homes = homes_of_another(&users, &users);
        assert!(homes[0].contains(PREFIX) && !homes[0].starts_with(own), "the mark names the user's home: {homes:?}");
        assert_eq!(homes, [homes[0].as_str(), "/dev/null", &homes[0]]);
        assert!(!Path::new(&homes[0]).exists(), "removed when that process ended");
    }

    /// A terminal on Windows gets `TEMP` from the registry, relative to the scratch home, so a test binary started in it finds the
    /// home of its test outside its own temporary folder.
    #[test]
    fn a_scratch_home_is_known_wherever_the_temporary_folder_is() {
        let elsewhere = home().join(format!("{PREFIX}1"));
        std::fs::create_dir_all(&elsewhere).unwrap();
        let given = elsewhere.to_str().unwrap();
        assert_eq!(homes_of_another(&elsewhere, &elsewhere), [given, "/dev/null", given]);
        assert!(elsewhere.is_dir(), "it belongs to the process that made it");
    }

    #[test]
    fn a_public_key_gets_a_command_that_leaves_the_real_home() {
        let line = authorized_key("ssh-ed25519 AAAA me\n", "echo hello");
        assert!(line.starts_with("command=\"cd \\\"$HOME\\\" && PATH=\\\"$PATH"), "{line}");
        assert!(line.ends_with("; echo hello; exec \\\"${SHELL:-/bin/sh}\\\" -c \\\"$SSH_ORIGINAL_COMMAND\\\"\" ssh-ed25519 AAAA me\n"), "{line}");
        let cargo = std::env::split_paths(&std::env::var_os("PATH").unwrap()).find(|dir| dir.join("cargo").is_file());
        assert!(cargo.is_none_or(|dir| line.contains(&format!(":{}", dir.display()))), "{line}");
    }

    #[test]
    fn the_toolchain_is_found_where_a_package_manager_put_it() {
        let folder = |name: &str, programs: &[&str]| {
            let dir = home().join("toolchains").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            programs.iter().for_each(|program| std::fs::write(dir.join(program), "").unwrap());
            dir
        };
        let (cargo, brew, none) = (folder("cargo-bin", &["cargo", "rustc"]), folder("brew", &["rustup", "cargo"]), folder("none", &["git"]));
        let path = std::env::join_paths([&none, &cargo, &brew]).unwrap();
        assert_eq!(toolchain_programs(Some(&path)), [brew, cargo]);
        assert!(toolchain_programs(None).is_empty());
    }
}
