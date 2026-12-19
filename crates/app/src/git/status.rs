//! Working tree state: `git status` parsing, staging, committing, identity.

use std::collections::HashMap;

use host::Host;

use super::{failure_text, git, git_ok, git_stdin};
use crate::ui::Palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mark {
    // Order matters: a folder shows the most important status among its contents.
    Untracked,
    Renamed,
    Added,
    Modified,
    Deleted,
    Conflict,
}

impl Mark {
    fn from_code(c: u8) -> Option<Mark> {
        match c {
            b'M' | b'T' => Some(Mark::Modified),
            b'A' | b'C' => Some(Mark::Added),
            b'D' => Some(Mark::Deleted),
            b'R' => Some(Mark::Renamed),
            b'U' => Some(Mark::Conflict),
            b'?' => Some(Mark::Untracked),
            _ => None,
        }
    }

    pub fn letter(self) -> &'static str {
        match self {
            Mark::Untracked => "N",
            Mark::Renamed => "R",
            Mark::Added => "A",
            Mark::Modified => "M",
            Mark::Deleted => "D",
            Mark::Conflict => "!",
        }
    }

    pub fn color(self, p: &Palette) -> u32 {
        let base = match self {
            Mark::Untracked | Mark::Added => p.success,
            Mark::Renamed => p.info,
            // Orange: between yellow `warning` and red `danger`.
            Mark::Modified => crate::ui::mix(p.warning, p.danger, 0.4),
            Mark::Deleted | Mark::Conflict => p.danger,
        };
        // Stay readable on every file-list background (normal, hover, selected): AA text ratio, with a little to spare.
        crate::ui::ensure_contrast(base, p.text, &[p.bg, p.surface, p.surface_hover, p.surface_active, crate::ui::focused_selection(p)], 4.6)
    }

    pub fn describe(self) -> &'static str {
        match self {
            Mark::Untracked => crate::i18n::t("New (untracked)"),
            Mark::Renamed => crate::i18n::t("Renamed"),
            Mark::Added => crate::i18n::t("Added"),
            Mark::Modified => crate::i18n::t("Modified"),
            Mark::Deleted => crate::i18n::t("Deleted"),
            Mark::Conflict => crate::i18n::t("Conflict"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Relative to the repository root.
    pub path: String,
    /// Old path on a rename.
    pub orig: Option<String>,
    /// Change in the index (staged).
    pub staged: Option<Mark>,
    /// Change in the working tree (unstaged).
    pub unstaged: Option<Mark>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Absolute root of the repository (`git rev-parse --show-toplevel`).
    pub root: String,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<Change>,
    /// HEAD commit (`None` before the first commit): when it changes, the gutter baseline is refreshed.
    pub head: Option<String>,
    /// The real git directory: in worktrees and submodules `.git` is a file and the directory lives elsewhere.
    pub git_dir: Option<String>,
    /// Fingerprint of every ref (branches, remote branches, tags, stash): changes when one is created, moved or deleted,
    /// even if HEAD stays where it is (the graph's labels depend on it).
    pub refs_stamp: u64,
    /// A merge, rebase, cherry-pick or revert that stopped half-way.
    pub op: crate::repos::OpState,
    /// The repository's `diff.algorithm` (its own config, then the user's).
    pub diff_algorithm: super::DiffAlgorithm,
}

impl Status {
    pub fn abs(&self, rel: &str) -> String {
        format!("{}/{rel}", self.root.trim_end_matches('/'))
    }

    /// Absolute path → most important mark; folders take the most important mark among their contents. A deletion marks
    /// only the deleted path: the folders around it are still there and would otherwise be drawn struck through.
    pub fn marks(&self) -> HashMap<String, Mark> {
        let mut out: HashMap<String, Mark> = HashMap::new();
        let root = self.root.trim_end_matches('/');
        let mut put = |at: &str, mark: Mark| {
            let e = out.entry(at.to_string()).or_insert(mark);
            // A path both deleted and present (`git rm --cached`: deleted in the index, untracked on disk) is there.
            *e = match (*e == Mark::Deleted, mark == Mark::Deleted) {
                (true, false) => mark,
                (false, true) => *e,
                _ => (*e).max(mark),
            };
        };
        for c in &self.changes {
            let Some(mark) = c.staged.max(c.unstaged) else { continue };
            let path = self.abs(&c.path);
            put(&path, mark);
            let kept = |m: Option<Mark>| m.filter(|m| *m != Mark::Deleted);
            let Some(folder_mark) = kept(c.staged).max(kept(c.unstaged)) else { continue };
            let mut at = path.as_str();
            while let Some(parent) = at.rfind('/').filter(|i| *i > root.len()).and_then(|i| at.get(..i)) {
                put(parent, folder_mark);
                at = parent;
            }
        }
        out
    }

    pub fn staged(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter().filter(|c| c.staged.is_some())
    }

    pub fn unstaged(&self) -> impl Iterator<Item = &Change> {
        self.changes.iter().filter(|c| c.unstaged.is_some())
    }
}

/// Output of `git status --porcelain=v1 -z --branch`.
pub fn parse_status(root: &str, out: &[u8]) -> Status {
    let mut st = Status { root: root.to_string(), ..Default::default() };
    let mut parts = out.split(|&b| b == 0).filter(|p| !p.is_empty());
    while let Some(entry) = parts.next() {
        if let Some(head) = entry.strip_prefix(b"## ") {
            parse_branch(&String::from_utf8_lossy(head), &mut st);
            continue;
        }
        // "XY path": two status letters, a space and at least one character of path.
        let [x, y, b' ', path @ ..] = entry else { continue };
        if path.is_empty() {
            continue;
        }
        let (x, y) = (*x, *y);
        let path = String::from_utf8_lossy(path).into_owned();
        // Rename/copy: the old path is a separate entry.
        let has_orig = matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C');
        let orig = if has_orig { parts.next().map(|o| String::from_utf8_lossy(o).into_owned()) } else { None };
        let conflict = matches!((x, y), (b'D', b'D') | (b'A', b'A') | (b'U', _) | (_, b'U'));
        let (staged, unstaged) = if conflict {
            (None, Some(Mark::Conflict))
        } else if x == b'?' {
            (None, Some(Mark::Untracked))
        } else {
            (Mark::from_code(x), Mark::from_code(y))
        };
        st.changes.push(Change { path, orig, staged, unstaged });
    }
    st.changes.sort_by(|a, b| a.path.cmp(&b.path));
    st
}

fn parse_branch(head: &str, st: &mut Status) {
    // "main...origin/main [ahead 1, behind 2]", "No commits yet on main", "HEAD (no branch)"
    let (names, counts) = match head.split_once(" [") {
        Some((n, c)) => (n, Some(c.trim_end_matches(']'))),
        None => (head, None),
    };
    if let Some(b) = names.strip_prefix("No commits yet on ").or_else(|| names.strip_prefix("Initial commit on ")) {
        st.branch = Some(b.to_string());
    } else if names.starts_with("HEAD (no branch)") {
        st.branch = None;
    } else {
        let (b, up) = names.split_once("...").map_or((names, None), |(b, u)| (b, Some(u)));
        st.branch = Some(b.to_string());
        st.upstream = up.map(str::to_string);
    }
    for c in counts.into_iter().flat_map(|c| c.split(", ")) {
        if let Some(n) = c.strip_prefix("ahead ") {
            st.ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = c.strip_prefix("behind ") {
            st.behind = n.parse().unwrap_or(0);
        }
    }
}

/// Repository settings that make git run a program: filter drivers (`git status` runs a clean filter on stale files),
/// diff and merge drivers, and the programs fetch, push, commit and rebase start. Matched against the lowercased names
/// `git config` prints (`core.fsmonitor` is handled separately: it is overridden, since `true` is the built-in daemon).
const PROGRAM_KEYS: &str = r"^(filter\..+\.(clean|smudge|process)|diff\.external|diff\..+\.(command|textconv)|merge\..+\.driver|core\.(sshcommand|askpass|gitproxy|editor|pager|hookspath)|sequence\.editor|credential\..*helper|gpg\.(.+\.)?program|uploadpack\.packobjectshook|extensions\.worktreeconfig)$";

/// The repository's own settings (its `.git/config` and what that includes) that name a program. Reading them runs
/// nothing. An error means they could not be read, which callers treat like a match.
pub fn program_settings(host: &dyn Host, dir: &str) -> Result<Vec<String>, String> {
    let out = git(host, dir, &["config", "--local", "--includes", "--name-only", "--get-regexp", PROGRAM_KEYS])?;
    match out.code {
        Some(0) => Ok(out.stdout_str().lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()),
        // Nothing matched.
        Some(1) => Ok(Vec::new()),
        _ => Err(failure_text(&out)),
    }
}

/// Status if the folder is inside a git repository; `None` otherwise.
/// `trusted == false`: the folder's author is not trusted. A repository's `core.fsmonitor` can run a command every time `git status`
/// runs (on open and every 4 seconds), so it is disabled in untrusted folders (the built-in watcher is unaffected). A repository
/// whose settings name any other program (a filter driver runs on `status` itself) gets no git at all until it is trusted: the
/// error says why, and without a status the editors show no blame or change marks either.
pub fn status_for(host: &dyn Host, dir: &str, trusted: bool) -> Result<Option<Status>, String> {
    let top = git(host, dir, &["rev-parse", "--show-toplevel", "--show-prefix", "--absolute-git-dir"])?;
    if !top.ok() {
        return Ok(None); // not a repository
    }
    if !trusted {
        let found = program_settings(host, dir).unwrap_or_else(|e| vec![e]);
        if !found.is_empty() {
            let shown: Vec<&str> = found.iter().map(String::as_str).take(3).collect();
            return Err(crate::i18n::tf(
                "Git is paused in this folder: its repository settings run programs ({}). Trust the folder to use Git here.",
                &[&shown.join(", ")],
            ));
        }
    }
    // The root is derived from the opened path: --show-toplevel resolves symlinks
    // (/tmp → /private/tmp), which would not match the paths in the tree.
    let text = top.stdout_str();
    let mut lines = text.lines();
    let toplevel = lines.next().unwrap_or_default().trim().to_string();
    let prefix = lines.next().unwrap_or_default().trim().trim_end_matches('/');
    let git_dir = lines.next().map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
    let dir = dir.trim_end_matches('/');
    let root = if prefix.is_empty() { dir.to_string() } else { dir.strip_suffix(&format!("/{prefix}")).map(str::to_string).unwrap_or(toplevel) };
    // --no-optional-locks: status must not rewrite the index; otherwise the watched
    // .git/index changes and triggers a new refresh (loop).
    let mut args = vec!["--no-optional-locks"];
    if !trusted {
        args.extend(["-c", "core.fsmonitor=false"]);
    }
    args.extend(["status", "--porcelain=v1", "-z", "--branch", "--untracked-files=all"]);
    let out = git_ok(host, &root, &args)?;
    let mut st = parse_status(&root, out.as_bytes());
    st.op = git_dir.as_deref().map_or_else(Default::default, |dir| crate::repos::OpState::read(host, dir));
    st.git_dir = git_dir;
    // One process for HEAD and all refs. Exit code 1 only means "no refs yet" (a repository without commits).
    let refs = git(host, &root, &["show-ref", "--head"]).ok().filter(|o| o.ok() || o.code == Some(1)).map(|o| o.stdout_str()).unwrap_or_default();
    (st.head, st.refs_stamp) = parse_show_ref(&refs);
    st.diff_algorithm = super::configured_diff_algorithm(host, &root);
    Ok(Some(st))
}

/// `git show-ref --head` output: HEAD's commit (the line ending in " HEAD") and a fingerprint of all lines.
pub fn parse_show_ref(out: &str) -> (Option<String>, u64) {
    use std::hash::{Hash as _, Hasher as _};
    let head = out.lines().find_map(|l| l.strip_suffix(" HEAD")).map(|h| h.trim().to_string()).filter(|h| !h.is_empty());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    out.hash(&mut hasher);
    (head, hasher.finish())
}

/// Content at a revision: `rev` is "HEAD" or "" (index). `None` if the file is not there.
pub fn show(host: &dyn Host, root: &str, rev: &str, rel: &str) -> Option<String> {
    let spec = format!("{rev}:{rel}");
    // `--no-textconv`: `.gitattributes` + `diff.<driver>.textconv` can run a command and yield converted text instead of the raw content.
    let out = git(host, root, &["show", "--no-textconv", &spec]).ok()?;
    // The editor does not put the BOM into the text: line 0 must not always look different in the comparison.
    out.ok().then(|| String::from_utf8_lossy(&out.stdout).trim_start_matches('\u{feff}').replace("\r\n", "\n"))
}

/// The size in bytes of each object `specs` name (`rev:path`, or `:path` for the index), `None` for one that is not there, from one
/// `git cat-file --batch-check`: no content is read, so a huge file can be refused before it travels over a connection.
/// The specs go one per line, so a path with a line break in it makes the count differ and the call fail: the caller then
/// reads without the cap, as it would without git.
pub fn blob_sizes(host: &dyn Host, root: &str, specs: &[&str]) -> Result<Vec<Option<u64>>, String> {
    let mut input = specs.join("\n");
    input.push('\n');
    let out = git_stdin(host, root, &["cat-file", "--batch-check"], Some(input.into_bytes()))?;
    if !out.ok() {
        return Err(failure_text(&out));
    }
    // `<oid> <type> <size>` for an object, `<spec> missing` for none.
    let sizes: Vec<Option<u64>> = out
        .stdout_str()
        .lines()
        .map(|line| if line.ends_with(" missing") { None } else { line.split(' ').nth(2).and_then(|size| size.parse().ok()) })
        .collect();
    if sizes.len() == specs.len() { Ok(sizes) } else { Err(format!("git cat-file answered {} of {} objects", sizes.len(), specs.len())) }
}

/// How git lists one file: its staged and unstaged marks, or `None` when it has no change. Neither side is read by the
/// client, so a file too large to show is still placed in the right sections.
///
/// A rename is only seen with both of its paths in the status, so a staged add is looked up again in the whole status: it
/// may be the new side of a rename, and `orig` then names the path in `HEAD`.
pub fn path_status(host: &dyn Host, root: &str, rel: &str) -> Result<Option<Change>, String> {
    let status = |untracked: &'static str, pathspec: &[&str]| {
        let mut args = vec![LITERAL_PATHSPECS, "--no-optional-locks", "-c", "core.fsmonitor=false", "status", "--porcelain=v1", "-z", untracked];
        args.extend_from_slice(pathspec);
        let out = git_ok(host, root, &args)?;
        Ok::<_, String>(parse_status(root, out.as_bytes()).changes.into_iter().find(|change| change.path == rel))
    };
    let change = status("--untracked-files=all", &["--", rel])?;
    // A staged add may be the new side of a rename, which only a status of the whole tree pairs up; renames are between
    // tracked paths, so that walk leaves untracked files out (a big repository may have many).
    if change.as_ref().is_some_and(|c| c.staged == Some(Mark::Added)) {
        return status("--untracked-files=no", &[]);
    }
    Ok(change)
}

/// Like [`show`], but a failure of git is not the same as "not there": `Ok(None)` is a file that does not exist in that revision (it was
/// added or deleted there, or the revision has no parent) and `Err` is why it could not be read (a damaged repository, a lock, no
/// permission). A comparison must not show an empty side for the second kind.
///
/// What failed is decided by the exit codes of plumbing commands, never by git's words: they are translated, so a German or Turkish
/// git would otherwise turn "not there" into an error.
pub fn show_checked(host: &dyn Host, root: &str, rev: &str, rel: &str) -> Result<Option<String>, String> {
    Ok(show_bytes_checked(host, root, rev, rel)?.map(|bytes| String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').replace("\r\n", "\n")))
}

/// [`show_checked`] without reading the content as text: the bytes of a file at `rev` (`""` is the index), for images and other
/// binary files.
pub fn show_bytes_checked(host: &dyn Host, root: &str, rev: &str, rel: &str) -> Result<Option<Vec<u8>>, String> {
    let spec = format!("{rev}:{rel}");
    let out = git(host, root, &["show", "--no-textconv", &spec])?;
    if out.ok() {
        return Ok(Some(out.stdout));
    }
    let why = || failure_text(&out).lines().next().unwrap_or_default().to_string();
    let succeeds = |args: &[&str]| git(host, root, args).map(|o| o.ok());
    if !succeeds(&["rev-parse", "--git-dir"])? {
        return Err(why());
    }
    if !succeeds(&["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")])? {
        return Ok(None);
    }
    // The revision is there. Is the path in its tree? An entry whose object cannot be read is a damaged repository, not an absent file.
    let listed = git(host, root, &["ls-tree", "-z", rev, "--", rel])?;
    if listed.ok() && listed.stdout.is_empty() { Ok(None) } else { Err(why()) }
}

/// Whether `hash` is the oldest commit a shallow clone has: its parent exists upstream but is not here, so "the file before this
/// commit" cannot be read and must not be shown as an empty file. A real first commit is not cut.
pub fn parent_is_cut(host: &dyn Host, root: &str, hash: &str) -> Result<bool, String> {
    let parents = git_ok(host, root, &["rev-list", "--parents", "-n", "1", hash])?;
    if parents.split_whitespace().nth(1).is_some() {
        return Ok(false);
    }
    let shallow = git_ok(host, root, &["rev-parse", "--is-shallow-repository"])?;
    if shallow.trim() != "true" {
        return Ok(false);
    }
    let file = git_ok(host, root, &["rev-parse", "--path-format=absolute", "--git-path", "shallow"])?;
    let (bytes, _) = host.read(file.trim()).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&bytes).lines().any(|line| line.trim() == hash))
}

