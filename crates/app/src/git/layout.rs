//! Where the control files of an untrusted repository are, and which repositories are inside it. Git changes the files of the
//! work tree while it runs: a settings file among them would be another one than the one that was judged.

use host::{HashEvent, Host, HostError};
use proto::Kind;

use super::gate::{Doubt, answered};
use crate::i18n::{t, tf};

/// Where git finds a repository.
pub(super) struct Place {
    /// The top of the work tree; a bare repository has none.
    pub(super) top: Option<String>,
    pub(super) git_dir: String,
    /// The git directory linked worktrees share; the same as `git_dir` in any other repository.
    common: String,
}

/// The repository around `dir`. When git finds none, its words are the error: they can also mean one that is damaged or belongs
/// to another user.
pub(super) fn place(host: &dyn Host, dir: &str) -> Result<Place, Doubt> {
    let out = super::gate::exec_to_judge(host, dir, &["rev-parse", "--absolute-git-dir", "--git-dir", "--git-common-dir", "--show-toplevel"])?;
    // Written the same way it is the same folder, and is looked at once.
    let common = |own: &str, common: &str, git_dir: &str| if common == own { git_dir.to_string() } else { joined(dir, common) };
    match (out.ok(), places(&out.stdout)?.as_slice()) {
        (true, [git_dir, own, shared, top]) => {
            Ok(Place { top: Some(top.trim_end_matches('/').to_string()), git_dir: git_dir.to_string(), common: common(own, shared, git_dir) })
        }
        // There is no work tree to show.
        (false, [git_dir, own, shared]) => Ok(Place { top: None, git_dir: git_dir.to_string(), common: common(own, shared, git_dir) }),
        (false, []) => Err(tf("its Git folder could not be read: {}", &[&super::failure_text(&out)]).into()),
        _ => Err(strange_path().into()),
    }
}

/// The paths in the output of `git rev-parse`, one per line.
fn places(out: &[u8]) -> Result<Vec<&str>, String> {
    let Some(lines) = out.strip_suffix(b"\n") else { return if out.is_empty() { Ok(Vec::new()) } else { Err(strange_path()) } };
    lines.split(|b| *b == b'\n').map(plain).collect()
}

/// A path that names one folder only, however it is read. Other bytes, a control character or a space at the end can get lost on
/// the way, and then the folder that is looked at is not the one git uses.
fn plain(path: &[u8]) -> Result<&str, String> {
    let path = std::str::from_utf8(path).map_err(|_| strange_path())?;
    let strange = path.is_empty() || path.contains(|c: char| c.is_control() || c == char::REPLACEMENT_CHARACTER) || path.ends_with(char::is_whitespace);
    if strange { Err(strange_path()) } else { Ok(path) }
}

fn strange_path() -> String {
    t("the path of its Git folder has characters that can be misread").into()
}

/// `path` as seen from `dir`.
fn joined(dir: &str, path: &str) -> String {
    let absolute = path.starts_with('/') || path.as_bytes().get(1) == Some(&b':');
    if absolute { path.to_string() } else { format!("{}/{path}", dir.trim_end_matches('/')) }
}

/// The parts of a resolved path. A backslash separates them on Windows only: elsewhere it can be a part of a name.
fn parts(path: &str) -> Vec<&str> {
    path.split(if path.starts_with('/') { '/' } else { '\\' }).filter(|part| !part.is_empty()).collect()
}

/// Whether git can write a file of the work tree `top` at `path` (both resolved). It never does so below a `.git`.
fn is_among_the_files(path: &str, top: &str) -> bool {
    parts(path).strip_prefix(parts(top).as_slice()).is_some_and(|below| !below.contains(&".git"))
}

/// What is known about the files that control a repository.
pub(super) struct Control {
    /// Why they cannot be relied on; empty when nothing speaks against it.
    pub(super) reasons: Vec<String>,
    /// Whether the file `also` is there.
    pub(super) has_also: bool,
}

