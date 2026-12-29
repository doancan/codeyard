//! Git history graph: places `git log --all` output into lanes.
//! Only parsing and layout live here (drawing is in `scm.rs`); testable.

use host::Host;

/// Name label attached to a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefLabel {
    pub name: String,
    pub kind: RefKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    /// The checked-out branch (HEAD).
    Head,
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphCommit {
    pub hash: String,
    pub short: String,
    pub parents: Vec<String>,
    pub author: String,
    pub email: String,
    /// "3 days ago"
    pub when: String,
    /// "2026-10-23 21:46"
    pub date: String,
    pub subject: String,
    pub refs: Vec<RefLabel>,
    /// The upstream has this commit and the checked-out branch does not: a pull would bring it in.
    pub incoming: bool,
    /// The checked-out branch has this commit and its upstream does not: a push would send it.
    pub outgoing: bool,
}

/// Whose history is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// All local and remote branches.
    #[default]
    All,
    /// Only the checked-out branch's (HEAD) history.
    Current,
}

/// Maximum lane count of the graph: more are squeezed into the last lane (so the left gutter doesn't keep growing).
pub const MAX_COLS: usize = 7;

/// Squeezes lanes into `max` columns: the overflow is drawn on top of each other in the last column.
pub fn cap_lanes(rows: &mut [GraphRow], max: usize) {
    let max = max.max(1);
    let fix = |c: &mut usize| *c = (*c).min(max - 1);
    for r in rows {
        fix(&mut r.col);
        for l in r.pass.iter_mut().chain(r.merge_in.iter_mut()).chain(r.fork_out.iter_mut()) {
            fix(&mut l.col);
        }
        r.width = r.width.min(max);
    }
}

/// A lane to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lane {
    pub col: usize,
    /// Color index (`lane_color`).
    pub color: usize,
    /// Only commits that are not pulled yet lead into it: drawn faint, like them.
    pub incoming: bool,
}

/// Drawing info for one row. Upper half: `above` and `merge_in`; lower half: `below` and `fork_out`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphRow {
    pub col: usize,
    pub color: usize,
    /// Lanes passing straight through the row.
    pub pass: Vec<Lane>,
    /// Line coming into the node from above (its color).
    pub above: Option<usize>,
    /// The line from above comes only from commits that are not pulled yet.
    pub above_incoming: bool,
    /// Other lanes waiting for the same commit: a curve from above into the node.
    pub merge_in: Vec<Lane>,
    /// Line continuing down from the node (first parent).
    pub below: Option<usize>,
    /// Curves from the node to the lanes of the extra parents (merge commit).
    pub fork_out: Vec<Lane>,
    /// Widest lane count in this row.
    pub width: usize,
    /// The commit is not pulled yet: its node and the lines it starts (`below`, `fork_out`) are faint.
    pub incoming: bool,
}

/// Colors in the rotating palette: one per branch, `lane_color` maps them onto the theme.
const COLORS: usize = 7;

/// The color of the checked-out branch's line: always the accent color, so the line you are on stands out.
pub const HEAD_COLOR: usize = COLORS;

/// A running lane: the commit it waits for, its color, and whether only commits that are not pulled yet wait on it.
struct Waiting {
    hash: String,
    color: usize,
    incoming: bool,
}

type Lanes = Vec<Option<Waiting>>;

fn lane(lanes: &Lanes, col: usize) -> Lane {
    let w = lanes[col].as_ref();
    Lane { col, color: w.map_or(0, |w| w.color), incoming: w.is_some_and(|w| w.incoming) }
}

/// The name a lane is known by: the first local or remote branch that points at the commit, without its remote (`origin/x` is `x`).
fn branch_name(c: &GraphCommit) -> Option<&str> {
    let by = |kind: RefKind| c.refs.iter().find(|r| r.kind == kind);
    let r = by(RefKind::Local).or_else(|| by(RefKind::Remote))?;
    Some(if r.kind == RefKind::Remote { r.name.split_once('/').map_or(r.name.as_str(), |(_, n)| n) } else { r.name.as_str() })
}

/// The color a branch prefers. The same name always gets the same color (the history shown, the limit or a reload change
/// nothing); the usual trunk names have colors of their own, so `main` is the same color in every repository.
fn preferred_color(name: &str) -> usize {
    match name {
        "main" | "master" | "trunk" => 0,
        "develop" | "dev" | "development" => 1,
        _ => {
            // FNV-1a: fixed by definition, unlike the standard hasher.
            let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
            (hash % COLORS as u64) as usize
        }
    }
}

/// `preferred` if no running lane has it, else the next free color after it; all in use: `preferred` (lanes then share).
fn free_color(preferred: usize, lanes: &Lanes) -> usize {
    (0..COLORS).map(|i| (preferred + i) % COLORS).find(|c| !lanes.iter().flatten().any(|w| w.color == *c)).unwrap_or(preferred % COLORS)
}

/// Drawing row for each commit. Commits must be ordered children-first (`git log --date-order`).
///
/// A lane's color belongs to its branch: the checked-out branch is `HEAD_COLOR`, a branch with a name gets the color its name
/// prefers (and the next free one if a lane on screen has it), a line without a name (a merged, deleted branch) the next free one.
///
/// A lane is faint (`Lane::incoming`) while only commits that are not pulled yet wait on it: the line from the last of them
/// into HEAD is faint, a local branch passing their rows is not, and a local commit that joins a faint lane makes the rest of
/// it full.
pub fn layout(commits: &[GraphCommit]) -> Vec<GraphRow> {
    let mut lanes: Lanes = Vec::new();
    let mut spare = 0usize;
    let mut rows = Vec::with_capacity(commits.len());
    for c in commits {
        let matching: Vec<usize> = lanes.iter().enumerate().filter(|(_, l)| l.as_ref().is_some_and(|w| w.hash == c.hash)).map(|(i, _)| i).collect();
        let width_before = lanes.len();
        let (col, color, above, above_incoming) = match matching.first() {
            Some(&i) => {
                let l = lane(&lanes, i);
                // HEAD below commits that are not pulled yet: the line coming in keeps the upstream's color, the checked-out line
                // is the accent color from HEAD on, behind or not.
                let color = if c.refs.iter().any(|r| r.kind == RefKind::Head) { HEAD_COLOR } else { l.color };
                (i, color, Some(l.color), l.incoming)
            }
            None => {
                let i = lanes.iter().position(Option::is_none).unwrap_or(lanes.len());
                if i == lanes.len() {
                    lanes.push(None);
                }
                let color = if c.refs.iter().any(|r| r.kind == RefKind::Head) {
                    HEAD_COLOR
                } else {
                    let unnamed = spare;
                    spare += 1;
                    free_color(branch_name(c).map_or(unnamed, preferred_color), &lanes)
                };
                (i, color, None, false)
            }
        };
        let merge_in: Vec<Lane> = matching.iter().skip(1).map(|&i| lane(&lanes, i)).collect();
        let passing: Vec<usize> = lanes.iter().enumerate().filter(|(i, l)| l.is_some() && *i != col && !matching.contains(i)).map(|(i, _)| i).collect();
        for &i in matching.iter().skip(1) {
            lanes[i] = None;
        }
        let mut below = None;
        let mut fork_out = Vec::new();
        match c.parents.split_first() {
            None => lanes[col] = None,
            Some((first, rest)) => {
                lanes[col] = Some(Waiting { hash: first.clone(), color, incoming: c.incoming });
                below = Some(color);
                for p in rest {
                    if let Some(j) = lanes.iter().position(|l| l.as_ref().is_some_and(|w| w.hash == *p)) {
                        // A commit that is here needs this line too: from here on it is not only the incoming ones'.
                        if let Some(w) = lanes[j].as_mut() {
                            w.incoming &= c.incoming;
                        }
                        fork_out.push(Lane { col: j, color: lane(&lanes, j).color, incoming: c.incoming });
                    } else {
                        let j = lanes.iter().position(Option::is_none).unwrap_or(lanes.len());
                        if j == lanes.len() {
                            lanes.push(None);
                        }
                        let k = free_color(spare, &lanes);
                        spare += 1;
                        lanes[j] = Some(Waiting { hash: p.clone(), color: k, incoming: c.incoming });
                        fork_out.push(Lane { col: j, color: k, incoming: c.incoming });
                    }
                }
            }
        }
        // Read once the parents are placed: a lane this commit joins is drawn full through its row, where the curve meets it.
        let pass: Vec<Lane> = passing.into_iter().map(|i| lane(&lanes, i)).collect();
        let width = width_before.max(lanes.len()).max(col + 1);
        while lanes.last().is_some_and(Option::is_none) {
            lanes.pop();
        }
        rows.push(GraphRow { col, color, pass, above, above_incoming, merge_in, below, fork_out, width, incoming: c.incoming });
    }
    rows
}

