//! Workbench: saving a window's terminals and bringing them back, with terminals that outlive the app.
//!
//! A window's terminals run in an agent daemon session that can outlive the app: for a local folder (with
//! `window.restoreSession`) the terminal daemon, the same binary started as `--daemon` on an owner-only socket in the
//! state folder (on Windows, a named pipe only this user can open); for an SSH folder the agent daemon on the server, which already keeps sessions across dropped
//! connections. The session id is a random secret saved with the window's terminals, and each terminal has a token (the
//! daemon's instance id and the terminal's own secret, never a process id).
//!
//! A session is kept only when the user is expected to come back: when the app quits (every window is told so), crashes
//! or is killed, and for `terminal.persistentSessionTimeout` minutes (0: not at all). Leaving on purpose (closing the
//! window, another connection) ends it and its shells at once. Close Folder and another folder keep the panel's
//! terminals, as without the daemon, and with them their session until the window closes. At the next start the
//! window takes the session back and each saved terminal, in the panel, in an editor group or in a window of its own,
//! with its token: those are the same processes, shown with "Reconnected to terminal session". Anything else (a refused
//! or missing token, a restarted daemon, restore off) comes back as a new shell as before, and nothing saved is ever
//! sent as input. One window owns a session: another window of this app never shares it, the local daemon refuses
//! another app instance while the window's connection lives, and a newer connection stops an older one from typing.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use super::term_tabs_glue::restore::MovedBack;
use super::*;
use crate::terminal_session::agent_ref::{Revive, revive_plan};
use crate::terminal_session::{SavedPty, SavedTerminal, SavedTerminals};

/// The terminal daemon's socket, set at startup (never in tests, which opt in per window).
static SOCKET: OnceLock<Sockets> = OnceLock::new();
/// Sessions of the windows of this process: two windows never share one.
static IN_USE: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Where the terminal daemon is looked for: the socket of this protocol, and (on Unix) the one without a version that every
/// release up to 0.14.0 used. An update from one of those finds its terminals there, on a daemon of the same protocol.
#[derive(Clone, Debug)]
pub(super) struct Sockets {
    ours: PathBuf,
    legacy: Option<PathBuf>,
}

/// Use the terminal daemon on `socket` (called once by `main`), or the old one beside it that holds the terminals.
#[cfg(any(unix, windows))]
pub fn enable_terminal_daemon(socket: PathBuf) {
    let _ = SOCKET.set(Sockets::beside(socket));
}

impl Sockets {
    /// `ours`, and on Unix the unversioned socket in its folder (unless `ours` is that one).
    fn beside(ours: PathBuf) -> Self {
        let legacy = cfg!(unix).then(|| ours.with_file_name(agent::daemon::LEGACY_SOCKET)).filter(|l| *l != ours);
        Sockets { ours, legacy }
    }
}

/// The socket the app uses: `terminals/d-<protocol>.sock` in the state folder, so a version that speaks another protocol
/// starts a daemon of its own instead of finding one it cannot talk to.
#[cfg(unix)]
pub fn terminal_daemon_socket() -> Option<PathBuf> {
    state_path()?.parent().map(|d| d.join("terminals").join(agent::daemon::socket_name(proto::VERSION)))
}

/// The named pipe the app uses on Windows: this user's, for this state folder.
#[cfg(windows)]
pub fn terminal_daemon_socket() -> Option<PathBuf> {
    let scope = state_path()?.parent()?.to_string_lossy().into_owned();
    agent::daemon::pipe_name(&scope).ok().map(PathBuf::from)
}

/// A window's connection to its session on the terminal daemon.
pub(super) struct TermDaemon {
    pub(super) host: Arc<host::RemoteHost>,
    pub(super) session: String,
    workspace: i64,
    /// The daemon's process (as the socket reports it), handed to the next version of an update.
    pid: Option<u32>,
    /// The socket it was reached on.
    socket: PathBuf,
    /// The app is quitting: leave the session to the daemon for the next start. Otherwise (the window closes, another
    /// connection, another folder opens with no terminal left in the panel) the session ends with this value and its
    /// shells with it.
    keep: bool,
}

impl Drop for TermDaemon {
    fn drop(&mut self) {
        if !self.keep {
            self.host.end_session();
        }
        release(&self.session);
    }
}

/// A session id this window holds (an SSH folder's): released when the window lets it go.
pub(super) struct Claim(String);

impl Drop for Claim {
    fn drop(&mut self) {
        release(&self.0);
    }
}

/// Claim `session` for this window; `false` if another window of this process has it.
fn claim(session: &str) -> bool {
    IN_USE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(HashSet::new).insert(session.to_string())
}

fn release(session: &str) {
    if let Some(set) = IN_USE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
        set.remove(session);
    }
}

/// A new exclusive session id: the prefix and 128 random bits as hex. Exclusive, so another app instance cannot take a
/// live window's terminals over (the daemon refuses it while this window's connection lives).
fn new_session() -> String {
    format!("{}{}", proto::EXCLUSIVE_SESSION, host::random_token())
}

