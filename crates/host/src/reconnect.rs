//! A dropped connection comes back on its own: the reader thread connects again with the same session, waiting a little longer
//! after each failure, until it works or the time is up. One connection serves a session, so a host whose session a newer
//! one takes over (Reload Window) must stop trying: it holds still while the newer one connects ([`ReconnectHold`]) and is
//! retired once that one is there.

use std::sync::Condvar;
use std::time::Duration;

use super::*;

/// Reconnecting is tried at least this long.
pub const RECONNECT_WINDOW: Duration = Duration::from_secs(300);
/// The wait before the first attempt, and before the first after the machine woke; each next one is twice as long.
const FIRST_DELAY: Duration = Duration::from_secs(1);
const LONGEST_DELAY: Duration = Duration::from_secs(15);
/// Two attempts are never this far apart, however slow the server is, unless the machine slept.
const SLEPT: Duration = Duration::from_secs(300);
/// How long reconnecting is tried at least after the machine woke: its network needs a moment.
const AFTER_WAKE: Duration = Duration::from_secs(120);
/// How long a retired connection is still read: the daemon has ended it, so what is on its way arrives at once. A dead one
/// says nothing.
const RETIRE_LIMIT: Duration = Duration::from_secs(2);

/// What the reader thread asks before it connects again.
#[derive(Default)]
pub(crate) struct Control {
    /// Newer connections being made for this session.
    holds: Mutex<usize>,
    changed: Condvar,
    /// How long the server keeps the session after a drop ([`Host::keep_through_drop`]); `None`: its own default.
    keep_secs: Mutex<Option<u64>>,
}

impl Control {
    pub(crate) fn keep_through_drop(&self, secs: u64) {
        *self.keep_secs.locked() = Some(secs);
    }

    /// How long reconnecting is tried: as long as the server keeps the session. Tests shorten it with
    /// `CODEYARD_RECONNECT_WINDOW_SECS` (otherwise "connection permanently lost" can't be exercised).
    fn window(&self) -> Duration {
        let fixed = std::env::var("CODEYARD_RECONNECT_WINDOW_SECS").ok().and_then(|v| v.parse::<u64>().ok());
        let kept = || self.keep_secs.locked().map_or(RECONNECT_WINDOW, Duration::from_secs).max(RECONNECT_WINDOW);
        fixed.map_or_else(kept, Duration::from_secs)
    }

    fn held(&self) -> bool {
        *self.holds.locked() > 0
    }

    /// Wait until `done` says so (asked again at every change) or `limit` has passed.
    pub(crate) fn wait(&self, limit: Option<Duration>, mut done: impl FnMut(usize) -> bool) {
        let holds = self.holds.locked();
        let waiting = |holds: &mut usize| !done(*holds);
        match limit {
            None => drop(self.changed.wait_while(holds, waiting).unwrap_or_else(std::sync::PoisonError::into_inner)),
            Some(limit) => drop(self.changed.wait_timeout_while(holds, limit, waiting).unwrap_or_else(std::sync::PoisonError::into_inner)),
        }
    }

    /// Something a waiter asks about changed. The lock orders this after the waiter's last look.
    pub(crate) fn notify(&self) {
        drop(self.holds.locked());
        self.changed.notify_all();
    }
}

/// While this lives, the host does not connect again by itself: a newer connection to its session is being made. Dropped
/// without [`Host::retire`] (that connection failed), the host goes on as before.
pub struct ReconnectHold(Arc<Shared>);

impl Drop for ReconnectHold {
    fn drop(&mut self) {
        *self.0.reconnect.holds.locked() -= 1;
        self.0.reconnect.notify();
    }
}

/// When to try again, and when to stop.
struct Patience {
    dropped_at: Duration,
    /// When the last attempt ended.
    last: Duration,
    /// The machine woke: not given up before this.
    at_least_until: Duration,
    delay: Duration,
}

impl Patience {
    fn new(now: Duration) -> Self {
        Self { dropped_at: now, last: now, at_least_until: now, delay: FIRST_DELAY }
    }

    /// An attempt failed at `now`: whether to go on, when trying lasts `window` from the drop.
    fn goes_on(&mut self, now: Duration, window: Duration) -> bool {
        if now.saturating_sub(self.last) > SLEPT {
            self.delay = FIRST_DELAY;
            self.at_least_until = now + AFTER_WAKE.min(window);
        } else {
            self.delay = (self.delay * 2).min(LONGEST_DELAY);
        }
        self.last = now;
        now < (self.dropped_at + window).max(self.at_least_until)
    }
}

impl Shared {
    fn closing(&self) -> bool {
        self.closing.load(Ordering::Relaxed)
    }

