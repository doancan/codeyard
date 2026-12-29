//! Entries kept for a while instead of being deleted: a delete over SSH (`Request::SetAside`) and the undo of a create or a copy
//! (`Request::DeleteUnchanged`) move them to `<folder>/<id>/<name>`. The folder is `~/.cache/codeyard/deleted` (`CODEYARD_DELETED_DIR` names another). See
//! docs/decisions/0007-deleted-files-on-ssh-hosts.md.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use proto::Error;

use super::fileops::{remove_in, rename_exclusive};
use super::{map_err, protect};

/// Limits of what is kept: older entries go, then the oldest ones until the rest fits.
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const MAX_BYTES: u64 = 1 << 30;
/// An entry this young stays even over `MAX_BYTES`: else undoing the delete of something large would fail at once.
const GRACE: Duration = Duration::from_secs(10 * 60);
/// An entry being removed: whoever restores or removes it at the same time finds it whole or not at all.
const PURGE: &str = "purge-";

static NEXT: AtomicU64 = AtomicU64::new(0);
/// When this process first kept an entry.
static STARTED: OnceLock<Instant> = OnceLock::new();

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
    STARTED.get_or_init(Instant::now);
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

/// How long this process has been keeping entries, by a clock that is never set; the longest time if it has not.
pub(super) fn running() -> Duration {
    STARTED.get().map_or(Duration::MAX, Instant::elapsed)
}

/// Remove what is past the limits, oldest first. Another client may be doing the same: what is already gone is no error.
/// Only entries named as `keep` names them are looked at, no link is followed, and nothing outside `folder` is touched.
/// `running` (see there) is the most an entry of this process can have aged, however far the clock was put forward.
pub(super) fn clean(folder: &Path, now: Duration, running: Duration) -> Result<(), Error> {
    let dir = match open_ours(folder) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(map_err(folder, e)),
    };
    let mut kept = Vec::new();
    // One that cannot be removed does not keep the others.
    let mut first_error = None;
    for entry in dir.entries().map_err(|e| map_err(folder, e))? {
        let Ok(entry) = entry else { continue };
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = folder.join(&name);
        if name.strip_prefix(PURGE).and_then(stamp).is_some() {
            // Left by a cleaning that was cut off.
            if let Err(e) = retry_while_busy(|| remove_in(&dir, &path)) {
                first_error = first_error.or(Some(map_err(&path, e)));
            }
        } else if let Some(stamp) = stamp(&name) {
            kept.push((stamp, name, size(&path)));
        }
    }
    kept.sort();
    // One that is over the limit alone is not counted: it goes itself instead of pushing out all the others.
    let mut total = kept.iter().map(|(_, _, size)| *size).filter(|size| *size <= MAX_BYTES).fold(0u64, u64::saturating_add);
    for ((at, process), name, size) in kept {
        let age = now.saturating_sub(at).min(if process == u64::from(std::process::id()) { running } else { Duration::MAX });
        let restored = age > GRACE && fs::read_dir(folder.join(&name)).is_ok_and(|mut inside| inside.next().is_none());
        let too_much = age > GRACE && (size > MAX_BYTES || total > MAX_BYTES);
        if !(age > MAX_AGE || restored || too_much) {
            continue;
        }
        let going = format!("{PURGE}{name}");
        let removed = match retry_while_busy(|| dir.rename(&name, &dir, &going)) {
            Ok(()) => retry_while_busy(|| remove_in(&dir, &folder.join(&going))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
        match removed {
            Ok(()) if size <= MAX_BYTES => total = total.saturating_sub(size),
            Ok(()) => {}
            Err(e) => first_error = first_error.or(Some(map_err(&folder.join(name), e))),
        }
    }
    first_error.map_or(Ok(()), Err)
}

/// Windows does not rename a folder while another client that measures it has something in it open. Two clients can also claim the
/// same entry there, as a rename that has found it goes on after the other's; the one that removes it second is refused until it
/// is gone.
fn retry_while_busy(change: impl Fn() -> io::Result<()>) -> io::Result<()> {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_DIR_NOT_EMPTY: i32 = 145;
    for _ in 0..50 {
        match change() {
            Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_DIR_NOT_EMPTY)) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            other => return other,
        }
    }
    change()
}

/// The time and the process in a name `keep` made: `<milliseconds>-<process>-<count>`.
fn stamp(name: &str) -> Option<(Duration, u64)> {
    let mut parts = name.split('-').map(|part| part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse::<u64>().ok()).flatten());
    let (at, process, _count) = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then(|| (Duration::from_millis(at), process))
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
    let dir = open_ours(folder)?;
    #[cfg(unix)]
    super::fileops::owner_only(&dir)?;
    #[cfg(not(unix))]
    drop(dir);
    Ok(())
}

/// Open `folder`, which has to be a real folder, not a link to one, that belongs to this user.
fn open_ours(folder: &Path) -> io::Result<Dir> {
    let refused = || io::Error::new(io::ErrorKind::PermissionDenied, "not a folder of this user");
    let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) else { return Err(refused()) };
    let parent = Dir::open_ambient_dir(parent, cap_std::ambient_authority())?;
    if !parent.symlink_metadata(name)?.is_dir() {
        return Err(refused());
    }
    let dir = parent.open_dir_nofollow(name)?;
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions.
        if dir.dir_metadata()?.uid() != unsafe { libc::geteuid() } {
            return Err(refused());
        }
    }
    Ok(dir)
}

#[cfg(unix)]
fn private_dir(path: &Path) -> io::Result<()> {
    std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(path)
}

/// Windows: a folder in the user's profile is the user's own.
#[cfg(not(unix))]
fn private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

#[cfg(test)]
#[path = "set_aside_tests.rs"]
mod tests;