/// Where a saved terminal was: the panel's `n`th, or the `n`th outside the panel (`workbench_term_restore.rs`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Slot {
    Panel(usize),
    Moved(usize),
}

/// Terminals taken back, and where each was.
pub(super) type Back = Vec<(Slot, host::TakenBack)>;

/// What taking a window's terminals back gave: those taken back, and where the others were whose processes are proven gone
/// (the daemon said the token is not one of its terminals, or no daemon that could hold the session has it). Any other saved
/// terminal may still run where it could not be reached: an agent there is never started a second time on its conversation.
#[derive(Default)]
pub(super) struct Adopted {
    pub(super) back: Back,
    pub(super) gone: Vec<Slot>,
    /// Those of `gone` that ended by themselves, in a session that is still there.
    pub(super) ended: Vec<(Slot, Vec<host::PtyEvent>)>,
}

/// What became of a terminal's shell that was not taken back.
pub(super) enum Fate {
    /// It ended by itself; what arrived of that.
    Ended(Vec<host::PtyEvent>),
    /// Gone with its session.
    Gone,
    /// It could not be asked: it may still run.
    Unknown,
}

/// Take one terminal back on `host`. It is given up only when the daemon says it is not ours (unknown, or another token), or
/// had to open the session anew. A failed connection proves nothing: the shell may still be ours.
fn take_back(host: &dyn Host, token: &SavedPty) -> Result<host::TakenBack, Fate> {
    if token.is_unstarted() {
        return Err(Fate::Gone);
    }
    host.pty_adopt(token.pty, token.instance.clone(), token.secret.clone()).map_err(|e| match e {
        host::HostError::Op(proto::Error::NotFound(_) | proto::Error::PermissionDenied(_)) => host.pty_remains(token.pty).map_or(Fate::Gone, Fate::Ended),
        // A session this connection had to open has no terminal of before.
        _ if !host.info().resumed => Fate::Gone,
        _ => Fate::Unknown,
    })
}

/// The fate of the terminal in `slot`, which was not taken back.
pub(super) fn fate_of<S: PartialEq>(slot: &S, gone: &[S], ended: &mut Vec<(S, Vec<host::PtyEvent>)>) -> Fate {
    match ended.iter().position(|(s, _)| s == slot) {
        Some(at) => Fate::Ended(ended.swap_remove(at).1),
        None if gone.contains(slot) => Fate::Gone,
        None => Fate::Unknown,
    }
}

/// What taking a session back gave.
struct Taken {
    /// The local daemon connection (`None` for an SSH folder, whose connection the window already has).
    daemon: Option<TermDaemon>,
    back: Back,
    /// Saved terminals whose processes are proven gone (`Adopted`).
    gone: Vec<Slot>,
    /// Those of `gone` that ended by themselves (`Adopted`).
    ended: Vec<(Slot, Vec<host::PtyEvent>)>,
    /// The saved session was in use by another app instance: new shells instead.
    in_use: bool,
    /// The pid of the daemon on the unversioned socket that refused this protocol: the old one, ended after the revive.
    mismatched: Option<u32>,
    /// The daemon still had the session.
    resumed: bool,
}

/// Why a session could not be opened.
enum Refused {
    /// Another live connection (another Codeyard instance) holds it.
    InUse,
    /// The daemon speaks another protocol (its pid, if the socket said).
    Mismatch(Option<u32>),
    Failed,
}

/// Take back, on `host`, the terminals whose tokens it accepts; then end the session's terminals no window can reach
/// any more (listed, not taken back, and not newer than the saved ones: a terminal opened since belongs to this window).
fn adopt_all(host: &dyn Host, tokens: &[(Slot, SavedPty)]) -> Adopted {
    let (mut back, mut gone, mut ended) = (Vec::new(), Vec::new(), Vec::new());
    // A shell that could not be asked about may still be ours, and killing it would end the user's running programs.
    let mut sure = true;
    for (slot, token) in tokens {
        match take_back(host, token) {
            Ok(taken) => back.push((*slot, taken)),
            Err(Fate::Gone) => gone.push(*slot),
            Err(Fate::Ended(events)) => {
                gone.push(*slot);
                ended.push((*slot, events));
            }
            Err(Fate::Unknown) => sure = false,
        }
    }
    if !sure {
        return Adopted { back, gone, ended };
    }
    let newest = tokens.iter().map(|(_, t)| t.pty).max().unwrap_or(0);
    for id in host.pty_list().unwrap_or_default() {
        if id <= newest && !back.iter().any(|(_, b)| b.pty.id == id) {
            host.pty_kill(id);
        }
    }
    Adopted { back, gone, ended }
}

