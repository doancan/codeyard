//! Where config and state live, and the one-time move from the app's old folder name.

use super::*;

/// The app's old name: config and state folders are moved to the new name on first launch.
const LEGACY_APP_DIR: &str = "codeapp";

/// Move config and state folders left under the old name (`codeapp`) to the new name. Only if the new
/// folder doesn't exist and the path wasn't overridden by an env var; `rename` within the same parent.
pub fn migrate_legacy_dirs() {
    let dirs = [settings::config_dir(), state_path().and_then(|p| p.parent().map(|d| d.to_path_buf()))];
    for new in dirs.into_iter().flatten() {
        if new.file_name().and_then(|n| n.to_str()) != Some(host::ssh::APP_DIR) {
            continue; // CODEYARD_CONFIG_DIR / CODEYARD_STATE_DIR
        }
        if let Err(e) = move_legacy_dir(&new) {
            crate::diagnostics::log::warn("files", format_args!("could not move the old {LEGACY_APP_DIR} folder to {}: {e}", new.display()));
        }
    }
}

/// Move the old-named folder next to `new` into `new` (if `new` is absent). Returns `true` if moved.
pub(crate) fn move_legacy_dir(new: &std::path::Path) -> std::io::Result<bool> {
    let old = new.with_file_name(LEGACY_APP_DIR);
    if !old.is_dir() || new.exists() {
        return Ok(false);
    }
    std::fs::rename(&old, new).map(|_| true)
}

/// Crash report folder: `crashes/` under the state folder.
pub(crate) fn crash_dir() -> Option<std::path::PathBuf> {
    state_path()?.parent().map(|d| d.join("crashes"))
}

/// Can be redirected with `CODEYARD_STATE_DIR` (so measurement scripts and
/// experiments don't pollute the user's recents list).
pub(crate) fn state_path() -> Option<std::path::PathBuf> {
    if let Some(dir) = std::env::var_os("CODEYARD_STATE_DIR") {
        return Some(std::path::PathBuf::from(dir).join("state.db"));
    }
    dirs::state_dir().or_else(dirs::data_local_dir).map(|d| d.join(host::ssh::APP_DIR).join("state.db"))
}
