//! The write half of a connection, owned by its own thread. Callers serialize a frame, queue it and (when they need
//! to know it went out) wait for the thread's answer, so a stalled peer (a full ssh pipe, a dead link) can block a
//! caller that asked to wait but never the UI thread, which only queues. The queue is bounded in bytes.

use std::collections::VecDeque;
use std::io::{self, BufWriter, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::Locked;

/// Bytes queued (including the frame being written) before a caller that waits has to wait for room. One frame is
/// always accepted into an empty queue, so a maximal frame still goes through.
const QUEUE_LIMIT: usize = proto::MAX_FRAME;
/// What fire-and-forget frames may add on top of the limit: keystrokes and edits are small, and they must not be lost or
/// block the caller. Past this the peer has not read for tens of megabytes and the connection is given up on.
const POST_SLACK: usize = 8 * 1024 * 1024;
/// How long a caller that waits for room in the queue keeps waiting.
const ROOM_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a caller waits for its frame to go out while the connection writes nothing at all. A big frame on a slow link
/// takes as long as it takes; a connection that stopped (a frozen peer, a dead link nothing else notices) is given up on.
const SEND_STALL: Duration = Duration::from_secs(60);
/// Largest piece written at once, so a big frame on a slow link shows its progress.
const PIECE: usize = 64 * 1024;

/// Why a frame a caller waited for did not go out.
#[derive(Debug)]
pub(crate) enum SendError {
    /// Not queued, or the connection failed before it was written whole: the peer cannot act on it.
    NotSent(io::Error),
    /// Queued, but the connection wrote nothing for a long time: it may still reach the peer.
    Stalled,
}

/// The connection's write end, counting what goes out into `progress`.
struct Progress {
    inner: Box<dyn Write + Send>,
    written: Arc<AtomicU64>,
}

impl Write for Progress {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(&buf[..buf.len().min(PIECE)])?;
        self.written.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

type Done = mpsc::Sender<io::Result<()>>;
type Then = Box<dyn FnOnce() + Send>;

struct Item {
    bytes: Vec<u8>,
    done: Option<Done>,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Item>,
    /// Queued bytes plus the frame the thread is writing right now.
    bytes: usize,
    /// Bytes of all frames ever queued, and of those written whole: a frame is out once `written` reaches the `enqueued`
    /// it was given (`post_marked`).
    enqueued: u64,
    written: u64,
    closed: bool,
    /// The first write error: everything queued behind it is failed with it and nothing new is accepted.
    failed: Option<io::ErrorKind>,
    /// Runs once the thread has stopped writing (`close_then`).
    then: Option<Then>,
    /// The thread has stopped: nothing more is written.
    finished: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Wakes the thread (work or close) and callers waiting for room.
    changed: Condvar,
}

pub(crate) struct Writer {
    shared: Arc<Shared>,
    /// Bytes this connection has written (the caller's counter, which outlives a reconnect).
    written: Arc<AtomicU64>,
    stall: Duration,
}

impl Writer {
    /// Write to `w` on a thread of its own, adding what goes out to `written`.
    pub(crate) fn start(w: BufWriter<Box<dyn Write + Send>>, written: Arc<AtomicU64>) -> io::Result<Writer> {
        Self::start_with(w, written, SEND_STALL)
    }

    pub(crate) fn start_with(w: BufWriter<Box<dyn Write + Send>>, written: Arc<AtomicU64>, stall: Duration) -> io::Result<Writer> {
        let inner = w.into_inner().map_err(io::IntoInnerError::into_error)?;
        let w = BufWriter::new(Box::new(Progress { inner, written: written.clone() }) as Box<dyn Write + Send>);
        let shared = Arc::new(Shared::default());
        let thread_shared = shared.clone();
        std::thread::Builder::new().name("host-writer".into()).spawn(move || run(&thread_shared, w))?;
        Ok(Writer { shared, written, stall })
    }

    /// Queue `bytes` and wait until they were written (and flushed), for as long as the connection keeps writing.
    pub(crate) fn send(&self, bytes: Vec<u8>) -> Result<(), SendError> {
        let (rx, _) = self.enqueue(bytes, Some(Instant::now() + ROOM_TIMEOUT)).map_err(SendError::NotSent)?;
        let mut seen = self.written.load(Ordering::Relaxed);
        loop {
            match rx.recv_timeout(self.stall) {
                Ok(written) => return written.map_err(SendError::NotSent),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(SendError::NotSent(io::ErrorKind::NotConnected.into())),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let now = self.written.load(Ordering::Relaxed);
                    if now == seen {
                        return Err(SendError::Stalled);
                    }
                    seen = now;
                }
            }
        }
    }

    /// Wait at most `limit` for queue room and the write together. A frame already queued stays queued.
    pub(crate) fn send_within(&self, bytes: Vec<u8>, limit: Duration) -> io::Result<()> {
        let deadline = Instant::now() + limit;
        let (rx, _) = self.enqueue(bytes, Some(deadline))?;
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
    }

    /// Queue `bytes` without waiting for anything. `WouldBlock` means the peer has stopped reading and the queue is
    /// full even with the slack: the caller has to treat the connection as lost, the frame is not queued.
    pub(crate) fn post(&self, bytes: Vec<u8>) -> io::Result<()> {
        self.enqueue(bytes, None).map(drop)
    }

    /// [`Self::post`], returning a mark for [`Self::written_through`].
    pub(crate) fn post_marked(&self, bytes: Vec<u8>) -> io::Result<u64> {
        self.enqueue(bytes, None).map(|(_, mark)| mark)
    }

    /// Everything queued up to `mark` has been written.
    pub(crate) fn written_through(&self, mark: u64) -> bool {
        self.shared.state.locked().written >= mark
    }

    /// Stop accepting frames; the thread writes what is queued and exits.
    pub(crate) fn close(&self) {
        self.shared.state.locked().closed = true;
        self.shared.changed.notify_all();
    }

    /// Like `close`, then `then` runs on the writer's thread once everything queued was written (or a write failed),
    /// so ending the connection in `then` cannot cut off a frame queued before (a `Bye`, the last keystrokes). Runs at
    /// once if the thread has already stopped.
    pub(crate) fn close_then(&self, then: impl FnOnce() + Send + 'static) {
        let mut st = self.shared.state.locked();
        st.closed = true;
        if st.finished {
            drop(st);
            then();
            return;
        }
        st.then = Some(Box::new(then));
        drop(st);
        self.shared.changed.notify_all();
    }

    /// The frame's done channel and its mark (see `post_marked`).
    fn enqueue(&self, bytes: Vec<u8>, deadline: Option<Instant>) -> io::Result<(mpsc::Receiver<io::Result<()>>, u64)> {
        let len = bytes.len();
        let mut st = self.shared.state.locked();
        loop {
            if let Some(kind) = st.failed {
                return Err(kind.into());
            }
            if st.closed {
                return Err(io::ErrorKind::NotConnected.into());
            }
            let cap = if deadline.is_some() { QUEUE_LIMIT } else { QUEUE_LIMIT + POST_SLACK };
            if st.bytes == 0 || st.bytes + len <= cap {
                break;
            }
            let Some(deadline) = deadline else {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "the connection is not accepting data"));
            };
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            st = self.shared.changed.wait_timeout(st, left).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
        let (tx, rx) = mpsc::channel();
        st.bytes += len;
        st.enqueued += len as u64;
        let mark = st.enqueued;
        st.queue.push_back(Item { bytes, done: deadline.map(|_| tx) });
        drop(st);
        self.shared.changed.notify_all();
        Ok((rx, mark))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.close();
    }
}

