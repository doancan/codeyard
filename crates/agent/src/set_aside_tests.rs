use super::*;
use crate::tests::tmpdir;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Some day in 2026.
const T: Duration = Duration::from_millis(1_790_000_000_123);

struct Place {
    home: PathBuf,
    folder: PathBuf,
}

impl Place {
    fn new(name: &str) -> Self {
        let dir = tmpdir(name);
        let home = dir.join("users/me");
        fs::create_dir_all(home.join("project")).unwrap();
        Self { folder: home.join(".cache/codeyard/deleted"), home }
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.home.join("project").join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn keep(&self, path: &Path, now: Duration) -> Result<PathBuf, Error> {
        keep(path, &self.home, &self.folder, now)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.folder).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

#[test]
fn an_entry_is_moved_with_its_name_and_can_be_moved_back() {
    let p = Place::new("aside-move");
    let file = p.file("İstanbul ğüş.txt", "text");
    let one = p.keep(&file, T).unwrap();
    assert!(!file.exists());
    assert_eq!(one.file_name(), file.file_name());
    assert_eq!(one.parent().unwrap().parent(), Some(p.folder.as_path()));
    // The same name at the same moment has a place of its own.
    let file = p.file("İstanbul ğüş.txt", "second");
    let two = p.keep(&file, T).unwrap();
    assert_ne!(one, two);
    rename_exclusive(&one, &file).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "text");
    // A folder with everything in it.
    let folder = p.home.join("project");
    let kept = p.keep(&folder, T).unwrap();
    assert_eq!(fs::read_to_string(kept.join("İstanbul ğüş.txt")).unwrap(), "text");
}

#[test]
fn home_its_parents_and_the_folder_itself_are_refused() {
    let p = Place::new("aside-guard");
    let other = p.keep(&p.file("a", ""), T).unwrap();
    for path in [p.home.clone(), p.home.parent().unwrap().to_path_buf(), PathBuf::from("/")] {
        assert!(matches!(p.keep(&path, T), Err(Error::PermissionDenied(_))), "{path:?}");
    }
    for path in [p.folder.clone(), p.home.join(".cache"), other.clone(), other.parent().unwrap().to_path_buf()] {
        assert!(matches!(p.keep(&path, T), Err(Error::Unsupported(_))), "{path:?}");
    }
    assert!(other.exists() && p.home.join("project").exists());
    assert_eq!(p.names().len(), 1, "a refusal leaves nothing behind");
    assert!(matches!(p.keep(&p.home.join("missing"), T), Err(Error::NotFound(_))));
}

#[cfg(unix)]
#[test]
fn the_folder_is_private_and_a_link_in_its_place_is_refused() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let p = Place::new("aside-private");
    let mode = |path: &Path| fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
    let kept = p.keep(&p.file("a", ""), T).unwrap();
    assert_eq!((mode(&p.folder), mode(kept.parent().unwrap())), (0o700, 0o700));
    fs::set_permissions(&p.folder, fs::Permissions::from_mode(0o755)).unwrap();
    p.keep(&p.file("b", ""), T).unwrap();
    assert_eq!(mode(&p.folder), 0o700, "narrowed again");

    let elsewhere = p.home.ancestors().nth(2).unwrap().join("elsewhere");
    fs::create_dir_all(elsewhere.join("1-1-1")).unwrap();
    fs::write(elsewhere.join("1-1-1/keep"), "keep").unwrap();
    fs::remove_dir_all(&p.folder).unwrap();
    symlink(&elsewhere, &p.folder).unwrap();
    let file = p.file("c", "c");
    assert!(matches!(p.keep(&file, T), Err(Error::PermissionDenied(_))));
    assert!(clean(&p.folder, T, Duration::MAX).is_err());
    assert!(file.exists() && elsewhere.join("1-1-1/keep").exists());
}

