//! Running commands (git) and piped long-lived processes (language servers).
//! If no program path is given, it is looked up through the user's login shell: when the app
//! is launched from the Dock or an ssh command, PATH does not include
//! directories like ~/.cargo/bin.

use std::io::{self, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(windows)]
#[path = "proc_job.rs"]
mod job;

/// Cap on one command's output (a huge `git diff`).
const MAX_OUTPUT: u64 = 32 * 1024 * 1024;

/// Extra environment for every `git` this process starts (the app sets the askpass bridge here, so a server that wants a login can
/// ask in the window). Only the local agent shares the process with the app; an agent on another machine never sees it.
static GIT_ENV: std::sync::OnceLock<Vec<(String, std::ffi::OsString)>> = std::sync::OnceLock::new();

/// Set once; later calls are ignored.
pub fn set_git_env(env: Vec<(String, std::ffi::OsString)>) {
    let _ = GIT_ENV.set(env);
}

fn is_git(program: &str) -> bool {
    std::path::Path::new(program).file_stem().is_some_and(|name| name == "git")
}

/// If `cwd` is given it must exist: otherwise silently running the command in the agent's own directory (`$HOME` over ssh) would, for example, run `git`
/// against a different repository.
pub fn command(program: &str, args: &[String], cwd: Option<&str>) -> std::io::Result<Command> {
    #[cfg(unix)]
    let mut cmd = if program.contains('/') {
        Command::new(program)
    } else {
        login_command(&std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into()), program)
    };
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        // Command searches .exe automatically, but language servers installed by npm
        // commonly use .cmd launchers. Let Rust quote batch-file arguments safely.
        let resolved = resolve_program(program);
        let mut c = Command::new(resolved);
        c.creation_flags(0x08000000); // CREATE_NO_WINDOW: no console flash for Git/LSP.
        c
    };
    #[cfg(windows)]
    let args = match args {
        // `cmd /C line`: cmd reads its command line itself, not by the C rules Rust quotes arguments with (a `\"` would
        // reach it as is). The line goes over untouched; `/S` keeps every quote inside the outer pair.
        [flag, line] if flag.eq_ignore_ascii_case("/c") && is_cmd(program) => {
            std::os::windows::process::CommandExt::raw_arg(&mut cmd, format!("/D /S /C \"{line}\""));
            &[]
        }
        _ => args,
    };
    cmd.args(args);
    if let Some(dir) = cwd {
        if !std::path::Path::new(dir).is_dir() {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, format!("the working directory {dir} does not exist")));
        }
        cmd.current_dir(dir);
    }
    // Keep git's own pager/colors/prompts from kicking in.
    cmd.env("GIT_TERMINAL_PROMPT", "0").env("GIT_PAGER", "cat").env("LC_ALL", "C");
    if let Some(env) = GIT_ENV.get().filter(|_| is_git(program)) {
        cmd.envs(env.iter().map(|(key, value)| (key, value)));
    }
    Ok(cmd)
}

/// `cmd`, `cmd.exe` or a path to it.
#[cfg(windows)]
fn is_cmd(program: &str) -> bool {
    let path = std::path::Path::new(program);
    path.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("cmd")) && path.extension().is_none_or(|e| e.eq_ignore_ascii_case("exe"))
}