/// `%D` output. `git log` is asked for full names ("HEAD -> refs/heads/main, refs/remotes/origin/main, tag: refs/tags/v1.0"),
/// because short names can't tell a local `feature/x` from the remote branch `origin/x`. Short names are still understood.
pub fn parse_refs(decor: &str) -> Vec<RefLabel> {
    let mut out = Vec::new();
    let short = |name: &str| -> (String, Option<RefKind>) {
        if let Some(n) = name.strip_prefix("refs/heads/") {
            (n.to_string(), Some(RefKind::Local))
        } else if let Some(n) = name.strip_prefix("refs/remotes/") {
            (n.to_string(), Some(RefKind::Remote))
        } else if let Some(n) = name.strip_prefix("refs/tags/") {
            (n.to_string(), Some(RefKind::Tag))
        } else {
            (name.to_string(), None)
        }
    };
    for part in decor.split(", ").map(str::trim).filter(|p| !p.is_empty()) {
        if let Some(rest) = part.strip_prefix("HEAD -> ") {
            out.push(RefLabel { name: short(rest).0, kind: RefKind::Head });
        } else if part == "HEAD" {
            out.push(RefLabel { name: "HEAD".into(), kind: RefKind::Head });
        } else if let Some(t) = part.strip_prefix("tag: ") {
            out.push(RefLabel { name: short(t).0, kind: RefKind::Tag });
        } else {
            let (name, kind) = short(part);
            // A remote's default branch pointer ("origin/HEAD") repeats the branch it points to.
            if kind == Some(RefKind::Remote) && name.ends_with("/HEAD") {
                continue;
            }
            let kind = kind.unwrap_or(if name.contains('/') && !name.starts_with("refs/") { RefKind::Remote } else { RefKind::Local });
            out.push(RefLabel { name, kind });
        }
    }
    out
}

const FORMAT: &str = "--format=%x1e%H%x1f%h%x1f%P%x1f%an%x1f%ae%x1f%ar%x1f%ad%x1f%D%x1f%s";

pub fn parse_graph_log(out: &str) -> Vec<GraphCommit> {
    out.split('\x1e')
        .filter_map(|rec| {
            let f: Vec<&str> = rec.trim_end_matches('\n').split('\x1f').collect();
            let [hash, short, parents, author, email, when, date, decor, subject] = f[..] else { return None };
            if hash.is_empty() {
                return None;
            }
            Some(GraphCommit {
                hash: hash.into(),
                short: short.into(),
                parents: parents.split_whitespace().map(str::to_string).collect(),
                author: author.into(),
                email: email.into(),
                when: when.into(),
                date: date.into(),
                subject: subject.into(),
                refs: parse_refs(decor),
                incoming: false,
                outgoing: false,
            })
        })
        .collect()
}

/// History of all branches (newest first, children first). Empty list for an empty repository.
pub fn log(host: &dyn Host, root: &str, limit: usize, scope: Scope) -> Result<Vec<GraphCommit>, String> {
    let n = format!("-n{limit}");
    let mut args = vec!["log", "--date-order", "--decorate=full", "--date=format:%Y-%m-%d %H:%M", &n, FORMAT];
    if scope == Scope::All {
        // The branches, tags and remote branches, and HEAD for a detached one. Not `--all`: that adds stashes (commits with an
        // "index on …" parent; the Stashes section lists them), notes, replaced and rewritten-away refs to the history.
        args.splice(1..1, ["--branches", "--tags", "--remotes", "HEAD"]);
    }
    // A file can be called HEAD, and git then asks which is meant.
    args.push("--");
    let out = crate::git::exec(host, root, &args, None)?;
    if !out.ok() {
        // No commits at all: not an error, an empty graph.
        if crate::git::head(host, root)?.is_none() {
            return Ok(Vec::new());
        }
        let err = out.stderr_str();
        return Err(if err.is_empty() { "git log failed".into() } else { err });
    }
    Ok(parse_graph_log(&out.stdout_str()))
}

/// Commits the upstream has and the checked-out branch does not (`HEAD..@{upstream}`): what a pull would bring in. Empty without
/// an upstream or a HEAD; the graph then simply draws nothing as incoming.
pub fn incoming(host: &dyn Host, root: &str, limit: usize) -> Result<std::collections::HashSet<String>, String> {
    between(host, root, limit, "HEAD..@{upstream}")
}

fn between(host: &dyn Host, root: &str, limit: usize, range: &str) -> Result<std::collections::HashSet<String>, String> {
    // The graph shows `limit` commits at most, so a branch far behind its upstream does not read the rest.
    let out = crate::git::exec(host, root, &["rev-list", &format!("-n{limit}"), range], None)?;
    if out.ok() {
        return Ok(out.stdout_str().lines().map(str::to_string).collect());
    }
    // Git has one exit code for every failure: ask for the two reasons that are none.
    if crate::git::head(host, root)?.is_none() || !crate::git::has_upstream(host, root)? { Ok(Default::default()) } else { Err(out.stderr_str()) }
}

/// Commits the checked-out branch has and its upstream does not (`@{upstream}..HEAD`): what a push would send. Empty without an
/// upstream (every commit would be "unpushed" then, which says nothing), or without a HEAD.
pub fn outgoing(host: &dyn Host, root: &str, limit: usize) -> Result<std::collections::HashSet<String>, String> {
    between(host, root, limit, "@{upstream}..HEAD")
}

/// Files a commit changed: (status letter, path, old path).
pub fn changed_files(host: &dyn Host, root: &str, hash: &str) -> Result<Vec<(char, String, Option<String>)>, String> {
    let out = crate::git::exec(host, root, &["-c", "core.quotepath=off", "show", "--name-status", "--format=", "-M", "--first-parent", hash], None)?;
    if !out.ok() {
        return Err(out.stderr_str());
    }
    Ok(parse_name_status(&out.stdout_str()))
}

/// `--name-status` lines: (status letter, path, old path on a rename).
pub fn parse_name_status(out: &str) -> Vec<(char, String, Option<String>)> {
    out.lines()
        .filter_map(|l| {
            let mut it = l.split('\t');
            let status = it.next()?.chars().next()?;
            let a = it.next()?.to_string();
            match it.next() {
                Some(b) => Some((status, b.to_string(), Some(a))),
                None => Some((status, a, None)),
            }
        })
        .collect()
}

/// A file change: status letter, path, old path (on rename), added/deleted lines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileChange {
    pub status: char,
    pub path: String,
    pub old: Option<String>,
    /// `None` for a binary file.
    pub added: Option<usize>,
    pub deleted: Option<usize>,
}

