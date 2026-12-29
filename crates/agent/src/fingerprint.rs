//! Whether an entry is still as it was left: undoing a create or a copy takes it away only then.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use proto::{Error, content_hash};

use super::fileops::{MAX_DEPTH, MAX_ENTRIES, remove_tree, rename_exclusive};
use super::{map_err, protect, set_aside};

/// A value for everything at `path`: names, kinds, sizes, modification times, identities and link targets, never following a
/// link. Contents are not read. A folder's own times are left out: adding an entry and taking it away again changes nothing.
pub(super) fn of(path: &Path) -> Result<u64, Error> {
    compute(path).map_err(|e| map_err(path, e))
}

pub(super) fn compute(path: &Path) -> io::Result<u64> {
    let mut remaining = MAX_ENTRIES;
    walk(path, 0, &mut remaining)
}

fn walk(path: &Path, depth: usize, remaining: &mut usize) -> io::Result<u64> {
    if depth > MAX_DEPTH || *remaining == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the folder is too deep or has too many entries to compare"));
    }
    *remaining -= 1;
    let meta = fs::symlink_metadata(path)?;
    let mut seen = identity(path, &meta)?;
    if meta.is_dir() {
        seen.push(b'd');
        let mut entries: Vec<_> = fs::read_dir(path)?.map(|entry| entry.map(|e| e.file_name())).collect::<io::Result<_>>()?;
        entries.sort();
        for name in entries {
            let child = walk(&path.join(&name), depth + 1, remaining)?;
            // Hashed on its own, so no name can pass for the value next to it.
            seen.extend(content_hash(name.as_encoded_bytes()).to_le_bytes());
            seen.extend(child.to_le_bytes());
        }
    } else {
        seen.push(if meta.file_type().is_symlink() { b'l' } else { b'f' });
        seen.extend(meta.len().to_le_bytes());
        let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
        seen.extend(modified.as_nanos().to_le_bytes());
        if meta.file_type().is_symlink() {
            seen.extend(fs::read_link(path)?.as_os_str().as_encoded_bytes());
        }
    }
    Ok(content_hash(&seen))
}

#[cfg(unix)]
fn identity(_: &Path, meta: &fs::Metadata) -> io::Result<Vec<u8>> {
    use std::os::unix::fs::MetadataExt;
    Ok([meta.dev().to_le_bytes(), meta.ino().to_le_bytes()].concat())
}

/// The creation time would not do: Windows gives a file the one of the file that had its name until seconds ago.
#[cfg(not(unix))]
fn identity(path: &Path, _: &fs::Metadata) -> io::Result<Vec<u8>> {
    Ok(super::file_identity::entry(path)?.to_le_bytes().to_vec())
}

/// Take `path` away if its fingerprint is still `expected`; otherwise `Conflict`, naming where the entry is.
///
/// It goes to `folder`, where `set_aside` keeps deleted entries: the answer is its place there. Where that cannot be done (another
/// disk) nothing is touched and the answer is `Unsupported` with the reason, unless `for_good` allows deleting it for good (`None`):
/// the comparison misses an edit of the same length within one tick of the file system's clock (2 s on FAT). In both cases it leaves its name first and is compared after that, so
/// an edit made while the comparison was running is found, and the entry goes back.
pub(super) fn take_back(path: &Path, expected: u64, for_good: bool, home: &Path, folder: &Path, now: Duration) -> Result<Option<PathBuf>, Error> {
    protect(path, home)?;
    let current = of(path)?;
    if current != expected {
        return Err(changed(path, current));
    }
    match set_aside::keep(path, home, folder, now) {
        Ok(kept) => return_if_changed(&kept, path, expected).map(|()| Some(kept)),
        Err(e @ Error::NotFound(_)) => Err(e),
        Err(why) if !for_good => {
            may_leave(path)?;
            Err(Error::Unsupported(if let Error::Unsupported(why) = why { why } else { why.to_string() }))
        }
        Err(_) => {
            let hidden = hide(path)?;
            return_if_changed(&hidden, path, expected)?;
            // A program that had a file open goes on writing to it. What it wrote during the first comparison is found here; what
            // it writes after this one is lost.
            return_if_changed(&hidden, path, expected)?;
            // Copies keep the modes of what they were made from, so a folder in it may be read-only.
            remove_tree(&hidden).map_err(|e| map_err(&hidden, e))?;
            Ok(None)
        }
    }
}

/// Whether the folder of `path` lets go of it: if not, deleting it for good would fail as well, and nobody has to be asked.
#[cfg(unix)]
fn may_leave(path: &Path) -> Result<(), Error> {
    use std::os::unix::ffi::OsStrExt;
    let parent = std::ffi::CString::new(parent(path).as_os_str().as_bytes()).map_err(|e| map_err(path, e.into()))?;
    // SAFETY: a string that ends in NUL and lives through the call.
    if unsafe { libc::access(parent.as_ptr(), libc::W_OK | libc::X_OK) } == 0 { Ok(()) } else { Err(map_err(path, io::Error::last_os_error())) }
}

/// Windows says so only when it is tried.
#[cfg(not(unix))]
fn may_leave(_: &Path) -> Result<(), Error> {
    Ok(())
}

fn parent(path: &Path) -> &Path {
    path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."))
}

/// `at` is what was at `path` a moment ago: unless it is still as `expected`, back it goes, and where the name was taken
/// meanwhile, both stay.
fn return_if_changed(at: &Path, path: &Path, expected: u64) -> Result<(), Error> {
    let current = of(at);
    if current.as_ref().is_ok_and(|value| *value == expected) {
        return Ok(());
    }
    match (rename_exclusive(at, path), current) {
        (Ok(()), Err(e)) => Err(e),
        (Ok(()), Ok(value)) => Err(changed(path, value)),
        (Err(_), value) => Err(changed(at, value.unwrap_or_default())),
    }
}

fn changed(place: &Path, current_hash: u64) -> Error {
    Error::Conflict { path: place.display().to_string(), current_hash }
}

/// Give `path` a name of its own beside it.
fn hide(path: &Path) -> Result<PathBuf, Error> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let hidden = parent(path).join(format!(".codeyard-undo-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match rename_exclusive(path, &hidden) {
            Ok(()) => return Ok(hidden),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(map_err(path, e)),
        }
    }
}

#[cfg(test)]
#[path = "fingerprint_tests.rs"]
mod tests;
