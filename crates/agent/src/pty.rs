//! Pseudo-terminal: `openpty` + shell. No dependencies (libc), to keep the agent small.

#[cfg(unix)]
use std::fs::File;
use std::io::{self, Write};
#[cfg(unix)]
use std::process::Child;

#[cfg(windows)]
use crate::Locked;

/// What to start in a new terminal.
#[derive(Debug, Clone, Default)]
pub struct Spawn {
    pub cols: u16,
    pub rows: u16,
    pub cwd: Option<String>,
    /// Program (`None`: the user's shell).
    pub shell: Option<String>,
    /// Arguments (`None`: a login shell, `-l`).
    pub args: Option<Vec<String>>,
    /// Added to the environment.
    pub env: Vec<(String, String)>,
    /// Set up shell integration (see `shell_integration`).
    pub integration: bool,
}

/// What is running in a terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub busy: Option<bool>,
    pub name: Option<String>,
    pub cwd: Option<String>,
}

/// Longest program name or folder reported.
#[cfg(unix)]
const MAX_STATUS_TEXT: usize = 1024;

#[cfg(unix)]
fn clip(s: String) -> String {
    s.chars().filter(|c| !c.is_control()).take(MAX_STATUS_TEXT).collect()
}

/// The shells this machine offers: `/etc/shells` (existing, executable, no `nologin`), at most 64.
#[cfg(unix)]
pub fn shells() -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let text = std::fs::read_to_string("/etc/shells").unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.contains("nologin") || out.iter().any(|s| s == line) {
            continue;
        }
        if std::fs::metadata(line).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) {
            out.push(line.to_string());
        }
        if out.len() >= 64 {
            break;
        }
    }
    out
}

#[cfg(windows)]
pub fn shells() -> Vec<String> {
    let mut out = Vec::new();
    for name in ["pwsh.exe", "powershell.exe", "cmd.exe", "wsl.exe"] {
        if std::process::Command::new("where").arg(name).output().is_ok_and(|o| o.status.success()) {
            out.push(name.to_string());
        }
    }
    if let Some(pf) = std::env::var_os("ProgramFiles") {
        let bash = std::path::Path::new(&pf).join("Git").join("bin").join("bash.exe");
        if bash.is_file() {
            out.push(bash.to_string_lossy().into_owned());
        }
    }
    out
}

#[cfg(unix)]
pub struct Pty {
    master: File,
    child: end::Shell,
    /// Keyboard input is written on a separate thread: a full terminal (e.g. a big paste into a stopped shell) must not block the dispatch
    /// thread and the `ptys` lock.
    input: Input,
}

#[cfg(windows)]
pub struct Pty {
    master: std::sync::Arc<std::sync::Mutex<Option<Box<dyn portable_pty::MasterPty + Send>>>>,
    /// Keyboard input is written on a separate thread (see unix `Pty::input`).
    input: Input,
    child: std::sync::Arc<std::sync::Mutex<Box<dyn portable_pty::Child + Send + Sync>>>,
}

#[cfg(unix)]
#[path = "pty_end.rs"]
mod end;
#[cfg(unix)]
pub use end::wait_for_endings;
#[cfg(unix)]
#[path = "pty_front.rs"]
mod front;

#[cfg(windows)]
#[path = "pty_job.rs"]
mod job;

