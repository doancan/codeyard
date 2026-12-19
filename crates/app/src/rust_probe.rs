//! Looking at the toolchain (is `cargo nextest` there, which targets are installed) must never leave the UI waiting on a
//! tool that hangs: the question runs on a thread of its own and is given up on after a limit. What the question asked the
//! host to run is then cancelled (`Host::exec_cancellable`), so the tool does not run on for minutes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

/// How long a question to a toolchain tool may take.
pub const LIMIT: Duration = Duration::from_secs(5);

/// The result of `question`, or `None` when it has not finished within `limit`. The question is left to finish on its own
/// thread; the flag it is given is set when the limit passes, and every command it started through `exec_cancellable` stops.
pub fn within<T: Send + 'static>(limit: Duration, question: impl FnOnce(&AtomicBool) -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    let given_up = Arc::new(AtomicBool::new(false));
    let flag = given_up.clone();
    std::thread::spawn(move || {
        let _ = tx.send(question(&flag));
    });
    let answer = rx.recv_timeout(limit).ok();
    if answer.is_none() {
        given_up.store(true, Ordering::Release);
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_in_time_is_returned_and_a_hang_is_given_up_on() {
        assert_eq!(within(Duration::from_secs(5), |_| 7), Some(7));
        let started = std::time::Instant::now();
        assert_eq!(within(Duration::from_millis(50), |_| std::thread::sleep(Duration::from_secs(3))), None);
        assert!(started.elapsed() < Duration::from_secs(2), "the caller did not wait for the hung tool");
    }

    #[test]
    fn giving_up_sets_the_flag_the_question_was_given_and_an_answer_in_time_does_not() {
        let (seen, flag_seen) = mpsc::channel();
        let gave_up = within(Duration::from_millis(50), move |cancel| {
            std::thread::sleep(Duration::from_millis(300));
            let _ = seen.send(cancel.load(Ordering::Acquire));
        });
        assert_eq!(gave_up, None);
        assert_eq!(flag_seen.recv_timeout(Duration::from_secs(3)), Ok(true), "the question sees that it was given up on");
        let (seen, flag_seen) = mpsc::channel();
        assert_eq!(within(Duration::from_secs(5), move |cancel| seen.send(cancel.load(Ordering::Acquire)).unwrap()), Some(()));
        assert_eq!(flag_seen.recv_timeout(Duration::from_secs(3)), Ok(false));
    }

    /// End to end on the local host: when the limit passes, the command the question started (and what it started) ends, which
    /// the process list shows, instead of running on for the agent's own ten minutes.
    #[cfg(unix)]
    #[test]
    fn giving_up_stops_the_command_the_question_started_and_its_child() {
        let pids = std::env::temp_dir().join(format!("codeyard-probe-pids-{}", std::process::id()));
        let _ = std::fs::remove_file(&pids);
        let script = format!("echo $$ > '{0}'; sleep 30 & echo $! >> '{0}'; wait", pids.display());
        let host = Arc::new(host::local());
        let asked = within(Duration::from_millis(1500), move |cancel| {
            use host::Host;
            host.exec_cancellable("/bin/sh", &["-c", &script], None, None, cancel)
        });
        assert!(asked.is_none(), "the command should still be running at the limit");
        let started: Vec<String> = std::fs::read_to_string(&pids).unwrap().lines().map(str::to_string).collect();
        let _ = std::fs::remove_file(&pids);
        assert_eq!(started.len(), 2, "the command did not start: {started:?}");
        let running = |pid: &str| {
            let state =
                std::process::Command::new("ps").args(["-o", "stat=", "-p", pid]).output().map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string());
            state.is_ok_and(|state| !state.is_empty() && !state.starts_with('Z'))
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        while started.iter().any(|pid| running(pid)) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let alive: Vec<_> = started.iter().filter(|pid| running(pid)).collect();
        assert!(alive.is_empty(), "still running after the limit: {alive:?}");
    }
}
