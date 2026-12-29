//! Squashing, rewording, reordering and autosquashing the commits that are not pushed yet (#270). The new history is built off to the side, in a temporary
//! worktree that starts at the run's parent, and installed with one `update-ref` that names the old tip: the branch has either
//! the whole new history or stays as it was, and the checkout's index and files are never touched (the tree at the tip is the
//! same before and after, which is checked, so what is in the index and on disk stays right).
//!
//! What is refused, before anything is written: a detached `HEAD`, a commit that is on the upstream (or on any remote when there
//! is no upstream), a merge among the commits that would be rewritten, the repository's first commit, a branch that is checked
//! out in another worktree, and more than [`MAX_COMMITS`] commits. Commits above a squashed run are replayed on top of it, so
//! none is dropped; a reorder that cannot be replayed without a conflict names the two commits and changes nothing.

use host::Host;

use super::facts::{current_branch, has_staged, upstream};
use super::{failure_text, git, git_ok, git_stdin, head};
use crate::i18n::{t, tf, tn};

/// Most commits one rewrite replays.
pub const MAX_COMMITS: usize = 1000;

/// What to do to the commits that are not pushed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rewrite {
    /// Make one commit of `run` (oldest first, an unbroken run on the branch) with `message`.
    Squash { run: Vec<String>, message: String },
    /// Swap a commit with its neighbour: `down` with its parent (older), otherwise with its child (newer).
    Move { hash: String, down: bool },
    /// Give one commit a new message (its changes, author and date stay).
    Reword { hash: String, message: String },
    /// What `git rebase -i --autosquash` does: every `fixup! <subject>` and `squash! <subject>` commit is folded into the commit it
    /// names. A fixup keeps that commit's message; a squash adds its own below it.
    Autosquash,
}

/// A commit's step on the way to the new history.
#[derive(Clone)]
enum Step {
    /// Replay one commit as it was (its message, author and date).
    Pick(String),
    /// Replay several as one commit with this message, the author and date of the first.
    Squash(Vec<String>, String),
}

struct Plan {
    /// How many fixup and squash commits an autosquash folds in.
    folded: usize,
    branch: String,
    old_tip: String,
    /// Where the new history starts: the parent of the lowest commit that changes.
    base: String,
    steps: Vec<Step>,
    /// The two commits a move swaps (the one asked for, its neighbour), named when the swap cannot be replayed.
    swapped: Option<(String, String)>,
}

/// The fixups of `commits` (hash and subject, oldest first): each target with the commits folded into it, in order, and whether
/// each is a `squash!` (its message is kept) rather than a `fixup!`. A target is the closest older commit whose subject is the
/// one named, else whose hash starts with it, else whose subject starts with it, as git matches them; `fixup! fixup! x` folds
/// into the target of `fixup! x`. A fixup that names nothing here stays where it is.
fn autosquash_targets(commits: &[(String, String)]) -> Vec<(String, Vec<(String, bool)>)> {
    let mut out: Vec<(String, Vec<(String, bool)>)> = Vec::new();
    // The commit each one ended up in, for a fixup of a fixup.
    let mut lands_in: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    for (i, (hash, subject)) in commits.iter().enumerate() {
        let (squash, named) = if let Some(rest) = subject.strip_prefix("fixup! ") {
            (false, rest)
        } else if let Some(rest) = subject.strip_prefix("squash! ") {
            (true, rest)
        } else {
            continue;
        };
        let older = &commits[..i];
        let found = older
            .iter()
            .rev()
            .find(|(_, s)| s == named)
            .or_else(|| {
                (named.len() >= 4 && named.chars().all(|c| c.is_ascii_hexdigit())).then(|| older.iter().rev().find(|(h, _)| h.starts_with(named))).flatten()
            })
            .or_else(|| older.iter().rev().find(|(_, s)| s.starts_with(named)));
        let Some((target, _)) = found else { continue };
        let target = lands_in.get(target.as_str()).cloned().unwrap_or_else(|| target.clone());
        lands_in.insert(hash, target.clone());
        match out.iter_mut().find(|(t, _)| *t == target) {
            Some((_, fixups)) => fixups.push((hash.clone(), squash)),
            None => out.push((target, vec![(hash.clone(), squash)])),
        }
    }
    out
}

