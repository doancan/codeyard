//! Ordered, cancellable filesystem batches. The agent owns exclusive copy/move semantics.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use host::{Host, HostError};

use crate::file_undo::{Change, Identity, Lost, Step};

#[derive(Clone)]
pub struct Clipboard {
    pub host: Arc<dyn Host>,
    pub paths: Vec<String>,
    pub cut: bool,
    /// The system clipboard's change number at the copy: a different one at paste means something was copied elsewhere since.
    pub stamp: isize,
}

#[derive(Clone)]
pub enum Operation {
    Copy(String),
    Move(String),
    Delete { trash: bool },
}

#[derive(Default)]
pub struct Progress {
    pub cancel: AtomicBool,
    pub completed: AtomicUsize,
    pub total: usize,
}

pub struct Completed {
    pub source: String,
    pub target: Option<String>,
    /// How to take it back.
    pub undo: Step,
    pub edits: Vec<serde_json::Value>,
    pub is_file: bool,
}

#[derive(Default)]
pub struct Outcome {
    pub completed: Vec<Completed>,
    pub failed: Vec<(String, String)>,
    pub remaining: Vec<String>,
    pub warnings: Vec<String>,
    /// Failed entries an SSH host could not set aside (another disk, no permission): they are still there, and can be deleted
    /// for good.
    pub not_set_aside: Vec<String>,
}

struct Failure {
    message: String,
    stop: bool,
    cancelled: bool,
}

impl From<HostError> for Failure {
    fn from(error: HostError) -> Self {
        Self {
            stop: matches!(error, HostError::Disconnected(_) | HostError::Uncertain(_)),
            cancelled: matches!(error, HostError::Op(proto::Error::Cancelled)),
            message: error.to_string(),
        }
    }
}

impl Failure {
    fn message(message: String) -> Self {
        Self { message, stop: false, cancelled: false }
    }
}

/// The question a batch asks before it starts: its title, the first line of its detail, the label of the button that
/// runs it, and whether it is destructive (a permanent delete, shown as a critical alert).
pub struct Question {
    pub title: String,
    pub detail: String,
    pub verb: String,
    pub destructive: bool,
}

/// What a batch of `n` entries on `host` (its label) asks. A delete on an SSH host names the host, and says whether it is
/// permanent or how to take it back.
pub fn question(op: &Operation, n: usize, host: &str, remote: bool) -> Question {
    use crate::i18n::{t, tf, tn};
    let generic = || tn("Apply a file operation to {} entry?", "Apply a file operation to {} entries?", n, &[]);
    let (title, detail, verb, destructive) = match op {
        Operation::Copy(dir) | Operation::Move(dir) => (
            generic(),
            tf("Destination: {0} on {1}. Existing files are never overwritten.", &[dir, &host]),
            if matches!(op, Operation::Copy(_)) { t("Copy") } else { t("Move") }.to_string(),
            false,
        ),
        Operation::Delete { trash: true } if remote => {
            (tn("Delete {0} item on {1}?", "Delete {0} items on {1}?", n, &[&host]), crate::file_undo::set_aside_note(host), t("Delete").to_string(), false)
        }
        Operation::Delete { trash: true } => (generic(), t("You can restore it from the Trash.").to_string(), t("Move to Trash").to_string(), false),
        Operation::Delete { trash: false } if remote => (
            tn("Permanently delete {0} item on {1}?", "Permanently delete {0} items on {1}?", n, &[&host]),
            tf("The items are deleted from {} at once and can't be restored.", &[&host]),
            t("Delete Permanently").to_string(),
            true,
        ),
        Operation::Delete { trash: false } => (generic(), t("This can't be undone.").to_string(), t("Delete Permanently").to_string(), true),
    };
    Question { title, detail, verb, destructive }
}