/// Details of the selected commit (the section under the graph).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitDetail {
    pub hash: String,
    pub author: String,
    pub email: String,
    pub date: String,
    pub parents: Vec<String>,
    /// Full message including the subject line.
    pub message: String,
    pub files: Vec<FileChange>,
    pub signature: Signature,
}

/// What git says of a commit's signature (`%G?`), with the signer (`%GS`) when there is one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Signature {
    #[default]
    Unsigned,
    /// `G`: good, from a trusted key.
    Good(String),
    /// `U`: good, but the key is not trusted (or, for SSH, not in `gpg.ssh.allowedSignersFile`).
    Untrusted(String),
    /// `X`, `Y`: good, but the signature or the key has expired.
    Expired(String),
    /// `R`: made with a revoked key.
    Revoked(String),
    /// `B`: the signature does not match the commit.
    Bad(String),
    /// `E`, or `N` on a commit that carries a signature: it cannot be checked here (no key, no `allowedSignersFile`, no gpg).
    Unverifiable,
}

impl Signature {
    /// From `%G?␟%GS` and whether the commit object has a `gpgsig` header.
    pub fn parse(out: &str, carries_signature: bool) -> Signature {
        let (code, signer) = out.trim_end_matches('\n').split_once('\x1f').unwrap_or((out.trim(), ""));
        let signer = signer.trim().to_string();
        match code.trim() {
            "G" => Signature::Good(signer),
            "U" => Signature::Untrusted(signer),
            "X" | "Y" => Signature::Expired(signer),
            "R" => Signature::Revoked(signer),
            "B" => Signature::Bad(signer),
            "E" => Signature::Unverifiable,
            _ if carries_signature => Signature::Unverifiable,
            _ => Signature::Unsigned,
        }
    }

    /// The badge text, its tooltip, and whether it is a warning.
    pub fn badge(&self) -> Option<(String, String, bool)> {
        use crate::i18n::{t, tf};
        let who = |s: &str| if s.is_empty() { String::new() } else { format!(" ({})", tf("signer: {}", &[&s])) };
        Some(match self {
            Signature::Unsigned => return None,
            Signature::Good(s) => (t("Verified").into(), tf("Good signature{}", &[&who(s)]), false),
            Signature::Untrusted(s) => {
                (t("Signed").into(), tf("Good signature{}, from a key that is not trusted (for SSH: not in gpg.ssh.allowedSignersFile)", &[&who(s)]), false)
            }
            Signature::Expired(s) => (t("Expired").into(), tf("Good signature{}, but it or its key has expired", &[&who(s)]), true),
            Signature::Revoked(s) => (t("Revoked").into(), tf("Signed{} with a revoked key", &[&who(s)]), true),
            Signature::Bad(s) => (t("Bad signature").into(), tf("The signature{} does not match the commit", &[&who(s)]), true),
            Signature::Unverifiable => {
                (t("Signed").into(), t("Signed, but it cannot be checked here: the key is missing (for SSH, set gpg.ssh.allowedSignersFile)").into(), false)
            }
        })
    }
}

/// The signature of `hash`. Checking costs a few milliseconds, so it is read for one commit at a time.
pub fn commit_signature(host: &dyn Host, root: &str, hash: &str) -> Result<Signature, String> {
    let raw = crate::git::git_ok(host, root, &["cat-file", "commit", hash])?;
    let carries = raw.split("\n\n").next().unwrap_or("").lines().any(|l| l.starts_with("gpgsig ") || l.starts_with("gpgsig-sha256 "));
    if !carries {
        return Ok(Signature::Unsigned);
    }
    Ok(crate::git::git_ok(host, root, &["show", "-s", "--format=%G?%x1f%GS", hash]).map_or(Signature::Unverifiable, |out| Signature::parse(&out, true)))
}

impl CommitDetail {
    pub fn totals(&self) -> (usize, usize) {
        self.files.iter().fold((0, 0), |(a, d), f| (a + f.added.unwrap_or(0), d + f.deleted.unwrap_or(0)))
    }
}

/// Output of `git show -s --format=%an␟%ae␟%ad␟%P␟%B`.
pub fn parse_detail_head(out: &str, hash: &str) -> CommitDetail {
    let mut f = out.splitn(5, '\x1f');
    let (author, email, date, parents) = (f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or(""));
    CommitDetail {
        hash: hash.into(),
        author: author.trim().into(),
        email: email.into(),
        date: date.into(),
        parents: parents.split_whitespace().map(str::to_string).collect(),
        message: f.next().unwrap_or("").trim().to_string(),
        files: Vec::new(),
        signature: Signature::Unsigned,
    }
}

/// Output of `git show --raw --numstat --format=`: first the status lines starting with ":", then
/// the number lines in the same order.
pub fn parse_changes(out: &str) -> Vec<FileChange> {
    let mut files: Vec<FileChange> = Vec::new();
    let mut counts: Vec<(Option<usize>, Option<usize>)> = Vec::new();
    for l in out.lines() {
        if let Some(rest) = l.strip_prefix(':') {
            let mut t = rest.split('\t');
            let Some(status) = t.next().and_then(|m| m.split_whitespace().last()).and_then(|s| s.chars().next()) else { continue };
            let Some(a) = t.next() else { continue };
            files.push(match t.next() {
                Some(b) => FileChange { status, path: b.into(), old: Some(a.into()), ..Default::default() },
                None => FileChange { status, path: a.into(), ..Default::default() },
            });
        } else {
            let mut t = l.splitn(3, '\t');
            if let (Some(a), Some(d), Some(_)) = (t.next(), t.next(), t.next()) {
                counts.push((a.parse().ok(), d.parse().ok()));
            }
        }
    }
    for (f, (a, d)) in files.iter_mut().zip(counts) {
        f.added = a;
        f.deleted = d;
    }
    files
}

pub fn commit_detail(host: &dyn Host, root: &str, hash: &str) -> Result<CommitDetail, String> {
    let head = crate::git::git_ok(host, root, &["show", "-s", "--date=format:%Y-%m-%d %H:%M", "--format=%an%x1f%ae%x1f%ad%x1f%P%x1f%B", hash])?;
    let mut d = parse_detail_head(&head, hash);
    d.signature = commit_signature(host, root, hash)?;
    d.files =
        parse_changes(&crate::git::git_ok(host, root, &["-c", "core.quotepath=off", "show", "--raw", "--numstat", "--format=", "-M", "--first-parent", hash])?);
    Ok(d)
}

/// Commit operations run from the graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitOp {
    /// Check out the commit (detached HEAD).
    Checkout,
    /// Create a new branch and switch to it.
    Branch(String),
    Tag(String),
    /// A tag with a message (an annotated tag object).
    AnnotatedTag {
        name: String,
        message: String,
    },
    CherryPick,
    Revert,
    Reset(ResetMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    Soft,
    Mixed,
    Hard,
}

impl ResetMode {
    pub fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }
}

