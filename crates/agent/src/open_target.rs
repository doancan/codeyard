//! The file a `codeyard FILE[:LINE[:COLUMN]]` command names, for the app's own command line and for the command in the
//! terminals of a server (`remote_command.rs`).

use std::path::{Component, Path, PathBuf};

/// `path` made absolute against `cwd`, without resolving links (the app shows the name the user typed).
pub fn absolute(path: &str, cwd: &Path) -> String {
    let p = Path::new(path);
    let joined = if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) };
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

/// `FILE:LINE:COLUMN` as `code -g` takes it: the position is a trailing run of `:number` parts (at most two); a colon that
/// belongs to the path (a Windows drive, `C:\x.rs`) is not one, and neither is a name that merely ends in digits.
pub fn split_goto(target: &str) -> (&str, Option<(usize, usize)>) {
    let number = |s: &str| s.parse::<usize>().ok().filter(|n| *n > 0);
    let mut path = target;
    let mut numbers = Vec::new();
    while numbers.len() < 2 {
        match path.rsplit_once(':').and_then(|(head, tail)| number(tail).map(|n| (head, n))) {
            Some((head, n)) if !head.is_empty() && !(head.len() == 1 && head.as_bytes()[0].is_ascii_alphabetic()) => {
                numbers.push(n);
                path = head;
            }
            _ => break,
        }
    }
    let goto = match numbers.as_slice() {
        [] => None,
        [line] => Some((*line, 1)),
        [col, line] => Some((*line, *col)),
        _ => None,
    };
    (path, goto)
}

/// The file that `target` names, seen from `cwd`, and the position in it. A trailing `:LINE[:COLUMN]` is a position, unless a
/// file has that whole name; with `explicit` (`-g`) it is one even then.
pub fn named<'a>(target: &'a str, explicit: bool, cwd: &Path) -> (&'a str, Option<(usize, usize)>) {
    if !explicit && std::fs::symlink_metadata(cwd.join(target)).is_ok() {
        return (target, None);
    }
    split_goto(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_is_what_follows_the_path() {
        let at = |s| split_goto(s);
        assert_eq!(at("src/a.rs"), ("src/a.rs", None));
        assert_eq!(at("src/a.rs:12"), ("src/a.rs", Some((12, 1))));
        assert_eq!(at("src/a.rs:12:5"), ("src/a.rs", Some((12, 5))));
        assert_eq!(at(r"C:\work\a.rs:3:4"), (r"C:\work\a.rs", Some((3, 4))), "the drive's colon is part of the path");
        assert_eq!(at(r"C:\a.rs"), (r"C:\a.rs", None));
        assert_eq!(at("C:7"), ("C:7", None), "a drive letter alone is no file name");
        assert_eq!(at("a.rs:0"), ("a.rs:0", None), "lines count from 1");
        assert_eq!(at("a:1:2:3"), ("a:1", Some((2, 3))), "at most two numbers: line 2, column 3");
    }

    #[cfg(unix)]
    #[test]
    fn paths_are_made_absolute_against_the_command_folder() {
        let cwd = Path::new("/work/repo");
        assert_eq!(absolute(".git/COMMIT_EDITMSG", cwd), "/work/repo/.git/COMMIT_EDITMSG");
        assert_eq!(absolute("../other/a.rs", cwd), "/work/other/a.rs");
        assert_eq!(absolute("./a.rs", cwd), "/work/repo/a.rs");
        assert_eq!(absolute("/etc/hosts", cwd), "/etc/hosts");
    }
}
