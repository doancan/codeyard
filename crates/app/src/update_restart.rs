//! The hand-over between the old and the new process of an update restart: which windows to reopen.
//!
//! The old version writes `update-restart.json` into the state folder right before it quits (after hot exit has saved every
//! window); the relaunch helper starts the new version with `--after-update`, which reads the file once and deletes it. A file
//! instead of folder arguments on the command line, because the folders of several windows would have to pass through `open
//! --args` and the Windows installer's `[Run]` parameters, and a path with quotes or spaces is exactly what those mangle. The
//! file is read only from the state folder (never from a project), only with the flag, only for the version the updater installed
//! and only for ten minutes; whatever is wrong with it, the new version starts like it always did.
//!
//! What comes back inside a window (tabs, cursors, unsaved edits) is not here: it is the folder's own session (`window.restoreSession`,
//! `files.hotExit`), restored when the folder is opened.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{App, WindowHandle};
use serde_json::{Value, json};

use crate::NewWindow;
use crate::workbench::Workbench;

#[path = "update_old_daemon.rs"]
pub mod old_daemon;

/// Command line flag that tells the new version it was started by an update restart.
pub const FLAG: &str = "--after-update";
const FILE: &str = "update-restart.json";
const SCHEMA: u64 = 1;
/// A restart takes seconds; a file this old belongs to a restart that did not happen.
const MAX_AGE: Duration = Duration::from_secs(10 * 60);
const MAX_WINDOWS: usize = 32;
/// How long the terminal daemon keeps the windows' terminals (agents among them) after a quit for an update: long enough for a
/// slow download of the new version or a restart the person comes back to later. An ordinary quit keeps
/// `terminal.persistentSessionTimeout`.
pub const UPDATE_KEEP: Duration = Duration::from_secs(3600);

/// When this process began quitting for an update restart. It counts only for `RESTART_WINDOW`: the quit follows within
/// seconds, so a mark left by a quit that did not happen never makes a later ordinary quit keep the terminals for an hour.
struct Restarting(std::time::Instant);
impl gpui::Global for Restarting {}
const RESTART_WINDOW: Duration = Duration::from_secs(60);

/// The app is about to quit for an update: the terminals are kept for `UPDATE_KEEP` (`keep_terminals_for_restart`).
pub fn mark_restarting(cx: &mut App) {
    mark_restarting_at(std::time::Instant::now(), cx);
}

fn mark_restarting_at(at: std::time::Instant, cx: &mut App) {
    cx.set_global(Restarting(at));
}

/// Seconds the terminals stay kept after this quit: `minutes` (the setting), at least `UPDATE_KEEP` for an update. A setting
/// of 0 means "never keep them" and stays so.
pub fn keep_secs(minutes: u64, update: bool) -> u64 {
    let secs = minutes.saturating_mul(60);
    if update && secs > 0 { secs.max(UPDATE_KEEP.as_secs()) } else { secs }
}

/// [`keep_secs`] for this quit.
pub fn terminal_keep_secs(minutes: u64, cx: &App) -> u64 {
    keep_secs(minutes, cx.try_global::<Restarting>().is_some_and(|r| r.0.elapsed() <= RESTART_WINDOW))
}

/// One window's folder: on this computer (`host` is `None`) or on an SSH host (its alias), and the set of projects (window
/// group, `rail_groups`) it was in: windows of one `group` come back as one projects list. Versions up to 0.15.0 wrote no group:
/// all their windows were one set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub host: Option<String>,
    pub path: String,
    pub group: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handover {
    /// The version the update installed: the only version that may read the file.
    pub to: String,
    pub windows: Vec<Folder>,
    /// Index into `windows` of the window that was in front.
    pub focused: usize,
    /// The pid of the terminal daemon the windows' terminals ran on, ended once the new version has revived them on a daemon
    /// of its own (another protocol; `old_daemon`). Versions up to 0.14.0 wrote none.
    pub old_daemon_pid: Option<u32>,
}

#[derive(Debug)]
pub enum HandoverError {
    Io(io::Error),
    Corrupt(&'static str),
    /// Written for another version: a leftover of an update that did not finish.
    WrongVersion {
        found: String,
        running: String,
    },
    /// Older than ten minutes, or from the future.
    Stale,
}

impl std::fmt::Display for HandoverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Corrupt(why) => write!(f, "malformed: {why}"),
            Self::WrongVersion { found, running } => write!(f, "written for version {found}, this is {running}"),
            Self::Stale => write!(f, "too old"),
        }
    }
}

impl std::error::Error for HandoverError {}