/// File names are not patterns: without this `[ab].txt` would also match `a.txt` and `b.txt`, and `:(exclude)` or `*` in a name would be magic.
const LITERAL_PATHSPECS: &str = "--literal-pathspecs";

/// The most bytes of file names given to one git command. Windows allows about 32 KB for a whole command line and unix has a limit
/// of its own: a selection of thousands of files would fail with "Argument list too long".
const MAX_ARGS_BYTES: usize = 20_000;

/// `items` in groups whose names fit one command line each (a group always holds at least one item).
fn batches<T>(items: &[T], name_len: impl Fn(&T) -> usize) -> impl Iterator<Item = &[T]> {
    let mut rest = items;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut bytes = 0;
        let fit = rest.iter().take_while(|item| {
            bytes += name_len(item) + 1;
            bytes <= MAX_ARGS_BYTES
        });
        let (group, tail) = rest.split_at(fit.count().max(1));
        rest = tail;
        Some(group)
    })
}

pub fn stage(host: &dyn Host, root: &str, paths: &[String]) -> Result<(), String> {
    for group in batches(paths, String::len) {
        let mut args = vec![LITERAL_PATHSPECS, "add", "-A", "--"];
        args.extend(group.iter().map(String::as_str));
        git_ok(host, root, &args)?;
    }
    Ok(())
}

