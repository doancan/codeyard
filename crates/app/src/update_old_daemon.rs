//! The terminal daemon of the version before an update, ended once its terminals have come back elsewhere.
//!
//! A version that speaks another daemon protocol cannot take the old daemon's terminals back: it runs its own daemon (on its
//! versioned socket) and revives them there, agents on their conversations. The old daemon's agents would then run twice, so
//! once every local project of the update's handover has restored its terminals, the old daemon (its pid from the handover,
//! or the process behind the unversioned socket that refused our protocol) is sent SIGTERM, which ends its sessions.
//!
//! It is ended only when that is sure to be right; otherwise it is left to end on its own when its sessions expire:
//! - a project of the handover never restored its terminals (it did not open, restore is off): its terminals may be the
//!   only copy of what runs there;
//! - an agent could not be started again on its conversation (it became a plain shell): the old one is the only copy;
//! - a window runs its terminals without a daemon, or on the old daemon itself (the same protocol: it took them back);
//! - the pid is this process, or no socket of the terminal daemons answers from it (it has ended and the pid may be
//!   another program's now);
//! - it answers there with our own protocol: then it is a daemon this version could have used, not the old one.
//!
//! Plain shells revived as new shells end with it, with whatever ran in their foreground: that daemon could not be
//! reached by this version anyway.

use std::path::PathBuf;

use gpui::App;

/// What is known about the old daemon while the handover's projects come back.
struct OldDaemon {
    pid: Option<u32>,
    /// The local projects of the handover (folder or workspace file) not fully restored yet: the panel's terminals and
    /// those outside the panel.
    waiting: Vec<Waiting>,
    /// A saved terminal did not come back as it was somewhere (`not_revived`).
    lost: bool,
    /// The daemon each restored window's terminals run on (`None`: no daemon).
    ours: Vec<Option<u32>>,
    /// The folders of the sockets those windows used: the old daemon's socket is looked for there.
    dirs: Vec<PathBuf>,
}

impl gpui::Global for OldDaemon {}

struct Waiting {
    path: String,
    panel: bool,
    moved: bool,
}

/// Which part of a window's restore is over.
pub enum Part {
    /// The panel's terminals (agents among them started again), and the daemon they run on and its socket.
    Panel { daemon: Option<u32>, socket: Option<PathBuf> },
    /// The terminals outside the panel.
    Moved,
}

/// An update's handover is being restored: `pid` (the old version's daemon, if it said) is ended once each of `paths` (its
/// local projects) has restored its terminals.
pub fn arm(pid: Option<u32>, paths: Vec<String>, cx: &mut App) {
    let waiting = paths.into_iter().map(|path| Waiting { path, panel: false, moved: false }).collect();
    cx.set_global(OldDaemon { pid: pid.filter(|p| *p > 1), waiting, lost: false, ours: Vec::new(), dirs: Vec::new() });
}

/// The daemon on the unversioned socket refused our protocol: it is the old one (when the handover named none).
pub fn found(pid: u32, cx: &mut App) {
    if cx.try_global::<OldDaemon>().is_some_and(|o| o.pid.is_none() && !o.waiting.is_empty()) {
        cx.global_mut::<OldDaemon>().pid = Some(pid);
    }
}

/// A saved terminal could not be revived as it was (an agent became a plain shell, or nothing could start at the terminal
/// limit): the old daemon is left alone.
pub fn not_revived(cx: &mut App) {
    if cx.has_global::<OldDaemon>() {
        cx.global_mut::<OldDaemon>().lost = true;
    }
}

/// `part` of the restore of the window of `path` (its folder or workspace file) is over.
pub fn restored(path: Option<String>, part: Part, cx: &mut App) {
    let Some(path) = path else { return };
    if !cx.has_global::<OldDaemon>() {
        return;
    }
    let old = cx.global_mut::<OldDaemon>();
    let Some(at) = old.waiting.iter().position(|w| w.path == path) else { return };
    match part {
        Part::Panel { daemon, socket } if !old.waiting[at].panel => {
            old.waiting[at].panel = true;
            old.ours.push(daemon);
            old.dirs.extend(socket.and_then(|s| s.parent().map(PathBuf::from)));
        }
        Part::Panel { .. } => {}
        Part::Moved => old.waiting[at].moved = true,
    }
    old.waiting.retain(|w| !(w.panel && w.moved));
    if !old.waiting.is_empty() {
        return;
    }
    let old = cx.remove_global::<OldDaemon>();
    if let Some(pid) = verdict(old.pid, old.lost, &old.ours, std::process::id()) {
        let dirs = old.dirs;
        cx.background_executor().spawn(async move { end(pid, &dirs) }).detach();
    }
}