/// Runs the commit operation; a conflicting cherry-pick/revert is rolled back (no half-done state is left behind).
pub fn run_op(host: &dyn Host, root: &str, hash: &str, op: &CommitOp) -> Result<String, String> {
    // A cherry-pick or revert that fails is aborted below: that must never be the user's own, still waiting for its conflicts.
    if matches!(op, CommitOp::CherryPick | CommitOp::Revert)
        && let Some(label) = crate::git::blocking_operation(host, root)?
    {
        return Err(crate::git::finish_first(label));
    }
    let git = |args: &[&str]| crate::git::git_ok(host, root, args);
    let short = &hash[..hash.len().min(7)];
    match op {
        CommitOp::Checkout => git(&["checkout", "--detach", hash]).map(|_| crate::i18n::tf("Checked out {} (detached HEAD)", &[&short])),
        CommitOp::Branch(name) => crate::git::plain_name(name)
            .and_then(|_| git(&["checkout", "-b", name, hash]).map(|_| crate::i18n::tf("Created branch {0} at {1}", &[&name, &short]))),
        CommitOp::Tag(name) => crate::git::create_tag(host, root, hash, name, None).map(|_| crate::i18n::tf("Tagged {0} as {1}", &[&short, &name])),
        CommitOp::AnnotatedTag { name, message } => {
            crate::git::create_tag(host, root, hash, name, Some(message)).map(|_| crate::i18n::tf("Tagged {0} as {1}", &[&short, &name]))
        }
        CommitOp::CherryPick => {
            let mut args = vec!["cherry-pick"];
            args.extend(mainline_args(host, root, hash)?);
            args.push(hash);
            match undone_on_failure(host, root, &args)? {
                None => Ok(crate::i18n::tf("Cherry-picked {}", &[&short])),
                Some(why) => Err(crate::i18n::tf("Cherry-pick stopped and was undone: {}", &[&why])),
            }
        }
        CommitOp::Revert => {
            let mut args = vec!["revert", "--no-edit"];
            args.extend(mainline_args(host, root, hash)?);
            args.push(hash);
            match undone_on_failure(host, root, &args)? {
                None => Ok(crate::i18n::tf("Reverted {}", &[&short])),
                Some(why) => Err(crate::i18n::tf("Revert stopped and was undone: {}", &[&why])),
            }
        }
        CommitOp::Reset(mode) => {
            // The old tip is named, so the commits that left the branch can be found again (`git reset <hash>`).
            let was = crate::git::short_head(host, root)?;
            git(&["reset", mode.flag(), hash]).map(|_| crate::i18n::tf("Reset to {0} ({1}); the branch was at {2}", &[&short, &&mode.flag()[2..], &was]))
        }
    }
}

/// Runs a cherry-pick or a revert, and takes back one that stopped: `Some` says why. `Err`: it is not known what git did, or it
/// did not start.
fn undone_on_failure(host: &dyn Host, root: &str, args: &[&str]) -> Result<Option<String>, String> {
    let out = crate::git::exec(host, root, args, None)?;
    if out.ok() {
        return Ok(None);
    }
    let why = if out.stderr_str().is_empty() { out.stdout_str() } else { out.stderr_str() };
    let why = why.trim().lines().next().unwrap_or("conflict").to_string();
    // Git refuses to begin when it would overwrite changes: nothing waits then.
    if crate::git::blocking_operation(host, root)?.is_some() {
        crate::git::git_ok(host, root, &[args[0], "--abort"])?;
    }
    Ok(Some(why))
}

/// A merge commit can only be cherry-picked or reverted relative to one parent; the first parent (the branch that was merged
/// into) is the usual mainline. Ordinary commits need no flag.
fn mainline_args(host: &dyn Host, root: &str, hash: &str) -> Result<Vec<&'static str>, String> {
    let parents = crate::git::git_ok(host, root, &["rev-list", "--parents", "-n", "1", hash])?.split_whitespace().count().saturating_sub(1);
    Ok(if parents > 1 { vec!["-m", "1"] } else { Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(hash: &str, parents: &[&str]) -> GraphCommit {
        GraphCommit {
            hash: hash.into(),
            short: hash.into(),
            parents: parents.iter().map(|p| p.to_string()).collect(),
            subject: hash.into(),
            ..Default::default()
        }
    }

    fn named(hash: &str, parents: &[&str], refs: &[(&str, RefKind)]) -> GraphCommit {
        GraphCommit { refs: refs.iter().map(|(n, k)| RefLabel { name: (*n).into(), kind: *k }).collect(), ..c(hash, parents) }
    }

    #[test]
    fn a_branch_keeps_its_color_whatever_is_around_it() {
        // `feature/x` has the same color on its own and in a history with other branches before it.
        let alone = layout(&[named("f", &["a"], &[("feature/x", RefKind::Local)]), c("a", &[])]);
        let busy = layout(&[named("o", &["a"], &[("other", RefKind::Local)]), named("f", &["a"], &[("feature/x", RefKind::Local)]), c("a", &[])]);
        let expected = preferred_color("feature/x");
        assert_eq!(alone[0].color, expected);
        // Beside `other` it may only move on if `other` has taken the color.
        let other = preferred_color("other");
        assert_eq!(busy[1].color, if other == expected { (expected + 1) % COLORS } else { expected });
    }

    #[test]
    fn a_remote_branch_has_the_color_of_the_local_one_with_its_name() {
        let local = layout(&[named("a", &[], &[("topic", RefKind::Local)])]);
        let remote = layout(&[named("a", &[], &[("origin/topic", RefKind::Remote)])]);
        assert_eq!(local[0].color, remote[0].color);
    }

    #[test]
    fn the_checked_out_branch_is_the_accent_color_along_its_whole_line() {
        let rows = layout(&[named("c", &["b"], &[("main", RefKind::Head)]), c("b", &["a"]), c("a", &[])]);
        assert!(rows.iter().all(|r| r.color == HEAD_COLOR), "{rows:?}");
        let p = theme::DARK;
        assert_eq!(lane_color(&p, HEAD_COLOR), p.accent);
        assert!((0..COLORS).all(|n| lane_color(&p, n) != p.accent), "no other lane may look like the checked-out one");
    }

    #[test]
    fn lanes_that_run_side_by_side_get_different_colors() {
        // Two unnamed tips and a merge's second parent, all alive at once.
        let rows = layout(&[c("x", &["r"]), c("y", &["r"]), c("m", &["r", "z"]), c("z", &["r"]), c("r", &[])]);
        let alive: Vec<usize> = rows[2].pass.iter().map(|l| l.color).chain([rows[2].color]).chain(rows[2].fork_out.iter().map(|l| l.color)).collect();
        let mut sorted = alive.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), alive.len(), "{alive:?}");
    }

    #[test]
    fn linear_history_stays_in_one_lane() {
        let rows = layout(&[c("c", &["b"]), c("b", &["a"]), c("a", &[])]);
        assert!(rows.iter().all(|r| r.col == 0 && r.width == 1));
        assert_eq!((rows[0].above, rows[0].below), (None, Some(0)));
        assert_eq!((rows[1].above, rows[1].below), (Some(0), Some(0)));
        assert_eq!((rows[2].above, rows[2].below), (Some(0), None));
    }

    #[test]
    fn merge_opens_a_lane_and_the_branch_point_closes_it() {
        // m merges b (first parent a-side) and f (feature); both descend from a.
        //   m
        //   |\
        //   b f
        //   |/
        //   a
        let rows = layout(&[c("m", &["b", "f"]), c("b", &["a"]), c("f", &["a"]), c("a", &[])]);
        assert_eq!(rows[0].fork_out.len(), 1, "merge forks to a second lane");
        assert_eq!(rows[0].fork_out[0].col, 1);
        assert_eq!(rows[1].col, 0);
        assert_eq!(rows[1].pass.iter().map(|l| l.col).collect::<Vec<_>>(), [1], "feature lane passes behind b");
        assert_eq!(rows[2].col, 1);
        assert_eq!(rows[2].pass.iter().map(|l| l.col).collect::<Vec<_>>(), [0]);
        // a is awaited by both lanes: it sits in lane 0 and lane 1 curves into it.
        assert_eq!((rows[3].col, rows[3].above.is_some()), (0, true));
        assert_eq!(rows[3].merge_in.iter().map(|l| l.col).collect::<Vec<_>>(), [1]);
        assert_eq!(rows[3].below, None);
    }

    #[test]
    fn independent_tips_get_their_own_lanes_and_colors() {
        let rows = layout(&[c("x", &["root"]), c("y", &["root"]), c("root", &[])]);
        assert_eq!((rows[0].col, rows[1].col), (0, 1));
        assert_ne!(rows[0].color, rows[1].color);
        assert_eq!(rows[2].merge_in.len(), 1);
    }

    #[test]
    fn lanes_are_reused_after_they_close() {
        let rows = layout(&[c("x", &["root"]), c("y", &["root"]), c("root", &["older"]), c("older", &[]), c("lone", &[])]);
        assert_eq!(rows[4].col, 0, "a closed lane is reused");
        assert!(rows.iter().all(|r| r.width <= 2));
    }

    #[test]
    fn many_lanes_are_squeezed_into_the_cap() {
        // History with nine independent tips: lanes reach 9; with a limit of 4 none is drawn past 3.
        let mut commits: Vec<GraphCommit> = (0..9).map(|i| c(&format!("t{i}"), &["root"])).collect();
        commits.push(c("root", &[]));
        let mut rows = layout(&commits);
        assert_eq!(rows.iter().map(|r| r.width).max(), Some(9));
        cap_lanes(&mut rows, 4);
        assert!(rows.iter().all(|r| r.col < 4 && r.width <= 4));
        assert!(rows.iter().flat_map(|r| r.pass.iter().chain(&r.merge_in).chain(&r.fork_out)).all(|l| l.col < 4));
    }

    #[test]
    fn commit_detail_is_parsed() {
        let head = parse_detail_head("Ada\x1fada@x.io\x1f2026-10-21 10:00\x1fp1 p2\x1fSubject line\n\nBody text\n", "abc");
        assert_eq!((head.author.as_str(), head.parents.len()), ("Ada", 2));
        assert_eq!(head.message, "Subject line\n\nBody text");
        let raw = ":100644 100644 a1 b1 M\tsrc/a.rs\n:000000 100644 0000 c1 A\tnew.txt\n:100644 100644 d1 e1 R087\told.rs\tnew.rs\n\n3\t1\tsrc/a.rs\n5\t0\tnew.txt\n-\t-\told.rs => new.rs\n";
        let files = parse_changes(raw);
        assert_eq!(files.len(), 3);
        assert_eq!((files[0].status, files[0].added, files[0].deleted), ('M', Some(3), Some(1)));
        assert_eq!((files[2].status, files[2].old.as_deref(), files[2].path.as_str(), files[2].added), ('R', Some("old.rs"), "new.rs", None));
        let d = CommitDetail { files, ..Default::default() };
        assert_eq!(d.totals(), (8, 1));
    }

    #[test]
    fn refs_are_classified() {
        let r = parse_refs("HEAD -> main, origin/main, tag: v0.1.0, feature");
        let kinds: Vec<RefKind> = r.iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [RefKind::Head, RefKind::Remote, RefKind::Tag, RefKind::Local]);
        assert_eq!(r[0].name, "main");
        assert_eq!(r[2].name, "v0.1.0");
        assert!(parse_refs("").is_empty());
    }

    #[test]
    fn full_ref_names_keep_slashed_local_branches_local() {
        let r = parse_refs(
            "HEAD -> refs/heads/main, refs/remotes/origin/main, refs/remotes/origin/HEAD, tag: refs/tags/v1.0, refs/heads/feature/tags, refs/remotes/origin/feature/tags",
        );
        let got: Vec<(&str, RefKind)> = r.iter().map(|l| (l.name.as_str(), l.kind)).collect();
        assert_eq!(
            got,
            [
                ("main", RefKind::Head),
                ("origin/main", RefKind::Remote),
                ("v1.0", RefKind::Tag),
                ("feature/tags", RefKind::Local),
                ("origin/feature/tags", RefKind::Remote),
            ]
        );
    }

    #[test]
    fn log_output_parses() {
        let out = "\x1eaaa\x1fa\x1fbbb ccc\x1fAda\x1fada@x.io\x1f2 days ago\x1f2026-10-21 10:00\x1fHEAD -> main\x1fMerge: x\n\x1ebbb\x1fb\x1f\x1fBob\x1fbob@x.io\x1f3 days ago\x1f2026-10-20 09:30\x1f\x1fRoot commit\n";
        let log = parse_graph_log(out);
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].parents, ["bbb", "ccc"]);
        assert_eq!(log[0].refs[0].kind, RefKind::Head);
        assert_eq!(log[1].parents.len(), 0);
        assert_eq!(log[1].subject, "Root commit");
        assert_eq!((log[0].email.as_str(), log[0].date.as_str()), ("ada@x.io", "2026-10-21 10:00"));
    }
}