impl From<io::Error> for HandoverError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Writes the file atomically: a half-written one is never seen by the new process.
pub fn write(dir: &Path, h: &Handover, now: SystemTime) -> Result<(), HandoverError> {
    let ms = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let windows: Vec<Value> = h.windows.iter().map(|w| json!({ "host": w.host, "path": w.path, "group": w.group })).collect();
    let doc = json!({ "schema": SCHEMA, "to": h.to, "written_ms": ms, "focused": h.focused, "windows": windows, "old_daemon_pid": h.old_daemon_pid });
    crate::fsutil::write_private(&file(dir), doc.to_string())?;
    Ok(())
}

/// Removes the file (a restart that did not happen). A missing file is fine.
pub fn discard(dir: &Path) {
    if let Err(e) = std::fs::remove_file(file(dir))
        && e.kind() != io::ErrorKind::NotFound
    {
        eprintln!("could not remove {}: {e}", file(dir).display());
    }
}

/// Reads and deletes the file: it is used once, whatever it holds. `Ok(None)`: there is none.
pub fn take(dir: &Path, running: &str, now: SystemTime) -> Result<Option<Handover>, HandoverError> {
    let bytes = match std::fs::read(file(dir)) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    discard(dir);
    parse(&bytes, running, now).map(Some)
}

fn parse(bytes: &[u8], running: &str, now: SystemTime) -> Result<Handover, HandoverError> {
    use HandoverError::{Corrupt, Stale, WrongVersion};
    let v: Value = serde_json::from_slice(bytes).map_err(|_| Corrupt("not JSON"))?;
    if v["schema"].as_u64() != Some(SCHEMA) {
        return Err(Corrupt("unknown schema"));
    }
    let to = v["to"].as_str().ok_or(Corrupt("no version"))?;
    if to != running {
        return Err(WrongVersion { found: to.into(), running: running.into() });
    }
    let written = v["written_ms"].as_u64().ok_or(Corrupt("no time"))?;
    match now.duration_since(UNIX_EPOCH + Duration::from_millis(written)) {
        Ok(age) if age <= MAX_AGE => {}
        _ => return Err(Stale),
    }
    let mut windows = Vec::new();
    for w in v["windows"].as_array().ok_or(Corrupt("no windows"))?.iter().take(MAX_WINDOWS) {
        let path = w["path"].as_str().filter(|p| !p.is_empty() && !p.contains('\0')).ok_or(Corrupt("bad path"))?;
        let host = match &w["host"] {
            Value::Null => None,
            // An alias is handed to ssh: one that looks like an option would be one.
            Value::String(h) if !h.is_empty() && !h.starts_with('-') && !h.contains('\0') => Some(h.clone()),
            _ => return Err(Corrupt("bad host")),
        };
        let group = w["group"].as_u64().and_then(|g| usize::try_from(g).ok()).filter(|g| *g < MAX_WINDOWS).unwrap_or(0);
        windows.push(Folder { host, path: path.into(), group });
    }
    if windows.is_empty() {
        return Err(Corrupt("no windows"));
    }
    let focused = v["focused"].as_u64().and_then(|i| usize::try_from(i).ok()).filter(|i| *i < windows.len()).unwrap_or(0);
    let old_daemon_pid = v["old_daemon_pid"].as_u64().and_then(|p| u32::try_from(p).ok()).filter(|p| *p > 1);
    Ok(Handover { to: to.into(), windows, focused, old_daemon_pid })
}

/// Opens the folders of `h`, each set of projects (`Folder::group`) as one list again: the set of the first folder in `first`
/// (the window the process started with) and windows of its group, every other set in a window of its own beside it
/// (`NewWindow::Apart`) and windows of that one's group. Projects are windows shown one at a time, so every other one of a set
/// is made hidden (`NewWindow::Behind`), and the one that was in front is then shown in its set's first window's place, which
/// steps back as a project switch does; its set is the one in front.
pub fn reopen_windows(
    h: &Handover,
    first: WindowHandle<Workbench>,
    new_window: &mut dyn FnMut(&mut App, NewWindow) -> Option<WindowHandle<Workbench>>,
    cx: &mut App,
) {
    // Before any window restores its terminals: the old daemon is ended once all of this computer's have.
    old_daemon::arm(h.old_daemon_pid, h.windows.iter().filter(|w| w.host.is_none()).map(|w| w.path.clone()).collect(), cx);
    let mut groups: Vec<usize> = Vec::new();
    for w in &h.windows {
        if !groups.contains(&w.group) {
            groups.push(w.group);
        }
    }
    let mut front = None;
    for (gi, group) in groups.into_iter().enumerate() {
        let mut lead: Option<WindowHandle<Workbench>> = None;
        let mut focused = None;
        for (i, folder) in h.windows.iter().enumerate().filter(|(_, w)| w.group == group) {
            let how = match lead {
                Some(lead) => NewWindow::Behind(crate::workbench::group_of(lead.window_id(), cx)),
                None => NewWindow::Apart,
            };
            let Some(window) = (if gi == 0 && lead.is_none() { Some(first) } else { new_window(cx, how) }) else { continue };
            if let NewWindow::Behind(g) = how {
                crate::workbench::join_group(window.window_id(), g, cx);
            }
            let folder = folder.clone();
            let done = window.update(cx, |wb, window, cx| {
                wb.reopen(folder.host, folder.path, window, cx);
                window.focus(&gpui::Focusable::focus_handle(wb, cx));
            });
            if done.is_err() {
                continue;
            }
            lead.get_or_insert(window);
            if i == h.focused {
                focused = Some(window);
            }
        }
        let Some(lead) = lead else { continue };
        if let Some(window) = focused {
            front = Some((lead, window));
        }
    }
    match front {
        Some((lead, window)) if window != lead => {
            let id = window.window_id();
            lead.update(cx, |wb, window, cx| wb.switch_to_project(id, window, cx)).ok();
        }
        Some((_, window)) => {
            window.update(cx, |_, window, _| window.activate_window()).ok();
        }
        None => {}
    }
}

