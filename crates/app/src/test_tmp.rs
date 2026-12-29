//! Test-only: the folder every test puts its scratch files in. One per test process, inside the system temporary folder;
//! on Unix it is removed when the process exits, and the folders of earlier runs that did not remove theirs (killed, or on
//! Windows) are removed by the next run. Without this, every run left hundreds of folders behind.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Short on purpose: Unix socket paths under it must stay below the platform's limit (104 bytes on macOS).
const PREFIX: &str = "cyt-";
/// The file that marks a folder as one of ours: a folder of another program that happens to share the name is left alone.
const MARK: &str = ".codeyard-test";

static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// This process's folder, created on first use.
pub(crate) fn root() -> PathBuf {
    ROOT.get_or_init(|| {
        let base = std::env::temp_dir();
        remove_abandoned(&base);
        let root = base.join(format!("{PREFIX}{}", std::process::id()));
        std::fs::create_dir_all(&root)
            .and_then(|()| std::fs::write(root.join(MARK), ""))
            .unwrap_or_else(|e| panic!("cannot create the test folder {}: {e}", root.display()));
        remove_at_exit();
        // What an undo takes away goes here, not to the folder of deleted files in the home of whoever runs the tests.
        // SAFETY: set once, before any test of an undo; only the agent in this process reads it.
        unsafe { std::env::set_var("CODEYARD_DELETED_DIR", root.join("deleted")) };
        root
    })
    .clone()
}

/// Removes the marked folders of test processes that no longer run; the ones of runs still going are left alone.
fn remove_abandoned(base: &Path) {
    let Ok(entries) = std::fs::read_dir(base) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.strip_prefix(PREFIX)).and_then(|p| p.parse::<u32>().ok()) else { continue };
        if pid != std::process::id() && entry.path().join(MARK).is_file() && !crate::crash::session::process_alive_for_test(pid) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(unix)]
fn remove_at_exit() {
    extern "C" fn remove() {
        if let Some(root) = ROOT.get() {
            let _ = std::fs::remove_dir_all(root);
        }
    }
    // SAFETY: `remove` is a plain function that touches only the finished `ROOT`; it runs once, as the process exits.
    unsafe {
        libc::atexit(remove);
    }
}

#[cfg(not(unix))]
fn remove_at_exit() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_of_finished_runs_are_removed_and_running_ones_kept() {
        let base = root().join("abandoned");
        let finished = std::process::Command::new("true").spawn().and_then(|mut c| c.wait().map(|_| c.id())).unwrap_or(u32::MAX);
        let (gone, mine, other) = (base.join(format!("{PREFIX}{finished}")), base.join(format!("{PREFIX}{}", std::process::id())), base.join("cyt-notes"));
        for dir in [&gone, &mine, &other] {
            std::fs::create_dir_all(dir.join("inner")).unwrap();
            std::fs::write(dir.join(MARK), "").unwrap();
        }
        remove_abandoned(&base);
        assert!(!gone.exists(), "a finished run's folder is removed");
        assert!(mine.exists() && other.exists(), "a running process's folder and other names stay");

        let unmarked = root().join("unmarked").join(format!("{PREFIX}{finished}"));
        std::fs::create_dir_all(&unmarked).unwrap();
        remove_abandoned(unmarked.parent().unwrap());
        assert!(unmarked.exists(), "a folder without the mark is not ours");
    }
}
