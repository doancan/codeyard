//! Daemon sessions that outlive this process: the terminals of a session kept for the next start keep running when
//! the process ends (no `Bye` on drop), and after a restart the saved ones are taken back. Output of terminals this
//! client has not taken back yet (what the daemon buffered while no one was attached, replayed when the session is
//! resumed) is kept per terminal, bounded, until `adopt` hands it over or the terminal is never claimed. Taking a
//! terminal back needs its token (`PtyAttach`); a refused token's buffered output is dropped unread.

use super::*;

/// Buffered output per terminal not taken back yet (the daemon keeps as much), and how many such terminals.
const ORPHAN_BYTES: usize = 256 * 1024;
const ORPHAN_TERMINALS: usize = 16;

/// How long leaving a session waits for the daemon to have read it: a dead connection must not hold the window or the quit.
pub(super) const LEAVE_LIMIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Finding the terminals whose end was sent into a connection that was already dead.
pub(super) enum EndCheck {
    /// Open before the reconnect; the daemon was asked what it still has.
    Listed(Vec<u32>),
    /// Not among those. The daemon takes an ended terminal off its list a moment before it says how it ended, so it was asked
    /// something else: with that answer a late exit is here too.
    Missing(Vec<u32>),
}

/// What arrived of one terminal's output on this host's connections.
#[derive(Default)]
pub(super) struct Arrived {
    pub(super) bytes: u64,
    /// Where the first of them is in all the terminal has written, once the daemon said how much that is.
    from: u64,
}

impl Arrived {
    /// The terminal had written `sequence` bytes when the daemon answered; what it sent before the answer has arrived.
    pub(super) fn note_position(&mut self, sequence: u64) {
        self.from = sequence.saturating_sub(self.bytes);
    }
}

impl Shared {
    /// Count `received` more bytes of `pty`'s output and give the receipts due for them: the agent stops reading a terminal
    /// that is a window ahead of them, so one that prints without end cannot fill the connection the others share.
    pub(super) fn confirm(&self, pty: u32, received: usize) {
        let due = {
            let mut unconfirmed = self.unconfirmed.locked();
            let bytes = unconfirmed.entry(pty).or_default();
            *bytes += received;
            let due = *bytes / proto::PTY_RECEIPT;
            *bytes %= proto::PTY_RECEIPT;
            due
        };
        for _ in 0..due {
            self.give_receipt(pty);
        }
    }

    /// The session was resumed: end again what was to end, and find out which terminals of this client (`ptys`: those opened
    /// from now on are not in question) ended unheard.
    pub(super) fn check_ends(&self) {
        let kills: Vec<u32> = self.kills.locked().iter().copied().collect();
        for pty in kills {
            let _ = self.post(0, &Request::PtyKill { pty });
        }
        let open: Vec<u32> = self.ptys.locked().keys().copied().collect();
        self.ask_for_ends(&Request::PtyList, EndCheck::Listed(open));
    }

    fn ask_for_ends(&self, request: &Request, check: EndCheck) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.waiters.locked().insert(id, Waiter::Ends(check));
        // A connection that is gone again is checked at the next reconnect.
        if self.post(id, request).is_err() {
            self.waiters.locked().remove(&id);
        }
    }

    pub(super) fn settle_ends(&self, check: EndCheck, answer: Response) {
        match (check, answer) {
            (EndCheck::Listed(open), Response::PtyList(running)) => {
                self.kills.locked().retain(|pty| running.contains(pty));
                let missing: Vec<u32> = open.into_iter().filter(|pty| !running.contains(pty)).collect();
                if !missing.is_empty() {
                    self.ask_for_ends(&Request::Ping, EndCheck::Missing(missing));
                }
            }
            (EndCheck::Missing(missing), _) => {
                for pty in missing {
                    if let Some(tx) = self.ptys.locked().remove(&pty) {
                        self.unconfirmed.locked().remove(&pty);
                        self.arrived.locked().remove(&pty);
                        self.ended_unseen.locked().insert(pty);
                        let _ = tx.send(PtyEvent::Exit(None));
                    }
                }
            }
            // An agent that cannot say.
            (EndCheck::Listed(_), _) => {}
        }
    }

    pub(super) fn give_receipt(&self, pty: u32) {
        if let Err(e) = self.post(0, &Request::PtyStatus { pty })
            && e.kind() == std::io::ErrorKind::WouldBlock
        {
            self.stalled();
        }
    }

    /// An event of a terminal nobody listens to (yet).
    pub(super) fn orphan(&self, pty: u32, event: PtyEvent) {
        let mut orphans = self.orphans.locked();
        let size = |e: &PtyEvent| if let PtyEvent::Output(d) = e { d.len() } else { 0 };
        // What nobody will get did not arrive.
        let drop_bytes = |cut: usize| {
            if let Some(arrived) = self.arrived.locked().get_mut(&pty) {
                arrived.bytes = arrived.bytes.saturating_sub(cut as u64);
            }
        };
        if !orphans.contains_key(&pty) && orphans.len() >= ORPHAN_TERMINALS {
            return drop_bytes(size(&event));
        }
        let events = orphans.entry(pty).or_default();
        events.push(event);
        let mut bytes: usize = events.iter().map(size).sum();
        while bytes > ORPHAN_BYTES && events.len() > 1 {
            let cut = size(&events.remove(0));
            bytes -= cut;
            drop_bytes(cut);
        }
    }
}

