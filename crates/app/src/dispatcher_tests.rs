//! The platform's own background executor (tests otherwise run on GPUI's simulated one).

use std::time::{Duration, Instant};

/// More tasks than libdispatch gives threads to while they block (64).
const BLOCKED: usize = 80;

/// Terminal output is paced by timers. With every background thread waiting for a server that stopped answering, they must
/// still fire, or the terminals of this computer stand still with the server's.
#[test]
fn timers_fire_while_every_background_thread_is_blocked() {
    let executor = gpui::background_executor();
    let (started, starts) = std::sync::mpsc::channel();
    let gate = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let tasks: Vec<_> = (0..BLOCKED)
        .map(|_| {
            let (started, gate) = (started.clone(), gate.clone());
            executor.spawn(async move {
                let _ = started.send(());
                let (open, opened) = &*gate;
                let (guard, _) = opened.wait_timeout_while(open.lock().unwrap(), Duration::from_secs(20), |open| !*open).unwrap();
                drop(guard);
            })
        })
        .collect();
    // The pool is full once no further task starts.
    let mut running = 0;
    while starts.recv_timeout(Duration::from_secs(1)).is_ok() {
        running += 1;
    }
    assert!(running < BLOCKED, "the pool took every task, so nothing here shows that timers do without it");
    let asked = Instant::now();
    let timer = executor.timer(Duration::from_millis(12));
    let (fired, fires) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        futures::executor::block_on(timer);
        let _ = fired.send(asked.elapsed());
    });
    let waited = fires.recv_timeout(Duration::from_secs(5));
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    drop(tasks);
    assert!(waited.is_ok(), "a 12 ms timer did not fire within 5 s");
}
