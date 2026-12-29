//! Whether an entry is still as it was left: undoing a create or a copy removes it only then.

use std::fs;
use std::io;
use std::path::Path;

use proto::{Error, content_hash};

use super::fileops::{MAX_DEPTH, MAX_ENTRIES, remove_tree};
use super::{map_err, protect};

/// A value for everything at `path`: names, kinds, sizes, modification times, identities and link targets, never following a
/// link. Contents are not read. A folder's own times are left out: adding an entry and taking it away again changes nothing.
pub(super) fn of(path: &Path) -> Result<u64, Error> {
    let mut remaining = MAX_ENTRIES;
    walk(path, 0, &mut remaining).map_err(|e| map_err(path, e))
}

fn walk(path: &Path, depth: usize, remaining: &mut usize) -> io::Result<u64> {
    if depth > MAX_DEPTH || *remaining == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the folder is too deep or has too many entries to compare"));
    }
    *remaining -= 1;
    let meta = fs::symlink_metadata(path)?;
    let mut seen = identity(&meta);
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

/// Remove `path` for good if its fingerprint is still `expected`; otherwise `Conflict`, and nothing is touched.
pub(super) fn delete_unchanged(path: &Path, expected: u64, home: &Path) -> Result<(), Error> {
    protect(path, home)?;
    let current = of(path)?;
    if current != expected {
        return Err(Error::Conflict { path: path.display().to_string(), current_hash: current });
    }
    // Copies keep the modes of what they were made from, so a folder in it may be read-only.
    remove_tree(path).map_err(|e| map_err(path, e))
}

#[cfg(test)]
#[path = "fingerprint_tests.rs"]
mod tests;