/// Open or take back `session` on the local daemon: the one on our versioned socket if it answers; else the one on the
/// unversioned socket if it speaks our protocol (an update from 0.14.0: its terminals are there, and that daemon is never
/// replaced); else ours, started if needed. Blocking.
fn take_session(sockets: &Sockets, session: String, tokens: &[(Slot, SavedPty)], workspace: i64) -> Result<Taken, Refused> {
    // Without an unversioned socket to fall back to (Windows, tests), ours is connected to (or started) at once, as before.
    let ours = sockets.legacy.as_ref().and_then(|_| connect(&sockets.ours, false));
    let mut mismatched = None;
    // Ours is started only when nothing listens on the unversioned socket or its daemon speaks another protocol. One that
    // answered and then failed (slow, closed, something else) may hold the terminals: this window does without a daemon
    // this time rather than split its sessions between two daemons.
    if ours.is_none()
        && let Some(legacy) = &sockets.legacy
        && let Some(conn) = connect(legacy, false)
    {
        match attach(Some(conn), legacy, &session, tokens, workspace) {
            Ok(taken) => return Ok(taken),
            Err(Refused::Mismatch(pid)) => mismatched = pid,
            Err(e) => return Err(e),
        }
    }
    let mut taken = match attach(ours.or_else(|| connect(&sockets.ours, true)), &sockets.ours, &session, tokens, workspace) {
        Ok(taken) => taken,
        Err(Refused::Mismatch(_)) => return Err(Refused::Failed),
        Err(e) => return Err(e),
    };
    // Ours runs but does not have the saved session: it may be on the unversioned daemon (one of our protocol that ours was
    // started beside). Taken back there, the empty session just opened on ours ends (it is dropped); else the one opened there.
    if !taken.resumed
        && !tokens.is_empty()
        && mismatched.is_none()
        && let Some(legacy) = &sockets.legacy
    {
        // Nothing listens there: no daemon holds the session, so its terminals are gone. One that answered and failed may hold them.
        if let Some(conn) = connect(legacy, false) {
            match attach(Some(conn), legacy, &session, tokens, workspace) {
                Ok(there) if there.resumed => return Ok(there),
                Ok(_) => {}
                Err(Refused::InUse) => return Err(Refused::InUse),
                Err(_) => taken.gone.clear(),
            }
        }
    }
    Ok(Taken { mismatched, ..taken })
}

/// Open or take back `session` over `conn` (to the daemon on `socket`).
fn attach(conn: Option<Conn>, socket: &std::path::Path, session: &str, tokens: &[(Slot, SavedPty)], workspace: i64) -> Result<Taken, Refused> {
    let (transport, close, pid) = conn.ok_or(Refused::Failed)?;
    let (host, resumed) = match host::RemoteHost::attach_session(transport, close, session, "Local") {
        Ok(v) => v,
        Err(host::HostError::Op(proto::Error::PermissionDenied(_))) => return Err(Refused::InUse),
        Err(host::HostError::Op(proto::Error::VersionMismatch { .. })) => return Err(Refused::Mismatch(pid)),
        Err(_) => return Err(Refused::Failed),
    };
    let host = Arc::new(host);
    // A daemon without the session has none of its terminals.
    let Adopted { back, gone, .. } =
        if resumed { adopt_all(host.as_ref(), tokens) } else { Adopted { gone: tokens.iter().map(|(s, _)| *s).collect(), ..Default::default() } };
    let daemon = TermDaemon { host, session: session.to_string(), workspace, pid, socket: socket.to_path_buf(), keep: false };
    Ok(Taken { daemon: Some(daemon), back, gone, ended: Vec::new(), in_use: false, mismatched: None, resumed })
}

/// A connection to a daemon: its transport, what ends it at once, and the daemon's pid.
type Conn = (host::Transport, Box<dyn FnOnce() + Send>, Option<u32>);

/// A connection to the daemon on `socket` (with `start`, started if none answers).
#[cfg(unix)]
fn connect(socket: &std::path::Path, start: bool) -> Option<Conn> {
    let stream = if start { agent::daemon::connect_or_start(socket) } else { agent::daemon::connect(socket) }.ok()?;
    let pid = agent::daemon::peer_pid(&stream);
    let closer = stream.try_clone().ok()?;
    let transport = host::Transport::pipes(Box::new(stream.try_clone().ok()?), Box::new(stream));
    Some((transport, Box::new(move || drop(closer.shutdown(std::net::Shutdown::Both))), pid))
}

/// A connection to the daemon's named pipe (with `start`, started if none answers).
#[cfg(windows)]
fn connect(pipe: &std::path::Path, start: bool) -> Option<Conn> {
    let pipe = if start { agent::daemon::connect_or_start(pipe) } else { agent::daemon::connect(pipe) }.ok()?;
    let closer = pipe.clone();
    let transport = host::Transport::pipes(Box::new(pipe.clone()), Box::new(pipe));
    Some((transport, Box::new(move || closer.shutdown()), None))
}

/// No terminal daemon on other systems (`terminal_daemon_for` never asks for one there).
#[cfg(not(any(unix, windows)))]
fn connect(_: &std::path::Path, _: bool) -> Option<Conn> {
    None
}

