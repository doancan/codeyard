//! The session's connection endpoint (`Link`): writes to the current connection, buffers terminal output, exits and
//! file changes while none is attached, and counts each terminal's output so a client that attaches to it again can
//! tell what it missed.

use std::collections::HashMap;
use std::io::{self, BufWriter, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use proto::{Error, Frame, PTY_RECEIPT, PTY_WINDOW, Response};

/// Maximum output kept per terminal while disconnected (the tail is kept).
const PTY_BACKLOG: usize = 256 * 1024;

/// How long a terminal waits for a receipt. A client that is there gives one for every 64 KB, so none for this long means a
/// connection that went dead unnoticed (a sleeping laptop, a frozen link): its programs must not stand still with it.
const RECEIPT_STALL: Duration = Duration::from_secs(15);

/// The session's connection endpoint. While disconnected (daemon mode, ssh dropped) terminal output, shell exits
/// and file changes are buffered and replayed in order on reconnect. Other responses are dropped (the client's
/// pending requests already got "no connection").
#[derive(Default)]
pub(crate) struct Link {
    inner: Mutex<LinkState>,
    /// Wakes the terminals that wait for receipts: one came, or there is no connection to wait for.
    receipts: Condvar,
}

#[derive(Default)]
struct LinkState {
    writer: Option<BufWriter<Box<dyn Write + Send>>>,
    /// Increments on every connect: so a stale connection's drop can't tear down the new one.
    generation: u64,
    backlog: Vec<(u32, Vec<u8>)>,
    /// Per terminal: bytes it has written so far (its output sequence number) and bytes cut from its backlog since a
    /// client last attached to it (`send_attached`).
    counts: HashMap<u32, (u64, u64)>,
    exits: Vec<(u32, Option<i32>)>,
    changes: Vec<(String, proto::ChangeKind)>,
    /// Per terminal: output written to this connection that no receipt has confirmed. `None` until the connection gives its
    /// first one: a client from before receipts never does.
    unconfirmed: Option<HashMap<u32, usize>>,
    /// The session is ending: no terminal waits any more, and no connection is taken.
    ending: bool,
}

pub(crate) type Out = Arc<Link>;

/// What became of a new connection.
pub(crate) enum Attached {
    /// It is the session's connection now, and this is its number.
    Generation(u64),
    /// The session is ending and takes no connection any more: its writer, unused.
    Ending(Box<dyn Write + Send>),
}

impl Link {
    /// A response (id ≠ 0) or an event (id 0). Events are buffered while disconnected.
    /// Borrowed response frames share the codec used for replay and daemon handshakes.
    pub(crate) fn send(&self, id: u32, body: Response) -> io::Result<()> {
        self.send_locked(&mut self.inner.lock().unwrap_or_else(|e| e.into_inner()), id, body)
    }

    fn send_locked(&self, st: &mut LinkState, id: u32, body: Response) -> io::Result<()> {
        if let Response::PtyOutput { pty, data } = &body {
            st.counts.entry(*pty).or_default().0 += data.len() as u64;
        }
        if let Some(w) = st.writer.as_mut() {
            match proto::write_frame(w, &Frame { id, body: &body }) {
                Ok(()) => {
                    if let (Response::PtyOutput { pty, data }, Some(unconfirmed)) = (&body, st.unconfirmed.as_mut()) {
                        *unconfirmed.entry(*pty).or_default() += data.len();
                    }
                    if let (Response::PtyExit { pty, .. }, Some(unconfirmed)) = (&body, st.unconfirmed.as_mut()) {
                        unconfirmed.remove(pty);
                    }
                    return Ok(());
                }
                // Frame too large (a huge directory listing, an `Exec` with both streams full): the connection is fine, only this response
                // could not be sent. It is reported as an error so the client doesn't wait forever; events (id 0) are dropped.
                Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                    if id != 0 {
                        let note = Response::Error(Error::Other(format!("the answer is too large to send ({e})")));
                        if proto::write_frame(w, &Frame { id, body: &note }).is_err() {
                            self.disconnect(st);
                        }
                    }
                    return Ok(());
                }
                Err(_) => self.disconnect(st), // connection dropped
            }
        }
        match body {
            Response::PtyOutput { pty, data } => {
                match st.backlog.iter_mut().find(|(p, _)| *p == pty) {
                    Some((_, buf)) => buf.extend_from_slice(&data),
                    None => st.backlog.push((pty, data)),
                }
                let mut cut = 0;
                for (_, buf) in st.backlog.iter_mut().filter(|(p, _)| *p == pty) {
                    if buf.len() > PTY_BACKLOG {
                        cut = buf.len() - PTY_BACKLOG;
                        buf.drain(..cut);
                    }
                }
                st.counts.entry(pty).or_default().1 += cut as u64;
            }
            Response::PtyExit { pty, code } => {
                st.counts.remove(&pty);
                st.exits.push((pty, code));
            }
            Response::FsChanged(c) => {
                for ch in c {
                    if !st.changes.contains(&ch) {
                        st.changes.push(ch);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// New connection: handshake response first, then the buffered events. A session that is ending says nothing on it and
    /// gives it back: this is decided under the lock that [`Self::end`] takes, so no client is told it has a session that is over.
    pub(crate) fn attach(&self, writer: Box<dyn Write + Send>, hello: Option<Frame<Response>>) -> io::Result<Attached> {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.ending {
            return Ok(Attached::Ending(writer));
        }
        let mut w = BufWriter::new(writer);
        if let Some(hello) = hello {
            proto::write_frame(&mut w, &Frame { id: hello.id, body: &hello.body })?;
        }
        // Clear only after a successful write: one that breaks midway must not lose buffered events (resent on next connect).
        for (pty, data) in &st.backlog {
            proto::write_frame(&mut w, &Frame { id: 0, body: &Response::PtyOutput { pty: *pty, data: data.clone() } })?;
        }
        for (pty, code) in &st.exits {
            proto::write_frame(&mut w, &Frame { id: 0, body: &Response::PtyExit { pty: *pty, code: *code } })?;
        }
        if !st.changes.is_empty() {
            proto::write_frame(&mut w, &Frame { id: 0, body: &Response::FsChanged(st.changes.clone()) })?;
        }
        st.backlog.clear();
        st.exits.clear();
        st.changes.clear();
        self.disconnect(&mut st); // whatever an older connection had not confirmed no longer counts
        st.writer = Some(w);
        st.generation += 1;
        Ok(Attached::Generation(st.generation))
    }

    /// Mark disconnected, but only if this is still the current connection.
    pub(crate) fn detach(&self, generation: u64) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.generation == generation {
            self.disconnect(&mut st);
        }
    }

    fn disconnect(&self, st: &mut LinkState) {
        st.writer = None;
        st.unconfirmed = None;
        self.receipts.notify_all();
    }

    /// The client on connection `generation` got `PTY_RECEIPT` more bytes of `pty`'s output. A connection's first receipt
    /// turns the waiting on; one from a connection that was taken over counts for nothing.
    pub(crate) fn receipt(&self, generation: u64, pty: u32) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if st.generation != generation {
            return;
        }
        if let Some(bytes) = st.unconfirmed.get_or_insert_default().get_mut(&pty) {
            *bytes = bytes.saturating_sub(PTY_RECEIPT);
        }
        self.receipts.notify_all();
    }

    /// Wait until less than a window of `pty`'s output is on its way to the client. Called by the terminal's own reader,
    /// before it hands over more: its program is held, nothing else is. When no receipt comes for `RECEIPT_STALL`, output
    /// goes on without them until the next one: into the connection's buffers, and once a write stalls into the backlog.
    pub(crate) fn wait_for_receipts(&self, pty: u32) {
        self.wait_for_receipts_within(pty, RECEIPT_STALL);
    }

    fn wait_for_receipts_within(&self, pty: u32, limit: Duration) {
        let full = |st: &mut LinkState| !st.ending && st.unconfirmed.as_ref().and_then(|u| u.get(&pty)).is_some_and(|bytes| *bytes >= PTY_WINDOW);
        let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (mut st, waited) = self.receipts.wait_timeout_while(st, limit, full).unwrap_or_else(|e| e.into_inner());
        if waited.timed_out() {
            st.unconfirmed = None;
            self.receipts.notify_all();
        }
    }

    /// The session is ending: terminals are read to their end without waiting for receipts.
    pub(crate) fn stop_waiting(&self) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).ending = true;
        self.receipts.notify_all();
    }

    /// The client on connection `generation` ends the session (`Bye`). `false` when a newer connection has taken the session
    /// over: it goes on with that one.
    pub(crate) fn end(&self, generation: u64) -> bool {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let current = st.generation == generation;
        st.ending |= current;
        current
    }

    pub(crate) fn generation(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).generation
    }

    pub(crate) fn is_attached(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).writer.is_some()
    }

    /// The answer to a client that attaches to terminal `pty` again: its output sequence number (bytes written so far) and
    /// the bytes cut from its backlog since the last such answer, a gap the client shows. Counted and sent in one step: output
    /// that went between the two would be ahead of the answer without being in its number.
    pub(crate) fn send_attached(&self, id: u32, pty: u32) -> io::Result<()> {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (sequence, cut) = st.counts.entry(pty).or_default();
        let (sequence, dropped) = (*sequence, std::mem::take(cut));
        self.send_locked(&mut st, id, Response::PtyAttached { pty, sequence, dropped })
    }
}

