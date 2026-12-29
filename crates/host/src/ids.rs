//! The numbers this client knows terminals and processes by. The server numbers them per session, from 1 again in a new
//! one, so its number names something else once the session is lost, while a view, a task or a language server may still hold
//! the old one. Therefore none of them gets the server's number: `route` and `bound` translate at the connection, a number is
//! never given twice on one host, and one of a lost session names nothing.

use std::borrow::Cow;

use super::*;

#[derive(Default)]
pub(super) struct Ids {
    /// The highest number given out in the sessions before this one.
    before: u32,
    /// The highest number given out so far.
    highest: u32,
}

impl Ids {
    /// Our number for the server's `id` (0 is no terminal on both sides).
    pub(super) fn ours(&mut self, id: u32) -> u32 {
        if id == 0 {
            return 0;
        }
        let ours = self.before.saturating_add(id);
        self.highest = self.highest.max(ours);
        ours
    }

    /// The server's number for `ours`; `None` when its session is lost.
    pub(super) fn servers(&self, ours: u32) -> Option<u32> {
        if ours == 0 { Some(0) } else { ours.checked_sub(self.before).filter(|id| *id > 0) }
    }

    fn translate(&mut self, response: &mut Response) {
        match response {
            Response::PtySpawned { pty: id }
            | Response::PtyOutput { pty: id, .. }
            | Response::PtyExit { pty: id, .. }
            | Response::PtyAttached { pty: id, .. }
            | Response::OpenFile { pty: id, .. }
            | Response::ProcSpawned { proc: id }
            | Response::ProcOutput { proc: id, .. }
            | Response::ProcExit { proc: id, .. } => *id = self.ours(*id),
            Response::PtyList(ids) => ids.iter_mut().for_each(|id| *id = self.ours(*id)),
            _ => {}
        }
    }

    /// `request` as the server is to get it; `None` when it names something of a lost session.
    fn for_server<'a>(&self, request: &'a Request) -> Option<Cow<'a, Request>> {
        let mut request = Cow::Borrowed(request);
        if self.before > 0
            && let Some(id) = named(request.to_mut())
        {
            *id = self.servers(*id)?;
        }
        Some(request)
    }
}

/// The terminal or process that `request` is about.
fn named(request: &mut Request) -> Option<&mut u32> {
    match request {
        Request::PtyInput { pty: id, .. }
        | Request::PtyResize { pty: id, .. }
        | Request::PtyKill { pty: id }
        | Request::PtyStatus { pty: id }
        | Request::PtyToken { pty: id }
        | Request::PtyAttach { pty: id, .. }
        | Request::ProcInput { proc: id, .. }
        | Request::ProcKill { proc: id } => Some(id),
        _ => None,
    }
}

/// Asked about something whose session is lost.
pub(super) fn lost() -> HostError {
    HostError::Op(proto::Error::NotFound("it ended with the session on the server".into()))
}

impl Shared {
    pub(super) fn translate(&self, response: &mut Response) {
        self.ids.locked().translate(response);
    }

    /// The encoded frame and the connection it is for, taken together: a reconnect to another session comes before both or
    /// after both (`lose_session`). `NotFound` when `req` names something of a lost session.
    pub(super) fn bound(&self, id: u32, req: &Request) -> std::io::Result<(Arc<outbox::Writer>, Vec<u8>)> {
        let ids = self.ids.locked();
        let req = ids.for_server(req).ok_or(std::io::ErrorKind::NotFound)?;
        Ok((self.writer()?, Self::encode(id, &req)?))
    }

    /// The server does not have the session any more: its terminals are gone, and so is all that was still to be said of them.
    /// Before the new connection can be written to.
    pub(super) fn lose_session(&self) {
        {
            let mut ids = self.ids.locked();
            ids.before = ids.highest;
            self.session_lost.store(true, Ordering::Relaxed);
        }
        self.arrived.locked().clear();
        self.orphans.locked().clear();
        self.kills.locked().clear();
        for (_, tx) in self.ptys.locked().drain() {
            let _ = tx.send(PtyEvent::Exit(None));
        }
        self.tell_open(OpenEvent::AllEnded);
    }

    /// The terminals still to be ended, by the server's numbers.
    pub(super) fn unheard_kills(&self) -> Vec<u32> {
        let ids = self.ids.locked();
        self.kills.locked().iter().filter_map(|pty| ids.servers(*pty)).collect()
    }
}

impl RemoteHost {
    /// See `Host::pty_kill`: said again after a reconnect if the server did not hear of it.
    pub(super) fn kill(&self, pty: u32) {
        {
            let ids = self.shared.ids.locked();
            if ids.servers(pty).is_none() {
                return;
            }
            self.shared.kills.locked().insert(pty);
        }
        self.notify(Request::PtyKill { pty });
    }

    /// See `Host::pty_kill_saved`.
    pub(super) fn kill_saved(&self, saved: u32) {
        let pty = {
            let mut ids = self.shared.ids.locked();
            if self.shared.session_lost.load(Ordering::Relaxed) {
                return;
            }
            ids.ours(saved)
        };
        // The session lost since: this number names nothing.
        self.kill(pty);
    }
}
