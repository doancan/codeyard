//! Filesystem-native, exclusive publication for Explorer moves and recursive copies.

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[cfg(unix)]
use cap_fs_ext::DirExt;
use cap_std::fs::Dir;
use proto::Error;

use super::map_err;

static NEXT_COPY: AtomicU64 = AtomicU64::new(0);
pub(super) const MAX_DEPTH: usize = 128;
pub(super) const MAX_ENTRIES: usize = 100_000;

/// Unlike `std::fs::rename` on Unix, this operation cannot replace an entry that
/// appears after the caller checked the destination. Unsupported filesystems fail closed.
pub fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let from = CString::new(from.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let to = CString::new(to.as_os_str().as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: both C strings are valid for the call. The exclusive flag is
        // enforced in the filesystem operation, rather than in a preceding stat.
        #[cfg(target_os = "macos")]
        let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
        #[cfg(target_os = "linux")]
        // musl does not export the libc wrapper; use the kernel operation on
        // both glibc and static agents so publication has identical semantics.
        let result = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, from.as_ptr(), libc::AT_FDCWD, to.as_ptr(), libc::RENAME_NOREPLACE) };
        if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
        let wide = |path: &Path| -> io::Result<Vec<u16>> {
            let absolute = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir()?.join(path) };
            let parent = absolute.parent().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
            let name = absolute.file_name().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
            // Canonicalize the parent for extended-length paths; canonicalizing
            // the entry itself would resolve a symlink we must move unchanged.
            Ok(fs::canonicalize(parent)?.join(name).as_os_str().encode_wide().chain(Some(0)).collect())
        };
        let from = wide(from)?;
        let to = wide(to)?;
        if from[..from.len() - 1].contains(&0) || to[..to.len() - 1].contains(&0) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        // SAFETY: NUL-terminated UTF-16 strings live through the call. Zero flags
        // deliberately excludes MOVEFILE_REPLACE_EXISTING and cross-volume copies.
        if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (from, to);
        Err(io::Error::new(io::ErrorKind::Unsupported, "exclusive rename is unavailable"))
    }
}

pub(super) fn copy(from: &Path, to: &Path) -> Result<u64, Error> {
    copy_cancellable(from, to, &AtomicBool::new(false))
}

/// Copy without replacing anything; answers the `fingerprint` of the copy. It is taken before the copy has its name, so nobody
/// else's change can be in it.
pub(super) fn copy_cancellable(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<u64, Error> {
    let source = fs::symlink_metadata(from).map_err(|e| map_err(from, e))?;
    match fs::symlink_metadata(to) {
        Ok(_) => return Err(Error::AlreadyExists(to.display().to_string())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(map_err(to, e)),
    }
    let parent = to.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let parent = fs::canonicalize(parent).map_err(|e| map_err(parent, e))?;
    if source.is_dir() {
        let source_path = fs::canonicalize(from).map_err(|e| map_err(from, e))?;
        if parent.starts_with(&source_path) {
            return Err(Error::PermissionDenied("a folder cannot be copied into itself".into()));
        }
    }
    // Reserve a sibling with an exclusive create, populate it privately, then publish.
    // The destination stays absent until the whole operation succeeds.
    for _ in 0..100 {
        let stage = parent.join(format!(".codeyard-copy-{}-{}", std::process::id(), NEXT_COPY.fetch_add(1, Ordering::Relaxed)));
        let file = match reserve(from, &stage, &source) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(map_err(&stage, e)),
            Ok(file) => file,
        };
        let mut remaining = MAX_ENTRIES;
        let result = populate(from, &stage, &source, file, 0, &mut remaining, cancel).and_then(|()| {
            check_cancel(cancel)?;
            let as_left = super::fingerprint::compute(&stage)?;
            rename_exclusive(&stage, to).map(|()| as_left)
        });
        if result.is_err() {
            // Only our exclusively reserved staging entry is removed. In particular,
            // never remove the requested destination after a conflicting publication.
            if let Err(cleanup) = remove_tree(&stage) {
                return Err(Error::Other(format!(
                    "{}; could not remove {}: {cleanup}",
                    result.err().map_or(String::new(), |e| e.to_string()),
                    stage.display()
                )));
            }
        }
        return result.map_err(|e| if e.kind() == io::ErrorKind::Interrupted && cancel.load(Ordering::Acquire) { Error::Cancelled } else { map_err(to, e) });
    }
    Err(Error::Other("could not reserve a temporary copy".into()))
}

fn reserve(from: &Path, to: &Path, meta: &fs::Metadata) -> io::Result<Option<fs::File>> {
    if meta.file_type().is_symlink() {
        let target = fs::read_link(from)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, to).map(|()| None)
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
            if meta.file_type().is_symlink_dir() { symlink_dir(target, to) } else { symlink_file(target, to) }.map(|()| None)
        }
    } else if meta.is_dir() {
        fs::create_dir(to).map(|()| None)
    } else if meta.is_file() {
        fs::OpenOptions::new().write(true).create_new(true).open(to).map(Some)
    } else {
        Err(io::Error::new(io::ErrorKind::Unsupported, "only regular files, folders and symlinks can be copied"))
    }
}

