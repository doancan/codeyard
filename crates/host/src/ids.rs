//! The numbers this client knows terminals and processes by. The server numbers them per session, from 1 again in a new
//! one, so its number names something else once the session is lost, while a view, a task or a language server may still hold
//! the old one. Therefore none of them gets the server's number: `route` and `bound` translate at the connection, a number is
//! never given twice on one host, and one of a lost session names nothing.

use super::*;

/// The number of the terminal or process that a request is about, by reference as the request is given.
macro_rules! named {
    ($request:expr) => {
        match $request {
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
    };
}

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
}

/// Asked about something whose session is lost.
pub(super) fn lost() -> HostError {
    HostError::Op(proto::Error::NotFound("it ended with the session on the server".into()))
}

impl Shared {
    pub(super) fn translate(&self, response: &mut Response) {
        self.ids.locked().translate(response);
    }

    /// The encoded frame and the connection it is for, of one session: a reconnect to another session comes before both or
    /// after both (`lose_session`). `NotFound` when `req` names something of a lost session.
    pub(super) fn bound(&self, id: u32, req: &Request) -> std::io::Result<(Arc<outbox::Writer>, Vec<u8>)> {
        let ours = named!(req).copied();
        loop {
            let (before, servers) = {
                let ids = self.ids.locked();
                (ids.before, ours.map(|ours| ids.servers(ours).ok_or(std::io::ErrorKind::NotFound)).transpose()?)
            };
            // Without the lock: a big save takes a while, and the reader needs it for everything that arrives.
            let frame = if servers == ours {
                Self::encode(id, req)?
            } else {
                let mut req = req.clone();
                if let (Some(number), Some(servers)) = (named!(&mut req), servers) {
                    *number = servers;
                }
                Self::encode(id, &req)?
            };
            let ids = self.ids.locked();
            if ids.before == before {
                return Ok((self.writer()?, frame));
            }
        }
    }

    /// Our number for terminal `saved` of the session a saved token is from; `None` when that session is lost. One decision:
    /// a session lost in between would lend the number to a terminal of the next one.
    pub(super) fn taken_from_session(&self, saved: u32) -> Option<u32> {
        let mut ids = self.ids.locked();
        (!self.session_lost.load(Ordering::Relaxed)).then(|| ids.ours(saved))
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
        // Lost since: `kill` finds that the number names nothing.
        if let Some(pty) = self.shared.taken_from_session(saved) {
            self.kill(pty);
        }
    }
}

#[cfg(test)]
#[path = "ids_tests.rs"]
mod tests;