fn short(hash: &str) -> &str {
    &hash[..hash.len().min(7)]
}

/// Commit what is staged as `fixup! <subject of hash>`, to be folded into that commit by an autosquash.
pub fn commit_fixup(host: &dyn Host, root: &str, hash: &str) -> Result<String, String> {
    if hash.len() < 4 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(t("The graph does not show the current branch's latest commit. Reload it and try again.").into());
    }
    if !has_staged(host, root)? {
        return Err(t("There is nothing to commit: no change is staged.").into());
    }
    let out = git(host, root, &["commit", "-q", "--no-edit", &format!("--fixup={hash}")])?;
    if !out.ok() {
        return Err(super::failure_text(&out));
    }
    Ok(tf("Committed a fixup for {}: Autosquash Fixup Commits folds it in", &[&short(hash)]))
}

/// The whole message of `hash`, to edit when rewording it.
pub fn commit_message(host: &dyn Host, root: &str, hash: &str) -> Result<String, String> {
    Ok(git_ok(host, root, &["show", "-s", "--format=%B", hash])?.trim_end().to_string())
}

/// The commits of `run` joined, oldest first, as the starting text of the squashed commit's message.
pub fn default_squash_message(host: &dyn Host, root: &str, run: &[String]) -> Result<String, String> {
    let mut messages = Vec::new();
    for hash in run {
        messages.push(git_ok(host, root, &["show", "-s", "--format=%B", hash])?.trim().to_string());
    }
    Ok(messages.join("\n\n"))
}

/// Rewrite the branch `HEAD` is on. `expected_tip` is the commit the caller saw as the tip: when the branch is anywhere else
/// nothing is changed. The text is what to tell the user.
pub fn rewrite(host: &dyn Host, root: &str, expected_tip: &str, what: &Rewrite) -> Result<String, String> {
    rewrite_limited(host, root, expected_tip, what, MAX_COMMITS)
}