    /// See [`Host::hold_reconnect`]. An attempt that is under way ends: it could take the session after the newer connection.
    pub(crate) fn hold(self: &Arc<Self>) -> ReconnectHold {
        *self.reconnect.holds.locked() += 1;
        if self.broken().is_some() {
            self.drop_unresponsive();
        }
        ReconnectHold(self.clone())
    }

    /// See [`Host::retire`].
    pub(crate) fn retire(self: &Arc<Self>) {
        // The session is the newer connection's now: no `Bye`.
        self.keep_session.store(true, Ordering::Relaxed);
        self.closing.store(true, Ordering::Relaxed);
        self.reconnect.notify();
        let end = |shared: &Self| {
            shared.fail("a newer connection replaced this one".into());
            shared.drop_unresponsive();
        };
        if self.broken().is_some() {
            return end(self);
        }
        let shared = self.clone();
        let reading = std::thread::Builder::new().name("host-retire".into()).spawn(move || {
            shared.reconnect.wait(Some(RETIRE_LIMIT), |_| shared.broken().is_some());
            end(&shared);
        });
        if reading.is_err() {
            end(self);
        }
    }

    /// One attempt. The child of an attempt under way is the host's, so closing or holding it ends the attempt.
    fn connect_again(&self, connector: &Connector, session: Option<&str>) -> Result<Reconnected> {
        let mut transport = connector()?;
        *self.child.locked() = transport.child.take();
        // Asked after the child is in place: from here on, whoever holds or closes the host ends it.
        let handshaken = if self.reconnect.held() || self.closing() {
            Err(HostError::Disconnected("not connecting any more".into()))
        } else {
            handshake(transport, session)
        };
        match handshaken {
            Ok((info, reader, writer, _, stderr)) => Ok(Reconnected { info, reader, writer, stderr }),
            Err(e) => {
                self.drop_unresponsive();
                Err(e)
            }
        }
    }
}

struct Reconnected {
    info: HostInfo,
    reader: BufReader<Box<dyn Read + Send>>,
    writer: BufWriter<Box<dyn Write + Send>>,
    stderr: Arc<Mutex<String>>,
}

pub(crate) struct Reconnect {
    pub(crate) connector: Connector,
    pub(crate) ssh_identity: Option<(String, String)>,
}

