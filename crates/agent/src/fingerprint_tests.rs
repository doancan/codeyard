use super::*;
use crate::tests::tmpdir;

fn conflict<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::Conflict { .. }))
}

/// Undo with the folder of deleted files on the same disk.
fn delete_unchanged(path: &Path, value: u64, home: &Path) -> Result<Option<PathBuf>, Error> {
    take_back(path, value, false, home, &home.with_file_name("deleted"), set_aside::now())
}

#[test]
fn a_tree_left_alone_keeps_its_value_and_any_change_in_it_shows() {
    let d = tmpdir("fingerprint");
    let tree = d.join("ağaç");
    fs::create_dir_all(tree.join("in/empty")).unwrap();
    fs::write(tree.join("in/a.txt"), "one").unwrap();
    fs::write(tree.join("b.txt"), "two").unwrap();
    let start = of(&tree).unwrap();
    assert_eq!(of(&tree).unwrap(), start);

    // Added and taken away again: as it was, though the folder's own time moved.
    fs::write(tree.join("new"), "").unwrap();
    assert_ne!(of(&tree).unwrap(), start, "an entry added");
    fs::remove_file(tree.join("new")).unwrap();
    assert_eq!(of(&tree).unwrap(), start);

    // Moved as a whole: the same entries.
    fs::rename(&tree, d.join("moved")).unwrap();
    assert_eq!(of(&d.join("moved")).unwrap(), start);
    fs::rename(d.join("moved"), &tree).unwrap();

    fs::rename(tree.join("in/a.txt"), tree.join("in/A2.txt")).unwrap();
    assert_ne!(of(&tree).unwrap(), start, "an entry renamed");
    fs::rename(tree.join("in/A2.txt"), tree.join("in/a.txt")).unwrap();
    assert_eq!(of(&tree).unwrap(), start);

    // Same size and time, another file.
    let time = fs::metadata(tree.join("b.txt")).unwrap().modified().unwrap();
    fs::write(d.join("other"), "owt").unwrap();
    fs::File::options().write(true).open(d.join("other")).unwrap().set_modified(time).unwrap();
    fs::rename(d.join("other"), tree.join("b.txt")).unwrap();
    assert_ne!(of(&tree).unwrap(), start, "an entry replaced");
    assert!(matches!(of(&d.join("missing")), Err(Error::NotFound(_))));
}

#[test]
fn only_what_is_unchanged_is_taken_away_and_it_is_kept() {
    let d = tmpdir("delete-unchanged");
    let home = d.join("home");
    fs::create_dir(&home).unwrap();
    let file = d.join("copy.txt");
    fs::write(&file, "copy").unwrap();
    let before = of(&file).unwrap();
    fs::write(&file, "edited").unwrap();
    assert!(conflict(delete_unchanged(&file, before, &home)));
    assert_eq!(fs::read_to_string(&file).unwrap(), "edited");
    let kept = delete_unchanged(&file, of(&file).unwrap(), &home).unwrap().unwrap();
    assert!(!file.exists());
    assert_eq!(fs::read_to_string(&kept).unwrap(), "edited");
    // The folder of deleted files cannot be used, as on another disk.
    fs::write(d.join("no folder"), "").unwrap();
    let value = of(&kept).unwrap();
    let refused = take_back(&kept, value, false, &home, &d.join("no folder"), set_aside::now());
    assert!(matches!(refused, Err(Error::Unsupported(_))), "{refused:?}");
    assert_eq!((fs::read_to_string(&kept).unwrap(), of(&kept).unwrap()), ("edited".into(), value), "nothing goes for good unless that is allowed");
    assert_eq!(take_back(&kept, value, true, &home, &d.join("no folder"), set_aside::now()), Ok(None));
    assert_eq!((kept.exists(), fs::read_dir(kept.parent().unwrap()).unwrap().count()), (false, 0), "gone, and nothing hidden is left");
    let value = of(&home).unwrap();
    assert!(matches!(delete_unchanged(&home, value, &home), Err(Error::PermissionDenied(_))), "protected like a delete");
}