pub fn unstage(host: &dyn Host, root: &str, paths: &[String]) -> Result<(), String> {
    // Before the first commit there is no HEAD: `rm --cached` is needed.
    let has_head = git(host, root, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok_and(|o| o.ok());
    for group in batches(paths, String::len) {
        let mut args =
            if has_head { vec![LITERAL_PATHSPECS, "reset", "-q", "HEAD", "--"] } else { vec![LITERAL_PATHSPECS, "rm", "-q", "--cached", "-r", "--"] };
        args.extend(group.iter().map(String::as_str));
        git_ok(host, root, &args)?;
    }
    Ok(())
}

/// Discard unstaged changes. Untracked files are deleted (the UI asks first).
pub fn discard(host: &dyn Host, root: &str, changes: &[Change]) -> Result<(), String> {
    let (untracked, tracked): (Vec<&Change>, Vec<&Change>) = changes.iter().partition(|c| c.unstaged == Some(Mark::Untracked));
    for (command, list) in [(&["checkout", "-q"][..], &tracked), (&["clean", "-f", "-q"][..], &untracked)] {
        for group in batches(list, |c| c.path.len()) {
            let mut args = vec![LITERAL_PATHSPECS];
            args.extend(command);
            args.push("--");
            args.extend(group.iter().map(|c| c.path.as_str()));
            git_ok(host, root, &args)?;
        }
    }
    Ok(())
}

/// Identity commits in this repository are made with: (name, email). `None` if not set.
pub fn identity(host: &dyn Host, root: &str) -> (Option<String>, Option<String>) {
    let get =
        |key: &str| git(host, root, &["config", "--get", key]).ok().filter(|o| o.ok()).map(|o| o.stdout_str().trim().to_string()).filter(|v| !v.is_empty());
    (get("user.name"), get("user.email"))
}

/// Turn git's error message into guidance for the user (what to do if the identity is missing).
pub fn explain_commit_error(err: &str) -> String {
    let e = err.to_lowercase();
    if e.contains("author identity unknown") || e.contains("unable to auto-detect email") || e.contains("please tell me who you are") {
        return crate::i18n::tf(
            "Git doesn't know who you are on this host. Run these in the terminal: {0} and {1}",
            &[&"git config --global user.name \"Your Name\"", &"git config --global user.email you@example.com"],
        );
    }
    err.to_string()
}

/// How a commit is made. `all`: also stage tracked changes (for "Commit All" when nothing is staged). `amend`: change the
/// last commit; if the message is empty the old message is kept. `signoff`: add a `Signed-off-by` trailer.
/// `no_verify`: skip the pre-commit and commit-msg hooks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommitOptions {
    pub all: bool,
    pub amend: bool,
    pub signoff: bool,
    pub no_verify: bool,
    /// A merge, cherry-pick or revert is half done and git has its message ready (`MERGE_MSG`): an empty message keeps it.
    pub prepared: bool,
}