/// Reader thread: dispatch frames; after a drop reconnect (if there is a connector)
/// and keep reading on the same thread.
pub(crate) fn reader_loop(shared: Arc<Shared>, mut reader: BufReader<Box<dyn Read + Send>>, reconnect: Option<Reconnect>, session: Option<String>) {
    loop {
        let why = loop {
            match proto::read_frame::<Response>(&mut reader) {
                Ok(Some(frame)) => shared.route(frame),
                Ok(None) => break "the agent closed the connection".to_string(),
                Err(e) => break e.to_string(),
            }
        };
        let (Some(Reconnect { connector, ssh_identity }), false) = (&reconnect, shared.closing()) else {
            shared.fail(why);
            return;
        };
        // Pending calls get "no connection" right away; terminals stay open.
        *shared.broken.locked() = Some(format!("reconnecting ({why})"));
        shared.clear_writer();
        shared.waiters.locked().clear();
        shared.drop_unresponsive();
        let clock = clock::current();
        let mut patience = Patience::new(clock.now());
        let mut attempt = 0;
        let mut error = why;
        loop {
            shared.reconnect.wait(None, |holds| holds == 0 || shared.closing());
            if shared.closing() {
                shared.fail("closed".into());
                return;
            }
            attempt += 1;
            shared.emit(ConnStatus::Reconnecting { attempt, error: error.clone() });
            clock.sleep(patience.delay);
            if shared.closing() || shared.reconnect.held() {
                continue;
            }
            let questions = askpass::Attempt::begin();
            let connected = shared.connect_again(connector, session.as_deref());
            if shared.closing() || shared.reconnect.held() {
                // Nobody owns this connection any more, or a newer one is about to: don't leak ssh or, when the window
                // closed for good, the session.
                if let Ok(Reconnected { mut writer, .. }) = connected
                    && shared.closing()
                    && !shared.keep_session.load(Ordering::Relaxed)
                {
                    let _ = proto::write_frame(&mut writer, &Frame { id: 0, body: Request::Bye });
                    drop(writer);
                    // It passes the `Bye` on and ends with its input; killed at once, it might not.
                    if let Some(mut child) = shared.child.locked().take() {
                        transfer::stop_gracefully(&mut child);
                    }
                }
                shared.drop_unresponsive();
                continue;
            }
            let connected = connected.and_then(|c| {
                let changed = ssh_identity.as_ref().is_some_and(|(hostname, home)| *hostname != c.info.hostname || *home != c.info.home);
                if !changed {
                    shared.set_writer(c.writer).map_err(|e| HostError::Disconnected(e.to_string()))?;
                }
                Ok((changed, c.info, c.reader, c.stderr))
            });
            match connected {
                Ok((changed, info, r, stderr)) => {
                    if changed {
                        shared.drop_unresponsive();
                        let why = "the SSH host or account changed; reconnect explicitly to open it".to_string();
                        *shared.broken.locked() = Some(why.clone());
                        shared.fail(why.clone());
                        shared.emit(ConnStatus::Lost(why));
                        return;
                    }
                    *shared.stderr.locked() = stderr;
                    if !info.resumed {
                        // The server lost the session: terminals are gone, and the new session numbers its own from 1 again.
                        shared.arrived.locked().clear();
                        shared.orphans.locked().clear();
                        shared.kills.locked().clear();
                        shared.ended_unseen.locked().clear();
                        shared.session_lost.store(true, Ordering::Relaxed);
                        for (_, tx) in shared.ptys.locked().drain() {
                            let _ = tx.send(PtyEvent::Exit(None));
                        }
                    }
                    shared.end_procs();
                    *shared.broken.locked() = None;
                    // A session the server had to open anew does not know it yet.
                    let keep = *shared.reconnect.keep_secs.locked();
                    if let Some(secs) = keep {
                        let _ = shared.post(0, &Request::KeepFor { secs });
                    }
                    if let Some(paths) = shared.last_watch.locked().clone() {
                        let _ = shared.post(0, &Request::Watch { paths });
                    }
                    if info.resumed {
                        shared.check_ends();
                    }
                    shared.emit(ConnStatus::Connected { resumed: info.resumed });
                    reader = shared.counted_reader(r);
                    break;
                }
                Err(e) => {
                    shared.drop_unresponsive();
                    error = e.to_string();
                    let hopeless = ssh_problem::needs_the_user(&e, questions.asked());
                    if hopeless || !patience.goes_on(clock.now(), shared.reconnect.window()) {
                        shared.fail(format!("gave up reconnecting: {error}"));
                        shared.emit(ConnStatus::Lost(error));
                        return;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);
    const WINDOW: Duration = Duration::from_secs(3 * 3600);

    /// Fails every attempt from `now` on, each taking `attempt`, until reconnecting is given up; when that is.
    fn give_up_at(patience: &mut Patience, mut now: Duration, attempt: Duration) -> Duration {
        loop {
            now += patience.delay + attempt;
            if !patience.goes_on(now, WINDOW) {
                return now;
            }
        }
    }

    #[test]
    fn reconnecting_is_tried_as_long_as_the_window_with_growing_waits() {
        let mut patience = Patience::new(HOUR);
        let mut waits = vec![patience.delay.as_secs()];
        for _ in 0..5 {
            assert!(patience.goes_on(HOUR, WINDOW));
            waits.push(patience.delay.as_secs());
        }
        assert_eq!(waits, [1, 2, 4, 8, 15, 15]);
        // Slow attempts (the server's own limits) are not taken for a sleeping machine.
        for attempt in [0, 30, 150] {
            let end = give_up_at(&mut Patience::new(HOUR), HOUR, Duration::from_secs(attempt));
            assert!((HOUR + WINDOW..HOUR + WINDOW + Duration::from_secs(attempt + 15)).contains(&end), "{attempt}: {end:?}");
        }
    }

    /// Slept through the whole window: the network is not up when the lid opens, so it is tried for a moment more, quickly.
    #[test]
    fn a_machine_that_wakes_gets_a_moment_for_its_network() {
        let mut patience = Patience::new(HOUR);
        for _ in 0..6 {
            assert!(patience.goes_on(HOUR, WINDOW));
        }
        let woke = HOUR + WINDOW * 3;
        assert!(patience.goes_on(woke, WINDOW));
        assert_eq!(patience.delay, FIRST_DELAY);
        let end = give_up_at(&mut patience, woke, Duration::ZERO);
        assert!((woke + AFTER_WAKE..woke + AFTER_WAKE + LONGEST_DELAY).contains(&end), "{end:?}");
        // A short window stays short.
        let mut short = Patience::new(HOUR);
        assert!(!short.goes_on(HOUR + SLEPT * 2, Duration::ZERO));
    }

    #[test]
    fn the_window_is_the_time_the_server_waits_but_never_short() {
        let control = Control::default();
        assert_eq!(control.window(), RECONNECT_WINDOW);
        for (secs, window) in [(0, RECONNECT_WINDOW), (60, RECONNECT_WINDOW), (3 * 3600, WINDOW)] {
            control.keep_through_drop(secs);
            assert_eq!(control.window(), window, "{secs}");
        }
    }
}
