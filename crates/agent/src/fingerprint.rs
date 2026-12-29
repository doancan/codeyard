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
    // Windows gives a file the creation time of the one that had its name seconds ago, so there a move can change the entry's own.
    let mut seen = if cfg!(windows) && depth == 0 { Vec::new() } else { identity(&meta) };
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
fn identity(meta: &fs::Metadata) -> Vec<u8> {
    use std::os::unix::fs::MetadataExt;
    [meta.dev().to_le_bytes(), meta.ino().to_le_bytes()].concat()
}

/// Windows: see `file_id`.
#[cfg(not(unix))]
fn identity(meta: &fs::Metadata) -> Vec<u8> {
    let created = meta.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    created.as_nanos().to_le_bytes().to_vec()
}

/// Take `path` away if its fingerprint is still `expected`; otherwise `Conflict`, naming where the entry is.
///
/// It goes to `folder`, where `set_aside` keeps deleted entries: the answer is its place there. Where that cannot be done (another
/// disk) it is deleted for good, and the answer is `None`. In both cases it leaves its name first and is compared after that, so
/// an edit made while the comparison was running is found, and the entry goes back.
pub(super) fn take_back(path: &Path, expected: u64, home: &Path, folder: &Path, now: Duration) -> Result<Option<PathBuf>, Error> {
    protect(path, home)?;
    let current = of(path)?;
    if current != expected {
        return Err(changed(path, current));
    }
    match set_aside::keep(path, home, folder, now) {
        Ok(kept) => return_if_changed(&kept, path, expected).map(|()| Some(kept)),
        Err(e @ Error::NotFound(_)) => Err(e),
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
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    loop {
        let hidden = parent.join(format!(".codeyard-undo-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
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