/// The message goes through stdin (`-F -`): no quoting or line-ending trouble.
pub fn commit(host: &dyn Host, root: &str, message: &str, opts: CommitOptions) -> Result<String, String> {
    let mut args = vec!["commit", "-q"];
    let keep_message = (opts.amend || opts.prepared) && message.trim().is_empty();
    args.extend(if keep_message { ["--no-edit"].as_slice() } else { ["-F", "-"].as_slice() });
    for (on, flag) in [(opts.all, "-a"), (opts.amend, "--amend"), (opts.signoff, "--signoff"), (opts.no_verify, "--no-verify")] {
        if on {
            args.push(flag);
        }
    }
    let stdin = (!keep_message).then(|| message.as_bytes().to_vec());
    let out = host.exec("git", &args, Some(root), stdin).map_err(|e| e.to_string())?;
    if out.ok() {
        Ok(git_ok(host, root, &["log", "-1", "--format=%h %s"]).unwrap_or_default().trim().to_string())
    } else {
        let msg = [out.stderr_str(), out.stdout_str().trim().to_string()].into_iter().find(|s| !s.is_empty());
        Err(explain_commit_error(&msg.unwrap_or_else(|| crate::i18n::t("git commit failed").into())))
    }
}

/// Undo the last commit: changes stay staged, and the message is returned (so it can be written back into the box).
/// On the first commit there is no `HEAD~1`: the branch ref is deleted (VS Code does the same).
pub fn undo_last_commit(host: &dyn Host, root: &str) -> Result<String, String> {
    let message = git_ok(host, root, &["log", "-1", "--format=%B"]).map_err(|_| crate::i18n::t("There is no commit to undo").to_string())?;
    let has_parent = git(host, root, &["rev-parse", "--verify", "-q", "HEAD~1"]).is_ok_and(|o| o.ok());
    if has_parent {
        git_ok(host, root, &["reset", "-q", "--soft", "HEAD~1"])?;
    } else {
        git_ok(host, root, &["update-ref", "-d", "HEAD"])?;
    }
    Ok(message.trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::repo;

    /// A shallow clone ends at a commit whose parent is not here: that is not "the file was added", and a real first commit is.
    #[cfg(unix)]
    #[test]
    fn the_end_of_a_shallow_clone_is_not_a_first_commit() {
        let Some((dir, run)) = repo("shallow-origin") else { return };
        for n in 2..=3 {
            std::fs::write(dir.join("f.txt"), format!("version {n}\n")).unwrap();
            run(&["commit", "-q", "-am", &format!("v{n}")]).unwrap();
        }
        let copy = dir.with_file_name(format!("codeyard-shallow-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&copy);
        let url = format!("file://{}", dir.display());
        let cloned = crate::test_git::git().args(["clone", "-q", "--depth", "1", &url]).arg(&copy).output().unwrap();
        assert!(cloned.status.success(), "{}", String::from_utf8_lossy(&cloned.stderr));
        let host = host::local();
        let (origin, shallow) = (dir.to_string_lossy().into_owned(), copy.to_string_lossy().into_owned());
        let head = |d: &std::path::Path| {
            let out = crate::test_git::git().args(["rev-parse", "HEAD"]).current_dir(d).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let first = {
            let out = crate::test_git::git().args(["rev-list", "--max-parents=0", "HEAD"]).current_dir(&dir).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        assert_eq!(parent_is_cut(&host, &origin, &head(&dir)), Ok(false), "a commit with a parent");
        assert_eq!(parent_is_cut(&host, &origin, &first), Ok(false), "the real first commit is where history starts");
        assert_eq!(parent_is_cut(&host, &shallow, &head(&copy)), Ok(true), "the boundary of the clone");
        let _ = std::fs::remove_dir_all(&copy);
    }

    #[test]
    fn show_checked_tells_a_missing_file_from_a_git_failure() {
        let Some((dir, run)) = repo("show-checked") else { return };
        std::fs::write(dir.join("\u{c7}al\u{131}\u{15f}ma \u{1f680}.txt"), "new\n").unwrap();
        run(&["add", "-A"]).unwrap();
        run(&["commit", "-q", "-m", "second"]).unwrap();
        let host = host::local();
        let d = dir.to_string_lossy().into_owned();
        assert_eq!(show_checked(&host, &d, "HEAD", "f.txt"), Ok(Some("base\n".into())));
        assert_eq!(show_checked(&host, &d, "HEAD", "\u{c7}al\u{131}\u{15f}ma \u{1f680}.txt"), Ok(Some("new\n".into())), "Turkish letters and emoji in a name");
        // The file is new in HEAD: the parent does not have it. That is "not there", not a failure.
        assert_eq!(show_checked(&host, &d, "HEAD^", "\u{c7}al\u{131}\u{15f}ma \u{1f680}.txt"), Ok(None));
        assert_eq!(show_checked(&host, &d, "HEAD", "never-existed.txt"), Ok(None));
        // The first commit has no parent.
        assert_eq!(show_checked(&host, &d, "HEAD~1^", "f.txt"), Ok(None));
        // A folder that is not a repository is a failure with git's words, not an empty side.
        let outside = std::env::temp_dir().join(format!("codeyard-show-checked-outside-{}", std::process::id()));
        std::fs::create_dir_all(&outside).unwrap();
        let err = show_checked(&host, &outside.to_string_lossy(), "HEAD", "f.txt").unwrap_err();
        assert!(!err.is_empty(), "git's own line comes with the failure");
        let _ = std::fs::remove_dir_all(&outside);
        // A damaged object store is a failure too.
        let objects = dir.join(".git/objects");
        let blob = run(&["rev-parse", "HEAD:f.txt"]).unwrap();
        let (fan, rest) = blob.trim().split_at(2);
        std::fs::remove_file(objects.join(fan).join(rest)).unwrap();
        assert!(show_checked(&host, &d, "HEAD", "f.txt").is_err(), "a missing object must not look like an absent file");
    }

    #[test]
    fn marks_reach_every_folder_of_a_path_with_any_characters() {
        let change = |path: &str| Change { path: path.into(), orig: None, staged: None, unstaged: Some(Mark::Modified) };
        let status = |root: &str, paths: &[&str]| Status { root: root.into(), changes: paths.iter().map(|p| change(p)).collect(), ..Default::default() };
        let st = status("/ev/Çalışma", &["src/ü/\u{1f680} roket.rs", "kök.txt"]);
        let marks = st.marks();
        for key in ["/ev/Çalışma/src/ü/\u{1f680} roket.rs", "/ev/Çalışma/src/ü", "/ev/Çalışma/src", "/ev/Çalışma/kök.txt"] {
            assert_eq!(marks.get(key), Some(&Mark::Modified), "{key}: {marks:?}");
        }
        // The root is where the climb stops: nothing above it, and no panic for an empty or trailing-slash root or an empty path.
        assert!(!marks.contains_key("/ev"));
        for (root, path) in [("", "a/b.rs"), ("/", "a/b.rs"), ("/r/", "a/b.rs"), ("/r", ""), ("/r", "/")] {
            let _ = status(root, &[path]).marks();
        }
        assert!(Status::default().marks().is_empty());
    }

    #[test]
    fn a_deleted_file_does_not_mark_its_folders_deleted() {
        let change = |path: &str, staged, unstaged| Change { path: path.into(), orig: None, staged, unstaged };
        let st = Status {
            root: "/r".into(),
            changes: vec![
                change("only/gone.rs", None, Some(Mark::Deleted)),
                change("mixed/gone.rs", Some(Mark::Deleted), None),
                change("mixed/sub/kept.rs", None, Some(Mark::Modified)),
                change("added/then-removed.rs", Some(Mark::Added), Some(Mark::Deleted)),
                change("clash/both.rs", None, Some(Mark::Conflict)),
            ],
            ..Default::default()
        };
        let marks = st.marks();
        assert_eq!(marks["/r/only/gone.rs"], Mark::Deleted, "the file itself is still marked");
        assert!(!marks.contains_key("/r/only"), "a folder that still exists is not deleted: {marks:?}");
        assert_eq!(marks["/r/mixed"], Mark::Modified, "the folder shows what is left in it");
        assert_eq!(marks["/r/mixed/sub"], Mark::Modified);
        assert_eq!(marks["/r/added/then-removed.rs"], Mark::Deleted);
        assert_eq!(marks["/r/added"], Mark::Added, "the staged half still reaches the folder");
        assert_eq!(marks["/r/clash"], Mark::Conflict);
    }

    #[test]
    fn a_file_untracked_after_its_removal_from_the_index_is_not_struck_through() {
        // `git rm --cached kept.rs`: deleted in the index, still on disk as an untracked file.
        let st = parse_status("/r", b"## main\0D  src/kept.rs\0?? src/kept.rs\0");
        let marks = st.marks();
        assert_eq!(marks["/r/src/kept.rs"], Mark::Untracked, "the file is still there: {marks:?}");
        assert_eq!(marks["/r/src"], Mark::Untracked);
    }

    #[test]
    fn show_ref_gives_head_and_a_fingerprint_that_follows_every_ref() {
        let base = "1111 HEAD\n1111 refs/heads/main\n2222 refs/remotes/origin/main\n";
        let (head, stamp) = parse_show_ref(base);
        assert_eq!(head.as_deref(), Some("1111"));
        // A new branch on the same commit, a moved remote branch, a tag: HEAD is the same, the fingerprint is not.
        for changed in [format!("{base}1111 refs/heads/feature/x\n"), base.replace("2222", "3333"), format!("{base}1111 refs/tags/v1\n")] {
            let (h, s) = parse_show_ref(&changed);
            assert_eq!(h.as_deref(), Some("1111"));
            assert_ne!(s, stamp, "{changed}");
        }
        // No commits yet: no HEAD.
        assert_eq!(parse_show_ref("").0, None);
    }

    #[test]
    fn parses_porcelain_status() {
        let out = b"## main...origin/main [ahead 2, behind 1]\0 M src/a.rs\0M  b.txt\0MM c.rs\0A  yeni.rs\0R  yeni ad.rs\0eski.rs\0?? dir/x.md\0UU cakis.rs\0 D silindi.rs\0";
        let st = parse_status("/r", out);
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert_eq!(st.upstream.as_deref(), Some("origin/main"));
        assert_eq!((st.ahead, st.behind), (2, 1));
        let get = |p: &str| st.changes.iter().find(|c| c.path == p).unwrap().clone();
        assert_eq!((get("src/a.rs").staged, get("src/a.rs").unstaged), (None, Some(Mark::Modified)));
        assert_eq!((get("b.txt").staged, get("b.txt").unstaged), (Some(Mark::Modified), None));
        assert_eq!((get("c.rs").staged, get("c.rs").unstaged), (Some(Mark::Modified), Some(Mark::Modified)));
        assert_eq!(get("yeni ad.rs").orig.as_deref(), Some("eski.rs"), "path with spaces and the old name");
        assert_eq!(get("dir/x.md").unstaged, Some(Mark::Untracked));
        assert_eq!(get("cakis.rs").unstaged, Some(Mark::Conflict));
        assert_eq!(st.staged().count(), 4);
        assert_eq!(st.unstaged().count(), 5);

        let marks = st.marks();
        assert_eq!(marks["/r/src/a.rs"], Mark::Modified);
        assert_eq!(marks["/r/src"], Mark::Modified, "folder carries its contents' mark");
        assert_eq!(marks["/r/dir"], Mark::Untracked);
        assert_eq!(marks["/r/silindi.rs"], Mark::Deleted);
        assert!(!marks.contains_key("/r"), "root is not marked");
    }

    #[test]
    fn branch_header_variants() {
        assert_eq!(parse_status("/r", b"## No commits yet on main\0").branch.as_deref(), Some("main"));
        assert_eq!(parse_status("/r", b"## HEAD (no branch)\0").branch, None);
        let st = parse_status("/r", b"## feature/x\0");
        assert_eq!((st.branch.as_deref(), st.upstream), (Some("feature/x"), None));
    }

    #[test]
    fn missing_identity_gets_actionable_message() {
        let m = explain_commit_error("Author identity unknown\n\n*** Please tell me who you are.\n\nRun\n\n  git config --global user.email");
        assert!(m.contains("git config --global user.name"), "{m}");
        assert_eq!(explain_commit_error("nothing to commit"), "nothing to commit");
    }

    #[test]
    fn identity_is_read_from_the_repo_config() {
        let dir = std::env::temp_dir().join(format!("codeyard-identity-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| crate::test_git::git().args(args).current_dir(&dir).output().is_ok_and(|o| o.status.success());
        if !run(&["init", "-q"]) {
            return;
        }
        let host = host::local();
        let d = dir.to_string_lossy().into_owned();
        // Local setting: read independently of the global setting.
        assert!(run(&["config", "user.name", "Ada Lovelace"]) && run(&["config", "user.email", "ada@example.com"]));
        assert_eq!(identity(&host, &d), (Some("Ada Lovelace".into()), Some("ada@example.com".into())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A repository's clean filter runs on `git status` for every file whose stat data is stale (any freshly extracted
    /// checkout). In an untrusted folder git is paused instead, and the filter never runs.
    #[cfg(unix)]
    #[test]
    fn an_untrusted_repository_with_a_filter_driver_pauses_git_instead_of_running_it() {
        let Some((dir, run)) = repo("filter-driver") else { return };
        let marker = dir.join("..").join(format!("codeyard-filter-marker-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        std::fs::write(dir.join(".gitattributes"), "* filter=x\n").unwrap();
        run(&["config", "filter.x.clean", &format!("sh -c 'touch {}; cat'", marker.display())]).unwrap();
        // Make the index stale, like a checkout copied from an archive.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(dir.join("f.txt")).unwrap().set_modified(later).unwrap();
        let host = host::local();
        let d = dir.to_string_lossy().into_owned();
        let err = status_for(&host, &d, false).expect_err("git must pause in an untrusted folder with a filter driver");
        assert!(err.contains("filter.x.clean"), "the message names the setting: {err}");
        assert!(!marker.exists(), "the repository's filter ran in an untrusted folder");
        // Trusted: git runs as in a terminal, filter included (this proves the test would notice).
        assert!(status_for(&host, &d, true).unwrap().is_some());
        assert!(marker.exists(), "the filter is expected to run for a trusted folder");
        let _ = std::fs::remove_file(&marker);
        // Ordinary settings do not pause anything.
        run(&["config", "--unset", "filter.x.clean"]).unwrap();
        run(&["config", "core.fsmonitor", "true"]).unwrap();
        assert!(status_for(&host, &d, false).unwrap().is_some());
        assert!(program_settings(&host, &d).unwrap().is_empty());
    }

    /// A repository can name a program in `core.fsmonitor` that `git status` runs; in an untrusted folder it must not run.
    #[cfg(unix)]
    #[test]
    fn status_in_an_untrusted_folder_does_not_run_the_repository_fsmonitor_command() {
        let Some((dir, run)) = repo("fsmonitor-hook") else { return };
        let marker = dir.join("..").join(format!("codeyard-fsmon-marker-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let hook = dir.join("hook.sh");
        std::fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\nprintf '\\0'\n", marker.display())).unwrap();
        crate::test_files::make_executable(&hook);
        let hook_path = hook.to_string_lossy().into_owned();
        if run(&["config", "core.fsmonitor", &hook_path]).is_none() {
            return;
        }
        let host = host::local();
        let d = dir.to_string_lossy().into_owned();
        // Untrusted: the command is not run.
        assert!(status_for(&host, &d, false).unwrap().is_some());
        assert!(!marker.exists(), "git status executed the repository's fsmonitor command in an untrusted folder");
        // Trusted: git behaves as in a terminal (this proves the test would notice the difference).
        let _ = status_for(&host, &d, true);
        assert!(marker.exists(), "the fsmonitor hook is expected to run for a trusted folder");
        let _ = std::fs::remove_file(&marker);
    }

    /// A file named `[ab].txt` is also a glob that matches `a.txt` and `b.txt`: paths must be taken literally.
    #[test]
    fn file_names_with_glob_characters_only_touch_that_file() {
        let Some((dir, run)) = repo("glob-names") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        let odd = "[ab].txt";
        for name in [odd, "a.txt", "b.txt"] {
            std::fs::write(dir.join(name), "x\n").unwrap();
        }
        stage(&host, &root, &[odd.to_string()]).unwrap();
        let staged = run(&["diff", "--cached", "--name-only"]).unwrap();
        assert_eq!(staged.trim(), odd, "only the named file is staged");
        unstage(&host, &root, &[odd.to_string()]).unwrap();
        assert_eq!(run(&["diff", "--cached", "--name-only"]).unwrap().trim(), "");
        let change = Change { path: odd.into(), orig: None, staged: None, unstaged: Some(Mark::Untracked) };
        discard(&host, &root, &[change]).unwrap();
        assert!(dir.join("a.txt").exists() && dir.join("b.txt").exists(), "discarding one untracked file deleted others");
        assert!(!dir.join(odd).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Staging a very large selection must not hit the operating system's limit on the length of a command line: the
    /// names go to the tool in several commands, each under `MAX_ARGS_BYTES`.
    #[test]
    fn staging_and_unstaging_many_long_paths_work() {
        let Some((dir, run)) = repo("many-paths") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        // Windows refuses paths over 260 characters, so there the names are short and there are more of them: the names add up to
        // the same size either way, and that is what has to be split.
        let fill = if cfg!(windows) { 50 } else { 200 };
        let count = 5 * MAX_ARGS_BYTES / (fill + 9) + 10;
        let names: Vec<String> = (0..count).map(|i| format!("{}{i:05}.txt", "n".repeat(fill))).collect();
        assert!(batches(&names, String::len).count() >= 5, "the names fit in few commands: the test no longer splits anything");
        for name in &names {
            std::fs::write(dir.join(name), "x\n").unwrap();
        }
        stage(&host, &root, &names).unwrap();
        assert_eq!(run(&["diff", "--cached", "--name-only"]).unwrap().lines().count(), names.len());
        unstage(&host, &root, &names).unwrap();
        assert_eq!(run(&["diff", "--cached", "--name-only"]).unwrap().lines().count(), 0);
        let changes: Vec<Change> = names.iter().map(|p| Change { path: p.clone(), orig: None, staged: None, unstaged: Some(Mark::Untracked) }).collect();
        discard(&host, &root, &changes).unwrap();
        assert!(names.iter().all(|n| !dir.join(n).exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commit_flags_add_a_signoff_trailer_and_skip_hooks() {
        let Some((dir, run)) = repo("commit-flags") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        // Plain commit: no trailer.
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        run(&["add", "-A"]).unwrap();
        commit(&host, &root, "plain", CommitOptions::default()).unwrap();
        assert!(!run(&["log", "-1", "--format=%B"]).unwrap().contains("Signed-off-by"));
        // Signed off.
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        run(&["add", "-A"]).unwrap();
        commit(&host, &root, "signed", CommitOptions { signoff: true, ..Default::default() }).unwrap();
        assert!(run(&["log", "-1", "--format=%B"]).unwrap().contains("Signed-off-by: Test <t@example.com>"));
        // A pre-commit hook that refuses: the commit fails, and --no-verify gets past it.
        #[cfg(unix)]
        {
            let hook = dir.join(".git/hooks/pre-commit");
            std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
            std::fs::write(&hook, "#!/bin/sh\necho refused by hook >&2\nexit 1\n").unwrap();
            crate::test_files::make_executable(&hook);
            std::fs::write(dir.join("c.txt"), "c\n").unwrap();
            run(&["add", "-A"]).unwrap();
            assert!(commit(&host, &root, "hooked", CommitOptions::default()).unwrap_err().contains("refused by hook"));
            commit(&host, &root, "skipped", CommitOptions { no_verify: true, ..Default::default() }).unwrap();
            assert_eq!(run(&["log", "-1", "--format=%s"]).unwrap().trim(), "skipped");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A real `git commit` with SSH signing and a key that is not there: what git prints reaches the plain-words explanation.
    #[test]
    fn a_commit_that_ssh_cannot_sign_is_explained() {
        let Some((dir, run)) = repo("commit-ssh-sign") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        run(&["config", "gpg.format", "ssh"]).unwrap();
        run(&["config", "commit.gpgsign", "true"]).unwrap();
        run(&["config", "user.signingkey", &dir.join("no-such-key.pub").to_string_lossy()]).unwrap();
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        run(&["add", "-A"]).unwrap();
        let err = commit(&host, &root, "signed", CommitOptions::default()).unwrap_err();
        let text = crate::git::explain(&err).unwrap_or_default();
        assert!(text.contains("user.signingkey names cannot be read"), "{err:?} → {text:?}");
        run(&["config", "--unset", "user.signingkey"]).unwrap();
        let err = commit(&host, &root, "signed", CommitOptions::default()).unwrap_err();
        assert!(crate::git::explain(&err).unwrap_or_default().contains("no key is set"), "{err:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