#[cfg(windows)]
fn resolve_program(program: &str) -> std::path::PathBuf {
    let path = std::path::Path::new(program);
    if path.extension().is_none() {
        let dirs: Vec<_> = if path.components().count() > 1 {
            vec![std::path::PathBuf::new()]
        } else {
            std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default()
        };
        for dir in dirs {
            for extension in ["exe", "com", "cmd", "bat"] {
                let candidate = dir.join(path).with_extension(extension);
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }
    path.to_path_buf()
}

pub struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Longest time for a single command: killed if exceeded (a hung network operation, git asking for credentials).
/// Only a safety net; normally we return when the command finishes.
pub const EXEC_TIMEOUT: Duration = Duration::from_secs(600);

/// Grace period for collecting data left in the pipes after the command finishes. Background processes
/// the command started (a daemon in the login shell's profile, git's
/// background maintenance) may keep the pipes open: if we waited for EOF, `exec` would wait as long as that process lives.
const DRAIN_GRACE: Duration = Duration::from_millis(100);

/// Run and wait for it to finish. If `stdin` is given, it is written and closed.
pub fn exec(program: &str, args: &[String], cwd: Option<&str>, stdin: Option<Vec<u8>>) -> io::Result<Output> {
    exec_with_timeout(program, args, cwd, stdin, EXEC_TIMEOUT)
}

/// A stdio handle requested with `Stdio::piped()`; `None` is not expected, but is an error rather than a panic.
fn piped<T>(handle: Option<T>) -> io::Result<T> {
    handle.ok_or_else(|| io::Error::other("child stdio was not piped"))
}

/// How long a command that ran out of time gets to clean up after a polite stop before it is killed.
#[cfg(unix)]
const TERM_GRACE: Duration = Duration::from_secs(3);

/// Stops a command that ran out of time, and everything it started (its process group). It is asked to end first: git then
/// removes its lock files (`index.lock`, ref locks), which a kill leaves behind to fail every later command; whatever is still
/// running after `TERM_GRACE`, or ignores the request, is killed.
#[cfg(unix)]
fn stop_group(child: &mut std::process::Child) {
    let group = -(child.id() as i32);
    // SAFETY: kill has no memory-safety preconditions; a negative pid names the group this child leads.
    unsafe { libc::kill(group, libc::SIGTERM) };
    let until = Instant::now() + TERM_GRACE;
    while Instant::now() < until && child.try_wait().ok().flatten().is_none() {
        std::thread::sleep(Duration::from_millis(10));
    }
    // SAFETY: as above. Nothing is left to find when everything ended by itself.
    unsafe { libc::kill(group, libc::SIGKILL) };
    let _ = child.kill();
    let _ = child.wait();
}

pub fn exec_with_timeout(program: &str, args: &[String], cwd: Option<&str>, stdin: Option<Vec<u8>>, timeout: Duration) -> io::Result<Output> {
    exec_cancellable(program, args, cwd, stdin, timeout, &AtomicBool::new(false))
}

/// `exec_with_timeout` that also stops when `cancel` is set (the client gave up waiting): the command and what it started are
/// stopped as on a timeout, and the error is `Interrupted`.
pub fn exec_cancellable(
    program: &str,
    args: &[String],
    cwd: Option<&str>,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<Output> {
    let mut cmd = command(program, args, cwd)?;
    // Its own process group, so a timeout can stop what the command started (git's ssh, a hook) and not only the command.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    // Its own job, assigned before the command runs, so a timeout can stop what the command started on Windows too.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    }
    let mut child = cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    #[cfg(windows)]
    let job = match job::Job::attach(&child) {
        Ok(job) => job,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    if let Some(data) = stdin {
        let mut w = piped(child.stdin.take())?;
        std::thread::spawn(move || {
            let _ = w.write_all(&data);
        });
    }
    let stdout = piped(child.stdout.take())?;
    let stderr = piped(child.stderr.take())?;
    match collect(&mut child, stdout, stderr, timeout, cancel) {
        Ok((stdout, stderr, status)) => {
            // What a finished command left running (a daemon it started) is not ours to stop, as on Unix.
            #[cfg(windows)]
            let _ = job.release();
            Ok(Output { code: exit_code(status), stdout, stderr })
        }
        Err(error) => {
            #[cfg(unix)]
            stop_group(&mut child);
            #[cfg(windows)]
            stop_job(&mut child, job);
            Err(error)
        }
    }
}

/// Stops a command that ran out of time or was cancelled, and everything it started: ending the job ends them all.
#[cfg(windows)]
fn stop_job(child: &mut std::process::Child, job: job::Job) {
    drop(job);
    let _ = child.kill();
    let _ = child.wait();
}

/// Why `collect` gave up: the time ran out, or the client no longer wants the answer.
fn stopped(timeout: Duration, cancel: &AtomicBool) -> io::Error {
    if cancel.load(Ordering::Acquire) {
        io::Error::new(io::ErrorKind::Interrupted, "cancelled")
    } else {
        io::Error::new(io::ErrorKind::TimedOut, format!("timed out after {} s", timeout.as_secs()))
    }
}

/// Read both pipes together (so one filling up doesn't stall the child); when the child exits, drain the remaining data
/// and return, even if the pipes stay open in another process.
#[cfg(unix)]
fn collect(
    child: &mut Child,
    stdout: std::process::ChildStdout,
    stderr: std::process::ChildStderr,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<(Vec<u8>, Vec<u8>, std::process::ExitStatus)> {
    use std::os::fd::AsRawFd;
    let fds = [stdout.as_raw_fd(), stderr.as_raw_fd()];
    for fd in fds {
        // SAFETY: `fd` belongs to `stdout`/`stderr`, which outlive this function body, so it is open; fcntl on an open fd only reads
        // and rewrites the status flags (no memory is passed).
        unsafe { libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK) };
    }
    let mut bufs = [Vec::new(), Vec::new()];
    let mut open = [true, true];
    let started = Instant::now();
    let mut exited: Option<(std::process::ExitStatus, Instant)> = None;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        // Finished and the pipes closed (normal path), or the grace period expired after finishing.
        if let Some((status, at)) = exited
            && (!open[0] && !open[1] || at.elapsed() >= DRAIN_GRACE)
        {
            return Ok((std::mem::take(&mut bufs[0]), std::mem::take(&mut bufs[1]), status));
        }
        if exited.is_none() && (started.elapsed() >= timeout || cancel.load(Ordering::Acquire)) {
            return Err(stopped(timeout, cancel));
        }
        let mut pfds: Vec<libc::pollfd> = (0..2).filter(|&i| open[i]).map(|i| libc::pollfd { fd: fds[i], events: libc::POLLIN, revents: 0 }).collect();
        // SAFETY: `pfds` is a live, non-empty Vec of initialised `pollfd`s and the count passed is its length; the fds stay
        // open because `stdout`/`stderr` are still owned here.
        let ready = if pfds.is_empty() { 0 } else { unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, 20) } };
        if pfds.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        if ready > 0 {
            for pfd in &pfds {
                if pfd.revents == 0 {
                    continue;
                }
                let i = if pfd.fd == fds[0] { 0 } else { 1 };
                loop {
                    // SAFETY: `chunk` is writable for `chunk.len()` bytes (the count passed), and the fd is open (see above).
                    let n = unsafe { libc::read(fds[i], chunk.as_mut_ptr().cast(), chunk.len()) };
                    if n > 0 {
                        if (bufs[i].len() as u64) < MAX_OUTPUT {
                            bufs[i].extend_from_slice(&chunk[..n as usize]);
                        }
                    } else if n == 0 {
                        open[i] = false; // EOF
                        break;
                    } else {
                        let e = io::Error::last_os_error();
                        if e.kind() != io::ErrorKind::WouldBlock && e.kind() != io::ErrorKind::Interrupted {
                            open[i] = false;
                        }
                        break;
                    }
                }
            }
        }
        if exited.is_none()
            && let Some(status) = child.try_wait()?
        {
            exited = Some((status, Instant::now()));
        }
    }
}

#[cfg(windows)]
fn collect(
    child: &mut Child,
    mut stdout: std::process::ChildStdout,
    mut stderr: std::process::ChildStderr,
    timeout: Duration,
    cancel: &AtomicBool,
) -> io::Result<(Vec<u8>, Vec<u8>, std::process::ExitStatus)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED};
    use windows_sys::Win32::System::Pipes::PeekNamedPipe;

    let mut bufs = [Vec::new(), Vec::new()];
    let mut open = [true, true];
    let started = Instant::now();
    let mut exited: Option<(std::process::ExitStatus, Instant)> = None;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        if let Some((status, at)) = exited
            && (!open[0] && !open[1] || at.elapsed() >= DRAIN_GRACE)
        {
            return Ok((std::mem::take(&mut bufs[0]), std::mem::take(&mut bufs[1]), status));
        }
        if exited.is_none() && (started.elapsed() >= timeout || cancel.load(Ordering::Acquire)) {
            return Err(stopped(timeout, cancel));
        }
        let mut read_any = false;
        for i in 0..2 {
            if !open[i] {
                continue;
            }
            let handle = if i == 0 { stdout.as_raw_handle() } else { stderr.as_raw_handle() };
            let mut available = 0;
            // SAFETY: `handle` comes from `stdout`/`stderr`, still owned here, so it is an open pipe handle. The null out-pointers
            // are the documented way to skip those outputs; `available` is a valid u32. Peeking first means neither stream can
            // block the other or bypass the timeout.
            if unsafe { PeekNamedPipe(handle, std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut available, std::ptr::null_mut()) } == 0 {
                let error = io::Error::last_os_error();
                if matches!(error.raw_os_error(), Some(e) if e == ERROR_BROKEN_PIPE as i32 || e == ERROR_PIPE_NOT_CONNECTED as i32) {
                    open[i] = false;
                    continue;
                }
                return Err(error);
            }
            let count = (available as usize).min(chunk.len());
            if count > 0 {
                read_any = true;
                let n = if i == 0 { stdout.read(&mut chunk[..count])? } else { stderr.read(&mut chunk[..count])? };
                if n == 0 {
                    open[i] = false;
                }
                let keep = n.min((MAX_OUTPUT as usize).saturating_sub(bufs[i].len()));
                bufs[i].extend_from_slice(&chunk[..keep]);
            }
        }
        if exited.is_none()
            && let Some(status) = child.try_wait()?
        {
            exited = Some((status, Instant::now()));
        }
        if !read_any {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// `program` found through the user's login shell, so it sees the `PATH` their shell setup builds. The program and its
/// arguments are passed as arguments, never inside the script, so nothing needs quoting. fish has no `$0` / `$@`
/// (`$argv` instead); a shell that is neither gets `/bin/sh`, which still reads the login profile.
#[cfg(unix)]
fn login_command(shell: &str, program: &str) -> Command {
    let name = std::path::Path::new(shell).file_name().map(|n| n.to_string_lossy().trim_start_matches('-').to_string()).unwrap_or_default();
    let (shell, script) = match name.as_str() {
        "fish" => (shell, "exec $argv"),
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "mksh" | "ash" | "yash" | "posh" => (shell, "exec \"$0\" \"$@\""),
        _ => ("/bin/sh", "exec \"$0\" \"$@\""),
    };
    let mut c = Command::new(shell);
    c.args(["-lc", script, program]);
    c
}

/// Long-lived process: written to via stdin, read via stdout (stderr is discarded). On Unix it leads its own process
/// group, so stopping it also stops what it started (a test runner's test binaries, an adapter's debuggee).
pub struct Proc {
    child: Child,
    waited: bool,
    /// Queue for the thread that writes to stdin: a stopped process's full pipe buffer must not block `write` (and with it the dispatch
    /// thread, `ProcKill`).
    input: Option<std::sync::mpsc::SyncSender<Vec<u8>>>,
    #[cfg(windows)]
    _job: job::Job,
}

pub fn spawn(program: &str, args: &[String], cwd: Option<&str>) -> io::Result<(Proc, impl Read + Send + 'static)> {
    let mut cmd = command(program, args, cwd)?;
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let (proc, stdout) = spawn_owned(cmd)?;
    Ok((proc, piped(stdout)?))
}

/// The user's shell, or `/bin/sh`.
#[cfg(unix)]
fn user_shell() -> String {
    std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into())
}