/// The saved session (retried briefly while its previous owner's connection is still closing: a killed app's socket
/// can take a moment to be noticed), else a new one. Blocking.
fn open_session(socket: &Sockets, saved: Option<String>, tokens: &[(Slot, SavedPty)], ws: i64) -> Option<Taken> {
    let mut in_use = false;
    if let Some(session) = saved {
        for attempt in 0..10 {
            match take_session(socket, session.clone(), tokens, ws) {
                Ok(taken) => return Some(taken),
                Err(Refused::InUse) if attempt < 9 => std::thread::sleep(std::time::Duration::from_millis(100)),
                Err(Refused::InUse) => in_use = true,
                Err(Refused::Failed | Refused::Mismatch(_)) => break,
            }
        }
        release(&session);
    }
    let session = Some(new_session()).filter(|s| claim(s))?;
    match take_session(socket, session.clone(), &[], ws) {
        Ok(taken) => Some(Taken { in_use, ..taken }),
        Err(_) => {
            release(&session);
            None
        }
    }
}

/// The line a shell shows in place of an agent whose conversation could not be resumed.
pub(super) fn lost_conversation_notice() -> String {
    crate::i18n::tf("Terminal session could not be restored: {}", &[&crate::i18n::t("the conversation could not be resumed; started a new shell")])
}

pub(super) fn saved_terminals_key(ws: i64) -> String {
    format!("terminals:{ws}")
}

/// Where an SSH folder's session id is kept, so connecting to it after a restart can resume the session.
fn remote_session_key(alias: &str, path: &str) -> String {
    format!("remote_session:{alias}\t{path}")
}

impl Workbench {
    /// Where new terminals of this window run, and whether they can be taken back after a restart (they get a token):
    /// the local terminal daemon session when the window has one, else the folder's host (an SSH folder's agent daemon
    /// session can be taken back; the in-process agent cannot).
    pub(super) fn terminal_host(&self) -> (Arc<dyn Host>, bool) {
        match &self.persist.term_daemon {
            Some(d) if Some(d.workspace) == self.persist.workspace_id && !self.remote.host.is_remote() => (d.host.clone(), true),
            _ => (self.remote.host.clone(), self.remote.host.is_remote() && self.remote.host.session().is_some()),
        }
    }

    /// The daemon process this window's terminals run on, if it has one.
    pub(super) fn terminal_daemon_pid(&self) -> Option<u32> {
        self.persist.term_daemon.as_ref().and_then(|d| d.pid)
    }

    /// The socket of the terminal daemon this window may use: restore on, a local folder, Unix.
    fn terminal_daemon_for(&self, cx: &App) -> Option<Sockets> {
        if !cfg!(any(unix, windows)) || !cx.global::<Settings>().restore_session || self.remote.host.is_remote() {
            return None;
        }
        self.persist.term_socket.clone().or_else(|| SOCKET.get().cloned())
    }

    /// The window's session, where its terminals are kept (local daemon or SSH folder).
    fn terminal_session(&self) -> Option<String> {
        match &self.persist.term_daemon {
            Some(d) if Some(d.workspace) == self.persist.workspace_id => Some(d.session.clone()),
            _ if self.remote.host.is_remote() => self.remote.host.session(),
            _ => None,
        }
    }

    /// The session to resume when connecting to `alias` for `path` (the one this window's terminals were kept in), if
    /// no other window of this app has it.
    pub(super) fn claim_remote_session(&mut self, alias: &str, path: Option<&str>) -> Option<String> {
        // The same host again (Reconnect, a reload): the session this window holds, whatever a folder's key says.
        if let Some(held) = self.persist.remote_claim.as_ref().map(|c| c.0.clone())
            && self.folder_alias().as_deref() == Some(alias)
            && self.remote.host.session().as_deref() == Some(held.as_str())
        {
            return Some(held);
        }
        self.persist.remote_claim = None;
        let saved = self.persist.state.as_ref()?.get(&remote_session_key(alias, path?)).filter(|s| !s.is_empty())?;
        let session = Some(saved).filter(|s| claim(s))?;
        self.persist.remote_claim = Some(Claim(session.clone()));
        Some(session)
    }

    /// The window is attached to its host: the session is this window's from now on, a new one too (`claim_remote_session` claims
    /// only a saved one), so another window that finds its id under a folder's key starts its own instead of taking this one over.
    pub(super) fn claim_attached_session(&mut self) {
        let Some(session) = self.remote.host.session().filter(|_| self.remote.host.is_remote()) else { return };
        if self.persist.remote_claim.as_ref().is_some_and(|c| c.0 == session) {
            return;
        }
        self.persist.remote_claim = claim(&session).then(|| Claim(session));
    }