/// Looks at the control files of the repository at `dir`. `top` is the work tree git changes, around `dir` when that is a
/// submodule; `worktree` is the repository's `core.worktree`; `going_on` adds the files of an operation in progress. `Err` when
/// a question got no answer.
pub(super) fn control(host: &dyn Host, dir: &str, place: &Place, top: &str, worktree: Option<&str>, going_on: bool, also: String) -> Result<Control, String> {
    let asked = vec![top.to_string(), place.git_dir.clone(), place.common.clone()];
    // Side by side: over a connection each question is a round trip.
    let (answers, links, has_also) = std::thread::scope(|s| {
        let links = s.spawn(|| links(host, place, going_on));
        let has_also = s.spawn(|| super::facts::is_there(host, &also).map_err(|e| Doubt::about(&also, e)));
        (host.real_paths(asked.clone()), links.join().unwrap_or_else(|_| Err(lost())), has_also.join().unwrap_or_else(|_| Err(lost())))
    });
    let found = || -> Result<Vec<String>, Doubt> {
        let answers = answers.map_err(|e| Doubt::about(dir, e))?;
        let [top, git_dir, common] = resolved(&asked, answers)?.try_into().map_err(|_| lost())?;
        let mut control = vec![git_dir.clone(), common];
        let links = links?;
        if !links.is_empty() {
            let answers = host.real_paths(links.clone()).map_err(|e| Doubt::about(dir, e))?;
            control.extend(resolved(&links, answers)?);
        }
        if let Some(path) = control.iter().find(|path| is_among_the_files(path, &top)) {
            return Ok(vec![tf("its Git folder is among its own files, which Git changes while it runs: {}", &[path])]);
        }
        match worktree {
            Some(value) if !is_submodule(host, dir, place, &git_dir)? => {
                Ok(vec![tf("its Git settings name another folder for its files: {}", &[&format!("core.worktree = {value}")])])
            }
            _ => Ok(Vec::new()),
        }
    };
    let mut reasons = answered(found())?.unwrap_or_else(|e| vec![e]);
    let has_also = answered(has_also)?.unwrap_or_else(|e| {
        reasons.push(e);
        false
    });
    Ok(Control { reasons, has_also })
}

/// The answers of `real_paths` to `asked`, all of which have to be there.
fn resolved(asked: &[String], answers: Vec<Result<String, proto::Error>>) -> Result<Vec<String>, String> {
    asked.iter().zip(answers).map(|(path, real)| real.map_err(|e| unreadable(path, &e.to_string()))).collect()
}

pub(super) fn unreadable(path: &str, why: &str) -> String {
    tf("{0} could not be read: {1}", &[&path, &why])
}

pub(super) fn lost() -> Doubt {
    Doubt::NoAnswer(t("the connection to the host was lost").into())
}

/// The links among the control files. Where they lead is looked at too, but for the hooks: none of them runs.
fn links(host: &dyn Host, place: &Place, going_on: bool) -> Result<Vec<String>, Doubt> {
    let mut dirs = vec![place.git_dir.clone()];
    if place.common != place.git_dir {
        dirs.push(place.common.clone());
    }
    if going_on {
        dirs.extend(["rebase-merge", "rebase-apply", "sequencer"].map(|operation| format!("{}/{operation}", place.git_dir)));
    }
    let mut links = Vec::new();
    for dir in dirs {
        match host.read_dir(&dir) {
            Ok(entries) => links.extend(entries.iter().filter(|e| e.kind == Kind::Symlink && e.name != "hooks").map(|e| format!("{dir}/{}", e.name))),
            Err(HostError::Op(proto::Error::NotFound(_))) => {}
            Err(e) => return Err(Doubt::about(&dir, e)),
        }
    }
    Ok(links)
}

/// Whether `core.worktree` is what git writes for a submodule: its git directory is below `modules` in the one of the parent or
/// of the parent's linked worktree, and belongs to the folder git takes the files from, which is around `dir`.
fn is_submodule(host: &dyn Host, dir: &str, place: &Place, git_dir: &str) -> Result<bool, Doubt> {
    let Some(top) = &place.top else { return Ok(false) };
    let text = match host.read(&format!("{top}/.git")) {
        Ok((text, _)) => text,
        // A folder, or not there: not what a submodule has.
        Err(HostError::Op(_)) => return Ok(false),
        Err(e) => return Err(Doubt::about(top, e)),
    };
    let Some(named) = text.strip_prefix(b"gitdir: ") else { return Ok(false) };
    // As git does: line ends are no part of the path.
    let end = named.iter().rposition(|b| !matches!(b, b'\n' | b'\r')).map_or(0, |last| last + 1);
    let asked = vec![joined(top, plain(&named[..end])?), top.clone(), dir.to_string()];
    let real: Vec<String> = host.real_paths(asked).map_err(|e| Doubt::about(dir, e))?.into_iter().flatten().collect();
    let [named, top, dir] = real.as_slice() else { return Ok(false) };
    Ok(named == git_dir && parts(git_dir).contains(&"modules") && parts(dir).starts_with(&parts(top)))
}

