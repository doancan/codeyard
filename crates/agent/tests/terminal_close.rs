//! Closing a terminal with real shells: the shell keeps its history, its background jobs end, a shell that ignores the
//! hang-up is ended after a short while, and nobody waits for any of it.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

test_home::isolate!();

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent::pty::{Pty, Spawn, spawn_with};

/// Far more than any step takes, for a loaded machine.
const LIMIT: Duration = Duration::from_secs(20);

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "waited for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

const PROMPT: &str = "ready> ";

type Output = Arc<Mutex<String>>;

/// A folder of the test's own; the shells get it as their home, so no real start file or history is read or written.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("codeyard-term-close-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Home(std::fs::canonicalize(dir).unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// The pid that a command of the shell wrote to `name`.
    fn pid(&self, name: &str) -> i32 {
        let mut pid = None;
        wait_until(name, || {
            pid = std::fs::read_to_string(self.path(name)).ok().and_then(|s| s.trim().parse().ok());
            pid.is_some()
        });
        pid.unwrap()
    }

    /// Starts `shell`; what it prints is gathered in `Output`.
    fn open(&self, shell: &str, args: &[&str]) -> (Pty, Output) {
        let home = self.0.to_string_lossy().into_owned();
        let env = [("PS1", PROMPT.to_string()), ("HOME", home.clone()), ("ZDOTDIR", home), ("HISTFILE", self.path("history").to_string_lossy().into_owned())];
        let (pty, mut reader) = spawn_with(Spawn {
            cols: 80,
            rows: 24,
            cwd: Some(self.0.to_string_lossy().into_owned()),
            shell: Some(shell.into()),
            args: Some(args.iter().map(|a| a.to_string()).collect()),
            env: env.map(|(k, v)| (k.to_string(), v)).into(),
            integration: false,
        })
        .unwrap();
        let output = Output::default();
        let printed = output.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = reader.read(&mut buf) {
                printed.lock().unwrap().push_str(&String::from_utf8_lossy(&buf[..n]));
            }
        });
        (pty, output)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn closing_keeps_the_history_and_ends_the_jobs(name: &str, shell: &str, args: &[&str]) {
    if !Path::new(shell).is_file() {
        return;
    }
    let home = Home::new(name);
    test_home::keep_zsh_from_asking(&home.0).unwrap();
    // The system's own zshrc names another file.
    std::fs::write(home.path(".zshrc"), "PS1='ready> '\nHISTFILE=$HOME/history\nSAVEHIST=100\nHISTSIZE=100\n").unwrap();
    let (mut pty, output) = home.open(shell, args);
    wait_until("the shell", || output.lock().unwrap().contains(PROMPT));
    let before = output.lock().unwrap().len();
    // The job tells its own pid: until its program runs it is a copy of the shell, which takes a hang-up differently.
    pty.input().write(b"sh -c 'echo $$ > job; exec sleep 300' & echo $$ > shell\r".to_vec()).unwrap();
    let (job, pid) = (home.pid("job"), home.pid("shell"));
    assert!(alive(job) && alive(pid));
    // Back at the prompt: a shell in the middle of a line does not know all its jobs yet.
    wait_until("the prompt", || output.lock().unwrap()[before..].contains(PROMPT));
    let asked = Instant::now();
    pty.kill();
    assert!(asked.elapsed() < Duration::from_millis(500), "closing does not wait");
    drop(pty);
    wait_until("the shell to end", || !alive(pid));
    wait_until("its job to end", || !alive(job));
    let history = std::fs::read_to_string(home.path("history")).unwrap_or_default();
    assert!(history.contains("sleep 300"), "the history of the session is saved: {history:?}");
}

#[test]
fn zsh_saves_its_history_and_ends_its_jobs() {
    closing_keeps_the_history_and_ends_the_jobs("zsh", "/bin/zsh", &["-i"]);
}