#[cfg(unix)]
#[test]
fn a_link_is_kept_as_a_link_and_cleaning_does_not_follow_it() {
    use std::os::unix::fs::symlink;
    let p = Place::new("aside-links");
    let outside = p.home.ancestors().nth(2).unwrap().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "keep").unwrap();
    let link = p.home.join("project/link");
    symlink(&outside, &link).unwrap();
    let kept = p.keep(&link, T).unwrap();
    assert_eq!(fs::read_link(&kept).unwrap(), outside);
    // A link among the entries, with a name like theirs.
    symlink(&outside, p.folder.join("1-1-1")).unwrap();
    clean(&p.folder, T + DAY * 30, Duration::MAX).unwrap();
    assert!(!kept.exists());
    assert_eq!(p.names(), ["1-1-1"]);
    assert_eq!(fs::read_to_string(outside.join("keep")).unwrap(), "keep");
}

/// A read-only folder cannot be emptied, and one without write permission on it cannot be moved from.
#[cfg(unix)]
#[test]
fn a_failed_move_changes_nothing_and_a_read_only_tree_is_cleaned() {
    use std::os::unix::fs::PermissionsExt;
    let p = Place::new("aside-readonly");
    let locked = p.home.join("project/locked");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("file"), "text").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        assert!(matches!(p.keep(&locked.join("file"), T), Err(Error::PermissionDenied(_))));
        assert!(locked.join("file").exists());
        assert_eq!(p.names(), Vec::<String>::new(), "no empty place stays");
    }
    let tree = p.home.join("project");
    let kept = p.keep(&tree, T).unwrap();
    assert!(kept.join("locked/file").exists());
    clean(&p.folder, T + DAY * 8, Duration::MAX).unwrap();
    assert_eq!(p.names(), Vec::<String>::new());
}

#[test]
fn old_entries_go_and_nothing_else_does() {
    let p = Place::new("aside-age");
    clean(&p.folder, T, Duration::MAX).expect("nothing was ever deleted");
    let old = p.keep(&p.file("old", ""), T - DAY * 7 - Duration::from_secs(1)).unwrap();
    let week = p.keep(&p.file("week", ""), T - DAY * 7).unwrap();
    // By a clock that was ahead.
    let ahead = p.keep(&p.file("ahead", ""), T + DAY).unwrap();
    // Not ours: whatever its age, and a file.
    fs::create_dir(p.folder.join("notes")).unwrap();
    fs::create_dir(p.folder.join("1-2")).unwrap();
    fs::write(p.folder.join("1-2-3"), "").unwrap();
    // Restored: its place is empty. One just made may be about to be filled.
    let restored = p.keep(&p.file("restored", ""), T - DAY).unwrap();
    fs::rename(&restored, p.home.join("project/restored")).unwrap();
    fs::create_dir(p.folder.join(format!("{}-1-1", T.as_millis()))).unwrap();
    // A cleaning that was cut off.
    fs::create_dir_all(p.folder.join("purge-5-5-5/x")).unwrap();
    clean(&p.folder, T, Duration::MAX).unwrap();
    assert!(!old.parent().unwrap().exists() && week.exists() && ahead.exists());
    assert!(!restored.parent().unwrap().exists());
    let ours = |name: &String| ![&week, &ahead].iter().any(|path| path.parent().unwrap().ends_with(name));
    let mut rest = vec!["1-2".to_string(), "1-2-3".into(), format!("{}-1-1", T.as_millis()), "notes".into()];
    rest.sort();
    assert_eq!(p.names().into_iter().filter(ours).collect::<Vec<_>>(), rest);
}

#[test]
fn over_the_size_the_oldest_go_first_and_a_fresh_one_stays() {
    let p = Place::new("aside-size");
    let big = |name: &str, age: Duration, bytes: u64| {
        let path = p.file(name, "");
        // Sparse: the length counts, the disk does not fill.
        fs::File::options().write(true).open(&path).unwrap().set_len(bytes).unwrap();
        p.keep(&path, T - age).unwrap()
    };
    let half = MAX_BYTES / 2;
    let oldest = big("oldest", DAY * 3, half);
    let older = big("older", DAY * 2, half);
    let newer = big("newer", DAY, half);
    clean(&p.folder, T, Duration::MAX).unwrap();
    assert!(!oldest.exists() && older.exists() && newer.exists(), "exactly the limit fits");
    let fresh = big("fresh", Duration::from_secs(60), MAX_BYTES);
    clean(&p.folder, T, Duration::MAX).unwrap();
    assert!(!older.exists() && !newer.exists() && fresh.exists());
}