/// A task: `TaskCommand` as given, `env` applied in order, stdout and stderr written to one pipe so the reader sees them
/// interleaved as the program wrote them. Standard input is closed. Nothing is added to the environment.
pub fn spawn_task(task: &proto::TaskCommand, cwd: Option<&str>, env: &[(String, Option<String>)]) -> io::Result<(Proc, impl Read + Send + 'static)> {
    let mut cmd = match task {
        proto::TaskCommand::Process { program, args } => {
            #[cfg(unix)]
            let mut c = if program.contains('/') { Command::new(program) } else { login_command(&user_shell(), program) };
            #[cfg(windows)]
            let mut c = Command::new(resolve_program(program));
            c.args(args);
            c
        }
        proto::TaskCommand::Shell { shell, args, line } => {
            #[cfg(unix)]
            {
                let mut c = Command::new(shell.clone().unwrap_or_else(user_shell));
                c.args(args.clone().unwrap_or_else(|| vec!["-l".into(), "-c".into()])).arg(line);
                c
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let program = shell.clone().unwrap_or_else(|| "cmd.exe".into());
                let cmd_exe = std::path::Path::new(&program).file_name().is_some_and(|n| n.eq_ignore_ascii_case("cmd.exe") || n.eq_ignore_ascii_case("cmd"));
                let mut c = Command::new(resolve_program(&program));
                if cmd_exe {
                    // cmd.exe parses its own command line: the line goes in verbatim, not re-quoted by Command.
                    for a in args.clone().unwrap_or_else(|| vec!["/d".into(), "/s".into(), "/c".into()]) {
                        c.raw_arg(a);
                    }
                    c.raw_arg(format!("\"{line}\""));
                } else {
                    c.args(args.clone().unwrap_or_else(|| vec!["-Command".into()])).arg(line);
                }
                c
            }
        }
    };
    if let Some(dir) = cwd {
        if !std::path::Path::new(dir).is_dir() {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("the working directory {dir} does not exist")));
        }
        cmd.current_dir(dir);
    }
    for (key, value) in env {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
    let (reader, writer) = io::pipe()?;
    cmd.stdin(Stdio::null()).stdout(writer.try_clone()?).stderr(writer);
    let (proc, _) = spawn_owned(cmd)?;
    // `cmd` (and with it the parent's copies of the write end) is gone: the reader ends when the last child closes it.
    Ok((proc, reader))
}