/// Preserve visible order; select a parent only once even when its children are marked.
/// Reject roots and traversal before handing any path to a destructive operation.
pub fn top_level(paths: Vec<String>, roots: &[String]) -> Vec<String> {
    let valid = |p: &str| {
        crate::ui::is_absolute_path(p)
            && !p.contains('\0')
            && !p.split('/').any(|s| s == ".." || s == ".")
            && !p.trim_end_matches('/').is_empty()
            && !p.trim_end_matches('/').ends_with(':')
            && !roots.iter().any(|r| r.trim_end_matches('/') == p.trim_end_matches('/') || r.starts_with(&format!("{}/", p.trim_end_matches('/'))))
    };
    let paths: Vec<_> = paths.into_iter().filter(|p| valid(p)).map(|p| p.trim_end_matches('/').to_string()).collect();
    let all: HashSet<_> = paths.iter().cloned().collect();
    let mut seen = HashSet::new();
    paths
        .into_iter()
        .filter(|p| {
            if !seen.insert(p.clone()) {
                return false;
            }
            let mut parent = p.as_str();
            while let Some((up, _)) = parent.rsplit_once('/') {
                if all.contains(up) {
                    return false;
                }
                parent = up;
            }
            true
        })
        .collect()
}

pub fn run(host: &dyn Host, paths: &[String], op: &Operation, progress: &Progress, clients: &[Arc<crate::lsp::Client>]) -> Outcome {
    let mut out = Outcome::default();
    for (i, source) in paths.iter().enumerate() {
        if progress.cancel.load(Ordering::Acquire) {
            out.remaining.extend_from_slice(&paths[i..]);
            break;
        }
        let mut edits = Vec::new();
        let result = match op {
            Operation::Copy(dir) => copy(host, source, dir, &progress.cancel).map(|(target, as_left)| {
                let undo = crate::file_undo::added(&target, as_left);
                (Some(target), undo)
            }),
            Operation::Move(dir) => {
                let target = crate::ui::join(dir, crate::ui::file_name(source));
                if dir == source || dir.starts_with(&format!("{source}/")) {
                    Err(Failure::message(crate::i18n::t("Can't move a folder into itself.").to_string()))
                } else if &target == source {
                    out.remaining.push(source.clone());
                    progress.completed.fetch_add(1, Ordering::Release);
                    continue;
                } else {
                    if host.stat(&target).is_err() {
                        edits = will_rename(clients, source, &target, &mut out.warnings);
                    }
                    if progress.cancel.load(Ordering::Acquire) {
                        out.remaining.extend_from_slice(&paths[i..]);
                        break;
                    }
                    move_entry(host, source, &target).map(|undo| (Some(target), undo)).map_err(Failure::from)
                }
            }
            Operation::Delete { trash } => delete_entry(host, source, *trash)
                .map(|undo| (None, undo))
                .inspect_err(|error| {
                    if *trash && host.is_remote() && can_delete_for_good(error) {
                        out.not_set_aside.push(source.clone());
                    }
                })
                .map_err(Failure::from),
        };
        match result {
            Ok((target, undo)) => {
                let is_file = matches!(op, Operation::Copy(_)) && target.as_ref().is_some_and(|t| host.stat(t).is_ok_and(|m| m.kind == proto::Kind::File));
                out.completed.push(Completed { source: source.clone(), target, undo, edits, is_file });
            }
            Err(error) if error.cancelled => {
                out.remaining.extend_from_slice(&paths[i..]);
                break;
            }
            Err(error) => {
                out.failed.push((source.clone(), error.message));
                if error.stop {
                    out.remaining.extend_from_slice(&paths[i + 1..]);
                    break;
                }
            }
        }
        progress.completed.fetch_add(1, Ordering::Release);
    }
    out
}