    /// Save the panel's terminals for the next start (with `window.restoreSession`; history only with
    /// `terminal.persistentScrollback`). Output-only terminals (tasks, tests) are not saved.
    pub(super) fn persist_terminals(&self, cx: &App) {
        let (Some(ws), Some(s)) = (self.persist.workspace_id, &self.persist.state) else { return };
        if self.terminals_on_their_way() {
            return;
        }
        let settings = cx.global::<Settings>();
        if !settings.restore_session {
            if let Err(e) = s.set(&saved_terminals_key(ws), "") {
                self.persist_failed(crate::workbench::notifications_glue::failures::Area::Terminals, &e);
            }
            return;
        }
        let lines = settings.terminal_persistent_scrollback;
        let mut active = 0;
        let mut terminals = Vec::new();
        for (ix, t) in self.terminals.iter().enumerate() {
            if let Some(saved) = t.read(cx).saved(lines).map(|saved| self.with_agent(t, saved)) {
                if ix == self.active_terminal {
                    active = terminals.len();
                }
                terminals.push(saved);
            }
        }
        // An agent still on its way back (its CLI listing its sessions) is saved in its place, so it is never lost meanwhile.
        if let Some((slot, saved)) = self.pending_agent_revival() {
            let at = slot.min(terminals.len());
            if at <= active && !terminals.is_empty() {
                active += 1;
            }
            terminals.insert(at, saved);
        }
        let session = self.terminal_session();
        // Kept under what the next start reopens: the workspace file when one is open (Recents and a restart reopen
        // that), else the folder.
        let opened = self.roots.workspace.as_ref().map(|w| w.path.clone()).or_else(|| self.root(cx));
        // Also while the link is down: the window still holds that session, and an older value would be resumed at the next start.
        if let (Some(alias), Some(opened), Some(session)) = (self.folder_alias(), opened, &session)
            && let Err(e) = s.set(&remote_session_key(&alias, &opened), session)
        {
            self.persist_failed(crate::workbench::notifications_glue::failures::Area::Terminals, &e);
        }
        let saved = SavedTerminals { version: 1, active, terminals, session };
        if let Some(json) = saved.to_json()
            && let Err(e) = s.set(&saved_terminals_key(ws), &json)
        {
            self.persist_failed(crate::workbench::notifications_glue::failures::Area::Terminals, &e);
        }
    }

    /// The window's saved terminals, with what an agent saved by 0.14.0 left out filled in (`settle_legacy_agent`).
    fn parse_saved_terminals(&self, text: &str, lines: usize) -> Option<SavedTerminals> {
        let mut saved = SavedTerminals::parse(text, lines)?;
        for t in &mut saved.terminals {
            self.settle_legacy_agent(t);
        }
        Some(saved)
    }

