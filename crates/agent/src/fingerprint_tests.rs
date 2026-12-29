use super::*;
use crate::tests::tmpdir;

fn conflict(result: Result<(), Error>) -> bool {
    matches!(result, Err(Error::Conflict { .. }))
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
fn only_what_is_unchanged_is_deleted() {
    let d = tmpdir("delete-unchanged");
    let home = d.join("home");
    fs::create_dir(&home).unwrap();
    let file = d.join("copy.txt");
    fs::write(&file, "copy").unwrap();
    let before = of(&file).unwrap();
    fs::write(&file, "edited").unwrap();
    assert!(conflict(delete_unchanged(&file, before, &home)));
    assert_eq!(fs::read_to_string(&file).unwrap(), "edited");
    delete_unchanged(&file, of(&file).unwrap(), &home).unwrap();
    assert!(!file.exists());
    let value = of(&home).unwrap();
    assert!(matches!(delete_unchanged(&home, value, &home), Err(Error::PermissionDenied(_))), "protected like a delete");
}

#[cfg(unix)]
#[test]
fn links_are_compared_and_deleted_themselves() {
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
    delete_unchanged(&tree, of(&tree).unwrap(), &d.join("home")).unwrap();
    assert!(!tree.exists());
    assert_eq!(fs::read_to_string(outside.join("keep")).unwrap(), "keep");
}
