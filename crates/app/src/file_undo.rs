//! Undo of the Explorer's file operations: what each one did, and taking it back.
//!
//! Every step remembers which entry it left behind. It is taken back only while that very entry is still there, and never over
//! anything else: the agent's rename refuses a name that is taken.

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use host::{Host, HostError};
use proto::{Kind, Meta};

use crate::file_batch::Progress;
use crate::i18n::{t, tf, tn};
use crate::ui::file_name;

/// Steps a window remembers.
pub const MAX_STEPS: usize = 50;

/// Which entry something was: writing to it keeps this, another one at the same path has its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    dir: bool,
    file_id: u64,
    created_ms: i64,
}

impl From<&Meta> for Identity {
    fn from(meta: &Meta) -> Self {
        Self { dir: meta.kind == Kind::Dir, file_id: meta.file_id, created_ms: meta.created_ms }
    }
}

/// One entry an operation changed.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Moved {
        from: String,
        to: String,
        was: Identity,
    },
    /// Deleted, and kept at `to`.
    Trashed {
        from: String,
        to: String,
        was: Identity,
    },
    /// Created or copied; `as_left` is its fingerprint.
    Added {
        path: String,
        as_left: u64,
    },
}

/// Something a step did that undo does not take back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// Deleted for good.
    Deleted,
    /// In the Recycle Bin, which does not say where.
    #[cfg_attr(not(windows), allow(dead_code, reason = "only Windows keeps the place to itself"))]
    RecycleBin,
    /// Uploaded or copied in from outside, perhaps over what was there.
    Transferred,
    /// Created, but it could not be recorded how it was left.
    Unknown,
}

impl Lost {
    pub fn text(self) -> &'static str {
        match self {
            Lost::Deleted => t("The last delete was permanent and can't be undone."),
            Lost::RecycleBin => t("Undo can't bring items back from the Recycle Bin. Restore them there."),
            Lost::Transferred => t("The last upload or copy from outside can't be undone."),
            Lost::Unknown => t("The last file operation can't be undone: its result could not be recorded."),
        }
    }
}

/// One operation, with everything it did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub changes: Vec<Change>,
    pub lost: Option<Lost>,
}

/// A batch is one step.
impl FromIterator<Step> for Step {
    fn from_iter<T: IntoIterator<Item = Step>>(steps: T) -> Self {
        steps.into_iter().fold(Step::default(), |mut all, step| {
            all.changes.extend(step.changes);
            all.lost = all.lost.or(step.lost);
            all
        })
    }
}

/// Where the steps belong: the host's label and the open folder.
pub type Place = (String, Option<String>);

#[derive(Default)]
pub struct History {
    place: Option<Place>,
    steps: VecDeque<Step>,
    running: Rc<()>,
}