impl RemoteHost {
    /// Take terminal `pty` of this session back with its token (see `Host::pty_adopt`).
    pub(super) fn adopt(&self, pty: u32, instance: String, secret: String) -> Result<TakenBack> {
        if self.shared.session_lost.load(Ordering::Relaxed) {
            return Err(ids::lost());
        }
        let pty = self.shared.ids.locked().ours(pty);
        let (tx, rx) = mpsc::channel();
        {
            // Registered before asking, so nothing that arrives meanwhile is lost; what came before goes first.
            let mut table = self.shared.ptys.locked();
            // Already someone's: one owner per terminal.
            if table.contains_key(&pty) {
                return Err(HostError::Op(proto::Error::AlreadyExists(format!("terminal {pty}"))));
            }
            for event in self.shared.orphans.locked().remove(&pty).unwrap_or_default() {
                let _ = tx.send(event);
            }
            table.insert(pty, tx);
        }
        match self.pty_attach(pty, instance, secret) {
            Ok((_, dropped)) => {
                let from = self.shared.arrived.locked().get(&pty).map_or(0, |a| a.from);
                Ok(TakenBack { pty: Pty { id: pty, events: rx }, dropped, from })
            }
            Err(e) => {
                self.shared.ptys.locked().remove(&pty);
                // For the next one who asks: another try, or `remains` when the terminal ended. Not in a session that numbers anew.
                if !self.shared.session_lost.load(Ordering::Relaxed) {
                    self.shared.orphans.locked().insert(pty, rx.try_iter().collect());
                }
                Err(e)
            }
        }
    }

    /// See `Host::pty_remains`.
    pub(super) fn remains(&self, pty: u32) -> Option<Vec<PtyEvent>> {
        let arrived = self.shared.orphans.locked().remove(&pty).unwrap_or_default();
        (!self.shared.session_lost.load(Ordering::Relaxed)).then_some(arrived)
    }

