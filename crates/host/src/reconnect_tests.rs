//! Reconnecting against a real agent daemon on a Unix socket: replaced connections, how long it is tried, what ends it.

use std::os::unix::net::UnixStream;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use super::*;

/// A daemon on a socket of its own, and the connections made to it.
pub(super) struct Daemon {
    dir: std::path::PathBuf,
    pub(super) sock: std::path::PathBuf,
    sessions: Arc<agent::daemon::Registry>,
}

impl Daemon {
    pub(super) fn start(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cy-reconnect-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sock = dir.join("d.sock");
        let sessions = Arc::new(agent::daemon::Registry::default());
        let (at, registry) = (sock.clone(), sessions.clone());
        std::thread::spawn(move || agent::daemon::run_with(&at, registry));
        let deadline = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(&sock).is_err() {
            assert!(Instant::now() < deadline, "the daemon listens");
            std::thread::sleep(Duration::from_millis(20));
        }
        Daemon { dir, sock, sessions }
    }

    /// Connects to the daemon as an ssh bridge does; counts the attempts in `made`.
    fn connector(&self, made: &Arc<AtomicUsize>) -> Connector {
        let (sock, made) = (self.sock.clone(), made.clone());
        Arc::new(move || {
            made.fetch_add(1, Ordering::SeqCst);
            let stream = UnixStream::connect(&sock).map_err(|e| HostError::Disconnected(e.to_string()))?;
            Ok(Transport::pipes(Box::new(stream.try_clone().unwrap()), Box::new(stream)))
        })
    }
}

/// Long enough for the daemon to see the connection end.
const AWAY: Duration = Duration::from_millis(300);

/// A network that can go away: connections are cut, and attempts wait until it is back.
#[derive(Default)]
pub(super) struct Network {
    down: AtomicBool,
    /// Connections stay open and carry nothing, as when the network is gone and nobody has noticed yet.
    dead: Arc<AtomicBool>,
    open: Mutex<Vec<UnixStream>>,
}

/// One direction of a connection over a network that can be `dead`.
struct Carried {
    stream: UnixStream,
    dead: Arc<AtomicBool>,
}

impl Read for Carried {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = self.stream.read(buf)?;
            if n == 0 || !self.dead.load(Ordering::SeqCst) {
                return Ok(n);
            }
        }
    }
}

impl Write for Carried {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.dead.load(Ordering::SeqCst) { Ok(buf.len()) } else { self.stream.write(buf) }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

impl Network {
    pub(super) fn connector(self: &Arc<Self>, sock: &std::path::Path) -> Connector {
        let (network, sock) = (self.clone(), sock.to_path_buf());
        Arc::new(move || {
            while network.down.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let stream = UnixStream::connect(&sock).map_err(|e| HostError::Disconnected(e.to_string()))?;
            network.open.locked().push(stream.try_clone().unwrap());
            let carried = |stream| Box::new(Carried { stream, dead: network.dead.clone() });
            Ok(Transport::pipes(carried(stream.try_clone().unwrap()), carried(stream)))
        })
    }