fn populate(from: &Path, to: &Path, meta: &fs::Metadata, file: Option<fs::File>, depth: usize, remaining: &mut usize, cancel: &AtomicBool) -> io::Result<()> {
    check_cancel(cancel)?;
    if depth > MAX_DEPTH || *remaining == 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "copy exceeds the folder depth or entry limit"));
    }
    *remaining -= 1;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_dir() {
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let source = entry.path();
            let dest = to.join(entry.file_name());
            let child_meta = fs::symlink_metadata(&source)?;
            let file = reserve(&source, &dest, &child_meta)?;
            populate(&source, &dest, &child_meta, file, depth + 1, remaining, cancel)?;
        }
    } else {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let mut source = options.open(from)?;
        if !source.metadata()?.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "source is no longer a regular file"));
        }
        let mut dest = file.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing reserved copy handle"))?;
        let mut chunk = vec![0u8; 256 * 1024];
        loop {
            check_cancel(cancel)?;
            let read = source.read(&mut chunk)?;
            if read == 0 {
                break;
            }
            dest.write_all(&chunk[..read])?;
        }
        dest.flush()?;
        dest.set_permissions(meta.permissions())?;
        return dest.sync_all();
    }
    fs::set_permissions(to, meta.permissions())
}

fn check_cancel(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(Ordering::Acquire) { Err(io::Error::new(io::ErrorKind::Interrupted, "copy cancelled")) } else { Ok(()) }
}

/// Remove `path` and what is in it, read-only folders too, following no link. What is gone already, removed by someone else at
/// the same time, is no error.
pub(super) fn remove_tree(path: &Path) -> io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    remove_in(&Dir::open_ambient_dir(parent, cap_std::ambient_authority())?, path)
}

/// `remove_tree` for an entry of the open folder `parent`. Each folder is opened as itself, never through a link, and everything
/// in it is reached from that handle: a folder swapped for a link meanwhile cannot lead the removal out of the tree.
#[cfg(unix)]
pub(super) fn remove_in(parent: &Dir, path: &Path) -> io::Result<()> {
    let name = path.file_name().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    gone_is_removed(remove_entry(parent, name))
}

#[cfg(unix)]
fn remove_entry(parent: &Dir, name: &std::ffi::OsStr) -> io::Result<()> {
    use cap_std::fs::PermissionsExt;
    if !parent.symlink_metadata(name)?.is_dir() {
        return parent.remove_file(name);
    }
    let dir = match parent.open_dir_nofollow(name) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            // macOS: it cannot be opened to be changed by its handle. Linux opens it whatever its permissions are.
            parent.set_symlink_permissions(name, cap_std::fs::Permissions::from_mode(0o700))?;
            parent.open_dir_nofollow(name)?
        }
        opened => opened?,
    };
    owner_only(&dir)?;
    let names: Vec<_> = dir.entries()?.map(|entry| entry.map(|e| e.file_name())).collect::<io::Result<_>>()?;
    for child in names {
        gone_is_removed(remove_entry(&dir, &child))?;
    }
    drop(dir);
    parent.remove_dir(name)
}

/// Give the open folder to its owner alone (0700).
#[cfg(unix)]
pub(super) fn owner_only(dir: &Dir) -> io::Result<()> {
    use cap_std::fs::PermissionsExt;
    if dir.dir_metadata()?.permissions().mode() & 0o777 == 0o700 {
        return Ok(());
    }
    let permissions = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    // On Linux the handle is an `O_PATH` one, which `fchmod` refuses; this path names what is open, not what has its name now.
    #[cfg(target_os = "linux")]
    {
        fs::set_permissions(format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(dir)), permissions)
            .map_err(|e| io::Error::other(format!("could not change its permissions through /proc: {e}")))
    }
    #[cfg(not(target_os = "linux"))]
    {
        dir.try_clone()?.into_std_file().set_permissions(permissions)
    }
}

/// Windows: the standard library removes a folder by handles, follows no link and ignores the read-only attribute.
#[cfg(windows)]
pub(super) fn remove_in(_parent: &Dir, path: &Path) -> io::Result<()> {
    use std::os::windows::fs::FileTypeExt;
    gone_is_removed(fs::symlink_metadata(path).and_then(|meta| {
        if meta.file_type().is_symlink_dir() {
            fs::remove_dir(path)
        } else if meta.is_dir() {
            fs::remove_dir_all(path)
        } else {
            if !meta.file_type().is_symlink() {
                make_stage_writable(path, meta.permissions())?;
            }
            fs::remove_file(path)
        }
    }))
}

fn gone_is_removed(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false, reason = "Windows clears the read-only attribute; Unix cleanup sets owner mode bits instead")]
fn make_stage_writable(path: &Path, mut permissions: fs::Permissions) -> io::Result<()> {
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions)
}

#[cfg(test)]
#[path = "fileops_tests.rs"]
mod tests;