// --- View modes ---

/// View of the GRAPH section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphView {
    /// One line per commit with branch lanes (default).
    #[default]
    Graph,
    /// One line per commit without lanes, with the commit time.
    Compact,
    /// List grouped by day ("Saturday, 24 Oct 2026").
    Dates,
}

impl GraphView {
    pub const ALL: [GraphView; 3] = [GraphView::Graph, GraphView::Compact, GraphView::Dates];

    pub fn id(self) -> &'static str {
        match self {
            GraphView::Graph => "graph",
            GraphView::Compact => "compact",
            GraphView::Dates => "dates",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GraphView::Graph => crate::i18n::t("Graph"),
            GraphView::Compact => crate::i18n::t("List"),
            GraphView::Dates => crate::i18n::t("Days"),
        }
    }

    pub fn from_id(id: &str) -> Option<GraphView> {
        Self::ALL.into_iter().find(|v| v.id() == id)
    }

    /// Row height (px): every view uses one line per commit, so switching views keeps the same density.
    pub fn row_height(self) -> f32 {
        ROW_H
    }
}

/// A row in the list: a commit (its index) or a day heading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphItem {
    Commit(usize),
    /// (heading, number of commits that day).
    Day(String, usize),
}

/// Month abbreviation, in the UI language (full name in Turkish).
fn month_name(i: usize) -> &'static str {
    use crate::i18n::t;
    match i {
        0 => t("Jan"),
        1 => t("Feb"),
        2 => t("Mar"),
        3 => t("Apr"),
        4 => t("May"),
        5 => t("Jun"),
        6 => t("Jul"),
        7 => t("Aug"),
        8 => t("Sep"),
        9 => t("Oct"),
        10 => t("Nov"),
        _ => t("Dec"),
    }
}

/// Day of the week (Monday=0), in the UI language.
fn weekday_name(i: usize) -> &'static str {
    use crate::i18n::t;
    match i {
        0 => t("Monday"),
        1 => t("Tuesday"),
        2 => t("Wednesday"),
        3 => t("Thursday"),
        4 => t("Friday"),
        5 => t("Saturday"),
        _ => t("Sunday"),
    }
}

/// "2026-10-24 21:46" → "Saturday, 24 Oct 2026" (no time zone needed: the local date in the text is used).
pub fn day_label(date: &str) -> Option<String> {
    let mut it = date.get(..10)?.split('-');
    let (y, m, d): (i64, i64, i64) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Day count (since 1970-01-01): the inverse of Howard Hinnant's civil-from-days.
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    // 1970-01-01 is a Thursday (Monday=0 → Thursday=3).
    let weekday = (days + 3).rem_euclid(7) as usize;
    Some(crate::i18n::tf("{0}, {1} {2} {3}", &[&weekday_name(weekday), &d, &month_name((m - 1) as usize), &y]))
}