    /// Ends every open connection; one that is over already does not mind.
    fn cut(&self) {
        for stream in self.open.locked().drain(..) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Away, and known to be, while `meanwhile` runs.
    pub(super) fn drop_while(&self, host: &RemoteHost, meanwhile: impl FnOnce()) {
        self.down.store(true, Ordering::SeqCst);
        self.cut();
        wait_for("the drop", || host.shared.broken().is_some());
        meanwhile();
        std::thread::sleep(AWAY);
        self.down.store(false, Ordering::SeqCst);
    }

    /// Dead while `meanwhile` runs, then noticed: the connection ends and is made again.
    fn dead_during(&self, status: &mpsc::Receiver<ConnStatus>, meanwhile: impl FnOnce()) {
        self.dead.store(true, Ordering::SeqCst);
        meanwhile();
        self.down.store(true, Ordering::SeqCst);
        self.cut();
        std::thread::sleep(AWAY);
        self.dead.store(false, Ordering::SeqCst);
        self.down.store(false, Ordering::SeqCst);
        wait_for("the session again", || matches!(status.try_recv(), Ok(ConnStatus::Connected { resumed: true })));
    }

    /// Away for `gone`; whether the session was still there afterwards.
    fn drop_for(&self, gone: Duration, host: &RemoteHost, status: &mpsc::Receiver<ConnStatus>) -> bool {
        // Answered: the server has read everything before it.
        host.stat("/").unwrap();
        self.down.store(true, Ordering::SeqCst);
        self.cut();
        std::thread::sleep(gone);
        self.down.store(false, Ordering::SeqCst);
        loop {
            match status.recv_timeout(Duration::from_secs(20)).expect("a connection") {
                ConnStatus::Connected { resumed } => return resumed,
                ConnStatus::Reconnecting { .. } => {}
                ConnStatus::Lost(why) => panic!("gave up: {why}"),
            }
        }
    }
}

/// How long a session waits for a dropped connection is the client's to say, also for the session the server opens anew after
/// it ended the first one, and again when it changes. (What a longer time than the daemon's own does: agent/tests/reattach.rs.)
#[test]
fn a_session_waits_for_a_dropped_connection_as_long_as_the_client_said() {
    let daemon = Daemon::start("keep");
    let network = Arc::new(Network::default());
    let host = RemoteHost::connect(network.connector(&daemon.sock), "w".into(), "ssh://fixture").unwrap();
    let status = host.status_events();
    host.keep_through_drop(0);
    assert!(!network.drop_for(AWAY, &host, &status), "the session ended with its connection");
    assert!(!network.drop_for(AWAY, &host, &status), "and so did the next one, on a connection made by itself");
    host.keep_through_drop(600);
    assert!(network.drop_for(AWAY, &host, &status), "a longer time counts from then on");
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub(super) fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Reload Window over a live connection: the daemon ends the replaced connection at once, and its host (something may still
/// hold it) must not connect again and take the session back from the new one, which would take it back in turn, for ever.
#[test]
fn a_replaced_connection_does_not_take_its_session_back() {
    let daemon = Daemon::start("replaced");
    let (old_made, new_made) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let old = RemoteHost::connect(daemon.connector(&old_made), "w".into(), "ssh://fixture").unwrap();
    let hold = old.hold_reconnect();
    let new = RemoteHost::connect(daemon.connector(&new_made), "w".into(), "ssh://fixture").unwrap();
    assert!(new.info().resumed);
    old.retire();
    drop(hold);
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!((old_made.load(Ordering::SeqCst), new_made.load(Ordering::SeqCst)), (1, 1), "neither connected again");
    assert!(new.stat("/").is_ok(), "the new connection serves the session");
    wait_for("the replaced one is over", || old.shared.broken().is_some());
}

/// The newer connection could not be made: the held host goes on, and takes its session back if it lost it meanwhile.
#[test]
fn a_held_connection_goes_on_when_the_newer_one_fails() {
    let daemon = Daemon::start("held");
    let (old_made, new_made) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let old = RemoteHost::connect(daemon.connector(&old_made), "w".into(), "ssh://fixture").unwrap();
    let hold = old.hold_reconnect();
    assert!(old.stat("/").is_ok(), "a live connection stays while the newer one is made");
    let new = RemoteHost::connect(daemon.connector(&new_made), "w".into(), "ssh://fixture").unwrap();
    // It got the session, then the window could not take it (unsaved files): it leaves the session alone.
    new.keep_session();
    drop(new);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(old_made.load(Ordering::SeqCst), 1, "held");
    let status = old.status_events();
    drop(hold);
    wait_for("the old one is back in its session", || matches!(status.try_recv(), Ok(ConnStatus::Connected { resumed: true })));
    assert!(old.stat("/").is_ok());
}

/// What the server sent before the newer connection came still reaches the terminals of the replaced one, then their events end.
#[test]
fn a_retired_connection_hands_over_all_it_received() {
    let daemon = Daemon::start("handover");
    let made = Arc::new(AtomicUsize::new(0));
    let old = RemoteHost::connect(daemon.connector(&made), "w".into(), "ssh://fixture").unwrap();
    let pty = old.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap();
    let (instance, secret) = old.pty_token(pty.id).unwrap();
    old.pty_input(pty.id, b"i=0; while [ $i -lt 20000 ]; do i=$((i+1)); echo n-$i; done; echo all-$((1+1))\n".to_vec());
    // Answered: the shell has its line. Typing that is still on its way when a newer connection comes is dropped with the old one.
    old.stat("/").unwrap();
    let hold = old.hold_reconnect();
    let new = RemoteHost::connect(daemon.connector(&made), "w".into(), "ssh://fixture").unwrap();
    old.retire();
    drop(hold);
    let TakenBack { pty: back, from, .. } = new.pty_adopt(pty.id, instance, secret).unwrap();
    let mut text = Vec::new();
    loop {
        match pty.events.recv_timeout(Duration::from_secs(10)).expect("the old events end") {
            PtyEvent::Output(data) => text.extend(data),
            PtyEvent::Exit(code) => break assert_eq!(code, None),
        }
    }
    assert_eq!(from, text.len() as u64, "the new events start where the old ones ended");
    while !String::from_utf8_lossy(&text).contains("all-2") {
        if let PtyEvent::Output(data) = back.events.recv_timeout(Duration::from_secs(10)).expect("the new events go on") {
            text.extend(data);
        }
    }
    let text = String::from_utf8_lossy(&text).replace('\r', "");
    // The prompt may come after the echo of the typed line, right before the first number.
    let numbers: Vec<usize> = text.lines().filter_map(|l| l.rsplit_once("n-")?.1.parse().ok()).collect();
    assert_eq!(numbers, (1..=20000).collect::<Vec<_>>(), "nothing lost, repeated or out of order at the seam");
    new.end_session();
}

/// A connection to a real daemon that drops at once; every attempt after it fails with `why`. How often it was tried until it
/// was given up, and what the user is told.
fn attempts_until_given_up(name: &str, why: &str, window: u64) -> (usize, String) {
    use_skipping_clock();
    let daemon = Daemon::start(name);
    let network = Arc::new(Network::default());
    let made = Arc::new(AtomicUsize::new(0));
    let (connect, count, why) = (network.connector(&daemon.sock), made.clone(), why.to_string());
    let connector: Connector = Arc::new(move || match count.fetch_add(1, Ordering::SeqCst) {
        0 => connect(),
        _ => Err(HostError::Disconnected(why.clone())),
    });
    let host = RemoteHost::connect(connector, "w".into(), "ssh://fixture").unwrap();
    let status = host.status_events();
    host.keep_through_drop(window);
    host.stat("/").unwrap();
    network.open.locked()[0].shutdown(std::net::Shutdown::Both).unwrap();
    loop {
        if let ConnStatus::Lost(told) = status.recv_timeout(Duration::from_secs(30)).expect("an end") {
            return (made.load(Ordering::SeqCst) - 1, told);
        }
    }
}

/// The network may be away for as long as the server keeps the terminals: it is tried all that time, not for five minutes.
#[test]
fn a_dropped_connection_is_tried_as_long_as_the_server_waits() {
    let (attempts, _) = attempts_until_given_up("patient", "connect to host db port 22: Network is unreachable", 3 * 3600);
    // Five minutes are 22 attempts, three hours about 720; tests that run beside this one move the same clock forward.
    assert!(attempts > 100, "{attempts} attempts");
}

/// Nothing changes by trying again when the login is refused or the host key changed: no password question every few seconds.
#[test]
fn a_failure_only_the_user_can_fix_ends_reconnecting_at_once() {
    for (name, why) in [("refused", "ayse@db: Permission denied (password)."), ("changed", "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @")] {
        let (attempts, told) = attempts_until_given_up(name, why, 3 * 3600);
        assert_eq!(attempts, 1, "{why}");
        assert!(told.contains(why), "{told}");
    }
}

/// A shell that ended while nobody was connected: its last output and its code are there for the connection that asks for it.
#[test]
fn the_end_of_a_shell_nobody_saw_is_handed_over() {
    let daemon = Daemon::start("ended");
    let network = Arc::new(Network::default());
    let old = RemoteHost::connect(network.connector(&daemon.sock), "w".into(), "ssh://fixture").unwrap();
    let pty = old.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap();
    let (instance, secret) = old.pty_token(pty.id).unwrap();
    let release = daemon.dir.join("release");
    old.pty_input(pty.id, format!("while [ ! -e {} ]; do sleep 0.05; done; echo last-$((40+2)); exit 5\n", release.display()).into_bytes());
    old.stat("/").unwrap();
    old.keep_session();
    drop(old);
    network.cut();
    std::thread::sleep(AWAY);
    std::fs::write(&release, "").unwrap();
    // A moment for the shell to end: nothing tells anyone.
    std::thread::sleep(Duration::from_secs(1));
    let new = RemoteHost::connect(network.connector(&daemon.sock), "w".into(), "ssh://fixture").unwrap();
    assert!(matches!(new.pty_adopt(pty.id, instance, secret), Err(HostError::Op(proto::Error::NotFound(_)))));
    let events = new.pty_remains(pty.id).expect("the session is there");
    let text: Vec<u8> = events.iter().filter_map(|e| if let PtyEvent::Output(d) = e { Some(d.clone()) } else { None }).flatten().collect();
    assert!(String::from_utf8_lossy(&text).contains("last-42"));
    assert!(matches!(events.last(), Some(PtyEvent::Exit(Some(5)))));
    // Another session knows nothing of it.
    let elsewhere = RemoteHost::connect(network.connector(&daemon.sock), "fresh".into(), "ssh://fixture").unwrap();
    assert!(elsewhere.pty_remains(pty.id).is_none());
}

/// Quitting: once `leave` returns the daemon has read how long the session waits, so the connection may be ended at once.
#[test]
fn leaving_waits_until_the_daemon_knows_and_never_long() {
    let daemon = Daemon::start("leave");
    let network = Arc::new(Network::default());
    let resumed = |secs| {
        let host = RemoteHost::connect(network.connector(&daemon.sock), "w".into(), "ssh://fixture").unwrap();
        host.keep_through_drop(600);
        host.leave(secs);
        host.keep_session();
        network.cut();
        // That one that is not kept goes at once, not with the reaper's next round, is tested in the agent.
        wait_for("the daemon sees the connection end", || if secs == 0 { daemon.sessions.is_empty() } else { !daemon.sessions.any_attached() });
        let again = RemoteHost::connect(network.connector(&daemon.sock), "w".into(), "ssh://fixture").unwrap();
        let resumed = again.info().resumed;
        again.end_session();
        resumed
    };
    assert!(!resumed(0), "ended with the connection");
    assert!(resumed(60), "kept");
    // A server that answers nothing.
    let (ours, mut theirs) = UnixStream::pair().unwrap();
    std::thread::spawn(move || {
        let mut frames = BufReader::new(theirs.try_clone().unwrap());
        let _ = proto::read_frame::<Request>(&mut frames);
        let info = HostInfo { version: proto::VERSION, os: "linux".into(), arch: "x86_64".into(), home: "/".into(), hostname: "h".into(), resumed: true };
        proto::write_frame(&mut theirs, &Frame { id: 1, body: Response::Hello(info) }).unwrap();
        while let Ok(Some(_)) = proto::read_frame::<Request>(&mut frames) {}
    });
    let transport = Mutex::new(Some(Transport::pipes(Box::new(ours.try_clone().unwrap()), Box::new(ours))));
    let connector: Connector = Arc::new(move || transport.locked().take().ok_or_else(|| HostError::Disconnected("once".into())));
    let mute = RemoteHost::connect(connector, "w".into(), "ssh://fixture").unwrap();
    let started = Instant::now();
    mute.leave(0);
    assert!(started.elapsed() < terminals::LEAVE_LIMIT * 2);
}

/// The end of `pty`'s events within ten seconds, and the text before it. Without one the failure names the caller's line and
/// tells what was known by then: which side lost the end.
#[track_caller]
fn end_of(host: &RemoteHost, pty: &Pty) -> (String, Option<i32>) {
    let mut text = Vec::new();
    loop {
        match pty.events.recv_timeout(Duration::from_secs(10)) {
            Ok(PtyEvent::Output(data)) => text.extend(data),
            Ok(PtyEvent::Exit(code)) => return (String::from_utf8_lossy(&text).into_owned(), code),
            Err(e) => {
                let (shared, text) = (&host.shared, String::from_utf8_lossy(&text));
                let (broken, listening) = (shared.broken(), shared.ptys.locked().contains_key(&pty.id));
                let asked = shared.waiters.locked().values().filter(|w| matches!(w, Waiter::Ends(_))).count();
                // Asked last: it waits for an answer.
                let running = host.pty_list();
                panic!(
                    "no end of terminal {} ({e:?}); text so far: {text:?}; connection broken: {broken:?}; its events are still expected: {listening}; questions about ends without an answer: {asked}; the server runs: {running:?}",
                    pty.id
                );
            }
        }
    }
}

/// The network is gone, nobody has noticed, and a shell ends: what the server said of it went nowhere. The reconnect finds out.
/// One that ends once the server knows has its output and code, and the others go on.
#[test]
fn a_shell_that_ended_into_a_dead_connection_is_found_out() {
    let daemon = Daemon::start("unheard");
    let network = Arc::new(Network::default());
    let host = RemoteHost::connect(network.connector(&daemon.sock), "w".into(), "ssh://fixture").unwrap();
    let status = host.status_events();
    host.keep_through_drop(600);
    let waiting = |name: &str, last: &str| {
        let (pty, release) = (host.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap(), daemon.dir.join(name));
        host.pty_input(pty.id, format!("while [ ! -e {} ]; do sleep 0.05; done; {last}\n", release.display()).into_bytes());
        (pty, release)
    };
    let ((unheard, first), (known, second), (alive, third)) =
        (waiting("first", "exit 5"), waiting("second", "echo last-$((40+2)); exit 6"), waiting("third", "echo on-$((1+1))"));
    host.stat("/").unwrap();
    network.dead_during(&status, || {
        std::fs::write(&first, "").unwrap();
        std::thread::sleep(Duration::from_secs(1));
    });
    let opened = host.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap();
    assert_eq!(end_of(&host, &unheard).1, None);
    let unseen = |pty: &Pty| host.pty_ended_unseen(pty.id);
    assert!(unseen(&unheard) && !unseen(&known) && !unseen(&alive) && !unseen(&opened));
    host.stat("/").unwrap();
    host.pty_input(opened.id, b"echo new-$((2+2)); exit 0\n".to_vec());
    let (text, end) = end_of(&host, &opened);
    assert!(text.contains("new-4") && end == Some(0), "{end:?}");
    network.down.store(true, Ordering::SeqCst);
    network.cut();
    std::thread::sleep(AWAY);
    std::fs::write(&second, "").unwrap();
    std::thread::sleep(Duration::from_secs(1));
    network.down.store(false, Ordering::SeqCst);
    let (text, end) = end_of(&host, &known);
    assert!(text.contains("last-42") && end == Some(6), "{end:?}");
    std::fs::write(&third, "").unwrap();
    host.pty_input(alive.id, b"exit 7\n".to_vec());
    let (text, end) = end_of(&host, &alive);
    assert!(text.contains("on-2") && end == Some(7), "{end:?}");
    host.end_session();
}

/// A terminal closed while the server cannot be reached ends once it can be, over this connection or over the one that follows.
#[test]
fn a_kill_the_server_did_not_get_is_sent_again() {
    let daemon = Daemon::start("kill");
    let network = Arc::new(Network::default());
    let host = RemoteHost::connect(network.connector(&daemon.sock), "w".into(), "ssh://fixture").unwrap();
    let status = host.status_events();
    host.keep_through_drop(600);
    let (closed, open) = (host.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap(), host.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap());
    host.stat("/").unwrap();
    network.dead_during(&status, || {
        host.pty_kill(closed.id);
        assert_eq!(host.shared.kills.locked().iter().copied().collect::<Vec<_>>(), [closed.id]);
    });
    wait_for("its end", || host.pty_list().is_ok_and(|running| running == [open.id]));
    wait_for("nothing left to say", || host.shared.kills.locked().is_empty());
    let hold = host.hold_reconnect();
    network.cut();
    wait_for("the drop", || host.shared.broken().is_some());
    host.pty_kill(open.id);
    assert_eq!(host.retire(), [open.id], "for the next connection to say");
    drop(hold);
}

/// A session that ended with its connection, and the next one, which the server numbers from 1 again.
struct NewSession {
    daemon: Daemon,
    network: Arc<Network>,
    host: RemoteHost,
    status: mpsc::Receiver<ConnStatus>,
    old: Opened,
    new: Opened,
}

/// In this order, so both sessions number them alike.
struct Opened {
    process: Proc,
    shells: Vec<Pty>,
}

impl Opened {
    fn on(host: &RemoteHost) -> Self {
        let process = host.proc_spawn("/bin/cat", Vec::new(), None).unwrap();
        Opened { process, shells: (0..3).map(|_| host.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap()).collect() }
    }
}

impl NewSession {
    fn start(name: &str) -> Self {
        let daemon = Daemon::start(name);
        let network = Arc::new(Network::default());
        let host = RemoteHost::connect(network.connector(&daemon.sock), "w".into(), "ssh://fixture").unwrap();
        let status = host.status_events();
        host.keep_through_drop(0);
        let old = Opened::on(&host);
        network.drop_while(&host, || {});
        wait_for("a new session", || matches!(status.try_recv(), Ok(ConnStatus::Connected { resumed: false })));
        // Later drops are survived.
        host.keep_through_drop(600);
        let new = Opened::on(&host);
        NewSession { daemon, network, host, status, old, new }
    }

    /// Everything new runs, got nothing typed and has its size.
    fn untouched(&self) {
        self.host.stat("/").unwrap();
        for pty in &self.new.shells {
            self.host.pty_input(pty.id, b"echo $((40+2)) `stty size`; exit 0\n".to_vec());
            let (text, code) = end_of(&self.host, pty);
            assert!(text.contains("42 24 80") && !text.contains("typed"), "{text}");
            assert_eq!(code, Some(0));
        }
    }
}

/// A view that ended, or one nobody replaced, still has the id its terminal had in the session before. It names nothing now.
#[test]
fn an_id_of_a_lost_session_reaches_no_terminal_of_the_next() {
    let after = NewSession::start("stale");
    for old in &after.old.shells {
        after.host.pty_input(old.id, b"echo typed\n".to_vec());
        after.host.pty_resize(old.id, 33, 11);
        after.host.pty_kill(old.id);
        // By its saved number, as a view that waits for its shell does.
        after.host.pty_kill_saved(old.id);
        assert_eq!(after.host.pty_status(old.id), PtyStatus::default());
        assert!(after.host.pty_token(old.id).is_err() && after.host.pty_saved_id(old.id).is_none());
    }
    after.untouched();
}

/// A process ends with its connection; what asks for its end later must not end one of the next session.
#[test]
fn an_id_of_a_lost_session_reaches_no_process_of_the_next() {
    let after = NewSession::start("stale-proc");
    after.host.proc_input(after.old.process.id, b"typed".to_vec());
    after.host.proc_kill(after.old.process.id);
    after.host.proc_input(after.new.process.id, b"mine".to_vec());
    assert_eq!(after.new.process.events.recv_timeout(Duration::from_secs(10)), Ok(ProcEvent::Output(b"mine".to_vec())));
}

/// A stale view closed while the connection is away: the kill kept for the reconnect, or handed to the next connection.
#[test]
fn a_kill_kept_for_a_lost_session_is_forgotten() {
    let after = NewSession::start("stale-kill");
    let kill_the_old = || after.old.shells.iter().for_each(|pty| after.host.pty_kill(pty.id));
    after.network.drop_while(&after.host, kill_the_old);
    wait_for("the session again", || matches!(after.status.try_recv(), Ok(ConnStatus::Connected { resumed: true })));
    after.untouched();
    let _hold = after.host.hold_reconnect();
    after.network.cut();
    wait_for("the drop", || after.host.shared.broken().is_some());
    kill_the_old();
    assert!(after.host.retire().is_empty());
}

/// A terminal of the second session can be saved, and taken back by the next connection, though the client numbers it apart.
#[test]
fn a_terminal_of_the_next_session_is_saved_by_the_servers_number() {
    let after = NewSession::start("saved");
    let pty = &after.new.shells[0];
    let (instance, secret) = after.host.pty_token(pty.id).unwrap();
    let saved = after.host.pty_saved_id(pty.id).unwrap();
    assert!(after.old.shells.iter().all(|old| old.id != pty.id));
    let _hold = after.host.hold_reconnect();
    let next = RemoteHost::connect(after.network.connector(&after.daemon.sock), "w".into(), "ssh://fixture").unwrap();
    after.host.retire();
    let back = next.pty_adopt(saved, instance, secret).unwrap().pty;
    next.pty_input(back.id, b"echo back-$((1+1)); exit 3\n".to_vec());
    let (text, code) = end_of(&next, &back);
    assert!(text.contains("back-2") && code == Some(3), "{text}");
    next.end_session();
}