    /// Bring the saved terminals back: the ones still running in the window's session are taken back as they are (in
    /// the panel here; those outside the panel when `restore_moved_terminals` places them), the others start again as
    /// new shells in their folders. Nothing saved is sent to any of them as input.
    pub(super) fn restore_terminals(&mut self, ws: i64, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.global::<Settings>().restore_session || !self.terminals.is_empty() {
            self.persist.parked = None;
            return;
        }
        let text = self.persist.state.as_ref().and_then(|s| s.get(&saved_terminals_key(ws))).filter(|t| !t.is_empty());
        let lines = cx.global::<Settings>().terminal_persistent_scrollback;
        let saved = match text.map(|t| self.parse_saved_terminals(&t, lines)) {
            None => SavedTerminals::default(),
            Some(Some(saved)) => saved,
            Some(None) => {
                self.notify(
                    NoticeSource::Terminal,
                    Notice::Error(crate::i18n::tf("Terminal session could not be restored: {}", &[&crate::i18n::t("the saved state is damaged")]).into()),
                );
                cx.notify();
                SavedTerminals::default()
            }
        };
        let keep_secs = cx.global::<Settings>().terminal_persistent_session_timeout * 60;
        // Every saved token of the window: the panel's and those of terminals outside the panel.
        let moved = self.saved_moved_terminals(ws).map(|m| m.tokens()).unwrap_or_default();
        let tokens: Vec<(Slot, SavedPty)> = saved
            .terminals
            .iter()
            .enumerate()
            .filter_map(|(ix, t)| Some((Slot::Panel(ix), t.token.clone()?)))
            .chain(moved.into_iter().map(|(ix, t)| (Slot::Moved(ix), t)))
            .collect();
        self.persist.restore_asked_at = self.remote.reconnects;
        self.persist.restore_same_session = self.remote.host.is_remote() && saved.session.is_some() && saved.session == self.remote.host.session();
        let taking = if let Some(socket) = self.terminal_daemon_for(cx) {
            // The local daemon: the saved session unless another window of this app already has it.
            self.persist.term_daemon = None;
            let session = saved.session.clone().filter(|s| claim(s));
            let tokens = if session.is_some() { tokens } else { Vec::new() };
            Some(cx.background_executor().spawn(async move {
                let taken = open_session(&socket, session, &tokens, ws);
                if let Some(d) = taken.as_ref().and_then(|t| t.daemon.as_ref()) {
                    d.host.keep_for(keep_secs);
                }
                taken
            }))
        } else if self.remote.host.is_remote() && self.remote.host.session().is_some() {
            // An SSH folder: its connection resumed the saved session if it could; take its terminals back on it.
            let host = self.remote.host.clone();
            let tokens = if self.persist.restore_same_session { tokens } else { Vec::new() };
            Some(cx.background_executor().spawn(async move {
                let Adopted { back, gone, ended } = adopt_all(host.as_ref(), &tokens);
                Some(Taken { daemon: None, back, gone, ended, in_use: false, mismatched: None, resumed: false })
            }))
        } else {
            None
        };
        self.persist.restore_turn += 1;
        let turn = self.persist.restore_turn;
        self.persist.term_restoring = taking.is_some();
        self.persist.panel_restoring = true;
        let host = self.remote.host.clone();
        let cwds: Vec<Option<String>> = saved.terminals.iter().map(|t| t.cwd.clone()).collect();
        // Which saved folders still exist, asked off the UI thread (over SSH each is a round trip).
        let present = cx
            .background_executor()
            .spawn(async move { cwds.iter().map(|c| c.as_ref().is_none_or(|c| host.stat(c).is_ok_and(|m| m.kind == proto::Kind::Dir))).collect::<Vec<_>>() });
        let asked = (self.remote.host.clone(), self.persist.workspace_id);
        cx.spawn_in(window, async move |this, cx| {
            let taken = match taking {
                Some(task) => task.await,
                None => None,
            };
            let present = present.await;
            this.update_in(cx, |this, window, cx| {
                if this.persist.restore_turn != turn {
                    // The window attached again meanwhile: the restore that runs now has the views.
                    return;
                }
                this.persist.term_restoring = false;
                this.persist.panel_restoring = false;
                // Another folder or connection by now: these terminals belonged to the previous one.
                if !Arc::ptr_eq(&asked.0, &this.remote.host) || asked.1 != this.persist.workspace_id || !this.terminals.is_empty() {
                    this.persist.pending_moved = None;
                    if Arc::ptr_eq(&asked.0, &this.remote.host) {
                        this.persist.parked = None;
                    }
                    this.open_wanted_terminal(window, cx);
                    return;
                }
                let (mut back, mut gone, mut ended, mut in_use) = (Vec::new(), Vec::new(), Vec::new(), false);
                if let Some(taken) = taken {
                    if let Some(daemon) = taken.daemon {
                        this.persist.term_daemon = Some(daemon);
                    }
                    if let Some(pid) = taken.mismatched {
                        crate::update_restart::old_daemon::found(pid, cx);
                    }
                    (back, gone, ended, in_use) = (taken.back, taken.gone, taken.ended, taken.in_use);
                }
                let moved_back: Vec<(usize, host::TakenBack)> = back
                    .extract_if(.., |(slot, _)| matches!(slot, Slot::Moved(_)))
                    .filter_map(|(slot, taken)| if let Slot::Moved(ix) = slot { Some((ix, taken)) } else { None })
                    .collect();
                let moved_ended: Vec<(usize, Vec<host::PtyEvent>)> = ended
                    .extract_if(.., |(slot, _)| matches!(slot, Slot::Moved(_)))
                    .filter_map(|(slot, events)| if let Slot::Moved(ix) = slot { Some((ix, events)) } else { None })
                    .collect();
                let reconnected = back.len() + moved_back.len();
                if !saved.terminals.is_empty() {
                    this.revive_terminals(&saved, Adopted { back, gone: gone.clone(), ended }, present, window, cx);
                }
                let moved_back = MovedBack {
                    back: moved_back,
                    gone: gone.iter().filter_map(|s| if let Slot::Moved(ix) = s { Some(*ix) } else { None }).collect(),
                    ended: moved_ended,
                };
                // Terminals outside the panel waited for the session: place them now, or keep what was taken back for
                // when their places are restored.
                match this.persist.pending_moved.take() {
                    Some(moved) => this.place_moved_terminals(moved, moved_back, window, cx),
                    None => this.persist.moved_back = moved_back,
                }
                this.parked_placed(park::Places::Panel);
                if reconnected > 0 {
                    this.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::t("Reconnected to terminal session").into()));
                }
                if in_use {
                    let why = crate::i18n::t("another Codeyard window has them; started new shells");
                    this.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::tf("Terminal session could not be restored: {}", &[&why]).into()));
                }
                this.report_panel_restored(cx);
                this.open_wanted_terminal(window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The panel's terminals are back (an agent still starting again reports this once it has): an update's old daemon may end
    /// once every project has (`update_restart::old_daemon`).
    pub(super) fn report_panel_restored(&self, cx: &mut App) {
        if self.agent_revival_in_flight() {
            return;
        }
        let socket = self.persist.term_daemon.as_ref().map(|d| d.socket.clone());
        let path = self.workspace_key(cx).filter(|(host, _)| host.is_none()).map(|(_, path)| path);
        crate::update_restart::old_daemon::restored(path, crate::update_restart::old_daemon::Part::Panel { daemon: self.terminal_daemon_pid(), socket }, cx);
    }

    /// The terminals outside the panel are back (`report_panel_restored`).
    pub(super) fn report_moved_restored(&mut self, cx: &mut App) {
        self.parked_placed(park::Places::Moved);
        let path = self.workspace_key(cx).filter(|(host, _)| host.is_none()).map(|(_, path)| path);
        crate::update_restart::old_daemon::restored(path, crate::update_restart::old_daemon::Part::Moved, cx);
    }

    /// The terminal asked for while the restore ran: a new one if none came back, else the panel's active one in front.
    pub(super) fn open_wanted_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.persist.terminal_wanted) {
            return;
        }
        if self.terminals.is_empty() {
            self.new_terminal(&NewTerminal, window, cx);
        } else {
            self.chrome.panel_open = true;
            self.chrome.bottom = Bottom::Terminal;
            self.focus_terminal(window, cx);
        }
    }