fn run(shared: &Shared, w: BufWriter<Box<dyn Write + Send>>) {
    write_queue(shared, w);
    let then = {
        let mut st = shared.state.locked();
        st.finished = true;
        st.then.take()
    };
    if let Some(then) = then {
        then();
    }
}

/// Write queued frames until the writer is closed and the queue is empty, or a write fails.
fn write_queue(shared: &Shared, mut w: BufWriter<Box<dyn Write + Send>>) {
    loop {
        let item = {
            let mut st = shared.state.locked();
            loop {
                if let Some(item) = st.queue.pop_front() {
                    break item;
                }
                if st.closed {
                    return;
                }
                st = shared.changed.wait(st).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let written = w.write_all(&item.bytes).and_then(|()| w.flush());
        let mut st = shared.state.locked();
        st.bytes -= item.bytes.len();
        match written {
            Ok(()) => {
                st.written += item.bytes.len() as u64;
                if let Some(done) = item.done {
                    let _ = done.send(Ok(()));
                }
                drop(st);
                shared.changed.notify_all();
            }
            Err(e) => {
                st.failed = Some(e.kind());
                for item in std::iter::once(item).chain(st.queue.drain(..)) {
                    if let Some(done) = item.done {
                        let _ = done.send(Err(e.kind().into()));
                    }
                }
                st.bytes = 0;
                drop(st);
                shared.changed.notify_all();
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_within_bounds_the_wait_for_queue_room() {
        struct Stalled {
            entered: mpsc::Sender<()>,
            release: mpsc::Receiver<()>,
        }
        impl Write for Stalled {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                let _ = self.entered.send(());
                let _ = self.release.recv_timeout(Duration::from_secs(2));
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (entered, ready) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let writer = Writer::start(BufWriter::new(Box::new(Stalled { entered, release: gate })), Arc::default()).unwrap();
        writer.post(vec![0; QUEUE_LIMIT]).unwrap();
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        let start = Instant::now();
        let result = writer.send_within(vec![1], Duration::from_millis(30));
        let elapsed = start.elapsed();
        drop(release);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(elapsed < Duration::from_secs(1), "30 ms queue timeout took {elapsed:?}");
    }

    /// Writes nothing ever again (a peer that stopped reading, a frozen daemon).
    struct Stuck;
    impl Write for Stuck {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_secs(3600));
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Writes slowly, a byte at a time, but keeps going.
    struct Trickle;
    impl Write for Trickle {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_millis(20));
            Ok(bytes.len().min(1))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_frame_the_connection_stops_writing_is_given_up_on() {
        let writer = Writer::start_with(BufWriter::with_capacity(0, Box::new(Stuck)), Arc::default(), Duration::from_millis(100)).unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(writer.send(vec![1, 2, 3]));
        });
        let result = rx.recv_timeout(Duration::from_secs(5)).expect("send must not wait for ever on a connection that writes nothing");
        assert!(matches!(result, Err(SendError::Stalled)));
    }

    #[test]
    fn a_frame_written_slowly_is_waited_for() {
        let writer = Writer::start_with(BufWriter::with_capacity(0, Box::new(Trickle)), Arc::default(), Duration::from_millis(200)).unwrap();
        // 30 bytes at 20 ms each: three times the stall limit in all, but never 200 ms without progress.
        assert!(writer.send(vec![7; 30]).is_ok());
    }

    #[test]
    fn close_then_runs_after_everything_queued_was_written() {
        struct Slow(Arc<Mutex<Vec<u8>>>);
        impl Write for Slow {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                std::thread::sleep(Duration::from_millis(20));
                self.0.locked().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let written = Arc::new(Mutex::new(Vec::new()));
        let writer = Writer::start(BufWriter::with_capacity(0, Box::new(Slow(written.clone()))), Arc::default()).unwrap();
        for b in 0..5u8 {
            writer.post(vec![b]).unwrap();
        }
        let (tx, rx) = mpsc::channel();
        let seen = written.clone();
        writer.close_then(move || {
            let _ = tx.send(seen.locked().clone());
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), vec![0, 1, 2, 3, 4], "all of it, before the hook");
        // The thread has stopped: a later hook runs at once.
        let (tx, rx) = mpsc::channel();
        writer.close_then(move || {
            let _ = tx.send(());
        });
        rx.try_recv().unwrap();
    }
}
