//! How a terminal's shell ends on Unix when its terminal is closed: a hang-up first, so it saves its history and passes the
//! hang-up on to its jobs, then SIGKILL for what is still there after [`PTY_GRACE`]. What the person put in the background to
//! outlive the terminal (`nohup … &`, `disown`) does, as in every terminal; the program in front does not.
//!
//! The wait is a thread's: closing a terminal never waits for its shell. The process guard keeps the shell's group until it
//! is reaped, so when this process ends in between the guard finishes the job.

use std::io;
use std::os::fd::AsRawFd;
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Locked;
use crate::guard::{PTY_GRACE, alive, forget, hang_up, signal};

/// How often a shell that is ending is looked at.
const POLL: Duration = Duration::from_millis(10);

/// Shells told to end that are still there.
static ENDING: AtomicUsize = AtomicUsize::new(0);

/// A terminal's shell. Its process and group ids are its own until it is reaped, so every look and signal goes through the
/// lock.
pub(super) struct Shell {
    child: Arc<Mutex<Child>>,
    pid: libc::pid_t,
    ending: AtomicBool,
}

impl Shell {
    pub fn new(child: Child) -> Self {
        Shell { pid: child.id() as libc::pid_t, child: Arc::new(Mutex::new(child)), ending: AtomicBool::new(false) }
    }

    pub fn id(&self) -> libc::pid_t {
        self.pid
    }

    /// The exit code once it has ended.
    pub fn try_wait(&self) -> io::Result<Option<i32>> {
        reap(&mut self.child.locked())
    }

    /// Hang up the shell and the program in front on the terminal `master`, and see to their end. Once.
    pub fn end(&self, master: &impl AsRawFd) {
        if self.ending.swap(true, Ordering::Relaxed) {
            return;
        }
        let mut child = self.child.locked();
        // SAFETY: `master` is this terminal's open master; tcgetpgrp only reads its foreground process group.
        let front = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
        let front = Some(front).filter(|front| *front != self.pid && in_session(*front, self.pid));
        if matches!(reap(&mut child), Ok(None)) {
            hang_up(self.pid);
        }
        front.into_iter().for_each(hang_up);
        drop(child);
        ENDING.fetch_add(1, Ordering::AcqRel);
        let (child, shell) = (self.child.clone(), self.pid);
        std::thread::spawn(move || {
            finish(&child, shell, front, Instant::now() + PTY_GRACE);
            ENDING.fetch_sub(1, Ordering::AcqRel);
        });
    }
}

/// Wait until every shell told to end has ended (each has a limit of its own). For a process about to exit.
pub fn wait_for_endings() {
    // Longer than a shell can take: a thread that never ran must not hold the exit for ever.
    let deadline = Instant::now() + PTY_GRACE * 2;
    while ENDING.load(Ordering::Acquire) > 0 && Instant::now() < deadline {
        std::thread::sleep(POLL);
    }
}

/// Wait for the shell and for the group in front; what is left at `deadline` is ended by force.
fn finish(child: &Mutex<Child>, shell: libc::pid_t, front: Option<libc::pid_t>, deadline: Instant) {
    let front_left = || front.is_some_and(|front| alive(front) && in_session(front, shell));
    loop {
        let shell_left = matches!(reap(&mut child.locked()), Ok(None));
        if !shell_left && !front_left() {
            return;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(POLL);
    }
    if let Some(front) = front.filter(|_| front_left()) {
        signal(front, libc::SIGKILL);
    }
    let mut child = child.locked();
    if matches!(reap(&mut child), Ok(None)) {
        signal(shell, libc::SIGKILL);
        let _ = child.wait();
        forget(shell as u32);
    }
}

/// The exit code of a shell that has ended. Reaped then: its group id is free from here on, so the guard must not keep it.
fn reap(child: &mut Child) -> io::Result<Option<i32>> {
    let Some(status) = child.try_wait()? else { return Ok(None) };
    forget(child.id());
    Ok(Some(crate::proc::exit_code(status).unwrap_or(1)))
}

/// Whether process group `group` belongs to the terminal session of `shell` (an id can be used again once its group ended).
fn in_session(group: libc::pid_t, shell: libc::pid_t) -> bool {
    // SAFETY: getsid only reads the session id of a process.
    group > 1 && unsafe { libc::getsid(group) } == shell
}