/// The submodules in the output of `git ls-files -s -z`, without what is inside them.
pub(super) fn submodules(list: &[u8]) -> Result<Vec<String>, String> {
    /// The host cuts longer output off.
    const MAX_BYTES: usize = 32 * 1024 * 1024;
    if list.len() >= MAX_BYTES || list.last().is_some_and(|last| *last != 0) {
        return Err(t("its list of files is too long to look for submodules").into());
    }
    let paths = list.split(|b| *b == 0).filter(|entry| entry.starts_with(b"160000 ")).map(|entry| entry.splitn(2, |b| *b == b'\t').nth(1).unwrap_or_default());
    // With other bytes the folder would not be found, and seem to be empty.
    paths.map(|path| String::from_utf8(path.to_vec()).map_err(|_| unreadable(&String::from_utf8_lossy(path), t("its name is not UTF-8")))).collect()
}

/// Whether git has a repository in the submodule at `dir`; it leaves the others alone.
pub(super) fn is_checked_out(host: &dyn Host, dir: &str) -> Result<bool, Doubt> {
    super::facts::is_there(host, &format!("{dir}/.git")).map_err(|e| Doubt::about(dir, e))
}

/// The folders below `top` that hold a `.git`, relative to it, on the disk: a branch, a stash or a commit that is applied can
/// make any of them a submodule, also one in an ignored folder. What cannot be listed can still be entered, so it is an error.
pub(super) fn repositories_inside(host: &dyn Host, top: &str) -> Result<Vec<String>, Doubt> {
    /// More is not waited for.
    const MAX_FILES: u32 = 300_000;
    let files = host.hash_tree(top, vec!["**/.git/**".into()], false, MAX_FILES, None).map_err(|e| Doubt::about(top, e))?;
    let mut found = Vec::new();
    loop {
        match files.next() {
            Some(HashEvent::Records(records)) => {
                // Another folder can have the name this one is shown with.
                if let Some(record) = records.iter().find(|r| r.path.contains(char::REPLACEMENT_CHARACTER)) {
                    return Err(unreadable(&record.path, t("its name is not UTF-8")).into());
                }
                if let Some((path, why)) = records.iter().find_map(|r| Some((&r.path, r.error.as_ref()?))) {
                    return Err(unreadable(path, why).into());
                }
                found.extend(records.iter().filter_map(|r| r.path.rsplit_once('/')).filter(|(_, name)| is_git_name(name)).map(|(dir, _)| dir.to_string()))
            }
            Some(HashEvent::Done { truncated: false, cancelled: false, .. }) => return Ok(found),
            Some(HashEvent::Done { .. }) => {
                return Err(tf("it has more than {} files, ignored ones included, to look through for other repositories", &[&MAX_FILES]).into());
            }
            Some(HashEvent::Failed(e)) => return Err(unreadable(top, &e.to_string()).into()),
            None => return Err(lost()),
        }
    }
}

/// Whether some file system opens an entry of this name as `.git`: in any case, and HFS+ skips characters that show nothing.
fn is_git_name(name: &str) -> bool {
    name.chars().filter(char::is_ascii).collect::<String>().eq_ignore_ascii_case(".git")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_folder_named_git_is_out_of_reach_of_the_work_tree() {
        for (path, among) in [
            ("/w/gd", true),
            ("/w", true),
            ("/w/.git", false),
            ("/w/.git/modules/x", false),
            ("/w/a\\.git\\b", true),
            ("/w/.git2/x", true),
            ("/wide/gd", false),
        ] {
            assert_eq!(is_among_the_files(path, "/w"), among, "{path}");
        }
        assert!(is_among_the_files(r"C:\w\gd", r"C:\w") && !is_among_the_files(r"C:\w\.git\worktrees\a", r"C:\w"));
    }

    /// `gd\r` and `gd` are two folders: the one git uses must be the one that is looked at.
    #[test]
    fn a_path_that_can_be_misread_is_refused() {
        assert_eq!(places(b"/w/.git\n.git\n/w\n").unwrap(), ["/w/.git", ".git", "/w"]);
        assert_eq!(places(b"").unwrap(), Vec::<&str>::new());
        for out in [&b"/w/gd\r\n"[..], b"/w/gd \n", b"/w/gd\xff\n", b"/w/gd\xef\xbf\xbd\n", b"/w/g\td\n", b"/w/gd", b"/w/gd\n\n", b"/w/gd\xc2\xa0\n"] {
            assert!(places(out).is_err(), "{:?}", String::from_utf8_lossy(out));
        }
    }

    #[test]
    fn a_list_of_files_that_is_not_complete_is_an_error() {
        assert_eq!(submodules(b"100644 0 0\ta\x00160000 0 0\tlib\tx\0").unwrap(), ["lib\tx"]);
        assert_eq!(submodules(b"").unwrap(), Vec::<String>::new());
        assert!(submodules(b"160000 0 0\tli").is_err());
        assert!(submodules(b"160000 0 0\t\xff\0").is_err());
        assert!(submodules(&vec![0; 32 * 1024 * 1024]).is_err());
    }
}