/// A project: its SSH alias (`None` on this computer) and its folder or workspace file.
pub type ProjectKey = (Option<String>, String);

/// The last run's projects (`window.restoreSession`, *Reopen Last Projects*): the first in the window asking when that one
/// holds none, every other in a window of its own. Each keeps its host, so the same folder on two hosts is two projects.
pub fn split_last(mut last: Vec<ProjectKey>, here_empty: bool) -> (Option<ProjectKey>, Vec<ProjectKey>) {
    let here = (here_empty && !last.is_empty()).then(|| last.remove(0));
    (here, last)
}

/// The last run's sets of projects, back (*Reopen Last Projects*, `window.restoreSession`): `here` (the rest of the asking
/// window's set) each in a window of its own of that window's group, made hidden, so the person keeps looking at the one on
/// screen; every other set in a window of its own beside it (`NewWindow::Apart`) with the rest of that set hidden behind it.
/// `front`: the project that was on screen; its set's window comes forward last (else the asking window stays in front).
/// Called once the asking window's update is over, so no window is read or updated from inside its own update.
pub fn reopen_sets(asking: gpui::AnyWindowHandle, here: Vec<ProjectKey>, others: Vec<Vec<ProjectKey>>, front: Option<ProjectKey>, cx: &mut App) {
    let mine = crate::workbench::group_of(asking.window_id(), cx);
    for (host, path) in here {
        let Some(window) = project_window(cx, NewWindow::Behind(mine)) else { continue };
        window.update(cx, |wb, window, cx| wb.reopen(host, path, window, cx)).ok();
    }
    let mut forward: Option<gpui::AnyWindowHandle> = None;
    for set in others {
        let mut lead: Option<WindowHandle<Workbench>> = None;
        for (host, path) in set {
            let how = lead.map_or(NewWindow::Apart, |l| NewWindow::Behind(crate::workbench::group_of(l.window_id(), cx)));
            let Some(window) = project_window(cx, how) else { continue };
            if front.as_ref().is_some_and(|f| f.0 == host && f.1 == path) {
                forward = Some(lead.unwrap_or(window).into());
            }
            window.update(cx, |wb, window, cx| wb.reopen(host, path, window, cx)).ok();
            lead.get_or_insert(window);
        }
    }
    // A set beside takes the keyboard as it opens: the one that was in front gets it back.
    let forward = forward.unwrap_or(asking);
    forward.update(cx, |_, window, _| window.activate_window()).ok();
}

/// A new project window made as `how` says (`crate::open_project_window`; in tests, the test's own, joined the same way).
pub(crate) fn project_window(cx: &mut App, how: NewWindow) -> Option<WindowHandle<Workbench>> {
    #[cfg(test)]
    if let Some(make) = cx.try_global::<TestWindows>().map(|t| t.0.clone()) {
        let window = make(cx, how)?;
        match how {
            NewWindow::Behind(group) => crate::workbench::join_group(window.window_id(), group, cx),
            NewWindow::Beside(opener) => crate::workbench::join_group_of(window.window_id(), opener.window_id(), cx),
            NewWindow::Apart => {}
        }
        return Some(window);
    }
    crate::open_project_window(cx, how)
}

/// How a test makes project windows (with in-memory state, never the user's).
#[cfg(test)]
pub struct TestWindows(pub std::rc::Rc<dyn Fn(&mut App, NewWindow) -> Option<WindowHandle<Workbench>>>);
#[cfg(test)]
impl gpui::Global for TestWindows {}

#[cfg(test)]
#[path = "update_restart_tests.rs"]
mod tests;
