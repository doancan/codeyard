use super::*;
use crate::tests::tmpdir;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Some day in 2026.
const T: Duration = Duration::from_millis(1_790_000_000_123);

struct Place {
    dir: PathBuf,
    home: PathBuf,
    folder: PathBuf,
}

impl Place {
    fn new(name: &str) -> Self {
        let dir = tmpdir(name);
        let home = dir.join("users/me");
        fs::create_dir_all(home.join("project")).unwrap();
        Self { folder: home.join(".cache/codeyard/deleted"), home, dir }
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

    let elsewhere = p.dir.join("elsewhere");
    fs::create_dir_all(elsewhere.join("1-1-1")).unwrap();
    fs::write(elsewhere.join("1-1-1/keep"), "keep").unwrap();
    fs::remove_dir_all(&p.folder).unwrap();
    symlink(&elsewhere, &p.folder).unwrap();
    let file = p.file("c", "c");
    assert!(matches!(p.keep(&file, T), Err(Error::PermissionDenied(_))));
    assert!(clean(&p.folder, T).is_err());
    assert!(file.exists() && elsewhere.join("1-1-1/keep").exists());
}

#[cfg(unix)]
#[test]
fn a_link_is_kept_as_a_link_and_cleaning_does_not_follow_it() {
    use std::os::unix::fs::symlink;
    let p = Place::new("aside-links");
    let outside = p.dir.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), "keep").unwrap();
    let link = p.home.join("project/link");
    symlink(&outside, &link).unwrap();
    let kept = p.keep(&link, T).unwrap();
    assert_eq!(fs::read_link(&kept).unwrap(), outside);
    // A link among the entries, with a name like theirs.
    symlink(&outside, p.folder.join("1-1-1")).unwrap();
    clean(&p.folder, T + DAY * 30).unwrap();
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
    clean(&p.folder, T + DAY * 8).unwrap();
    assert_eq!(p.names(), Vec::<String>::new());
}

#[test]
fn old_entries_go_and_nothing_else_does() {
    let p = Place::new("aside-age");
    clean(&p.folder, T).expect("nothing was ever deleted");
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
    clean(&p.folder, T).unwrap();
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
    clean(&p.folder, T).unwrap();
    assert!(!oldest.exists() && older.exists() && newer.exists(), "exactly the limit fits");
    let huge = big("huge", Duration::from_secs(60), MAX_BYTES * 2);
    clean(&p.folder, T).unwrap();
    assert!(!older.exists() && !newer.exists() && huge.exists(), "what was just deleted can still be undone");
    clean(&p.folder, T + GRACE).unwrap();
    assert!(!huge.exists());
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
                    clean(&p.folder, T).unwrap();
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
    if fs::metadata(&build).unwrap().dev() == fs::metadata(&p.dir).unwrap().dev() {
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