    /// Put the saved terminals in the panel: the ones taken back, the others as new shells.
    fn revive_terminals(&mut self, saved: &SavedTerminals, adopted: Adopted, present: Vec<bool>, window: &mut Window, cx: &mut Context<Self>) {
        let Adopted { mut back, gone, mut ended } = adopted;
        let panel_open = self.chrome.panel_open;
        let fallback = self.root(cx);
        for (ix, (t, here)) in saved.terminals.iter().zip(present).enumerate() {
            if let Some(at) = back.iter().position(|(slot, _)| *slot == Slot::Panel(ix)) {
                let (_, taken) = back.swap_remove(at);
                let term = self.reattached_terminal(taken, t, window, cx);
                self.terminals.push(term);
                continue;
            }
            if let Some(term) = self.view_without_shell(t, fate_of(&Slot::Panel(ix), &gone, &mut ended), window, cx) {
                self.terminals.push(term);
                continue;
            }
            // A process not proven gone may still run where it could not be reached.
            let resumable = t.token.is_none() || gone.contains(&Slot::Panel(ix));
            self.revive_as_new_shell(t, here && resumable, here, fallback.clone(), window, cx);
        }
        self.active_terminal = saved.active.min(self.terminals.len().saturating_sub(1));
        // Restoring does not open the panel on its own.
        self.chrome.panel_open = panel_open;
        self.persist_terminals(cx);
        cx.notify();
    }

    /// A view for a terminal taken back from the window's session, listened to like any other: the one that showed it before
    /// a reload, else a new one.
    pub(super) fn reattached_terminal(
        &mut self,
        back: host::TakenBack,
        saved: &SavedTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<crate::terminal::TerminalView> {
        let (host, _) = self.terminal_host();
        let term = match self.unpark(saved.token.as_ref(), cx) {
            Some(term) => {
                term.update(cx, |t, cx| t.resume(host, back, cx));
                term
            }
            None => cx.new(|cx| crate::terminal::TerminalView::reattached(host, back, saved, cx)),
        };
        self.adopt_terminal(&term, window, cx);
        // An agent's terminal is the window's agent again, before anything saves the window's terminals without it.
        if let Some(agent) = &saved.agent {
            self.reattach_agent(&term, agent, saved.cwd.as_deref(), window, cx);
        }
        term
    }

    /// `saved` of `term`, with the agent it runs (if it runs this window's agent) in place of its program and arguments:
    /// those hold the account's settings and are never saved.
    pub(super) fn with_agent(&self, term: &Entity<crate::terminal::TerminalView>, saved: SavedTerminal) -> SavedTerminal {
        match self.agent_ref_for(term).and_then(crate::terminal_session::AgentRef::sanitized) {
            Some(agent) => SavedTerminal { shell: None, args: None, agent: Some(agent), ..saved },
            None => saved,
        }
    }

    /// A saved terminal that cannot be taken back: an agent with a known conversation resumes it (`resume_saved_agent`) when
    /// `resumable` (its process is proven gone, and its folder is there); anything else is a new shell in its folder (or the
    /// workspace folder), its saved history shown as output and a line saying what happened. The shell is a plain terminal: it
    /// is never saved as the agent it replaces.
    fn revive_as_new_shell(&mut self, t: &SavedTerminal, resumable: bool, here: bool, fallback: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if resumable && matches!(revive_plan(t), Revive::Resume(_)) && self.resume_saved_agent(t, self.terminals.len(), window, cx) {
            return;
        }
        self.start_shell_for(t, here, fallback, window, cx);
    }

    /// The new shell of [`revive_as_new_shell`](Self::revive_as_new_shell), last in the panel.
    pub(in crate::workbench) fn start_shell_for(
        &mut self,
        t: &SavedTerminal,
        here: bool,
        fallback: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<crate::terminal::TerminalView>> {
        let cwd = if here { t.cwd.clone() } else { fallback };
        let before = self.terminals.len();
        let launch = crate::terminal::Launch { shell: t.shell.clone(), args: t.args.clone(), env: Vec::new(), color: t.color.clone() };
        self.new_terminal_launch(cwd, launch, window, cx);
        // An agent that comes back as a shell (or anything that cannot start at the terminal limit) is not revived: an update's
        // old daemon keeps the only copy (`update_restart::old_daemon`).
        let term = self.terminals.get(before).cloned();
        let lost = t.agent.is_some() || t.legacy == crate::terminal_session::Legacy::Lost;
        if term.is_none() || lost {
            crate::update_restart::old_daemon::not_revived(cx);
        }
        let term = term?;
        let mut shown = String::new();
        if let Some(history) = &t.history {
            shown.push_str(history);
            shown.push('\n');
        }
        // A shell that simply starts again in its own folder needs no notice; only a fallback folder is worth saying.
        if !here {
            let status = crate::i18n::tf(
                "Terminal session could not be restored: {}",
                &[&crate::i18n::tf("the folder {} no longer exists; started a new shell in the workspace folder", &[&t.cwd.clone().unwrap_or_default()])],
            );
            shown.push_str(&format!("\x1b[2m{status}\x1b[0m\n"));
        } else if lost {
            let status = lost_conversation_notice();
            shown.push_str(&format!("\x1b[2m{status}\x1b[0m\n"));
        }
        term.update(cx, |term, cx| {
            term.icon = t.icon.clone().filter(|i| crate::terminal_profiles::ICONS.contains(&i.as_str()));
            if let Some(title) = &t.title {
                term.set_fixed_title(title.clone());
            }
            // Output only: shown in the terminal, never sent to the shell.
            term.append(shown.as_bytes(), cx);
        });
        Some(term)
    }

    /// "Terminal: Clear Saved Terminal History": the saved histories of this folder are removed now (terminals are still
    /// restored; history is saved again at the next save only while `terminal.persistentScrollback` is above 0), and so
    /// are the recent commands and folders.
    pub(super) fn clear_saved_terminal_history(&mut self, cx: &mut Context<Self>) {
        self.clear_recent_terminal_history();
        let (Some(ws), Some(s)) = (self.persist.workspace_id, &self.persist.state) else { return };
        if let Some(mut saved) = s.get(&saved_terminals_key(ws)).and_then(|t| self.parse_saved_terminals(&t, 0)) {
            for t in &mut saved.terminals {
                t.history = None;
            }
            if let Some(json) = saved.to_json()
                && let Err(e) = s.set(&saved_terminals_key(ws), &json)
            {
                self.persist_failed(crate::workbench::notifications_glue::failures::Area::Terminals, &e);
            }
        }
        self.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::t("Saved terminal history cleared").into()));
        cx.notify();
    }