pub(crate) fn send(out: &Out, id: u32, body: Response) -> io::Result<()> {
    out.send(id, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const LIMIT: Duration = Duration::from_millis(200);

    fn attach(link: &Link) -> u64 {
        let Attached::Generation(generation) = link.attach(Box::new(io::sink()), None).unwrap() else { panic!("ending") };
        generation
    }

    fn fill(link: &Link, pty: u32) {
        link.send(0, Response::PtyOutput { pty, data: vec![0; PTY_WINDOW] }).unwrap();
    }

    fn waited(link: &Link, pty: u32) -> bool {
        let started = Instant::now();
        link.wait_for_receipts_within(pty, LIMIT);
        started.elapsed() >= LIMIT
    }

    /// What a connection was sent.
    #[derive(Clone, Default)]
    struct Sent(Arc<Mutex<Vec<u8>>>);

    impl Write for Sent {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A client places the output after the answer by the number in it: the number is exactly what was sent before the answer,
    /// also while the terminal prints.
    #[test]
    fn the_answer_to_an_attach_counts_all_output_sent_before_it() {
        let (link, sent) = (Link::default(), Sent::default());
        link.attach(Box::new(sent.clone()), None).unwrap();
        std::thread::scope(|threads| {
            for _ in 0..4 {
                threads.spawn(|| (0..20_000).for_each(|_| link.send(0, Response::PtyOutput { pty: 1, data: b"x".to_vec() }).unwrap()));
            }
            (1..=5_000).for_each(|id| link.send_attached(id, 1).unwrap());
        });
        let sent = sent.0.lock().unwrap();
        let (mut frames, mut output, mut answers) = (&sent[..], 0, 0);
        while let Some(frame) = proto::read_frame::<Response>(&mut frames).unwrap() {
            match frame.body {
                Response::PtyOutput { data, .. } => output += data.len() as u64,
                Response::PtyAttached { sequence, .. } => {
                    assert_eq!(sequence, output, "answer {}", frame.id);
                    answers += 1;
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!((output, answers), (80_000, 5_000));
    }

    /// The far end of a dead connection gives no receipts, yet nothing says that it is gone: the program goes on.
    #[test]
    fn a_terminal_stops_waiting_when_receipts_stop_and_waits_again_when_they_return() {
        let link = Link::default();
        let connection = attach(&link);
        link.receipt(connection, 0);
        fill(&link, 1);
        assert!(waited(&link, 1), "a full window is waited for");
        fill(&link, 1);
        assert!(!waited(&link, 1), "but not again while no receipt comes");
        link.receipt(connection, 1);
        fill(&link, 1);
        assert!(waited(&link, 1), "a client that is back paces the output again");
    }

    #[test]
    fn only_the_current_connection_ends_the_session_and_then_none_is_taken() {
        let (link, late) = (Link::default(), Sent::default());
        let old = attach(&link);
        let new = attach(&link);
        assert!(!link.end(old), "the session goes on with the connection that took it over");
        assert!(link.end(new));
        assert!(matches!(link.attach(Box::new(late.clone()), None).unwrap(), Attached::Ending(_)));
        assert!(late.0.lock().unwrap().is_empty());
    }

    #[test]
    fn a_receipt_of_a_replaced_connection_does_not_count_for_the_new_one() {
        let link = Link::default();
        let old = attach(&link);
        attach(&link);
        link.receipt(old, 0);
        fill(&link, 1);
        assert!(!waited(&link, 1), "the new client gave no receipt");
    }
}
