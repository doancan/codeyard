//! The output of a terminal on Unix, read while watching which program is in front. The process guard has to know it: with
//! job control that program is a group of its own, and once this process is gone the system no longer says which one it was.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use crate::guard::{front_changed, in_session};

/// A program that starts or ends prints or is echoed; this long after the last output it is in place. Nothing is looked at
/// while the terminal stays quiet.
const SETTLED: Duration = Duration::from_millis(300);
/// While output keeps coming.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// Reads a terminal's output (a copy of its master).
pub struct Output {
    master: File,
    shell: libc::pid_t,
    /// The group in front, as the guard knows it.
    front: libc::pid_t,
    looked: Instant,
    /// Something was read since the last look.
    news: bool,
}

impl Output {
    pub(super) fn new(master: File, shell: libc::pid_t) -> Self {
        Output { master, shell, front: shell, looked: Instant::now(), news: false }
    }

    fn look(&mut self) {
        (self.looked, self.news) = (Instant::now(), false);
        // SAFETY: `master` is this terminal's open master; tcgetpgrp only reads its foreground process group.
        let front = unsafe { libc::tcgetpgrp(self.master.as_raw_fd()) };
        // No group, or one that has just ended: the shell takes over in a moment.
        if front != self.front && in_session(front, self.shell) {
            self.front = front;
            front_changed(self.shell, front);
        }
    }

    /// Whether nothing comes for `SETTLED`.
    fn pauses(&self) -> bool {
        let mut ready = libc::pollfd { fd: self.master.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: `ready` is one live pollfd, as the count says.
        unsafe { libc::poll(&mut ready, 1, SETTLED.as_millis() as libc::c_int) == 0 }
    }
}

impl Read for Output {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.news && (self.looked.elapsed() >= LOOK_EVERY || self.pauses()) {
            self.look();
        }
        let read = self.master.read(buf)?;
        self.news = true;
        Ok(read)
    }
}