    /// See `Host::leave`.
    pub(super) fn leave_session(&self, secs: u64) {
        let deadline = std::time::Instant::now() + LEAVE_LIMIT;
        if self.shared.broken().is_none() {
            let (tx, answered) = mpsc::channel();
            let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
            self.shared.waiters.locked().insert(id, Waiter::Once(tx));
            // The daemon answers in order: once it has answered the second it has read the first.
            if self.shared.post(0, &Request::KeepFor { secs }).is_ok() && self.shared.post(id, &Request::Ping).is_ok() {
                let _ = answered.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()));
            }
            self.shared.waiters.locked().remove(&id);
        }
        self.shared.closing.store(true, Ordering::Relaxed);
        self.shared.reconnect.notify();
    }

    /// End the session now (`Bye`): the daemon closes its terminals at once instead of keeping them for a restart.
    pub fn end_session(&self) {
        self.shared.keep_session.store(false, Ordering::Relaxed);
        self.shared.closing.store(true, Ordering::Relaxed);
        if let Ok(w) = self.shared.writer()
            && let Ok(bytes) = Shared::encode(0, &Request::Bye)
        {
            let _ = w.send_within(bytes, std::time::Duration::from_secs(1));
        }
    }

    /// Hello with `session` on `t`, then read; `true` with it when the daemon still had that session (`resumed`), whose
    /// terminals are then taken back with `pty_adopt`. Never reconnects: a lost connection is final, as another window
    /// or process may have taken the session over. `close` ends the connection when the host is dropped, so the daemon
    /// sees it go at once. The session is kept for the next start unless `end_session` is called.
    pub fn attach_session(t: Transport, close: Box<dyn FnOnce() + Send>, session: &str, label: impl Into<String>) -> Result<(Self, bool)> {
        // A handshake that fails (one that timed out still has a thread reading the socket) ends the connection here: no
        // one else will, and the daemon and that thread would otherwise keep it open for ever.
        let (info, reader, writer, child, stderr) = match handshake(t, Some(session)) {
            Ok(handshaken) => handshaken,
            Err(e) => {
                close();
                return Err(e);
            }
        };
        let shared = Arc::new(Shared { next_id: AtomicU32::new(2), ..Default::default() });
        shared.keep_session.store(true, Ordering::Relaxed);
        *shared.closer.locked() = Some(close);
        *shared.session.locked() = Some(session.to_string());
        shared.set_writer(writer).map_err(|e| HostError::Disconnected(e.to_string()))?;
        *shared.child.locked() = child;
        *shared.stderr.locked() = stderr;
        let reader_shared = shared.clone();
        let session = session.to_string();
        std::thread::Builder::new()
            .name("host-reader".into())
            .spawn(move || reader_loop(reader_shared, reader, None, Some(session)))
            .map_err(|e| HostError::Disconnected(e.to_string()))?;
        let resumed = info.resumed;
        Ok((RemoteHost { shared, info, label: label.into(), remote: false }, resumed))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    fn transport(sock: &std::path::Path) -> (Transport, Box<dyn FnOnce() + Send>) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let stream = loop {
            match UnixStream::connect(sock) {
                Ok(s) => break s,
                Err(e) => assert!(Instant::now() < deadline, "no daemon: {e}"),
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let closer = stream.try_clone().unwrap();
        (Transport::pipes(Box::new(stream.try_clone().unwrap()), Box::new(stream)), Box::new(move || drop(closer.shutdown(std::net::Shutdown::Both))))
    }

    /// A daemon that takes the connection but never answers the handshake: the attempt gives up and the connection is
    /// ended, so neither side keeps it (and a thread blocked reading it) for ever.
    #[test]
    fn a_handshake_that_times_out_ends_the_connection() {
        use std::io::Read as _;
        let dir = std::env::temp_dir().join(format!("codeyard-mute-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("mute.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let (ended_tx, ended) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            // Reads the hello and whatever follows, answering nothing, until the client lets go.
            while stream.read(&mut buf).is_ok_and(|n| n > 0) {}
            let _ = ended_tx.send(());
        });
        let (t, close) = transport(&sock);
        // SAFETY: read by the handshake below; another test's handshake meanwhile only gets a shorter limit.
        unsafe { std::env::set_var("CODEYARD_HANDSHAKE_TIMEOUT_SECS", "1") };
        let result = RemoteHost::attach_session(t, close, "x-mute", "Local");
        // SAFETY: as above.
        unsafe { std::env::remove_var("CODEYARD_HANDSHAKE_TIMEOUT_SECS") };
        assert!(matches!(result, Err(HostError::Disconnected(ref why)) if why.contains("did not answer")), "{:?}", result.err());
        ended.recv_timeout(Duration::from_secs(5)).expect("the connection must be ended when the handshake gives up");
    }

    fn read_until(pty: &Pty, want: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = String::new();
        while !seen.contains(want) {
            assert!(Instant::now() < deadline, "waited for {want:?}, got {seen:?}");
            if let Ok(PtyEvent::Output(d)) = pty.events.recv_timeout(Duration::from_millis(200)) {
                seen.push_str(&String::from_utf8_lossy(&d));
            }
        }
    }

    #[test]
    fn a_dropped_client_leaves_its_terminal_and_a_new_one_takes_it_back_with_buffered_output() {
        let dir = std::env::temp_dir().join(format!("codeyard-host-reattach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sock = dir.join("t.sock");
        let s2 = sock.clone();
        std::thread::spawn(move || agent::daemon::run(&s2));

        let (t, close) = transport(&sock);
        let (first, resumed) = RemoteHost::attach_session(t, close, "host-window", "Local").unwrap();
        assert!(!resumed, "a new session has nothing to take back");
        let spec = PtySpec { cols: 80, rows: 24, shell: Some("/bin/sh".into()), ..Default::default() };
        let pty = first.pty_spawn_ex(spec).unwrap();
        let (instance, secret) = first.pty_token(pty.id).unwrap();
        first.pty_input(pty.id, b"sleep 0.4; echo written-while-away\n".to_vec());
        std::thread::sleep(Duration::from_millis(100));
        drop(first); // no Bye: the session and its shell stay
        std::thread::sleep(Duration::from_millis(800));

        let (t, close) = transport(&sock);
        let (second, resumed) = RemoteHost::attach_session(t, close, "host-window", "Local").unwrap();
        assert!(resumed);
        assert!(second.pty_attach(pty.id, instance.clone(), "0".repeat(32)).is_err(), "a wrong secret is refused");
        let TakenBack { pty: back, dropped, .. } = second.pty_adopt(pty.id, instance, secret).unwrap();
        assert_eq!(dropped, 0, "nothing lost");
        let back = &back;
        read_until(back, "written-while-away");
        second.pty_input(pty.id, b"echo still-here\n".to_vec());
        read_until(back, "still-here");
        assert_eq!(second.pty_list().unwrap(), vec![pty.id]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Far more than a window of output (`proto::PTY_WINDOW`) reaches the client whole, on the first connection and on one
    /// that resumed the session: the receipts keep up.
    #[test]
    fn long_output_arrives_whole_before_and_after_a_resume() {
        let dir = std::env::temp_dir().join(format!("codeyard-host-receipts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sock = dir.join("t.sock");
        let s2 = sock.clone();
        std::thread::spawn(move || agent::daemon::run(&s2));
        let flood = |host: &RemoteHost, pty: &Pty| {
            host.pty_input(pty.id, b"yes 0123456 | head -c 2000000 | tr -d '\\n'; echo end-$((40+2))\n".to_vec());
            let (deadline, mut seen) = (Instant::now() + Duration::from_secs(30), Vec::new());
            while !seen.ends_with(b"end-42\r\n") && !String::from_utf8_lossy(&seen[seen.len().saturating_sub(200)..]).contains("end-42") {
                assert!(Instant::now() < deadline, "stopped after {} bytes", seen.len());
                if let Ok(PtyEvent::Output(d)) = pty.events.recv_timeout(Duration::from_millis(200)) {
                    seen.extend(d);
                }
            }
            assert!(seen.len() >= 2_000_000 * 7 / 8, "{} bytes", seen.len());
        };
        let (t, close) = transport(&sock);
        let (first, _) = RemoteHost::attach_session(t, close, "receipts", "Local").unwrap();
        let pty = first.pty_spawn_ex(PtySpec { cols: 80, rows: 24, shell: Some("/bin/sh".into()), ..Default::default() }).unwrap();
        let (instance, secret) = first.pty_token(pty.id).unwrap();
        flood(&first, &pty);
        drop(first);
        let (t, close) = transport(&sock);
        let (second, resumed) = RemoteHost::attach_session(t, close, "receipts", "Local").unwrap();
        assert!(resumed);
        let TakenBack { pty: back, .. } = second.pty_adopt(pty.id, instance, secret).unwrap();
        flood(&second, &back);
        second.end_session();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A terminal not named when the session is resumed (one shown elsewhere in the window) is taken back later with
    /// `pty_adopt`: what the daemon replayed for it meanwhile is kept for it, and a wrong token gets nothing.
    #[test]
    fn a_terminal_adopted_after_the_resume_still_gets_its_buffered_output() {
        let dir = std::env::temp_dir().join(format!("codeyard-host-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sock = dir.join("t.sock");
        let s2 = sock.clone();
        std::thread::spawn(move || agent::daemon::run(&s2));

        let (t, close) = transport(&sock);
        let (first, _) = RemoteHost::attach_session(t, close, "adopt-window", "Local").unwrap();
        let spec = PtySpec { cols: 80, rows: 24, shell: Some("/bin/sh".into()), ..Default::default() };
        let pty = first.pty_spawn_ex(spec).unwrap();
        let (instance, secret) = first.pty_token(pty.id).unwrap();
        first.pty_input(pty.id, b"sleep 0.3; echo replayed-for-later\n".to_vec());
        std::thread::sleep(Duration::from_millis(100));
        drop(first);
        std::thread::sleep(Duration::from_millis(700));

        let (t, close) = transport(&sock);
        let (second, resumed) = RemoteHost::attach_session(t, close, "adopt-window", "Local").unwrap();
        assert!(resumed);
        assert_eq!(second.session().as_deref(), Some("adopt-window"));
        std::thread::sleep(Duration::from_millis(300)); // the replay arrives before anyone adopts the terminal
        let TakenBack { pty: back, dropped, .. } = second.pty_adopt(pty.id, instance.clone(), secret).unwrap();
        assert_eq!(dropped, 0);
        read_until(&back, "replayed-for-later");
        second.pty_input(pty.id, b"echo adopted\n".to_vec());
        read_until(&back, "adopted");
        assert!(second.pty_adopt(pty.id, instance, "f".repeat(32)).is_err(), "taken already");
        second.pty_input(pty.id, b"echo still-mine\n".to_vec());
        read_until(&back, "still-mine");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