/// Rows to list given the view and filter. `keep`: whether the commit is listed (search, "mine",
/// "hide merges"). In the `Dates` view a heading row is added when the day changes.
pub fn build_items(commits: &[GraphCommit], keep: impl Fn(&GraphCommit) -> bool, view: GraphView) -> Vec<GraphItem> {
    let mut out: Vec<GraphItem> = Vec::new();
    let mut day: Option<(String, usize)> = None; // (day key, index of the heading)
    for (ix, c) in commits.iter().enumerate() {
        if !keep(c) {
            continue;
        }
        if view == GraphView::Dates {
            let key = c.date.get(..10).unwrap_or("").to_string();
            if day.as_ref().is_none_or(|(k, _)| *k != key) {
                out.push(GraphItem::Day(day_label(&c.date).unwrap_or_else(|| key.clone()), 0));
                day = Some((key, out.len() - 1));
            }
            if let Some((_, h)) = &day
                && let GraphItem::Day(_, n) = &mut out[*h]
            {
                *n += 1;
            }
        }
        out.push(GraphItem::Commit(ix));
    }
    out
}

// --- Drawing ---

use gpui::{Bounds, IntoElement, PathBuilder, Pixels, Styled as _, canvas, fill, point, px, size};

use crate::ui::{self, Palette};

pub const LANE_W: f32 = 11.;
const PAD: f32 = 7.;
const LINE_W: f32 = 1.8;
/// Height of a graph row: one line, like a tree row.
pub const ROW_H: f32 = 22.;

/// Lane colors, from the theme colors in an order that keeps neighbors apart. `HEAD_COLOR` (and anything past the palette) is the
/// accent color, which no other lane uses.
pub fn lane_color(p: &Palette, n: usize) -> u32 {
    [p.success, p.syntax_keyword, p.warning, p.syntax_function, p.danger, p.syntax_type, p.info].get(n).copied().unwrap_or(p.accent)
}

/// Width of the graph (px): `cols` lanes. Each row is only as wide as its own lanes, so text sits right after the
/// graph and moves right only where branches run side by side.
pub fn width_px(cols: usize) -> f32 {
    PAD * 2. + cols.saturating_sub(1) as f32 * LANE_W
}

fn x_of(left: Pixels, col: usize) -> Pixels {
    left + px(PAD + col as f32 * LANE_W)
}

/// How strongly what belongs only to commits that are not pulled yet is drawn: their nodes and lines, and (through
/// `incoming_text`) their text. One level for all of it, so such a row recedes evenly instead of in patches.
pub const INCOMING_ALPHA: f32 = 0.5;

/// The least contrast the faint text of a commit that is not pulled yet keeps against the row: WCAG AA for text, which every
/// built-in theme promises (ACCESSIBILITY.md). It recedes to about the muted text's level, never below what is readable.
pub const INCOMING_TEXT_CONTRAST: f64 = 4.5;

/// The one text color of a row that is not pulled yet (subject, author, hash): the text color at `INCOMING_ALPHA` over the
/// panel; where a theme would make that too faint on the row's backgrounds (plain, hovered, selected), the muted text color,
/// which every theme keeps AA on all three.
pub fn incoming_text(p: &Palette) -> u32 {
    let faint = ui::mix(p.surface, p.text, INCOMING_ALPHA);
    let readable = [p.surface, p.surface_hover, p.surface_active].iter().all(|&bg| theme::themes::contrast(faint, bg) >= INCOMING_TEXT_CONTRAST);
    if readable { faint } else { p.text_muted }
}

/// The base color of a label (`ref_chip_colors`) on a row that is not pulled yet: the lane's color at `INCOMING_ALPHA` over the
/// panel. The chip keeps its own AA floor for its text, so it recedes with the row and stays readable (an opacity would not).
pub fn incoming_lane(lane: u32, p: &Palette) -> u32 {
    ui::mix(p.surface, lane, INCOMING_ALPHA)
}

/// Lane drawing for a row, as wide as the row's own lanes; `head`: the checked-out commit (ringed node), `merge`: merge.
/// What belongs only to commits that are not pulled yet (`GraphRow::incoming` and the lanes marked so) is drawn at
/// `INCOMING_ALPHA`, with a hollow node; the lines of local history stay full where they pass such a row.
pub fn lane_element(row: GraphRow, head: bool, merge: bool, p: Palette) -> impl IntoElement {
    let w = width_px(row.width.max(row.col + 1));
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let (top, bottom) = (bounds.top(), bounds.bottom());
            let mid = top + (bottom - top) / 2.;
            let left = bounds.left();
            let stroke = |window: &mut gpui::Window, color: usize, faint: bool, build: &dyn Fn(&mut PathBuilder)| {
                let mut b = PathBuilder::stroke(px(LINE_W));
                build(&mut b);
                if let Ok(path) = b.build() {
                    window.paint_path(path, ui::ca(lane_color(&p, color), if faint { INCOMING_ALPHA } else { 1. }));
                }
            };
            for l in &row.pass {
                let x = x_of(left, l.col);
                stroke(window, l.color, l.incoming, &|b| {
                    b.move_to(point(x, top));
                    b.line_to(point(x, bottom));
                });
            }
            let nx = x_of(left, row.col);
            if let Some(color) = row.above {
                stroke(window, color, row.above_incoming, &|b| {
                    b.move_to(point(nx, top));
                    b.line_to(point(nx, mid));
                });
            }
            if let Some(color) = row.below {
                stroke(window, color, row.incoming, &|b| {
                    b.move_to(point(nx, mid));
                    b.line_to(point(nx, bottom));
                });
            }
            for l in &row.merge_in {
                let x = x_of(left, l.col);
                stroke(window, l.color, l.incoming, &|b| {
                    b.move_to(point(x, top));
                    b.curve_to(point(nx, mid), point(x, mid));
                });
            }
            for l in &row.fork_out {
                let x = x_of(left, l.col);
                stroke(window, l.color, l.incoming, &|b| {
                    b.move_to(point(nx, mid));
                    b.curve_to(point(x, bottom), point(x, mid));
                });
            }
            let color = lane_color(&p, row.color);
            let dot = |window: &mut gpui::Window, r: f32, color: u32| {
                let b = Bounds::new(point(nx - px(r), mid - px(r)), size(px(r * 2.), px(r * 2.)));
                window.paint_quad(fill(b, ui::c(color)).corner_radii(px(r)));
            };
            if row.incoming {
                // A hollow ring: on its way here, not part of this checkout yet.
                let ring = |window: &mut gpui::Window, r: f32, color: u32, alpha: f32| {
                    let b = Bounds::new(point(nx - px(r), mid - px(r)), size(px(r * 2.), px(r * 2.)));
                    window.paint_quad(fill(b, ui::ca(color, alpha)).corner_radii(px(r)));
                };
                ring(window, 4., color, INCOMING_ALPHA);
                dot(window, 2.4, p.surface);
            } else if head {
                dot(window, 5.5, p.text);
                dot(window, 3.8, color);
            } else if merge {
                dot(window, 4.5, color);
                dot(window, 2.2, p.surface);
            } else {
                dot(window, 4., color);
            }
        },
    )
    .w(px(w))
    .h(px(ROW_H))
    .flex_none()
}

/// (text, background) colors of a branch / tag chip: HEAD is filled with the accent color, a branch takes the color of its line
/// in the graph (`lane`, from `lane_color`), so the label and the line it names read as one; a tag is always the warning
/// color. The others get colored text and a background lightly mixed from the color. To hit AA (4.5) for small (10 px) text in
/// every theme, the text darkens/lightens toward the text color when needed.
pub fn ref_chip_colors(kind: RefKind, lane: u32, p: &Palette) -> (u32, u32) {
    let fg = match kind {
        RefKind::Head => return (p.on_accent, p.accent),
        RefKind::Local | RefKind::Remote => lane,
        RefKind::Tag => p.warning,
    };
    // Background is 20% of the color; if unreadable (low-contrast themes like Solarized) the mix is reduced and the text is also
    // shifted toward the text color.
    let mut best = (fg, tint(fg, p.bg));
    for share in [0.20, 0.14, 0.08, 0.04, 0.0] {
        let bg = ui::mix(p.bg, fg, share);
        let text = ui::ensure_contrast(fg, p.text, &[bg], 4.6);
        best = (text, bg);
        if theme::themes::contrast(text, bg) >= 4.5 {
            break;
        }
    }
    best
}