#[cfg(windows)]
mod windows {
    use super::*;
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};

    /// A cursor position report: the answer to the console host's start-up question (`ESC [ 6 n`).
    const CURSOR_REPORT: &[u8] = b"\x1b[1;1R";

    fn size(cols: u16, rows: u16) -> PtySize {
        PtySize { cols: cols.max(1), rows: rows.max(1), pixel_width: 0, pixel_height: 0 }
    }

    pub fn spawn_with(spec: Spawn) -> io::Result<(Pty, Box<dyn io::Read + Send>)> {
        let Spawn { cols, rows, cwd, shell, args, mut env, integration } = spec;
        // The console host the pseudo console starts, and the shell, end with this process (pty_job.rs).
        let hosts = super::job::console_hosts();
        let pair = native_pty_system().openpty(size(cols, rows)).map_err(io::Error::other)?;
        super::job::adopt_new_console_hosts(&hosts);
        let shell = shell
            .filter(|s| !s.is_empty())
            .map(std::ffi::OsString::from)
            .or_else(|| std::env::var_os("COMSPEC"))
            .unwrap_or_else(|| proto::WINDOWS_DEFAULT_SHELL.into());
        // PowerShell started without arguments of its own gets the integration (cmd has no hook for it).
        let args = match (args, integration) {
            (None, true) => crate::shell_integration::powershell_args(&shell.to_string_lossy()).inspect(|_| {
                env.push(("CODEYARD_SHELL_INTEGRATION".into(), "1".into()));
            }),
            (args, _) => args,
        };
        let mut cmd = CommandBuilder::new(shell);
        for a in args.unwrap_or_default() {
            cmd.arg(a);
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        let cwd = cwd.as_deref();
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "codeyard");
        if let Some(dir) = cwd.filter(|d| std::path::Path::new(d).is_dir()) {
            cmd.cwd(dir);
        }
        // Open the streams before spawning, so a setup failure cannot orphan a shell.
        let reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
        let mut writer = pair.master.take_writer().map_err(io::Error::other)?;
        // Ignoring Ctrl+C passes from a process to the ones it starts: had this one been started that way (by a launcher
        // with CREATE_NEW_PROCESS_GROUP, or the relaunch after an update), no program in the terminal would stop on
        // Ctrl+C. Take it normally again before the shell starts.
        unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0) };
        let child = pair.slave.spawn_command(cmd).map_err(io::Error::other)?;
        if let Some(pid) = child.process_id() {
            super::job::adopt(pid);
        }
        let child = std::sync::Arc::new(std::sync::Mutex::new(child));
        drop(pair.slave);
        let master = std::sync::Arc::new(std::sync::Mutex::new(Some(pair.master)));
        let input = Input::start(move |chunk| writer.write_all(chunk).and_then(|()| writer.flush()));
        let (monitor_child, monitor_master, monitor_input) = (child.clone(), master.clone(), input.clone());
        std::thread::spawn(move || {
            loop {
                if !matches!(monitor_child.locked().try_wait(), Ok(None)) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            // The console host asks where the cursor is when it starts (the pseudo console inherits the cursor) and waits
            // for the answer, which the terminal on the other end gives. A terminal closed before it answered (closed at
            // once, or never shown) left a host that never ended; on Windows 10 and Server 2022 it then spun at a full
            // core. The shell has ended here and the pseudo console closes next, so an answer it did not need is read by no one.
            let _ = monitor_input.write(CURSOR_REPORT.to_vec());
            // ConPTY keeps its output pipe open until the pseudo-console closes,
            // even after the shell exits. Close it while the output thread drains.
            let master = monitor_master.locked().take();
            drop(master);
        });
        Ok((Pty { master, input, child }, reader))
    }

    /// How long the programs in a closed terminal get to end by themselves. Windows ends them itself after five seconds.
    const GRACE: std::time::Duration = std::time::Duration::from_secs(2);

    /// Closing the pseudo console is the hang-up of Windows: every program in it gets the close event (a shell saves its
    /// history then) and ends. The shell is ended by force when it is still there after `GRACE`. On a thread of its own:
    /// closing can wait for the console host.
    pub fn end(pty: &Pty) {
        let Some(master) = pty.master.locked().take() else { return };
        // The console host may still wait for this answer (see the monitor in `spawn_with`).
        let _ = pty.input.write(CURSOR_REPORT.to_vec());
        let child = pty.child.clone();
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + GRACE;
            // Its own thread too: a console host that does not let go must not hold up the end by force.
            std::thread::spawn(move || drop(master));
            while matches!(child.locked().try_wait(), Ok(None)) {
                if std::time::Instant::now() >= deadline {
                    let _ = child.locked().kill();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        });
    }

    pub fn resize(pty: &Pty, cols: u16, rows: u16) -> io::Result<()> {
        let master = pty.master.locked();
        master.as_ref().ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?.resize(size(cols, rows)).map_err(io::Error::other)
    }
}

#[cfg(windows)]
pub use windows::{resize, spawn_with};