/// The pid to end, when every project has come back: none while an agent became a plain shell, a window runs without a
/// daemon or on the old one, or the old one is this process.
fn verdict(pid: Option<u32>, lost: bool, ours: &[Option<u32>], me: u32) -> Option<u32> {
    let pid = pid.filter(|p| *p > 1 && *p != me)?;
    let reached = ours.iter().all(|d| d.is_some_and(|d| d != pid));
    (!lost && reached).then_some(pid)
}

/// SIGTERM to `pid` if it answers on a terminal daemon's socket in `dirs` (so it is still that daemon) and refuses our
/// protocol there. A daemon this version can talk to is never ended: its terminals were not revived elsewhere.
#[cfg(unix)]
fn end(pid: u32, dirs: &[PathBuf]) {
    let sockets = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('d') && n.ends_with(".sock")));
    for socket in sockets {
        let Some(stream) = agent::daemon::connect(&socket).ok().filter(|s| agent::daemon::peer_pid(s) == Some(pid)) else { continue };
        if !refuses_our_protocol(&stream) {
            crate::diagnostics::log::warn("terminal", format_args!("the old terminal daemon ({pid}) speaks this protocol; left alone"));
            return;
        }
        let Ok(raw) = libc::pid_t::try_from(pid) else { return };
        // SAFETY: kill takes plain integers; `raw` answers on a terminal daemon socket (the connection is still held, so it
        // has not been replaced meanwhile) and refused our protocol there.
        unsafe { libc::kill(raw, libc::SIGTERM) };
        drop(stream);
        return;
    }
    crate::diagnostics::log::warn("terminal", format_args!("the old terminal daemon ({pid}) has no socket any more; left alone"));
}

/// Whether the daemon on `stream` answers our hello with a version mismatch (anything else, or no answer within two
/// seconds: it does not).
#[cfg(unix)]
fn refuses_our_protocol(stream: &std::os::unix::net::UnixStream) -> bool {
    let Ok(mut w) = stream.try_clone() else { return false };
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let hello = proto::Request::Hello { client_version: proto::VERSION, session: None };
    if proto::write_frame(&mut w, &proto::Frame { id: 1, body: hello }).is_err() {
        return false;
    }
    let mut r = std::io::BufReader::new(stream);
    matches!(proto::read_frame::<proto::Response>(&mut r), Ok(Some(proto::Frame { body: proto::Response::Error(proto::Error::VersionMismatch { .. }), .. })))
}

/// No old daemon is ended on other systems: their daemon's pipe name is not versioned.
#[cfg(not(unix))]
fn end(_: u32, _: &[PathBuf]) {}

/// The old daemon's pid as known now (tests).
#[cfg(test)]
pub fn pid_for_test(cx: &App) -> Option<u32> {
    cx.try_global::<OldDaemon>().and_then(|o| o.pid)
}

#[cfg(test)]
mod tests {
    use super::verdict;

    #[test]
    fn the_old_daemon_is_ended_only_when_nothing_of_it_is_left_without_a_copy() {
        let ours = [Some(20), Some(20)];
        assert_eq!(verdict(Some(10), false, &ours, 1000), Some(10), "every project revived on another daemon");
        assert_eq!(verdict(None, false, &ours, 1000), None, "no old daemon known");
        assert_eq!(verdict(Some(10), true, &ours, 1000), None, "an agent became a plain shell: the old one is its only copy");
        assert_eq!(verdict(Some(10), false, &[Some(20), None], 1000), None, "a window runs without a daemon");
        assert_eq!(verdict(Some(20), false, &ours, 1000), None, "the same daemon took the terminals back (same protocol)");
        assert_eq!(verdict(Some(1000), false, &ours, 1000), None, "never this process");
        assert_eq!(verdict(Some(1), false, &ours, 1000), None, "never init");
    }
}
