//! One terminal must not hold up the others of its session: not one whose program stopped reading its input, not one that
//! prints without end, not one whose shell let go of its terminal but still runs.

use std::io::{self, BufReader};
use std::time::{Duration, Instant};

use proto::{Frame, PTY_RECEIPT, PTY_WINDOW, Request, Response};

use crate::serve;

/// Far above what an answer takes on a loaded machine, far below the holds these tests are about.
const PROMPT: Duration = Duration::from_secs(5);

struct Client {
    w: io::PipeWriter,
    frames: std::sync::mpsc::Receiver<Frame<Response>>,
}

impl Client {
    fn new() -> Self {
        let (req_r, w) = io::pipe().unwrap();
        let (resp_r, resp_w) = io::pipe().unwrap();
        std::thread::spawn(move || serve(req_r, resp_w));
        let (tx, frames) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(resp_r);
            while let Ok(Some(frame)) = proto::read_frame::<Response>(&mut r) {
                if tx.send(frame).is_err() {
                    break;
                }
            }
        });
        Client { w, frames }
    }

    fn send(&mut self, id: u32, body: Request) {
        proto::write_frame(&mut self.w, &Frame { id, body }).unwrap();
    }

    fn input(&mut self, pty: u32, text: &str) {
        self.send(0, Request::PtyInput { pty, data: text.as_bytes().to_vec() });
    }

    fn shell(&mut self) -> u32 {
        self.send(1, Request::PtySpawn { cols: 80, rows: 24, cwd: None, shell: Some("/bin/sh".into()) });
        loop {
            if let Response::PtySpawned { pty } = self.frames.recv_timeout(Duration::from_secs(30)).unwrap().body {
                return pty;
            }
        }
    }

    /// Reads until `pty` has printed `want`.
    fn wait_for(&mut self, pty: u32, want: &str, limit: Duration) {
        let (deadline, mut seen) = (Instant::now() + limit, Vec::new());
        while !String::from_utf8_lossy(&seen).contains(want) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.frames.recv_timeout(left) {
                Ok(Frame { body: Response::PtyOutput { pty: from, data }, .. }) if from == pty => {
                    // Only the end can still become `want`: searching megabytes again for every chunk takes minutes.
                    seen.drain(..seen.len().saturating_sub(want.len()));
                    seen.extend(data);
                }
                Ok(_) => {}
                Err(_) => panic!("terminal {pty} did not print {want:?} within {limit:?}; it ended with {:?}", String::from_utf8_lossy(&seen)),
            }
        }
    }

    /// Bytes `pty` prints until it has printed `at_least` and then nothing for `quiet`, or far more than a window.
    fn output_until_quiet(&mut self, pty: u32, at_least: usize, quiet: Duration) -> usize {
        let mut bytes = 0;
        while bytes < 8 * PTY_WINDOW
            && let Ok(frame) = self.frames.recv_timeout(if bytes < at_least { Duration::from_secs(30) } else { quiet })
        {
            if let Response::PtyOutput { pty: from, data } = frame.body
                && from == pty
            {
                bytes += data.len();
            }
        }
        bytes
    }
}

/// Mouse reports to a program that is busy: many small chunks that nothing reads.
#[test]
fn a_program_that_does_not_read_its_input_does_not_hold_the_other_terminals() {
    let mut c = Client::new();
    let (busy, quiet) = (c.shell(), c.shell());
    c.input(busy, "stty raw -echo; echo is-$((1+1)); sleep 60\n");
    c.wait_for(busy, "is-2", Duration::from_secs(30));
    for _ in 0..3000 {
        c.input(busy, "\x1b[<35;10;10M");
    }
    c.input(quiet, "echo quiet-$((40+2))\n");
    c.wait_for(quiet, "quiet-42", PROMPT);
}

#[test]
fn a_shell_that_let_go_of_its_terminal_does_not_hold_the_other_terminals() {
    let mut c = Client::new();
    c.send(
        1,
        Request::PtySpawnEx {
            cols: 80,
            rows: 24,
            cwd: None,
            shell: Some("/bin/sh".into()),
            args: Some(vec!["-c".into(), "exec sleep 20 </dev/null >/dev/null 2>&1".into()]),
            env: Vec::new(),
            integration: false,
        },
    );
    let Response::PtySpawned { pty: detached } = c.frames.recv_timeout(Duration::from_secs(30)).unwrap().body else { panic!("spawn") };
    std::thread::sleep(Duration::from_millis(500));
    let started = Instant::now();
    let quiet = c.shell();
    c.input(quiet, "echo quiet-$((40+2))\n");
    c.wait_for(quiet, "quiet-42", PROMPT);
    assert!(started.elapsed() < PROMPT, "opening a terminal waited {:?}", started.elapsed());
    // It can still be closed, and its end is told.
    c.send(0, Request::PtyKill { pty: detached });
    let deadline = Instant::now() + PROMPT;
    while !matches!(c.frames.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("the exit").body, Response::PtyExit { pty, .. } if pty == detached)
    {
    }
}

/// A client that gives receipts gets at most a window of a terminal's output ahead of them, so a flood cannot fill the
/// connection; the other terminals go on, and each receipt lets more through.
#[test]
fn output_waits_for_the_clients_receipts() {
    let mut c = Client::new();
    let (flood, quiet) = (c.shell(), c.shell());
    c.send(0, Request::PtyStatus { pty: 0 });
    c.input(flood, "yes 0123456789\n");
    let first = c.output_until_quiet(flood, PTY_WINDOW, Duration::from_secs(1));
    assert!((PTY_WINDOW..PTY_WINDOW + 64 * 1024).contains(&first), "{first} bytes without a receipt");
    c.input(quiet, "echo quiet-$((40+2))\n");
    c.wait_for(quiet, "quiet-42", PROMPT);
    c.send(0, Request::PtyStatus { pty: flood });
    let more = c.output_until_quiet(flood, PTY_RECEIPT / 2, Duration::from_secs(1));
    assert!((PTY_RECEIPT / 2..PTY_RECEIPT + 64 * 1024).contains(&more), "{more} bytes after one receipt");
}

/// A client from before the receipts never gives one: its terminals are not held.
#[test]
fn output_does_not_wait_for_a_client_that_gives_no_receipts() {
    let mut c = Client::new();
    let pty = c.shell();
    c.input(pty, "yes 0123456789 | head -c 2000000; echo all-$((40+2))\n");
    c.wait_for(pty, "all-42", Duration::from_secs(30));
}

/// Leaving while a terminal waits for a receipt ends the session: its shells are killed and reaped.
#[test]
fn a_session_ends_while_a_terminal_waits_for_a_receipt() {
    let mut c = Client::new();
    let flood = c.shell();
    c.send(0, Request::PtyStatus { pty: 0 });
    c.input(flood, "yes 0123456789\n");
    c.output_until_quiet(flood, PTY_WINDOW, Duration::from_millis(500));
    c.send(0, Request::Bye);
    let deadline = Instant::now() + PROMPT;
    loop {
        match c.frames.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("the session did not end"),
        }
    }
}