    /// Tell the window's server how long its terminals wait when the connection drops (`terminal.disconnectedSessionTimeout`).
    /// Also without `window.restoreSession`: a dropped connection is not a restart.
    pub(super) fn keep_terminals_through_drops(&self, cx: &App) {
        if self.remote.host.is_remote() && self.remote.host.session().is_some() {
            self.remote.host.keep_through_drop(cx.global::<Settings>().terminal_disconnected_session_timeout * 60);
        }
    }

    /// The app is quitting: this window's terminals stay in their session for `terminal.persistentSessionTimeout`
    /// minutes, for the next start (with 0, they end with the app as when the window is closed); at least an hour when it
    /// quits for an update (`update_restart::UPDATE_KEEP`).
    ///
    /// Returns the connection to an SSH folder's server, if it has one, with the seconds that server still has to be told
    /// (`Host::leave`, which waits).
    fn keep_terminals_for_restart(&mut self, cx: &App) -> Option<(Arc<dyn Host>, u64)> {
        let settings = cx.global::<Settings>();
        let secs = if settings.restore_session { crate::update_restart::terminal_keep_secs(settings.terminal_persistent_session_timeout, cx) } else { 0 };
        let keep = secs > 0;
        if let Some(d) = self.persist.term_daemon.as_mut().filter(|_| keep) {
            d.host.keep_for(secs);
            d.keep = true;
            self.persist.keeping_terminals = true;
        }
        let remote = self.remote.host.is_remote() && self.remote.host.session().is_some();
        if remote && keep {
            self.remote.host.keep_session();
            self.persist.keeping_terminals = true;
        }
        remote.then(|| (self.remote.host.clone(), secs))
    }

    /// Use a terminal daemon on `socket` in this window (tests; the app sets it once for every window).
    #[cfg(all(test, unix))]
    pub(crate) fn use_terminal_daemon_for_test(&mut self, socket: PathBuf) {
        self.persist.term_socket = Some(Sockets { ours: socket, legacy: None });
    }

    /// Look for the terminal daemon on `ours`, else on `legacy`, as the app does (tests).
    #[cfg(all(test, unix))]
    pub(crate) fn use_terminal_daemons_for_test(&mut self, ours: PathBuf, legacy: PathBuf) {
        self.persist.term_socket = Some(Sockets { ours, legacy: Some(legacy) });
    }
}

/// The app is quitting, by itself or for an update: every window's terminals stay for the next start, or end
/// (`keep_terminals_for_restart`), and then every ssh connection is closed. In this order: a server that has not been told
/// takes the closed connection for a dropped one and lets the shells run on for `terminal.disconnectedSessionTimeout`.
pub fn leave_servers(cx: &mut App) {
    tell_servers(cx);
    host::ssh::close_all_masters();
}

/// All servers are told at once, so a dead connection holds the quit for one `Host::leave` at most.
fn tell_servers(cx: &mut App) {
    let windows: Vec<_> = cx.windows().into_iter().filter_map(|w| w.downcast::<Workbench>()).collect();
    // A window that is already gone has left its server.
    let leaving = windows.into_iter().filter_map(|w| w.update(cx, |wb, _, cx| wb.keep_terminals_for_restart(cx)).ok().flatten());
    let leaving: Vec<_> = leaving.collect();
    std::thread::scope(|scope| {
        for (host, secs) in &leaving {
            scope.spawn(|| host.leave(*secs));
        }
    });
}

#[path = "workbench_term_park.rs"]
pub(super) mod park;

#[cfg(all(test, unix))]
#[path = "workbench_term_daemon_tests.rs"]
mod tests;