#[test]
fn clients_cleaning_at_once_do_not_get_in_each_others_way() {
    let p = Place::new("aside-concurrent");
    for round in 0..10 {
        for i in 0..20 {
            let folder = p.home.join("project").join(format!("f{i}"));
            fs::create_dir_all(folder.join("in")).unwrap();
            fs::write(folder.join("in/file"), "text").unwrap();
            p.keep(&folder, T - DAY * 8).unwrap();
        }
        let fresh = p.keep(&p.file("fresh", "text"), T).unwrap();
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    barrier.wait();
                    clean(&p.folder, T, Duration::MAX).unwrap();
                });
            }
        });
        assert_eq!(fs::read_to_string(&fresh).unwrap(), "text");
        assert_eq!(p.names().len(), round + 1, "{:?}", p.names());
    }
}

/// Moving between disks is a copy, which this never does. Runs where the build folder and the temporary one are on two disks.
#[cfg(unix)]
#[test]
fn another_disk_is_refused_and_the_entry_stays() {
    use std::os::unix::fs::MetadataExt;
    let p = Place::new("aside-disk");
    let build = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    if fs::metadata(&build).unwrap().dev() == fs::metadata(p.home.ancestors().nth(2).unwrap()).unwrap().dev() {
        return;
    }
    let folder = build.join(format!("codeyard-aside-{}", std::process::id()));
    let file = p.file("a", "text");
    let result = keep(&file, &p.home, &folder, T);
    let left = fs::read_dir(&folder).unwrap().count();
    fs::remove_dir_all(&folder).unwrap();
    assert!(matches!(result, Err(Error::Other(_))), "{result:?}");
    assert_eq!((fs::read_to_string(&file).unwrap().as_str(), left), ("text", 0));
}

/// A folder in a kept tree is swapped for a link while it is being emptied: what the link points to is not touched.
#[cfg(unix)]
#[test]
fn a_link_swapped_in_while_cleaning_leads_nowhere() {
    use std::os::unix::fs::symlink;
    const FILES: usize = 4000;
    let p = Place::new("aside-swap");
    let (tree, outside) = (p.home.join("project/tree"), p.home.ancestors().nth(2).unwrap().join("outside"));
    for dir in [&tree.join("in"), &outside] {
        fs::create_dir_all(dir).unwrap();
        (0..FILES).for_each(|i| fs::write(dir.join(i.to_string()), "").unwrap());
    }
    let kept = p.keep(&tree, T - DAY * 8).unwrap();
    let place = kept.parent().unwrap().file_name().unwrap().to_str().unwrap().to_string();
    let going = p.folder.join(format!("{PURGE}{place}/tree"));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !fs::read_dir(going.join("in")).is_ok_and(|files| files.count() < FILES) {}
            fs::rename(going.join("in"), going.join("moved")).unwrap();
            symlink(&outside, going.join("in")).unwrap();
        });
        let _ = clean(&p.folder, T, Duration::MAX);
    });
    assert_eq!(fs::read_dir(&outside).unwrap().count(), FILES, "files outside the folder were deleted");
    clean(&p.folder, T, Duration::MAX).unwrap();
    assert_eq!((p.names(), fs::read_dir(&outside).unwrap().count()), (Vec::<String>::new(), FILES));
}

/// Whatever the folders allow, they are the user's own and go.
#[cfg(unix)]
#[test]
fn folders_without_any_permission_are_cleaned() {
    use std::os::unix::fs::PermissionsExt;
    let p = Place::new("aside-modes");
    let tree = p.home.join("project/tree");
    for mode in [0o000, 0o300, 0o400, 0o500] {
        let dir = tree.join(format!("{mode:o}"));
        fs::create_dir_all(dir.join("in")).unwrap();
        fs::write(dir.join("in/file"), "").unwrap();
        fs::set_permissions(dir.join("in"), fs::Permissions::from_mode(mode)).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    }
    p.keep(&tree, T - DAY * 8).unwrap();
    clean(&p.folder, T, Duration::MAX).unwrap();
    assert_eq!(p.names(), Vec::<String>::new());
}

