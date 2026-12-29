//! What the numbers' lock is held for: never the encoding of a frame, always a whole decision about a lost session.

use std::time::Duration;

use super::*;
use crate::tests::piped_agent;

/// A big save must not hold up the reader, which translates every number it receives.
#[test]
fn a_big_frame_is_encoded_without_the_lock() {
    let shared = Shared::default();
    shared.set_writer(BufWriter::new(Box::new(std::io::sink()) as Box<dyn Write + Send>)).unwrap();
    // A second session: requests are looked into, and those that name something are rewritten.
    shared.ids.locked().ours(1);
    shared.lose_session();
    let save = Request::Write { path: "/f".into(), data: vec![7; 40 << 20], expect_hash: None };
    let encoded = AtomicBool::new(false);
    let (mut free, mut held) = (0_u64, 0_u64);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            shared.bound(3, &save).unwrap();
            encoded.store(true, Ordering::SeqCst);
        });
        while !encoded.load(Ordering::SeqCst) {
            match shared.ids.try_lock() {
                Ok(_) => free += 1,
                Err(_) => held += 1,
            }
            std::thread::yield_now();
        }
    });
    assert!(free > held, "free {free} times, held {held} times");
}

/// The session is lost between the question whether it is and the number's translation: the saved number is not one of the
/// next session's.
#[test]
fn a_terminal_is_not_taken_from_a_session_that_is_lost_meanwhile() {
    let host = piped_agent();
    host.shared.session_lost.store(false, Ordering::Relaxed);
    let theirs = host.pty_spawn(80, 24, None, None).unwrap();
    let (instance, secret) = host.pty_token(theirs.id).unwrap();
    let saved = host.pty_saved_id(theirs.id).unwrap();
    host.shared.ptys.locked().clear();
    std::thread::scope(|scope| {
        let mut ids = host.shared.ids.locked();
        let taking = scope.spawn(|| host.pty_adopt(saved, instance, secret));
        // Time to get as far as the lock.
        std::thread::sleep(Duration::from_millis(200));
        ids.before = ids.highest;
        host.shared.session_lost.store(true, Ordering::Relaxed);
        drop(ids);
        assert!(matches!(taking.join().unwrap(), Err(HostError::Op(proto::Error::NotFound(_)))));
    });
}