/// Label background: 20% of the color, the rest is the background; readable with the text on light and dark themes.
pub fn tint(color: u32, bg: u32) -> u32 {
    let mix = |shift: u32| {
        let (c, b) = ((color >> shift) & 0xff, (bg >> shift) & 0xff);
        (c * 20 + b * 80) / 100
    };
    (mix(16) << 16) | (mix(8) << 8) | mix(0)
}

#[cfg(test)]
mod tint_tests {
    use super::tint;

    fn channels(c: u32) -> [u32; 3] {
        [(c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff]
    }

    #[test]
    fn a_tag_tint_is_a_fifth_of_the_color_over_the_background() {
        // Light on a light background, dark on a dark one: the label reads against the text color in every theme.
        let color = 0xb45309;
        let (light, dark) = (tint(color, 0xffffff), tint(color, 0x1b1b1d));
        let lum = |c: u32| channels(c).iter().sum::<u32>();
        assert!(lum(light) > 3 * 0x80, "the tint over white is light: {light:06x}");
        assert!(lum(dark) < 3 * 0x80, "the tint over a dark background is dark: {dark:06x}");
        assert!(lum(light) > lum(dark), "light {light:06x} dark {dark:06x}");
        assert_eq!(tint(0x123456, 0x123456), 0x123456, "the same color over itself is unchanged");
        assert_eq!(tint(0xffffff, 0x000000), 0x333333, "20% of white over black");
    }

    #[test]
    fn tint_never_overflows_a_channel() {
        for (c, b) in [(0xffffff, 0xffffff), (0x000000, 0xffffff), (0xff00ff, 0x00ff00)] {
            assert!(channels(tint(c, b)).iter().all(|&x| x <= 255));
        }
    }
}

#[cfg(test)]
mod preview {
    use super::*;

    /// `GRAPH_SVG=/path.svg cargo test dump_graph_svg -- --ignored`: dumps the layout to SVG (for eyeballing).
    #[test]
    #[ignore = "manual: writes an SVG for eyeballing the layout, asserts nothing; needs GRAPH_SVG=<path>"]
    fn dump_graph_svg() {
        let Ok(out) = std::env::var("GRAPH_SVG") else {
            eprintln!("dump_graph_svg: GRAPH_SVG is not set, nothing was written");
            return;
        };
        let c = |h: &str, p: &[&str]| GraphCommit {
            hash: h.into(),
            short: h.into(),
            parents: p.iter().map(|x| x.to_string()).collect(),
            subject: format!("commit {h}"),
            ..Default::default()
        };
        // main plus two feature branches: one merged into main, the other open; there is also an old branch.
        let commits = vec![
            c("m3", &["m2", "g2"]),
            c("g2", &["g1"]),
            c("m2", &["m1", "f3"]),
            c("g1", &["m1"]),
            c("f3", &["f2"]),
            c("m1", &["m0"]),
            c("f2", &["f1"]),
            c("f1", &["m0"]),
            c("old2", &["old1"]),
            c("m0", &["root"]),
            c("old1", &["root"]),
            c("root", &[]),
        ];
        // The upstream's merge m3 and m2 are not pulled yet: faint, while g and f pass their rows at full strength.
        let mut commits = commits;
        for k in commits.iter_mut().filter(|k| k.hash == "m3" || k.hash == "m2") {
            k.incoming = true;
        }
        let rows = layout(&commits);
        let cols = rows.iter().map(|r| r.width).max().unwrap_or(1);
        let p = theme::DARK;
        let (lane_w, row_h, pad) = (LANE_W, 22.0, 8.0);
        let x = |col: usize| pad + col as f32 * lane_w;
        let mut svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='520' height='{}' style='background:#1b1f23'>", rows.len() as f32 * row_h);
        // Color and opacity attributes of a stroke or a fill.
        let color = |n: usize, faint: bool| format!("#{:06x}' opacity='{}", lane_color(&p, n), if faint { INCOMING_ALPHA } else { 1. });
        for (i, r) in rows.iter().enumerate() {
            let (top, mid, bot) = (i as f32 * row_h, i as f32 * row_h + row_h / 2., (i + 1) as f32 * row_h);
            let line = |a: (f32, f32), b: (f32, f32), ctrl: Option<(f32, f32)>, col: &str| match ctrl {
                Some(k) => format!("<path d='M{} {} Q{} {} {} {}' stroke='{col}' stroke-width='1.6' fill='none'/>", a.0, a.1, k.0, k.1, b.0, b.1),
                None => format!("<line x1='{}' y1='{}' x2='{}' y2='{}' stroke='{col}' stroke-width='1.6'/>", a.0, a.1, b.0, b.1),
            };
            for l in &r.pass {
                svg += &line((x(l.col), top), (x(l.col), bot), None, &color(l.color, l.incoming));
            }
            if let Some(k) = r.above {
                svg += &line((x(r.col), top), (x(r.col), mid), None, &color(k, r.above_incoming));
            }
            if let Some(k) = r.below {
                svg += &line((x(r.col), mid), (x(r.col), bot), None, &color(k, r.incoming));
            }
            for l in &r.merge_in {
                svg += &line((x(l.col), top), (x(r.col), mid), Some((x(l.col), mid)), &color(l.color, l.incoming));
            }
            for l in &r.fork_out {
                svg += &line((x(r.col), mid), (x(l.col), bot), Some((x(l.col), mid)), &color(l.color, l.incoming));
            }
            svg += &format!("<circle cx='{}' cy='{}' r='4' fill='{}'/>", x(r.col), mid, color(r.color, r.incoming));
            svg += &format!(
                "<text x='{}' y='{}' fill='#ddd' opacity='{}' font-size='12' font-family='Helvetica'>{} ({} cols)</text>",
                pad * 2. + cols as f32 * lane_w,
                mid + 4.,
                if r.incoming { INCOMING_ALPHA } else { 1. },
                commits[i].subject,
                r.width
            );
        }
        svg += "</svg>";
        std::fs::write(out, svg).unwrap();
    }
}

#[cfg(test)]
mod hardening {
    use super::*;

    /// Layout must not break on random (but valid: a parent is always older) history.
    #[test]
    fn random_histories_lay_out_consistently() {
        let mut x = 424242u64;
        let mut next = |m: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % m
        };
        for round in 0..300 {
            let n = 1 + next(60) as usize;
            // Parents of commit i come only from i+1.. (children-first order).
            let commits: Vec<GraphCommit> = (0..n)
                .map(|i| {
                    let mut parents = Vec::new();
                    if i + 1 < n {
                        parents.push(format!("c{}", i + 1 + next((n - i - 1).min(6) as u64) as usize));
                        if next(4) == 0 {
                            let p = format!("c{}", i + 1 + next((n - i - 1).min(6) as u64) as usize);
                            if !parents.contains(&p) {
                                parents.push(p);
                            }
                        }
                    }
                    GraphCommit { hash: format!("c{i}"), short: format!("c{i}"), parents, subject: format!("s{i}"), ..Default::default() }
                })
                .collect();
            let mut rows = layout(&commits);
            assert_eq!(rows.len(), n, "round {round}");
            cap_lanes(&mut rows, MAX_COLS);
            for (i, r) in rows.iter().enumerate() {
                assert!(r.col < MAX_COLS && r.width <= MAX_COLS && r.width > r.col.min(r.width.saturating_sub(1)), "round {round} row {i}: {r:?}");
                assert!(r.pass.iter().chain(&r.merge_in).chain(&r.fork_out).all(|l| l.col < MAX_COLS), "round {round} row {i}");
                assert_eq!(r.below.is_some(), !commits[i].parents.is_empty(), "round {round} row {i}");
            }
        }
    }

