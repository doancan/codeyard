//! `codeyard FILE` in a terminal of a server (`agent`'s `remote_command.rs`): the server asks this client to open the file.
//!
//! Only the connections `ssh::connect_session` makes take such requests. Their agent was put there by this version of the
//! app; any other one may be older, and a frame it does not know would end its connection.

use proto::{FileToOpen, OpenState};

use super::*;

/// What the server says about the files its commands want opened.
#[derive(Debug, Clone, PartialEq)]
pub enum OpenEvent {
    /// Open `file`, asked for in terminal `pty`, and say what became of it with [`Host::answer_open`]. Comes again under the
    /// same number `open` after a reconnect.
    Asked { open: u64, pty: u32, file: FileToOpen },
    /// Nobody waits for `open` any more.
    Ended { open: u64 },
    /// The session on the server is lost, and every request with it.
    AllEnded,
}

/// How far a connection takes requests.
#[derive(Default)]
pub(super) enum Taking {
    /// The agent may not know them.
    #[default]
    Never,
    /// Nobody has asked for them ([`Host::open_requests`]).
    Offered,
    To(mpsc::Sender<OpenEvent>),
}

impl Shared {
    pub(super) fn tell_open(&self, event: OpenEvent) {
        if let Taking::To(tx) = &*self.opens.locked() {
            let _ = tx.send(event);
        }
    }

    /// A new connection to the agent: it asks again for what is not over once it hears that this client takes requests.
    pub(super) fn take_opens_again(&self) {
        if matches!(*self.opens.locked(), Taking::To(_)) {
            let _ = self.post(0, &Request::AcceptOpens);
        }
    }
}

impl RemoteHost {
    /// The agent at the other end is this version's.
    pub(crate) fn offering_opens(self) -> Self {
        *self.shared.opens.locked() = Taking::Offered;
        self
    }

    pub(super) fn take_opens(&self) -> Option<mpsc::Receiver<OpenEvent>> {
        let (tx, rx) = mpsc::channel();
        {
            let mut opens = self.shared.opens.locked();
            if matches!(*opens, Taking::Never) {
                return None;
            }
            *opens = Taking::To(tx);
        }
        self.notify(Request::AcceptOpens);
        Some(rx)
    }

    pub(super) fn say_opened(&self, open: u64, state: OpenState) {
        if !matches!(*self.shared.opens.locked(), Taking::Never) {
            self.notify(Request::OpenAnswer { open, state });
        }
    }
}
