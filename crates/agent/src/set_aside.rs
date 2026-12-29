//! Deleted entries kept for a while (`Request::SetAside`): a delete over SSH moves them to `<folder>/<id>/<name>`, so it can be
//! undone. The folder is `~/.cache/codeyard/deleted` (`CODEYARD_DELETED_DIR` names another). See
//! docs/decisions/0007-deleted-files-on-ssh-hosts.md.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use proto::Error;

use super::fileops::{remove_tree, rename_exclusive};
use super::{map_err, protect};

/// Limits of what is kept: older entries go, then the oldest ones until the rest fits.
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const MAX_BYTES: u64 = 1 << 30;
/// An entry this young stays even over `MAX_BYTES`: else undoing the delete of something large would fail at once.
const GRACE: Duration = Duration::from_secs(10 * 60);
/// An entry being removed: whoever restores or removes it at the same time finds it whole or not at all.
const PURGE: &str = "purge-";

static NEXT: AtomicU64 = AtomicU64::new(0);

pub(super) fn folder(home: &Path) -> PathBuf {
    std::env::var_os("CODEYARD_DELETED_DIR").filter(|dir| !dir.is_empty()).map_or_else(|| home.join(".cache/codeyard/deleted"), PathBuf::from)
}

/// Time since the epoch by this machine's clock.
pub(super) fn now() -> Duration {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default()
}

/// Move `path` into `folder` and say where it is now. Refused like a delete for home and its parents, and for `folder` itself,
/// what is in it and what holds it. Nothing changes on failure (another disk, no permission).
pub(super) fn keep(path: &Path, home: &Path, folder: &Path, now: Duration) -> Result<PathBuf, Error> {
    protect(path, home)?;
    let name = path.file_name().ok_or_else(|| Error::PermissionDenied(path.display().to_string()))?;
    make_folder(folder).map_err(|e| map_err(folder, e))?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let entry = fs::canonicalize(parent).map_err(|e| map_err(parent, e))?.join(name);
    let kept = fs::canonicalize(folder).map_err(|e| map_err(folder, e))?;
    if kept.starts_with(&entry) || entry.starts_with(&kept) {
        return Err(Error::Unsupported(format!("{} belongs to the folder of deleted files", path.display())));
    }
    for _ in 0..100 {
        let place = folder.join(format!("{}-{}-{}", now.as_millis(), std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match private_dir(&place) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(map_err(&place, e)),
            Ok(()) => {}
        }
        let to = place.join(name);
        return match rename_exclusive(path, &to) {
            Ok(()) => Ok(to),
            Err(e) => {
                // Empty: only a folder that holds nothing can be removed this way.
                let _ = fs::remove_dir(&place);
                Err(map_err(path, e))
            }
        };
    }
    Err(Error::Other("could not make a place for the deleted files".into()))
}

/// Remove what is past the limits, oldest first. Another client may be doing the same: what is already gone is no error.
/// Only entries named as `keep` names them are looked at, no link is followed, and nothing outside `folder` is touched.
pub(super) fn clean(folder: &Path, now: Duration) -> Result<(), Error> {
    match is_ours(folder) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(map_err(folder, e)),
    }
    let mut kept = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| map_err(folder, e))? {
        let Ok(entry) = entry else { continue };
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
        let path = entry.path();
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        if name.strip_prefix(PURGE).and_then(stamp).is_some() {
            // Left by a cleaning that was cut off.
            remove_tree(&path).map_err(|e| map_err(&path, e))?;
        } else if let Some(at) = stamp(&name) {
            kept.push((at, name, path));
        }
    }
    kept.sort();
    let sizes: Vec<u64> = kept.iter().map(|(_, _, path)| size(path)).collect();
    let mut total = sizes.iter().fold(0u64, |sum, size| sum.saturating_add(*size));
    let mut first_error = None;
    for ((at, name, path), size) in kept.into_iter().zip(sizes) {
        let age = now.saturating_sub(at);
        let restored = age > GRACE && fs::read_dir(&path).is_ok_and(|mut inside| inside.next().is_none());
        if !(age > MAX_AGE || restored || total > MAX_BYTES && age > GRACE) {
            continue;
        }
        let going = folder.join(format!("{PURGE}{name}"));
        let removed = match rename_exclusive(&path, &going) {
            Ok(()) => remove_tree(&going),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        match removed {
            Ok(()) => total = total.saturating_sub(size),
            // One that cannot be removed does not keep the others.
            Err(e) => first_error = first_error.or(Some(map_err(&path, e))),
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// The time in a name `keep` made: `<milliseconds>-<process>-<count>`.
fn stamp(name: &str) -> Option<Duration> {
    let mut parts = name.split('-').map(|part| part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse::<u64>().ok()).flatten());
    let (at, _process, _count) = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then(|| Duration::from_millis(at))
}

/// Bytes under `path`, no link followed; what cannot be read counts for nothing.
fn size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    let Ok(entries) = fs::read_dir(path) else { return 0 };
    entries.flatten().fold(0, |sum: u64, entry| sum.saturating_add(size(&entry.path())))
}

fn make_folder(folder: &Path) -> io::Result<()> {
    if let Some(parent) = folder.parent() {
        fs::create_dir_all(parent)?;
    }
    match private_dir(folder) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    is_ours(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if fs::symlink_metadata(folder)?.permissions().mode() & 0o777 != 0o700 {
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// A real folder, not a link to one, that belongs to this user.
fn is_ours(folder: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(folder)?;
    #[cfg(unix)]
    let own = {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions.
        meta.uid() == unsafe { libc::geteuid() }
    };
    #[cfg(not(unix))]
    let own = true;
    if meta.is_dir() && own { Ok(()) } else { Err(io::Error::new(io::ErrorKind::PermissionDenied, "not a folder of this user")) }
}

fn private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    fs::create_dir(path)
}

#[cfg(test)]
#[path = "set_aside_tests.rs"]
mod tests;