    #[test]
    fn garbage_log_output_is_tolerated() {
        assert!(parse_graph_log("").is_empty());
        assert!(parse_graph_log("\x1e\x1e\x1e").is_empty());
        assert!(parse_graph_log("\x1ehash\x1fonly").is_empty(), "record with missing fields is skipped");
        let _ = parse_changes(":\n:::\t\n\t\t\n-\t-\n99999999999999999999\t1\tx\n");
        let _ = parse_detail_head("\x1f\x1f", "h");
        assert_eq!(parse_refs(", , HEAD -> , tag: ").len(), 2);
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    fn commit(i: usize, date: &str, parents: usize) -> GraphCommit {
        GraphCommit {
            hash: format!("h{i}"),
            short: format!("h{i}"),
            parents: (0..parents).map(|p| format!("p{p}")).collect(),
            date: date.into(),
            ..Default::default()
        }
    }

    #[test]
    fn day_labels_have_the_right_weekday_and_month() {
        assert_eq!(day_label("2026-10-24 21:46").as_deref(), Some("Saturday, 24 Oct 2026"));
        assert_eq!(day_label("1970-01-01 00:00").as_deref(), Some("Thursday, 1 Jan 1970"));
        assert_eq!(day_label("2000-02-29 12:00").as_deref(), Some("Tuesday, 29 Feb 2000"), "leap day");
        assert_eq!(day_label("2024-12-31 23:59").as_deref(), Some("Tuesday, 31 Dec 2024"));
        assert_eq!(day_label("2026-13-01 00:00"), None);
        assert_eq!(day_label("garbage"), None);
        assert_eq!(day_label(""), None);
    }

    #[test]
    fn the_dates_view_groups_by_day_and_counts() {
        let commits =
            vec![commit(0, "2026-10-24 21:46", 1), commit(1, "2026-10-24 09:00", 1), commit(2, "2026-10-23 18:00", 2), commit(3, "2026-10-21 08:00", 1)];
        let items = build_items(&commits, |_| true, GraphView::Dates);
        assert_eq!(
            items,
            vec![
                GraphItem::Day("Saturday, 24 Oct 2026".into(), 2),
                GraphItem::Commit(0),
                GraphItem::Commit(1),
                GraphItem::Day("Friday, 23 Oct 2026".into(), 1),
                GraphItem::Commit(2),
                GraphItem::Day("Wednesday, 21 Oct 2026".into(), 1),
                GraphItem::Commit(3),
            ]
        );
        // Filter also fixes headings and counts: with the merges (2 parents) gone, 23 Oct doesn't appear at all.
        let no_merges = build_items(&commits, |c| c.parents.len() < 2, GraphView::Dates);
        assert_eq!(no_merges.iter().filter(|i| matches!(i, GraphItem::Day(..))).count(), 2);
        assert!(!no_merges.contains(&GraphItem::Commit(2)));
    }

    #[test]
    fn graph_and_compact_views_have_no_headers_and_keep_order() {
        let commits: Vec<_> = (0..5).map(|i| commit(i, "2026-10-24 10:00", 1)).collect();
        for view in [GraphView::Graph, GraphView::Compact] {
            let items = build_items(&commits, |c| c.hash != "h2", view);
            assert_eq!(items, vec![GraphItem::Commit(0), GraphItem::Commit(1), GraphItem::Commit(3), GraphItem::Commit(4)], "{view:?}");
        }
        assert!(build_items(&[], |_| true, GraphView::Dates).is_empty());
    }

    #[test]
    fn view_ids_round_trip_and_row_heights_fit_their_content() {
        for v in GraphView::ALL {
            assert_eq!(GraphView::from_id(v.id()), Some(v));
            assert!(!v.label().is_empty());
        }
        assert_eq!(GraphView::from_id("nope"), None);
        assert_eq!(GraphView::default(), GraphView::Graph);
        // One line per commit in every view: a 13 px subject (20 px line) fits.
        for v in GraphView::ALL {
            assert!(v.row_height() >= 20., "{v:?}");
        }
    }
}

#[cfg(test)]
mod stash_tests {
    use super::*;

    /// A stash is not history: its "WIP on" commit and the internal "index on" commit stay out of the graph.
    #[test]
    fn stashes_do_not_show_up_in_the_graph() {
        let Some((dir, run)) = crate::git::repo_for_test("graph-stash") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        std::fs::write(dir.join("f.txt"), "changed\n").unwrap();
        std::fs::write(dir.join("new.txt"), "untracked\n").unwrap();
        run(&["add", "f.txt"]).unwrap();
        run(&["stash", "push", "-q", "-u"]).unwrap();
        assert!(!run(&["stash", "list"]).unwrap().is_empty(), "the stash exists");
        let subjects: Vec<String> = log(&host, &root, 50, Scope::All).unwrap().into_iter().map(|c| c.subject).collect();
        assert_eq!(subjects, ["base"], "only history is drawn: {subjects:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod signature_tests {
    use super::*;

    #[test]
    fn signature_codes_are_read_as_git_means_them() {
        assert_eq!(Signature::parse("G\x1fme@x\n", true), Signature::Good("me@x".into()));
        assert_eq!(Signature::parse("U\x1fme@x", true), Signature::Untrusted("me@x".into()));
        assert_eq!(Signature::parse("Y\x1f", true), Signature::Expired(String::new()));
        assert_eq!(Signature::parse("B\x1fx", true), Signature::Bad("x".into()));
        assert_eq!(Signature::parse("N\x1f", true), Signature::Unverifiable, "signed, but nothing here can check it");
        assert_eq!(Signature::parse("N\x1f", false), Signature::Unsigned);
        assert!(Signature::Unsigned.badge().is_none());
        assert!(Signature::Bad("x".into()).badge().unwrap().2, "a bad signature is a warning");
    }

    /// A real SSH-signed commit: "Signed" (cannot be checked) without an allowed-signers file, "Verified" with one.
    #[test]
    fn an_ssh_signed_commit_is_verified_with_allowed_signers() {
        let Some((dir, run)) = crate::git::repo_for_test("graph-signature") else { return };
        let key = dir.join("key");
        let made = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "signer@test", "-f"]).arg(&key).output();
        if !made.is_ok_and(|o| o.status.success()) {
            return; // no ssh-keygen here
        }
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        let unsigned = run(&["rev-parse", "HEAD"]).unwrap().trim().to_string();
        assert_eq!(commit_detail(&host, &root, &unsigned).unwrap().signature, Signature::Unsigned);
        run(&["config", "gpg.format", "ssh"]).unwrap();
        run(&["config", "user.signingkey", key.to_str().unwrap()]).unwrap();
        run(&["commit", "-q", "-S", "--allow-empty", "-m", "signed"]).expect("ssh signing works");
        let signed = run(&["rev-parse", "HEAD"]).unwrap().trim().to_string();
        assert_eq!(commit_detail(&host, &root, &signed).unwrap().signature, Signature::Unverifiable);
        let public = std::fs::read_to_string(key.with_extension("pub")).unwrap();
        let allowed = dir.join("allowed");
        std::fs::write(&allowed, format!("signer@test {public}")).unwrap();
        run(&["config", "gpg.ssh.allowedSignersFile", allowed.to_str().unwrap()]).unwrap();
        assert_eq!(commit_detail(&host, &root, &signed).unwrap().signature, Signature::Good("signer@test".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
#[path = "graph_incoming_tests.rs"]
mod incoming_tests;