/// Ask the language servers what else changes when `from` becomes `to` (imports); the edits are for after the move.
pub fn will_rename(clients: &[Arc<crate::lsp::Client>], from: &str, to: &str, warnings: &mut Vec<String>) -> Vec<serde_json::Value> {
    let params = serde_json::json!({"files": [{"oldUri": crate::lsp::path_to_uri(from), "newUri": crate::lsp::path_to_uri(to)}]});
    let mut edits = Vec::new();
    for client in clients {
        match client.request("workspace/willRenameFiles", params.clone(), std::time::Duration::from_secs(5)) {
            Ok(v) if !v.is_null() => edits.push(crate::lsp::remap_edit_uris(&v, from, to)),
            Ok(_) => {}
            Err(e) => warnings.push(format!("willRenameFiles ({}): {e}", client.config.language)),
        }
    }
    edits
}

/// Create `path` with the folders it is missing; all of them are taken back together.
pub fn create_entry(host: &dyn Host, path: &str, is_dir: bool) -> host::Result<Step> {
    let first = crate::file_undo::first_missing(host, path);
    if is_dir {
        host.create_dir(path)?
    } else {
        host.create_file(path)?
    }
    Ok(crate::file_undo::created(host, &first, path))
}

/// Move or rename one entry.
pub fn move_entry(host: &dyn Host, from: &str, to: &str) -> host::Result<Step> {
    let was = Identity::from(&host.lstat(from)?);
    host.rename(from, to)?;
    Ok(Step { changes: vec![Change::Moved { from: from.to_string(), to: to.to_string(), was }], lost: None })
}

/// Delete one entry: for good, or (`trash`) into this computer's Trash or an SSH host's folder of deleted files.
pub fn delete_entry(host: &dyn Host, path: &str, trash: bool) -> host::Result<Step> {
    if !trash {
        host.delete(path)?;
        return Ok(Step { lost: Some(Lost::Deleted), ..Default::default() });
    }
    let was = Identity::from(&host.lstat(path)?);
    let kept = if host.is_remote() {
        Some(host.set_aside(path)?)
    } else {
        crate::trash::move_to_trash(std::path::Path::new(path)).map_err(|e| HostError::Op(trash_error(path, &e)))?.map(|to| crate::ui::local_path(&to))
    };
    Ok(match kept {
        Some(to) => Step { changes: vec![Change::Trashed { from: path.to_string(), to, was }], lost: None },
        None => Step { lost: Some(Lost::RecycleBin), ..Default::default() },
    })
}

fn trash_error(path: &str, error: &std::io::Error) -> proto::Error {
    match error.kind() {
        std::io::ErrorKind::NotFound => proto::Error::NotFound(path.to_string()),
        std::io::ErrorKind::PermissionDenied => proto::Error::PermissionDenied(path.to_string()),
        _ => proto::Error::Other(error.to_string()),
    }
}

/// Whether an entry that could not be put in the Trash is there to be deleted for good instead.
pub fn can_delete_for_good(error: &HostError) -> bool {
    !matches!(error, HostError::Disconnected(_) | HostError::Uncertain(_) | HostError::Op(proto::Error::NotFound(_)))
}

fn copy(host: &dyn Host, source: &str, dir: &str, cancel: &AtomicBool) -> Result<(String, u64), Failure> {
    if dir == source || dir.starts_with(&format!("{source}/")) {
        return Err(Failure::message(crate::i18n::t("Can't copy a folder into itself.").into()));
    }
    let name = crate::ui::file_name(source);
    for target in std::iter::once(crate::ui::join(dir, name)).chain((0..1000).map(|n| crate::ui::join(dir, &crate::workbench::copy_name(name, n)))) {
        match host.copy_path_cancellable(source, &target, cancel) {
            Ok(as_left) => return Ok((target, as_left)),
            Err(HostError::Op(proto::Error::AlreadyExists(_))) => continue,
            Err(e) => return Err(Failure::from(e)),
        }
    }
    Err(Failure::message(crate::i18n::t("too many copies").to_string()))
}

#[cfg(test)]
#[path = "file_batch_tests.rs"]
mod tests;