/// Spawn in an owned process group / job. Returns the child's stdout if it was piped.
fn spawn_owned(mut cmd: Command) -> io::Result<(Proc, Option<std::process::ChildStdout>)> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
        // Assign ownership before any user code can run or create descendants.
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    }
    let mut child = cmd.spawn()?;
    drop(cmd);
    #[cfg(unix)]
    crate::guard::task_started(child.id());
    #[cfg(windows)]
    let job = match job::Job::attach(&child) {
        Ok(job) => job,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(512);
    std::thread::spawn(move || {
        let Some(mut stdin) = stdin else { return };
        while let Ok(chunk) = rx.recv() {
            if stdin.write_all(&chunk).and_then(|_| stdin.flush()).is_err() {
                break;
            }
        }
        // When the queue closes (`wait`/`drop`) `stdin` is dropped: the process sees EOF.
    });
    Ok((
        Proc {
            child,
            waited: false,
            input: Some(tx),
            #[cfg(windows)]
            _job: job,
        },
        stdout,
    ))
}

impl Proc {
    /// Enqueue; never blocks. `WouldBlock` if the process isn't reading and the queue (512 chunks) is full.
    pub fn write(&mut self, data: &[u8]) -> io::Result<()> {
        use std::sync::mpsc::TrySendError;
        match self.input.as_ref() {
            Some(tx) => tx.try_send(data.to_vec()).map_err(|e| match e {
                TrySendError::Full(_) => io::Error::new(io::ErrorKind::WouldBlock, "the process is not reading its input"),
                TrySendError::Disconnected(_) => io::ErrorKind::BrokenPipe.into(),
            }),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    pub fn wait(&mut self) -> Option<i32> {
        self.input = None;
        self.waited = true;
        self.forget();
        self.child.wait().ok().and_then(exit_code)
    }

    /// The group leaves the process guard before its leader is reaped (after that its id may be reused).
    fn forget(&self) {
        #[cfg(unix)]
        crate::guard::forget(self.child.id());
    }

    /// Poll without taking the process out of its session's table. Closing stdout
    /// must not make a still-running command impossible to cancel.
    pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
        let Some(status) = self.child.try_wait()? else { return Ok(None) };
        // Reaped: the group id is free from here on, so the guard must not keep it.
        self.forget();
        self.input = None;
        self.waited = true;
        Ok(Some(exit_code(status).unwrap_or(1)))
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        self.input = None;
        // Kill before any wait/try_wait can reap the leader. Even an exited,
        // unreaped leader reserves its pid, so the owned group cannot be reused.
        #[cfg(unix)]
        if !self.waited
            && let Ok(pid) = i32::try_from(self.child.id())
        {
            // SAFETY: kill has no memory-safety preconditions; a negative pid names the group this child leads.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
        }
        if !self.waited {
            self.forget();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Exit code; for a process killed by a signal, 128 + signal as in the shell (SIGSEGV → 139).
/// `None` only if waiting failed: the client treats this as a lost connection.
pub(crate) fn exit_code(status: std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return Some(128 + sig);
        }
    }
    status.code()
}

#[cfg(test)]
#[path = "proc_tests.rs"]
mod tests;

#[cfg(all(test, windows))]
#[path = "proc_windows_tests.rs"]
mod windows_tests;