#[test]
fn bash_saves_its_history_and_ends_its_jobs() {
    closing_keeps_the_history_and_ends_the_jobs("bash", "/bin/bash", &["--norc", "-i"]);
}

/// A program in front that ignores the hang-up, in a shell that does too: both end after the short while, and only then.
#[test]
fn what_ignores_the_hang_up_is_ended_after_a_short_while() {
    let home = Home::new("stubborn");
    let (mut pty, _) = home.open("/bin/sh", &["-c", "trap '' HUP; echo $$ > shell; sleep 300 & echo $! > child; wait"]);
    let (shell, child) = (home.pid("shell"), home.pid("child"));
    let asked = Instant::now();
    pty.kill();
    wait_until("the shell to end", || pty.try_wait().unwrap().is_some());
    assert!(asked.elapsed() >= Duration::from_secs(1), "it got time to end by itself");
    assert_eq!(pty.try_wait().unwrap(), Some(128 + libc::SIGKILL));
    wait_until("the program to end", || !alive(shell) && !alive(child));
}

/// The program in front is a group of its own under a shell with job control.
#[test]
fn a_program_in_front_that_ignores_the_hang_up_ends_too() {
    let home = Home::new("front");
    let (mut pty, _) = home.open("/bin/bash", &["--norc", "-i"]);
    pty.input().write(b"/bin/sh -c 'trap \"\" HUP; echo $$ > front; while :; do sleep 1; done'\r".to_vec()).unwrap();
    let front = home.pid("front");
    pty.kill();
    drop(pty);
    wait_until("the program in front to end", || !alive(front));
}

/// Through the protocol, as the app closes one: answered at once, the end is told once with its code, and other requests are
/// served meanwhile although the shell takes its time.
#[test]
fn a_closed_terminal_holds_nothing_up_and_its_end_is_told_once() {
    use proto::{Frame, Request, Response};
    let home = Home::new("session");
    let (request_read, mut requests) = std::io::pipe().unwrap();
    let (mut answers, answer_write) = std::io::pipe().unwrap();
    let served = std::thread::spawn(move || agent::serve(request_read, answer_write));
    let mut ask = |id, body: Request| proto::write_frame(&mut requests, &Frame { id, body: &body }).unwrap();
    let mut next = move || proto::read_frame::<Response>(&mut answers).unwrap();
    let line = format!("cd '{}'; trap '' HUP; echo $$ > shell; while :; do sleep 1; done", home.0.display());
    ask(
        1,
        Request::PtySpawnEx {
            cols: 80,
            rows: 24,
            cwd: None,
            shell: Some("/bin/sh".into()),
            args: Some(vec!["-c".into(), line]),
            env: Vec::new(),
            integration: false,
        },
    );
    let pty = loop {
        if let Some(Frame { id: 1, body: Response::PtySpawned { pty } }) = next() {
            break pty;
        }
    };
    home.pid("shell");
    let asked = Instant::now();
    ask(2, Request::PtyKill { pty });
    ask(3, Request::Ping);
    // Said again after a reconnect.
    ask(4, Request::PtyKill { pty });
    let (mut pinged, mut ends) = (None, Vec::new());
    while ends.is_empty() {
        match next().expect("the session goes on") {
            Frame { id: 3, .. } => pinged = Some(asked.elapsed()),
            Frame { body: Response::PtyExit { code, .. }, .. } => ends.push(code),
            _ => {}
        }
    }
    assert!(pinged.expect("answered before the shell ended") < Duration::from_secs(1));
    assert_eq!(ends, [Some(128 + libc::SIGKILL)]);
    ask(5, Request::Ping);
    std::thread::sleep(Duration::from_millis(1200));
    ask(6, Request::Bye);
    drop(ask);
    drop(requests);
    while let Some(frame) = next() {
        assert!(!matches!(frame.body, Response::PtyExit { .. }), "told once");
    }
    let _ = served.join().unwrap();
}