/// One entry over the whole limit is not worth all the others: it goes itself, once it is no longer fresh.
#[test]
fn an_entry_over_the_limit_does_not_push_the_others_out() {
    let p = Place::new("aside-huge");
    let small = p.keep(&p.file("small", "text"), T - DAY * 6).unwrap();
    let path = p.file("huge", "");
    fs::File::options().write(true).open(&path).unwrap().set_len(MAX_BYTES + 1).unwrap();
    let huge = p.keep(&path, T - Duration::from_secs(60)).unwrap();
    clean(&p.folder, T, Duration::MAX).unwrap();
    assert!(small.exists() && huge.exists(), "what was just deleted can still be undone");
    clean(&p.folder, T + GRACE, Duration::MAX).unwrap();
    assert!(small.exists() && !huge.exists());
}

/// The clock is put forward by a year: what this process keeps is no older than the process.
#[test]
fn a_clock_put_forward_does_not_age_the_entries_of_this_process() {
    let p = Place::new("aside-clock");
    let kept = p.keep(&p.file("a", "text"), T).unwrap();
    assert!(running() < DAY, "it keeps entries since a moment ago");
    clean(&p.folder, T + DAY * 365, running()).unwrap();
    assert!(kept.exists());
    clean(&p.folder, T + DAY * 365, DAY * 8).unwrap();
    assert!(!kept.exists());
}

/// What a cut-off cleaning left and nobody can remove (locked, or in use) is reported, and everything else still goes.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_leftover_that_cannot_be_removed_does_not_stop_the_cleaning() {
    let p = Place::new("aside-stuck");
    p.keep(&p.file("old", ""), T - DAY * 8).unwrap();
    let stuck = ["purge-1-1-1", "purge-2-2-2"].map(|name| p.folder.join(name));
    stuck.iter().for_each(|dir| fs::create_dir(dir).unwrap());
    fs::write(stuck[0].join("file"), "").unwrap();
    fs::write(stuck[1].join("file"), "").unwrap();
    let locks = stuck.each_ref().map(|dir| Lock::new(&dir.join("file")));
    // Never cut off by the first one, in whatever order the folder is read.
    fs::create_dir_all(p.folder.join("purge-3-3-3/in")).unwrap();
    let error = clean(&p.folder, T, Duration::MAX).unwrap_err().to_string();
    assert_eq!(p.names(), ["purge-1-1-1", "purge-2-2-2"]);
    assert_eq!(error.matches("purge-").count(), 1, "reported once: {error}");
    drop(locks);
    clean(&p.folder, T, Duration::MAX).unwrap();
    assert_eq!(p.names(), Vec::<String>::new());
}

/// Keeps a file from being removed while it lives.
#[cfg(target_os = "macos")]
struct Lock(std::ffi::CString);

#[cfg(target_os = "macos")]
impl Lock {
    fn new(file: &Path) -> Self {
        let lock = Self(std::ffi::CString::new(file.as_os_str().as_encoded_bytes()).unwrap());
        lock.set(libc::UF_IMMUTABLE);
        lock
    }

    fn set(&self, flags: libc::c_uint) {
        // SAFETY: a string that ends in NUL and lives through the call.
        assert_eq!(unsafe { libc::chflags(self.0.as_ptr(), flags) }, 0, "{}", io::Error::last_os_error());
    }
}

#[cfg(target_os = "macos")]
impl Drop for Lock {
    fn drop(&mut self) {
        self.set(0);
    }
}

#[cfg(windows)]
struct Lock(#[allow(dead_code, reason = "held, not read")] fs::File);

#[cfg(windows)]
impl Lock {
    fn new(file: &Path) -> Self {
        use std::os::windows::fs::OpenOptionsExt;
        Self(fs::File::options().read(true).share_mode(0).open(file).unwrap())
    }
}