#[cfg(unix)]
mod imp {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    use super::*;

    fn winsize(cols: u16, rows: u16) -> libc::winsize {
        libc::winsize { ws_row: rows.max(1), ws_col: cols.max(1), ws_xpixel: 0, ws_ypixel: 0 }
    }

    /// Start the shell; the returned `Output` is for reading what it prints.
    pub fn spawn_with(spec: Spawn) -> io::Result<(Pty, front::Output)> {
        let Spawn { cols, rows, cwd, shell, args, mut env, integration } = spec;
        let (cwd, shell) = (cwd.as_deref(), shell.as_deref());
        let (mut master, mut slave) = (0, 0);
        let mut ws = winsize(cols, rows);
        // SAFETY: `master`, `slave` and `ws` are valid for the call. Null name and termios mean "don't return a name" and "default
        // termios". `&mut ws` coerces to whichever pointer mutability this platform's libc declares, so no cast is needed.
        // Linux's libc declares the window size `*const`, macOS's `*mut`: clippy sees only the one it is run on.
        #[allow(clippy::unnecessary_mut_passed)]
        let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut ws) };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: openpty succeeded, so both are open fds that nothing else owns; ownership moves to the OwnedFds.
        let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        // The shell must not inherit the master (other children spawned meanwhile would keep the pty open). The slave ends are
        // dup2'd onto 0-2 in the child, which clears the flag on the copies.
        for fd in [&master, &slave] {
            // SAFETY: the fd is open (owned by `fd`); F_SETFD only changes the descriptor flags.
            unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(fd), libc::F_SETFD, libc::FD_CLOEXEC) };
        }

        let shell = shell.map(str::to_string).or_else(|| std::env::var("SHELL").ok()).unwrap_or_else(|| "/bin/sh".into());
        // A login shell with integration: the shell's own way to load the hook scripts.
        let args = match (args, integration) {
            (None, true) => crate::shell_integration::setup(&shell, &mut env),
            (args, _) => args,
        };
        let mut cmd = Command::new(&shell);
        match args {
            Some(args) => cmd.args(args),
            None => cmd.arg("-l"),
        };
        cmd.envs(env);
        cmd.env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("TERM_PROGRAM", "codeyard")
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        if let Some(dir) = cwd.filter(|d| std::path::Path::new(d).is_dir()) {
            cmd.current_dir(dir);
        }
        // SAFETY: the closure runs between fork and exec, so it may only make async-signal-safe calls: setsid and ioctl are, and
        // `last_os_error` reads errno without allocating. It captures nothing.
        unsafe {
            cmd.pre_exec(|| {
                // New session + this PTY as controlling terminal: so Ctrl+C and job control work.
                if libc::setsid() < 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                reset_signals();
                Ok(())
            });
        }
        #[cfg(debug_assertions)]
        crate::home_guard::check(&cmd)?;
        let child = cmd.spawn()?;
        // `setsid` made the shell the leader of its own session and process group.
        crate::guard::pty_started(child.id());
        attach(child, File::from(master), File::try_clone)
    }

    /// What a program in a new terminal expects of its signals: default actions and none blocked. An application started from
    /// a background job (`cmd &` in a script, `nohup`) inherits `SIGINT` and `SIGQUIT` as ignored, and an ignored signal stays
    /// ignored through `exec`: without this, Ctrl+C in the terminal stops nothing. Only async-signal-safe calls (`signal`,
    /// `sigemptyset`, `sigprocmask`), as the code between fork and exec requires.
    pub(super) fn reset_signals() {
        // SAFETY: plain libc calls on a stack-local set; the result of each is irrelevant (a failure leaves the inherited state).
        unsafe {
            for sig in [libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGHUP, libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU, libc::SIGALRM] {
                libc::signal(sig, libc::SIG_DFL);
            }
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        }
    }

    /// Give the started shell its reader and writer threads. If a handle cannot be made (out of file descriptors), the shell is
    /// stopped and reaped here: it is not yet owned by a `Pty`, whose `Drop` would otherwise do it.
    pub(super) fn attach(mut child: Child, master: File, try_clone: impl Fn(&File) -> io::Result<File>) -> io::Result<(Pty, front::Output)> {
        let (reader, mut writer) = match try_clone(&master).and_then(|reader| Ok((reader, try_clone(&master)?))) {
            Ok(handles) => handles,
            Err(e) => {
                crate::guard::forget(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        let output = front::Output::new(reader, child.id() as libc::pid_t);
        Ok((Pty { master, child: end::Shell::new(child), input: Input::start(move |chunk| writer.write_all(chunk)) }, output))
    }

    pub fn resize(pty: &Pty, cols: u16, rows: u16) -> io::Result<()> {
        let ws = winsize(cols, rows);
        let fd = std::os::fd::AsRawFd::as_raw_fd(&pty.master);
        // SAFETY: `fd` is the open master, and `&ws` points to a live winsize, which is what TIOCSWINSZ reads.
        if unsafe { libc::ioctl(fd, libc::TIOCSWINSZ as _, &ws) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(unix)]
pub use imp::{resize, spawn_with};

/// A login shell (the agent's own tests and the old request).
#[cfg(test)]
pub fn spawn(cols: u16, rows: u16, cwd: Option<&str>, shell: Option<&str>) -> io::Result<(Pty, impl io::Read)> {
    spawn_with(Spawn { cols, rows, cwd: cwd.map(str::to_string), shell: shell.map(str::to_string), ..Spawn::default() })
}

/// Input a terminal's program has not read yet, at most: typing, mouse reports and pastes far beyond what anyone sends to a
/// busy program. A paste of any size still goes in whole as long as less than this waits before it.
const INPUT_LIMIT: usize = 16 * 1024 * 1024;

/// The terminal's input queue, to write to without holding the table of terminals. Writing never waits: the thread that
/// queues input serves every terminal of the session.
#[derive(Clone)]
pub struct Input {
    queue: std::sync::mpsc::Sender<Vec<u8>>,
    waiting: std::sync::Arc<Waiting>,
}

#[derive(Default)]
struct Waiting {
    /// Bytes queued and not yet taken by the terminal.
    bytes: std::sync::atomic::AtomicUsize,
    /// Input was refused and the program has not made room since.
    refused: std::sync::atomic::AtomicBool,
}

/// Why input was not queued.
#[derive(Debug, PartialEq, Eq)]
pub enum InputError {
    /// The program is not reading and `INPUT_LIMIT` bytes wait for it. `first`: nothing was refused since it last made room.
    Full { first: bool },
    /// The terminal has ended.
    Closed,
}

impl Input {
    /// A queue whose input a thread of its own hands to `write` in order, until `write` fails.
    pub(crate) fn start(mut write: impl FnMut(&[u8]) -> io::Result<()> + Send + 'static) -> Self {
        use std::sync::atomic::Ordering;
        let (queue, chunks) = std::sync::mpsc::channel::<Vec<u8>>();
        let waiting = std::sync::Arc::new(Waiting::default());
        let taken = waiting.clone();
        std::thread::spawn(move || {
            while let Ok(chunk) = chunks.recv() {
                if write(&chunk).is_err() {
                    break;
                }
                taken.bytes.fetch_sub(chunk.len(), Ordering::Relaxed);
            }
        });
        Input { queue, waiting }
    }

    /// Queue `data` whole, or refuse it whole.
    pub fn write(&self, data: Vec<u8>) -> Result<(), InputError> {
        use std::sync::atomic::Ordering;
        if self.waiting.bytes.load(Ordering::Relaxed) >= INPUT_LIMIT {
            return Err(InputError::Full { first: !self.waiting.refused.swap(true, Ordering::Relaxed) });
        }
        self.waiting.refused.store(false, Ordering::Relaxed);
        self.waiting.bytes.fetch_add(data.len(), Ordering::Relaxed);
        self.queue.send(data).map_err(|_| InputError::Closed)
    }
}

impl Pty {
    /// Its input queue (the writer thread feeds the terminal from it).
    pub fn input(&self) -> Input {
        self.input.clone()
    }

    /// The foreground program and the shell's folder.
    #[cfg(unix)]
    pub fn status(&self) -> Status {
        let shell = self.child.id();
        let fd = std::os::fd::AsRawFd::as_raw_fd(&self.master);
        // SAFETY: `fd` is the open master of this terminal; tcgetpgrp only reads its foreground process group.
        let fg = unsafe { libc::tcgetpgrp(fd) };
        let busy = (fg > 0).then_some(fg != shell);
        let name = busy.filter(|b| *b).and_then(|_| process_name(fg)).map(clip);
        Status { busy, name, cwd: process_cwd(shell).map(clip) }
    }

    #[cfg(windows)]
    pub fn status(&self) -> Status {
        Status::default()
    }

    /// End what runs in the terminal, as closing its window does everywhere: a hang-up, which lets the shell save its history
    /// and pass it on to its jobs, and the end by force for what is still there after a short while. Never waits; asking
    /// again changes nothing.
    pub fn kill(&mut self) {
        #[cfg(unix)]
        self.child.end(&self.master);
        #[cfg(windows)]
        windows::end(self);
    }

    /// The exit code once the shell has ended, without waiting for it: a shell can close its terminal and go on running.
    pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
        #[cfg(unix)]
        {
            self.child.try_wait()
        }
        #[cfg(windows)]
        {
            Ok(self.child.locked().try_wait()?.map(|s| s.exit_code() as i32))
        }
    }

    /// Exit code (called after the read end closes).
    #[cfg(test)]
    pub fn wait(&mut self) -> Option<i32> {
        #[cfg(unix)]
        {
            loop {
                match self.child.try_wait() {
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
                    ended => return ended.ok().flatten(),
                }
            }
        }
        #[cfg(windows)]
        {
            self.child.locked().wait().ok().map(|s| s.exit_code() as i32)
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // A closed session leaves no shell behind, not even as a zombie: a thread of its own sees to its end.
        self.kill();
    }
}

#[cfg(target_os = "linux")]
fn process_name(pid: libc::pid_t) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(target_os = "linux")]
fn process_cwd(pid: libc::pid_t) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok().map(|p| p.to_string_lossy().into_owned())
}

#[cfg(target_os = "macos")]
fn process_name(pid: libc::pid_t) -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: `buf` is a writable buffer of the given size; proc_name writes at most that many bytes and returns the length.
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

#[cfg(target_os = "macos")]
fn process_cwd(pid: libc::pid_t) -> Option<String> {
    // SAFETY: an all-zero proc_vnodepathinfo is a valid value of this plain C struct.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: `info` is writable and `size` is its exact size, as PROC_PIDVNODEPATHINFO expects.
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&mut info as *mut libc::proc_vnodepathinfo).cast(), size) };
    if n != size {
        return None;
    }
    let path = &info.pvi_cdir.vip_path;
    // SAFETY: the kernel fills `vip_path` with a NUL-terminated C string inside the array.
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(path.as_ptr().cast::<u8>(), std::mem::size_of_val(path)) };
    let end = bytes.iter().position(|b| *b == 0)?;
    Some(String::from_utf8_lossy(&bytes[..end]).into_owned()).filter(|s| !s.is_empty())
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn process_name(_: libc::pid_t) -> Option<String> {
    None
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn process_cwd(_: libc::pid_t) -> Option<String> {
    None
}

#[cfg(test)]
mod input_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn input_is_refused_at_the_limit_and_taken_again_once_the_program_reads() {
        let (written, seen) = std::sync::mpsc::channel();
        let (read, turn) = std::sync::mpsc::channel::<()>();
        let input = Input::start(move |chunk| {
            turn.recv().map_err(io::Error::other)?;
            written.send(chunk.len()).map_err(io::Error::other)
        });
        input.write(vec![0; INPUT_LIMIT - 1]).unwrap();
        // Less than the limit waits, so a paste of any size goes in whole.
        input.write(vec![1; INPUT_LIMIT]).unwrap();
        assert_eq!(input.write(vec![2]), Err(InputError::Full { first: true }));
        assert_eq!(input.write(vec![2]), Err(InputError::Full { first: false }), "told once");
        let limit = Duration::from_secs(10);
        for expected in [INPUT_LIMIT - 1, INPUT_LIMIT] {
            read.send(()).unwrap();
            assert_eq!(seen.recv_timeout(limit).unwrap(), expected);
        }
        // The count follows the write, on the queue's thread.
        let deadline = Instant::now() + limit;
        while input.write(vec![3; 7]).is_err() {
            assert!(Instant::now() < deadline, "input must be taken again");
            std::thread::sleep(Duration::from_millis(5));
        }
        read.send(()).unwrap();
        assert_eq!(seen.recv_timeout(limit).unwrap(), 7, "refused input was not queued");
    }

    #[test]
    fn input_to_an_ended_terminal_is_told_apart() {
        let input = Input::start(|_| Err(io::ErrorKind::BrokenPipe.into()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while input.write(vec![0]) != Err(InputError::Closed) {
            assert!(Instant::now() < deadline, "the queue must close");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Read;

    fn wait_for(p: &Pty, what: &str, want: impl Fn(&Status) -> bool) -> Status {
        let start = std::time::Instant::now();
        loop {
            let s = p.status();
            if want(&s) {
                return s;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(10), "{what}: {s:?}");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[test]
    fn the_foreground_program_and_the_folder_are_reported() {
        let dir = std::env::temp_dir().join(format!("codeyard-pty-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(dir).unwrap().to_string_lossy().into_owned();
        let spec = Spawn {
            cols: 80,
            rows: 24,
            cwd: Some(dir.clone()),
            shell: Some("/bin/sh".into()),
            args: Some(Vec::new()),
            env: vec![("CODEYARD_T".into(), "1".into())],
            integration: false,
        };
        let (mut p, mut reader) = spawn_with(spec).unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while reader.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        let idle = wait_for(&p, "idle shell", |s| s.busy == Some(false));
        assert_eq!(idle.cwd.as_deref(), Some(dir.as_str()), "the shell's folder");
        p.input().write(b"sleep 30\n".to_vec()).unwrap();
        let busy = wait_for(&p, "a program in the foreground", |s| s.busy == Some(true));
        assert_eq!(busy.name.as_deref(), Some("sleep"));
        p.kill();
    }

    #[test]
    fn a_shell_ended_by_a_signal_reports_128_plus_the_signal() {
        let args = Some(vec!["-c".into(), "kill -KILL $$".into()]);
        let (mut p, _reader) = spawn_with(Spawn { cols: 80, rows: 24, shell: Some("/bin/sh".into()), args, ..Spawn::default() }).unwrap();
        assert_eq!(p.wait(), Some(128 + libc::SIGKILL), "same code as a killed process in proc.rs");
    }

    /// A program started by a background job has `SIGINT` ignored, and an ignored signal survives `exec`. The shell of a
    /// terminal must still be stopped by it, or Ctrl+C does nothing in that terminal.
    #[test]
    fn a_terminal_gets_default_signals_even_when_the_app_ignores_sigint() {
        let spec =
            Spawn { cols: 80, rows: 24, shell: Some("/bin/sh".into()), args: Some(vec!["-c".into(), "kill -INT $$; echo alive".into()]), ..Spawn::default() };
        // SAFETY: only this test's window of the process runs with SIGINT ignored; it is put back right after the spawn.
        let before = unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
        let started = spawn_with(spec);
        unsafe { libc::signal(libc::SIGINT, before) };
        let (mut p, mut reader) = started.unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while reader.read(&mut buf).is_ok_and(|n| n > 0) {}
        });
        assert_eq!(p.wait(), Some(128 + libc::SIGINT), "the shell was stopped by the signal instead of ignoring it");
    }

    #[test]
    fn a_shell_is_reaped_when_its_terminal_handles_cannot_be_made() {
        let child = std::process::Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = child.id() as libc::pid_t;
        let master = File::open("/dev/null").unwrap();
        let failing = |_: &File| Err(io::Error::from_raw_os_error(libc::EMFILE));
        assert!(imp::attach(child, master, failing).is_err());
        // SAFETY: signal 0 only checks that the process exists.
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        assert!(!alive, "the shell must be killed and reaped, not left as a zombie");
    }

    #[test]
    fn listed_shells_exist() {
        for s in shells() {
            assert!(std::path::Path::new(&s).is_file(), "{s}");
        }
    }
}