#[cfg(unix)]
#[test]
fn links_are_compared_and_taken_away_themselves() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let d = tmpdir("fingerprint-links");
    let outside = d.join("outside");
    fs::create_dir(&outside).unwrap();
    let tree = d.join("tree");
    fs::create_dir(&tree).unwrap();
    symlink(&outside, tree.join("link")).unwrap();
    symlink("nowhere", tree.join("broken")).unwrap();
    let start = of(&tree).unwrap();
    fs::write(outside.join("keep"), "keep").unwrap();
    assert_eq!(of(&tree).unwrap(), start, "what a link points to is not part of the tree");
    // A read-only folder, as a copy keeps it, can still be removed.
    fs::create_dir(tree.join("locked")).unwrap();
    fs::write(tree.join("locked/file"), "").unwrap();
    fs::set_permissions(tree.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
    fs::write(d.join("no folder"), "").unwrap();
    assert_eq!(take_back(&tree, of(&tree).unwrap(), true, &d.join("home"), &d.join("no folder"), set_aside::now()), Ok(None));
    assert!(!tree.exists());
    assert_eq!(fs::read_to_string(outside.join("keep")).unwrap(), "keep");
}

/// An edit made while a copy is being taken back is never lost, wherever the entry ends up. `folder` cannot be used when it is a
/// file, as on another disk.
#[test]
fn an_edit_during_the_undo_is_never_lost() {
    for usable in [true, false] {
        for quarters in [1, 2, 4, 6] {
            let d = tmpdir(&format!("undo-edits-{usable}-{quarters}"));
            let folder = d.join("deleted");
            if !usable {
                fs::write(&folder, "").unwrap();
            }
            let tree = d.join("copy");
            fs::create_dir(&tree).unwrap();
            (0..1000).for_each(|i| fs::write(tree.join(i.to_string()), "copied").unwrap());
            let start = std::time::Instant::now();
            let value = of(&tree).unwrap();
            // The first file compared, from a quarter of the time one comparison takes to twice that.
            let at = start.elapsed() * quarters / 4;
            let edited = std::thread::scope(|scope| {
                let editor = scope.spawn(|| {
                    std::thread::sleep(at);
                    let file = fs::File::options().write(true).truncate(true).open(tree.join("0"));
                    file.is_ok_and(|mut file| io::Write::write_all(&mut file, b"edited").is_ok())
                });
                let _ = take_back(&tree, value, true, &d.join("home"), &folder, set_aside::now());
                editor.join().unwrap()
            });
            let found = |dir: &Path| fs::read(dir.join("0")).is_ok_and(|text| text == b"edited");
            let kept = || fs::read_dir(&folder).is_ok_and(|places| places.flatten().any(|place| found(&place.path().join("copy"))));
            assert!(!edited || found(&tree) || kept(), "usable {usable}, {quarters} quarters: the edit is gone");
        }
    }
}

/// Changed, and someone else has its name by now: both stay, and the answer says where.
#[test]
fn a_changed_entry_whose_name_was_taken_stays_where_it_is() {
    let d = tmpdir("undo-taken");
    let (path, hidden) = (d.join("a.txt"), d.join("hidden"));
    fs::write(&path, "copied").unwrap();
    let value = of(&path).unwrap();
    fs::rename(&path, &hidden).unwrap();
    // Longer: of the same length, within one tick of the file system's clock, it could not be told from the copy.
    fs::write(&hidden, "edited since").unwrap();
    fs::write(&path, "another").unwrap();
    let Err(Error::Conflict { path: at, .. }) = return_if_changed(&hidden, &path, value) else { panic!() };
    assert_eq!(Path::new(&at), hidden);
    assert_eq!((fs::read_to_string(&path).unwrap(), fs::read_to_string(&hidden).unwrap()), ("another".into(), "edited since".into()));
    fs::remove_file(&path).unwrap();
    let Err(Error::Conflict { path: at, .. }) = return_if_changed(&hidden, &path, value) else { panic!() };
    assert_eq!((Path::new(&at), fs::read_to_string(&path).unwrap()), (path.as_path(), "edited since".into()));
}

/// A copy answers how it was left before anyone else could reach it.
#[test]
fn a_copy_answers_its_own_fingerprint() {
    let d = tmpdir("copy-fingerprint");
    fs::create_dir_all(d.join("from/in")).unwrap();
    fs::write(d.join("from/in/a"), "a").unwrap();
    let left = super::super::fileops::copy(&d.join("from"), &d.join("to")).unwrap();
    assert_eq!(left, of(&d.join("to")).unwrap());
    fs::write(d.join("to/in/a"), "edited").unwrap();
    assert_ne!(left, of(&d.join("to")).unwrap());
}