fn rewrite_limited(host: &dyn Host, root: &str, expected_tip: &str, what: &Rewrite, limit: usize) -> Result<String, String> {
    let plan = plan(host, root, expected_tip, what, limit)?;
    let plan_folded = plan.folded;
    let dir = format!("{}/codeyard-rewrite-{}", git_ok(host, root, &["rev-parse", "--absolute-git-dir"])?.trim(), now_ms());
    let built = git_ok(host, root, &["worktree", "add", "--detach", "--quiet", &dir, &plan.base]).and_then(|_| build(host, &dir, &plan));
    // Gone in every outcome: a failure, a refusing hook and a conflict leave nothing behind.
    let _ = git(host, root, &["worktree", "remove", "--force", &dir]);
    let _ = git(host, root, &["worktree", "prune"]);
    let new_tip = built?;
    // The files at the tip must be what they were: then the index and the working tree, which belong to the old tip, are right
    // for the new one too.
    let (old_tree, new_tree) = (tree_of(host, root, &plan.old_tip)?, tree_of(host, root, &new_tip)?);
    if old_tree != new_tree {
        return Err(t("The rewritten commits would end with different files. Nothing was changed.").into());
    }
    install(host, root, &plan, &new_tip)?;
    Ok(match what {
        Rewrite::Squash { run, .. } => tn("Squashed {0} commit into {1}", "Squashed {0} commits into {1}", run.len(), &[&short(&new_tip)]),
        Rewrite::Move { hash, .. } => tf("Moved {}", &[&short(hash)]),
        Rewrite::Reword { hash, .. } => tf("Reworded {}", &[&short(hash)]),
        Rewrite::Autosquash => tn("Folded {0} fixup commit", "Folded {0} fixup commits", plan_folded, &[]),
    })
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

fn tree_of(host: &dyn Host, root: &str, commit: &str) -> Result<String, String> {
    Ok(git_ok(host, root, &["rev-parse", &format!("{commit}^{{tree}}")])?.trim().to_string())
}

/// Check everything that can be checked without writing, and decide the steps.
fn plan(host: &dyn Host, root: &str, expected_tip: &str, what: &Rewrite, limit: usize) -> Result<Plan, String> {
    let Some(branch) = current_branch(host, root)? else { return Err(t("Commits can only be rewritten on a branch, and HEAD is detached.").into()) };
    let old_tip = head(host, root)?.ok_or_else(super::moved_message)?;
    if old_tip != expected_tip {
        return Err(super::moved_message());
    }
    // A merge, cherry-pick or revert waiting for the user: moving the branch under it would leave it pointing at the wrong place.
    if let Some(label) = super::blocking_operation(host, root)? {
        return Err(super::finish_first(label));
    }
    if checked_out_elsewhere(host, root, &branch)? {
        return Err(tf("The branch {} is checked out in another worktree, so its commits cannot be rewritten here.", &[&branch]));
    }
    // The commits that are not on the upstream and not on any remote branch, newest first along the branch: a commit that went to
    // a second remote (a fork) is shared too, whatever the upstream says.
    let upstream = upstream(host, root)?;
    let mut exclude: Vec<String> = upstream.iter().map(|r| format!("^{r}")).collect();
    exclude.extend(["--not".into(), "--remotes".into()]);
    let range = |extra: &[&str]| -> Vec<String> {
        let mut args: Vec<String> = vec!["rev-list".into()];
        args.extend(extra.iter().map(|s| s.to_string()));
        args.push("HEAD".into());
        args.extend(exclude.clone());
        // A file can be called HEAD, and git then asks which is meant.
        args.push("--".into());
        args
    };
    let run_git = |args: Vec<String>| git_ok(host, root, &args.iter().map(String::as_str).collect::<Vec<_>>());
    let unpushed: std::collections::HashSet<String> = run_git(range(&[]))?.lines().map(str::to_string).collect();
    // `hash parent...` per commit of the branch's own line, newest first.
    let chain: Vec<(String, Vec<String>)> = run_git(range(&["--first-parent", "--parents"]))?
        .lines()
        .map(|line| {
            let mut ids = line.split_whitespace().map(str::to_string);
            (ids.next().unwrap_or_default(), ids.collect())
        })
        .collect();
    let at = |hash: &str| chain.iter().position(|(h, _)| h == hash);
    let mut swapped = None;
    let mut folded = 0;
    // `lowest` and `highest` are positions in `chain`: the oldest commit that changes has the biggest one.
    let (lowest, highest, steps_for): (usize, usize, Box<dyn Fn(&[String]) -> Vec<Step>>) = match what {
        Rewrite::Squash { run, message } => {
            if run.len() < 2 {
                return Err(t("Choose at least two commits to squash.").into());
            }
            if run.iter().any(|h| !unpushed.contains(h)) {
                return Err(t("Only commits that are not pushed can be squashed").into());
            }
            let (Some(oldest), Some(newest)) = (at(&run[0]), at(&run[run.len() - 1])) else {
                return Err(t("The chosen commits are not one run of this branch.").into());
            };
            // `chain` is newest first: the run is the slice from its newest to its oldest, which must be exactly `run`.
            let in_order = oldest >= newest && oldest - newest + 1 == run.len() && chain[newest..=oldest].iter().rev().zip(run).all(|((h, _), r)| h == r);
            if !in_order {
                return Err(t("The chosen commits are not one run of this branch.").into());
            }
            let (run, message) = (run.clone(), message.clone());
            (oldest, newest, Box::new(move |_| vec![Step::Squash(run.clone(), message.clone())]))
        }
        Rewrite::Move { hash, down } => {
            let Some(here) = at(hash) else { return Err(t("Only commits that are not pushed can be moved").into()) };
            // `chain[0]` is the tip: the neighbour above is the next newer one, below the next older one.
            let other = if *down { here + 1 } else { here.wrapping_sub(1) };
            let Some((neighbour, _)) = chain.get(other) else {
                return Err(if *down { t("There is no commit below to swap with") } else { t("There is no commit above to swap with") }.into());
            };
            if !unpushed.contains(hash) || !unpushed.contains(neighbour) {
                return Err(t("Only commits that are not pushed can be moved").into());
            }
            let (low, high) = (here.max(other), here.min(other));
            swapped = Some((hash.clone(), neighbour.clone()));
            (low, high, Box::new(move |c: &[String]| vec![Step::Pick(c[0].clone()), Step::Pick(c[1].clone())]))
        }
        Rewrite::Reword { hash, message } => {
            let Some(here) = at(hash) else { return Err(t("Only commits that are not pushed can be reworded").into()) };
            if message.trim().is_empty() {
                return Err(t("The message of the commit cannot be empty.").into());
            }
            let (hash, message) = (hash.clone(), message.clone());
            (here, here, Box::new(move |_| vec![Step::Squash(vec![hash.clone()], message.clone())]))
        }
        Rewrite::Autosquash => {
            let subjects: Vec<(String, String)> = run_git(vec![
                "log".into(),
                "--first-parent".into(),
                "--format=%H%x1f%s".into(),
                "-n".into(),
                chain.len().to_string(),
                "HEAD".into(),
                "--".into(),
            ])?
            .lines()
            .filter_map(|l| l.split_once('\x1f').map(|(h, s)| (h.to_string(), s.to_string())))
            .collect();
            // Oldest first, as the rebase replays them.
            let oldest_first: Vec<(String, String)> =
                chain.iter().rev().map(|(h, _)| (h.clone(), subjects.iter().find(|(x, _)| x == h).map(|(_, s)| s.clone()).unwrap_or_default())).collect();
            let folds = autosquash_targets(&oldest_first);
            if folds.is_empty() {
                return Err(t("There is no fixup! or squash! commit to fold into a commit that is not pushed.").into());
            }
            folded = folds.iter().map(|(_, f)| f.len()).sum();
            let target_at = |h: &str| oldest_first.iter().position(|(x, _)| x == h).unwrap_or(0);
            let first = folds.iter().map(|(target, _)| target_at(target)).min().unwrap_or(0);
            let mut steps = Vec::new();
            for (hash, _) in &oldest_first[first..] {
                if folds.iter().any(|(_, fixups)| fixups.iter().any(|(f, _)| f == hash)) {
                    continue;
                }
                match folds.iter().find(|(target, _)| target == hash) {
                    None => steps.push(Step::Pick(hash.clone())),
                    Some((target, fixups)) => {
                        let mut message = git_ok(host, root, &["show", "-s", "--format=%B", target])?.trim_end().to_string();
                        for (fixup, squash) in fixups {
                            if *squash {
                                // A squash adds its own message, without the line that named the target.
                                let body = git_ok(host, root, &["show", "-s", "--format=%b", fixup])?.trim().to_string();
                                if !body.is_empty() {
                                    message = format!("{message}\n\n{body}");
                                }
                            }
                        }
                        let mut run = vec![target.clone()];
                        run.extend(fixups.iter().map(|(f, _)| f.clone()));
                        steps.push(Step::Squash(run, format!("{message}\n")));
                    }
                }
            }
            let lowest = chain.len() - 1 - first;
            (lowest, 0, Box::new(move |_| steps.clone()))
        }
    };
    // Every commit from the run's oldest to the tip is replayed, so each must be an ordinary single-parent commit; the
    // oldest needs a parent to start from.
    if chain[highest..=lowest].iter().any(|(_, parents)| parents.len() > 1) {
        return Err(t("A merge commit cannot be part of the run, or above it").into());
    }
    let Some(base) = chain[lowest].1.first().cloned() else { return Err(t("The first commit of the repository cannot be rewritten").into()) };
    if lowest + 1 > limit {
        return Err(tf("Rewriting more than {} commits is refused", &[&limit]));
    }
    // The new order of the part that changes (oldest first), then every commit above it as it was.
    let changed: Vec<String> = match what {
        Rewrite::Squash { run, .. } => run.clone(),
        Rewrite::Move { .. } => vec![chain[highest].0.clone(), chain[lowest].0.clone()],
        Rewrite::Reword { .. } | Rewrite::Autosquash => Vec::new(),
    };
    let mut steps = steps_for(&changed);
    steps.extend(chain[..highest].iter().rev().map(|(h, _)| Step::Pick(h.clone())));
    Ok(Plan { folded, branch, old_tip, base, steps, swapped })
}

fn checked_out_elsewhere(host: &dyn Host, root: &str, branch: &str) -> Result<bool, String> {
    let listing = git_ok(host, root, &["worktree", "list", "--porcelain"])?;
    let wanted = format!("branch refs/heads/{branch}");
    Ok(listing.lines().filter(|l| l.trim_end() == wanted).count() > 1)
}

/// Replay the steps in the temporary worktree `dir`; the new tip.
fn build(host: &dyn Host, dir: &str, plan: &Plan) -> Result<String, String> {
    let mut before = plan.base.clone();
    for step in &plan.steps {
        let hashes: Vec<&str> = match step {
            Step::Pick(h) => vec![h.as_str()],
            Step::Squash(run, _) => run.iter().map(String::as_str).collect(),
        };
        let mut args = vec!["cherry-pick", "--no-commit"];
        args.extend(&hashes);
        let applied = git(host, dir, &args)?;
        const CONFLICT: i32 = 1;
        if !applied.ok() && applied.code != Some(CONFLICT) {
            return Err(failure_text(&applied));
        }
        if !applied.ok() {
            return Err(match (step, &plan.swapped) {
                (Step::Pick(_), Some((moved, other))) => tf("Moving {0} would conflict with {1}: nothing was changed", &[&short(moved), &short(other)]),
                (Step::Pick(h), None) => tf("{} would conflict while the commits are rewritten: nothing was changed", &[&short(h)]),
                (Step::Squash(..), _) => tf("{} would conflict while the commits are rewritten: nothing was changed", &[&short(hashes[0])]),
            });
        }
        let committed = match step {
            // `-C`: the message, author and date of the commit being replayed.
            Step::Pick(h) => git(host, dir, &["commit", "--allow-empty", "--no-edit", "-C", h]),
            Step::Squash(_, message) => {
                let ident = git_ok(host, dir, &["show", "-s", "--format=%an <%ae>%x1f%aI", hashes[0]])?;
                let (author, date) = ident.trim().split_once('\x1f').unwrap_or((ident.trim(), ""));
                let mut args = vec!["commit", "--allow-empty", "-F", "-", "--author", author];
                if !date.is_empty() {
                    args.extend(["--date", date]);
                }
                git_stdin(host, dir, &args, Some(message.clone().into_bytes()))
            }
        }?;
        if !committed.ok() {
            let why = super::failure_text(&committed);
            return Err(tf("A commit could not be made while rewriting ({}). Nothing was changed.", &[&why.lines().next().unwrap_or("git commit failed")]));
        }
        before = git_ok(host, dir, &["rev-parse", "HEAD"])?.trim().to_string();
    }
    Ok(before)
}

/// Move the branch to `new_tip` if it is still at the old tip, and `HEAD` is still on it.
fn install(host: &dyn Host, root: &str, plan: &Plan, new_tip: &str) -> Result<(), String> {
    if current_branch(host, root)?.as_ref() != Some(&plan.branch) {
        return Err(super::moved_message());
    }
    let reference = format!("refs/heads/{}", plan.branch);
    let moved = git(host, root, &["update-ref", "-m", "codeyard: rewrite unpushed commits", &reference, new_tip, &plan.old_tip])?;
    if moved.ok() {
        return Ok(());
    }
    // Moved by someone else, or refused for a reason of git's own.
    Err(if head(host, root)?.as_ref() == Some(&plan.old_tip) { failure_text(&moved) } else { super::moved_message() })
}

#[cfg(test)]
#[path = "rewrite_tests.rs"]
mod tests;