/// An operation that has not said yet what it did (`History::begin`).
pub struct Running(#[allow(dead_code, reason = "held, not read")] Rc<()>);

impl History {
    /// Until the result is dropped an undo has to wait: it would take back the operation before.
    pub fn begin(&self) -> Running {
        Running(self.running.clone())
    }

    pub fn is_waiting(&self) -> bool {
        Rc::strong_count(&self.running) > 1
    }

    pub fn push(&mut self, place: Place, step: Step) {
        if step == Step::default() {
            return;
        }
        self.enter(place);
        self.steps.push_back(step);
        if self.steps.len() > MAX_STEPS {
            self.steps.pop_front();
        }
    }

    pub fn take(&mut self, place: Place) -> Option<Step> {
        self.enter(place);
        self.steps.pop_back()
    }

    /// Another host or folder: its paths are not the ones here.
    fn enter(&mut self, place: Place) {
        if self.place.as_ref() != Some(&place) {
            self.steps.clear();
            self.place = Some(place);
        }
    }

    pub fn moved_to(&self, path: &str) -> bool {
        self.steps.iter().flat_map(|step| &step.changes).any(|change| matches!(change, Change::Moved { to, .. } if to == path))
    }

    /// This window wrote `path`, which puts a new file in its place: it is the same one to the user.
    pub fn rewritten(&mut self, path: &str, now: Identity) {
        for change in self.steps.iter_mut().flat_map(|step| &mut step.changes) {
            if let Change::Moved { to, was, .. } = change
                && to == path
            {
                *was = now;
            }
        }
    }
}

/// What became of a step.
#[derive(Default)]
pub struct Outcome {
    /// Taken back, with the edits language servers answered a move with.
    pub undone: Vec<(Change, Vec<serde_json::Value>)>,
    /// Not taken back, and why. It can be tried again.
    pub kept: Vec<(Change, String)>,
    /// Not taken back, and never will be.
    pub refused: Vec<(Change, String)>,
    /// Not reached (cancelled, or the connection was lost).
    pub remaining: Vec<Change>,
    pub warnings: Vec<String>,
}

impl Outcome {
    /// What another undo can still do, in the order it was done.
    pub fn left(&self) -> Step {
        let changes = self.remaining.iter().chain(self.kept.iter().rev().map(|(change, _)| change)).cloned().collect();
        Step { changes, lost: None }
    }
}

enum Problem {
    Retry(String),
    Refused(String),
    /// The connection is gone: nothing more can be done, and this one may or may not have been.
    Stop(String),
}

impl From<HostError> for Problem {
    fn from(error: HostError) -> Self {
        match error {
            HostError::Disconnected(_) | HostError::Uncertain(_) => Problem::Stop(error.to_string()),
            error => Problem::Retry(error.to_string()),
        }
    }
}

/// Take `changes` back, the last one first. `unsaved` are the paths of tabs with changes that are not on disk.
pub fn run(host: &dyn Host, mut changes: Vec<Change>, unsaved: &[String], progress: &Progress, clients: &[Arc<crate::lsp::Client>]) -> Outcome {
    let mut out = Outcome::default();
    while let Some(change) = changes.pop() {
        if progress.cancel.load(Ordering::Acquire) {
            changes.push(change);
            break;
        }
        match revert(host, &change, unsaved, clients, &mut out.warnings) {
            Ok(edits) => out.undone.push((change, edits)),
            Err(Problem::Retry(why)) => out.kept.push((change, why)),
            Err(Problem::Refused(why)) => out.refused.push((change, why)),
            Err(Problem::Stop(why)) => {
                out.kept.push((change, why));
                break;
            }
        }
        progress.completed.fetch_add(1, Ordering::Release);
    }
    out.remaining = changes;
    out
}

fn revert(
    host: &dyn Host,
    change: &Change,
    unsaved: &[String],
    clients: &[Arc<crate::lsp::Client>],
    warnings: &mut Vec<String>,
) -> Result<Vec<serde_json::Value>, Problem> {
    match change {
        Change::Moved { from, to, was } => {
            if !is_ready_to_move_back(host, from, to, *was)? {
                return Ok(Vec::new());
            }
            let edits = crate::file_batch::will_rename(clients, to, from, warnings);
            move_back(host, from, to)?;
            Ok(edits)
        }
        Change::Trashed { from, to, was } => {
            if !is_ready_to_move_back(host, from, to, *was)? {
                return Ok(Vec::new());
            }
            move_back(host, from, to).map_err(|problem| match problem {
                Problem::Retry(why) if !host.is_remote() => Problem::Retry(tf("The system did not let it be taken out of the Trash: {}", &[&why])),
                other => other,
            })?;
            if !host.is_remote() {
                crate::trash::forget(std::path::Path::new(to));
            }
            Ok(Vec::new())
        }
        Change::Added { path, as_left } => {
            let under = format!("{path}/");
            if unsaved.iter().any(|open| open == path || open.starts_with(&under)) {
                return Err(Problem::Retry(tf("“{}” has unsaved changes in a tab.", &[&file_name(path)])));
            }
            match host.delete_unchanged(path, *as_left) {
                // Gone already, by an undo whose answer was lost or by someone else.
                Ok(()) | Err(HostError::Op(proto::Error::NotFound(_))) => Ok(Vec::new()),
                Err(HostError::Op(proto::Error::Conflict { .. })) => Err(Problem::Refused(tf("“{}” has changed since, so it stays.", &[&file_name(path)]))),
                Err(e) => Err(e.into()),
            }
        }
    }
}

/// Whether `to` is still the entry that was moved there and `from` is free. `false`: it is back already (the answer of an undo
/// can be lost with the connection).
fn is_ready_to_move_back(host: &dyn Host, from: &str, to: &str, was: Identity) -> Result<bool, Problem> {
    let at_old = entry(host, from)?;
    match entry(host, to)? {
        Some(now) if now == was => {}
        Some(_) => return Err(Problem::Refused(tf("“{}” is another file now, so it stays.", &[&file_name(to)]))),
        None if at_old == Some(was) => return Ok(false),
        None => return Err(Problem::Refused(tf("“{}” is no longer there.", &[&file_name(to)]))),
    }
    // Where case makes no difference, the old name of a rename that changed only case is the entry itself.
    if at_old.is_some_and(|other| other != was) { Err(occupied(from)) } else { Ok(true) }
}

fn entry(host: &dyn Host, path: &str) -> Result<Option<Identity>, Problem> {
    match host.lstat(path) {
        Ok(meta) => Ok(Some(Identity::from(&meta))),
        Err(HostError::Op(proto::Error::NotFound(_))) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn move_back(host: &dyn Host, from: &str, to: &str) -> Result<(), Problem> {
    host.rename(to, from).map_err(|error| match error {
        HostError::Op(proto::Error::AlreadyExists(_)) => occupied(from),
        error => error.into(),
    })
}

fn occupied(path: &str) -> Problem {
    Problem::Retry(tf("“{}” is taken by something else now, which is never overwritten.", &[&path]))
}

/// What an undo did, for the notice.
pub fn summary(undone: &[Change]) -> String {
    match undone {
        [Change::Moved { from, to, .. }] if crate::workbench::parent_of(from) == crate::workbench::parent_of(to) => {
            tf("Renamed “{0}” back to “{1}”.", &[&file_name(to), &file_name(from)])
        }
        [Change::Moved { from, .. }] => tf("Moved “{0}” back to {1}.", &[&file_name(from), &crate::workbench::parent_of(from)]),
        [Change::Trashed { from, .. }] => tf("Restored “{}”.", &[&file_name(from)]),
        [Change::Added { path, .. }] => tf("Removed “{}” again.", &[&file_name(path)]),
        many => tn("Undid the last file operation for {} item.", "Undid the last file operation for {} items.", many.len(), &[]),
    }
}

/// What a delete with `files.enableTrash` does on an SSH host.
pub fn set_aside_note(host: &str) -> String {
    tf("Undo in the Explorer brings it back while this window is open. {} keeps deleted files for up to 7 days.", &[&host])
}

/// `path` created or copied here by an operation: how it was left, or that it could not be told.
pub fn added(host: &dyn Host, path: &str) -> Step {
    match host.fingerprint(path) {
        Ok(as_left) => Step { changes: vec![Change::Added { path: path.to_string(), as_left }], lost: None },
        Err(_) => Step { lost: Some(Lost::Unknown), ..Default::default() },
    }
}

/// The highest folder above `path` that is missing, or `path` itself: creating `path` creates all of it, and undo removes it.
pub fn first_missing(host: &dyn Host, path: &str) -> String {
    let mut first = path.to_string();
    loop {
        let parent = crate::workbench::parent_of(&first);
        if parent == first || !matches!(host.lstat(&parent), Err(HostError::Op(proto::Error::NotFound(_)))) {
            return first;
        }
        first = parent;
    }
}

#[cfg(test)]
#[path = "file_undo_tests.rs"]
mod tests;
