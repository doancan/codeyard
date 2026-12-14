//! `Host`: the UI's single entry to the file system, search and terminals. Local
//! and remote speak the same framed protocol: the local agent runs on a thread
//! (over a pipe), the remote one over `ssh` stdio. One code path.
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod askpass;
mod clock;
pub use clock::use_skipping_clock;
pub mod forward;
mod outbox;
pub mod ssh;
pub mod ssh_config;
pub mod ssh_hosts;
#[cfg(unix)]
mod ssh_limits;
pub mod ssh_problem;
mod terminals;
pub mod transfer;

#[cfg(target_os = "linux")]
const LINUX_RUNTIME_DIR: &str = "/usr/lib/codeyard-runtime";

/// Runtime helpers ship alongside the editor on macOS and in a separate package on Linux.
pub fn codeyard_runtime_helper(name: &str) -> std::path::PathBuf {
    let beside = std::env::current_exe().map(|path| path.with_file_name(name));
    #[cfg(target_os = "linux")]
    if !beside.as_ref().is_ok_and(|path| path.is_file()) {
        return std::path::Path::new(LINUX_RUNTIME_DIR).join(name);
    }
    beside.unwrap_or_else(|_| name.into())
}

/// Resolve tools without requiring a terminal launch of the editor. Container tools
/// commonly install outside the GUI process's PATH.
pub fn find_program(program: &str) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    #[cfg(windows)]
    {
        if let Some(p) = std::env::var_os("ProgramFiles") {
            let root = PathBuf::from(p);
            dirs.extend([root.join("Docker/Docker/resources/bin"), root.join("RedHat/Podman"), root.join("WSL")]);
        }
        if let Some(p) = std::env::var_os("SystemRoot") {
            dirs.push(PathBuf::from(p).join("System32"));
        }
        if let Some(p) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(p).join("npm"));
        }
    }
    #[cfg(unix)]
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/Applications/Docker.app/Contents/Resources/bin"].map(PathBuf::from));
    let extensions: &[&str] = if cfg!(windows) { &["", "exe", "com", "cmd", "bat"] } else { &[""] };
    dirs.into_iter()
        .flat_map(|dir| {
            extensions.iter().map(move |ext| {
                let path = dir.join(program);
                if ext.is_empty() || path.extension().is_some() { path } else { path.with_extension(ext) }
            })
        })
        .find(|p| p.is_file() && is_executable(p))
}

#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(_: &std::path::Path) -> bool {
    true
}

/// Platform-aware construction (login PATH, npm launchers, hidden Windows consoles).
pub fn process_command(program: &str, args: &[String], cwd: Option<&str>) -> std::io::Result<std::process::Command> {
    let path = find_program(program);
    agent::proc::command(path.as_ref().and_then(|p| p.to_str()).unwrap_or(program), args, cwd)
}

use std::collections::HashMap;
use std::io::{BufReader, BufWriter, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use proto::{ChangeKind, DirEntry, Frame, HostInfo, Meta, Request, Response, SearchQuery};

pub type FsChanges = Vec<(String, ChangeKind)>;

/// `Mutex::lock` that ignores poisoning. The guarded state (tables of sessions, buffers) stays
/// consistent across a panicking holder, and a poison panic would take down every other thread.
pub(crate) trait Locked<T> {
    fn locked(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T> Locked<T> for Mutex<T> {
    fn locked(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Fold `new` into the changes a slow consumer has not read yet: one entry per path (the agent only reports the few paths it
/// was asked to watch, so the result is bounded by that set however long the consumer stalls). The kinds combine the way the
/// path's history reads: created then modified is created, removed then created is modified, anything then removed is removed.
pub fn merge_fs_changes(pending: &mut FsChanges, new: FsChanges) {
    let mut index: std::collections::HashMap<String, usize> = pending.iter().enumerate().map(|(i, (p, _))| (p.clone(), i)).collect();
    for (path, kind) in new {
        match index.get(&path) {
            Some(&i) => {
                pending[i].1 = match (pending[i].1, kind) {
                    (ChangeKind::Created, ChangeKind::Modified) => ChangeKind::Created,
                    (ChangeKind::Removed, ChangeKind::Created) => ChangeKind::Modified,
                    (_, k) => k,
                }
            }
            None => {
                index.insert(path.clone(), pending.len());
                pending.push((path, kind));
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum HostError {
    /// The agent refused the operation (not found, permission denied, conflict...).
    Op(proto::Error),
    /// The connection dropped or could never be established.
    Disconnected(String),
    /// A mutating request may still be running; the caller must inspect before retrying.
    Uncertain(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::Op(e) => e.fmt(f),
            HostError::Disconnected(m) => write!(f, "not connected: {m}"),
            HostError::Uncertain(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for HostError {}

/// A terminal to open with a chosen program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PtySpec {
    pub cols: u16,
    pub rows: u16,
    pub cwd: Option<String>,
    pub shell: Option<String>,
    /// `None`: a login shell.
    pub args: Option<Vec<String>>,
    pub env: Vec<(String, String)>,
    pub integration: bool,
}

/// What runs in a terminal (`Host::pty_status`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PtyStatus {
    /// A program other than the shell holds the terminal (`None`: unknown).
    pub busy: Option<bool>,
    pub name: Option<String>,
    pub cwd: Option<String>,
}

pub type Result<T> = std::result::Result<T, HostError>;

pub struct FileList {
    pub paths: Vec<String>,
    pub truncated: bool,
}

/// A running search: `rx` yields `SearchChunk`s first, then `SearchDone` (or `Error`).
pub struct SearchStream {
    pub id: u32,
    pub rx: mpsc::Receiver<Response>,
}

/// A running `HashTree`: records arrive in chunks, then one `Done` (or `Failed`). `next` returns `None` when the connection
/// dropped before the end, so a caller keeps what it got and can say the result is partial.
pub struct HashStream {
    pub id: u32,
    pub rx: mpsc::Receiver<Response>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HashEvent {
    Records(Vec<proto::HashRecord>),
    Done { entries: u32, truncated: bool, cancelled: bool },
    Failed(proto::Error),
}

impl HashStream {
    pub fn next(&self) -> Option<HashEvent> {
        loop {
            return Some(match self.rx.recv().ok()? {
                Response::HashChunk(records) => HashEvent::Records(records),
                Response::HashDone { entries, truncated, cancelled } => HashEvent::Done { entries, truncated, cancelled },
                Response::Error(e) => HashEvent::Failed(e),
                _ => continue,
            });
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PtyEvent {
    Output(Vec<u8>),
    /// The shell exited (or the connection dropped: `None`).
    Exit(Option<i32>),
}

pub struct Pty {
    pub id: u32,
    pub events: mpsc::Receiver<PtyEvent>,
}

/// Piped process (language server): events have the same shape as a terminal's.
pub type ProcEvent = PtyEvent;

pub struct Proc {
    pub id: u32,
    pub events: mpsc::Receiver<ProcEvent>,
}

/// Result of a finished command.
#[derive(Debug, Clone)]
pub struct ExecOutput {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl ExecOutput {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    pub fn stdout_str(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_str(&self) -> String {
        String::from_utf8_lossy(&self.stderr).trim().to_string()
    }
}

/// Blocking calls (the UI runs them on a background executor); streams return channels.
pub trait Host: Send + Sync + 'static {
    fn info(&self) -> &HostInfo;
    /// Name shown in the status bar: "Local", "ssh://node-dev".
    fn label(&self) -> String;
    fn is_remote(&self) -> bool;
    /// How long a request to this host takes to be answered at the least (the last liveness probe of a remote connection),
    /// `None` for the local machine and before the first probe.
    fn round_trip(&self) -> Option<std::time::Duration> {
        None
    }
    fn call(&self, req: Request) -> Result<Response>;
    fn search(&self, query: SearchQuery) -> Result<SearchStream>;
    /// Folder comparison (see `Request::HashTree`). Stop it with `cancel(stream.id)`.
    fn hash_tree(&self, root: &str, ignore: Vec<String>, gitignore: bool, limit: u32, only: Option<Vec<String>>) -> Result<HashStream>;
    fn cancel(&self, id: u32);
    fn pty_spawn(&self, cols: u16, rows: u16, cwd: Option<String>, shell: Option<String>) -> Result<Pty>;

    /// A terminal running `shell` with `args` (instead of a login shell) and extra environment variables.
    fn pty_spawn_ex(&self, spec: PtySpec) -> Result<Pty> {
        self.pty_spawn(spec.cols, spec.rows, spec.cwd, spec.shell)
    }

    /// Whether a program holds the terminal's foreground, and the shell's folder.
    fn pty_status(&self, pty: u32) -> PtyStatus {
        match self.call(Request::PtyStatus { pty }) {
            Ok(Response::PtyStatus { busy, name, cwd }) => PtyStatus { busy, name, cwd },
            _ => PtyStatus::default(),
        }
    }

    /// The token to take terminal `pty` back after a restart: (agent instance, terminal secret).
    fn pty_token(&self, pty: u32) -> Result<(String, String)> {
        match self.call(Request::PtyToken { pty })? {
            Response::PtyToken { instance, secret } => Ok((instance, secret)),
            other => Err(unexpected(other)),
        }
    }

    /// Take terminal `pty` of this session back with its token: (output sequence number, bytes lost while away).
    fn pty_attach(&self, pty: u32, instance: String, secret: String) -> Result<(u64, u64)> {
        match self.call(Request::PtyAttach { pty, instance, secret })? {
            Response::PtyAttached { sequence, dropped, .. } => Ok((sequence, dropped)),
            other => Err(unexpected(other)),
        }
    }

    /// Take terminal `pty` of this session back after a restart, with its token: a `Pty` that first gets what the
    /// terminal wrote since this connection opened, and the bytes it lost before that. `Unsupported` where terminals
    /// cannot be taken back.
    fn pty_adopt(&self, pty: u32, instance: String, secret: String) -> Result<(Pty, u64)> {
        let _ = (pty, instance, secret);
        Err(HostError::Op(proto::Error::Unsupported("taking terminals back".into())))
    }

    /// The daemon session this connection uses (`None`: none, e.g. the in-process agent).
    fn session(&self) -> Option<String> {
        None
    }

    /// Leave the session (and its terminals) to the daemon when this connection ends, instead of ending it (`Bye`).
    fn keep_session(&self) {}

    /// How long the daemon keeps the session after the connection ends (seconds; 0: not at all).
    fn keep_for(&self, secs: u64) {
        let _ = secs;
    }

    /// The session's open terminals.
    fn pty_list(&self) -> Result<Vec<u32>> {
        match self.call(Request::PtyList)? {
            Response::PtyList(ids) => Ok(ids),
            other => Err(unexpected(other)),
        }
    }

    /// The shells the machine offers.
    fn list_shells(&self) -> Vec<String> {
        match self.call(Request::ListShells) {
            Ok(Response::Shells(list)) => list,
            _ => Vec::new(),
        }
    }
    /// No reply expected (so a keystroke doesn't wait for a round trip).
    fn pty_input(&self, pty: u32, data: Vec<u8>);
    fn pty_resize(&self, pty: u32, cols: u16, rows: u16);
    fn pty_kill(&self, pty: u32);
    /// Change the watched paths (resends the whole set).
    fn watch(&self, paths: Vec<String>);
    /// Change events; a new call replaces the previous one.
    fn fs_events(&self) -> mpsc::Receiver<FsChanges>;
    /// Connection state (reconnection).
    fn status_events(&self) -> mpsc::Receiver<ConnStatus>;
    /// Start a long-running process (language server). `Exit(None)` arrives if the connection drops.
    fn proc_spawn(&self, program: &str, args: Vec<String>, cwd: Option<String>) -> Result<Proc>;
    /// No reply expected.
    fn proc_input(&self, proc: u32, data: Vec<u8>);
    fn proc_kill(&self, proc: u32);

    /// Run a task (`Request::TaskSpawn`): output and exit arrive like a piped process's; `proc_kill` stops it and what it
    /// started. `Exit(None)` after a kill or when the connection drops.
    fn task_spawn(&self, command: proto::TaskCommand, cwd: Option<String>, env: Vec<(String, Option<String>)>) -> Result<Proc> {
        let _ = (command, cwd, env);
        Err(HostError::Op(proto::Error::Unsupported("tasks".into())))
    }

    /// Large file: (line count, size). The agent scans the file on the first call.
    fn line_index(&self, path: &str) -> Result<(u64, u64)> {
        match self.call(Request::LineIndex { path: path.into() })? {
            Response::LineIndex { lines, size } => Ok((lines, size)),
            other => Err(unexpected(other)),
        }
    }

    fn read_lines(&self, path: &str, start: u64, count: u32) -> Result<Vec<String>> {
        match self.call(Request::ReadLines { path: path.into(), start, count })? {
            Response::Lines(l) => Ok(l),
            other => Err(unexpected(other)),
        }
    }

    /// Run the command and wait (git).
    fn exec(&self, program: &str, args: &[&str], cwd: Option<&str>, stdin: Option<Vec<u8>>) -> Result<ExecOutput> {
        let req = Request::Exec { program: program.into(), args: args.iter().map(|a| a.to_string()).collect(), cwd: cwd.map(str::to_string), stdin };
        match self.call(req)? {
            Response::Exited { code, stdout, stderr } => Ok(ExecOutput { code, stdout, stderr }),
            other => Err(unexpected(other)),
        }
    }

    fn read_dir(&self, path: &str) -> Result<Vec<DirEntry>> {
        match self.call(Request::ReadDir { path: path.into() })? {
            Response::Entries(e) => Ok(e),
            other => Err(unexpected(other)),
        }
    }

    fn stat(&self, path: &str) -> Result<Meta> {
        match self.call(Request::Stat { path: path.into() })? {
            Response::Stat(m) => Ok(m),
            other => Err(unexpected(other)),
        }
    }

    /// Inspect an entry without following its final symlink or Windows directory junction.
    fn lstat(&self, path: &str) -> Result<Meta> {
        match self.call(Request::Lstat { path: path.into() })? {
            Response::Stat(meta) => Ok(meta),
            other => Err(unexpected(other)),
        }
    }

    /// (content, hash)
    fn read(&self, path: &str) -> Result<(Vec<u8>, u64)> {
        match self.call(Request::Read { path: path.into() })? {
            Response::File { data, hash } => Ok((data, hash)),
            other => Err(unexpected(other)),
        }
    }

    /// Read a preview file beneath `root` in one call, without following symlinks.
    ///
    /// # Errors
    /// Returns the agent's path, file type, size or I/O error, or a transport error.
    fn read_preview(&self, root: &str, path: &str) -> Result<(Vec<u8>, u64)> {
        match self.call(Request::ReadPreview { root: root.into(), path: path.into() })? {
            Response::File { data, hash } => Ok((data, hash)),
            other => Err(unexpected(other)),
        }
    }

    /// Where each path really is, every symbolic link followed (`Request::RealPaths`): one result per path, in order.
    fn real_paths(&self, paths: Vec<String>) -> Result<Vec<std::result::Result<String, proto::Error>>> {
        let n = paths.len();
        match self.call(Request::RealPaths { paths })? {
            Response::RealPaths(list) if list.len() == n => Ok(list),
            other => Err(unexpected(other)),
        }
    }

    /// Files under the root (relative), honouring .gitignore.
    fn list_files(&self, root: &str, limit: u32) -> Result<FileList> {
        match self.call(Request::ListFiles { root: root.into(), limit })? {
            Response::Files { paths, truncated } => Ok(FileList { paths, truncated }),
            other => Err(unexpected(other)),
        }
    }

    fn create_file(&self, path: &str) -> Result<()> {
        self.done(Request::CreateFile { path: path.into() })
    }

    fn create_dir(&self, path: &str) -> Result<()> {
        self.done(Request::CreateDir { path: path.into() })
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.done(Request::Rename { from: from.into(), to: to.into() })
    }

    fn copy_path(&self, from: &str, to: &str) -> Result<()> {
        self.done(Request::Copy { from: from.into(), to: to.into() })
    }

    fn copy_path_cancellable(&self, from: &str, to: &str, cancel: &AtomicBool) -> Result<()> {
        if cancel.load(Ordering::Acquire) {
            return Err(HostError::Op(proto::Error::Cancelled));
        }
        self.copy_path(from, to)
    }

    fn delete(&self, path: &str) -> Result<()> {
        self.done(Request::Delete { path: path.into() })
    }

    fn done(&self, req: Request) -> Result<()> {
        match self.call(req)? {
            Response::Done => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// Returns the new hash. `Conflict` if the disk differs from `expect_hash`.
    fn write(&self, path: &str, data: Vec<u8>, expect_hash: Option<u64>) -> Result<u64> {
        match self.call(Request::Write { path: path.into(), data, expect_hash })? {
            Response::Written { hash } => Ok(hash),
            other => Err(unexpected(other)),
        }
    }

    /// Publish a complete new file atomically, refusing every existing destination entry.
    fn write_new(&self, path: &str, data: Vec<u8>) -> Result<u64> {
        match self.call(Request::WriteNew { path: path.into(), data })? {
            Response::Written { hash } => Ok(hash),
            other => Err(unexpected(other)),
        }
    }
}

fn unexpected(r: Response) -> HostError {
    match r {
        Response::Error(e) => HostError::Op(e),
        other => HostError::Disconnected(format!("unexpected response: {other:?}")),
    }
}

/// The party waiting for a request's reply.
enum Waiter {
    Once(mpsc::Sender<Response>),
    /// Until `SearchDone`, `HashDone` or `Error` arrives.
    Stream(mpsc::Sender<Response>),
    /// If the reply is `PtySpawned`, the event channel is registered on the reader thread, so
    /// later output frames can't be lost.
    PtySpawn(mpsc::Sender<Response>, mpsc::Sender<PtyEvent>),
    ProcSpawn(mpsc::Sender<Response>, mpsc::Sender<ProcEvent>),
}

/// Connection state (shown in the UI).
#[derive(Debug, Clone, PartialEq)]
pub enum ConnStatus {
    /// `resumed`: returned to the previous session (terminals are alive).
    Connected {
        resumed: bool,
    },
    Reconnecting {
        attempt: u32,
        error: String,
    },
    /// The reconnection window ran out.
    Lost(String),
}

/// The two ends of an agent connection (ssh process or pipe).
pub struct Transport {
    pub r: Box<dyn Read + Send>,
    pub w: Box<dyn Write + Send>,
    pub child: Option<Child>,
    pub stderr: Arc<Mutex<String>>,
    /// The other end is the agent's `--attach` bridge started by a remote shell: what the shell printed comes first, then
    /// [`proto::ATTACH_SYNC`], then the frames.
    pub attach_sync: bool,
}

impl Transport {
    pub fn pipes(r: Box<dyn Read + Send>, w: Box<dyn Write + Send>) -> Self {
        Transport { r, w, child: None, stderr: Arc::default(), attach_sync: false }
    }

    /// This transport's reader starts with what a remote shell printed and [`proto::ATTACH_SYNC`] (the `--attach` bridge).
    pub fn bridged(self) -> Self {
        Transport { attach_sync: true, ..self }
    }
}

/// Establishes a new connection (called again on reconnect).
pub type Connector = Arc<dyn Fn() -> Result<Transport> + Send + Sync>;

/// Reconnect attempts (the server-side session waits as long).
pub const RECONNECT_WINDOW: std::time::Duration = std::time::Duration::from_secs(300);

/// How long reconnecting is tried: 5 minutes by default; tests shorten it with `CODEYARD_RECONNECT_WINDOW_SECS`
/// (otherwise "connection permanently lost" can't be exercised).
fn reconnect_window() -> std::time::Duration {
    std::env::var("CODEYARD_RECONNECT_WINDOW_SECS").ok().and_then(|v| v.parse::<u64>().ok()).map_or(RECONNECT_WINDOW, std::time::Duration::from_secs)
}

#[derive(Default)]
struct Shared {
    waiters: Mutex<HashMap<u32, Waiter>>,
    ptys: Mutex<HashMap<u32, mpsc::Sender<PtyEvent>>>,
    procs: Mutex<HashMap<u32, mpsc::Sender<ProcEvent>>>,
    fs: Mutex<Option<mpsc::Sender<FsChanges>>>,
    broken: Mutex<Option<String>>,
    writer: Mutex<Option<Arc<outbox::Writer>>>,
    child: Mutex<Option<Child>>,
    stderr: Mutex<Arc<Mutex<String>>>,
    status: Mutex<Vec<mpsc::Sender<ConnStatus>>>,
    /// Watch set to resend on reconnect.
    last_watch: Mutex<Option<Vec<String>>>,
    closing: std::sync::atomic::AtomicBool,
    /// The session is meant to outlive this connection (a terminal daemon's): no `Bye` when it is dropped.
    keep_session: AtomicBool,
    /// Ends the connection itself when the host is dropped (a socket whose read half the reader thread still holds).
    closer: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// The daemon session this connection opened or resumed.
    session: Mutex<Option<String>>,
    /// Events of terminals this client has not taken back (yet): buffered, bounded, for `pty_adopt` (terminals.rs).
    orphans: Mutex<HashMap<u32, Vec<PtyEvent>>>,
    next_id: AtomicU32,
    /// Pin the call timeout (seconds; 0 = default table). For tests and diagnostics.
    call_limit_millis: AtomicU64,
    /// How long the last `Ping` took to be answered, in microseconds (0: not measured yet).
    round_trip_micros: AtomicU64,
    /// Bytes read from and written to the connection so far: a link that moves bytes is alive even while a `Ping` reply
    /// waits behind a big frame.
    received: Arc<AtomicU64>,
    sent: Arc<AtomicU64>,
    /// The outbox mark of the last `Ping`: once it is written, only bytes coming back show the agent is alive.
    ping_mark: AtomicU64,
}

/// A stream that counts the bytes it moves into `count`.
struct Counted<S> {
    inner: S,
    count: Arc<AtomicU64>,
}

impl<S: Read> Read for Counted<S> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// Heartbeat interval and how long a single probe waits.
const HEARTBEAT_EVERY: std::time::Duration = std::time::Duration::from_secs(15);
const HEARTBEAT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(20);

/// The heartbeat's interval and probe deadline: tests shorten them with `CODEYARD_HEARTBEAT_MILLIS` (the interval; the deadline
/// keeps its ratio to it).
fn heartbeat_timing() -> (std::time::Duration, std::time::Duration) {
    match std::env::var("CODEYARD_HEARTBEAT_MILLIS").ok().and_then(|v| v.parse::<u64>().ok()).filter(|m| *m > 0) {
        Some(every) => (std::time::Duration::from_millis(every), std::time::Duration::from_millis(every * 4 / 3)),
        None => (HEARTBEAT_EVERY, HEARTBEAT_DEADLINE),
    }
}

impl Shared {
    /// Bytes received and sent so far, to tell later whether the link moved anything since.
    fn traffic(&self) -> (u64, u64) {
        (self.received.load(Ordering::Relaxed), self.sent.load(Ordering::Relaxed))
    }

    /// The link is busy, not dead, since `before`: bytes came back, or the frames queued ahead of the last `Ping` are still
    /// going out (it waits behind them). What is written after the `Ping` went out proves nothing: a frozen agent's ssh
    /// takes it in all the same.
    fn moved_since(&self, before: (u64, u64)) -> bool {
        let (received, sent) = self.traffic();
        let ping_out = self.writer().is_ok_and(|w| w.written_through(self.ping_mark.load(Ordering::Relaxed)));
        received > before.0 || (sent > before.1 && !ping_out)
    }

    /// The reader of a new connection, counting what it reads.
    fn counted_reader(&self, r: BufReader<Box<dyn Read + Send>>) -> BufReader<Box<dyn Read + Send>> {
        BufReader::new(Box::new(Counted { inner: r, count: self.received.clone() }))
    }

    /// Send `Ping` to the agent; `false` if `Done` doesn't arrive within `limit`.
    fn ping(&self, limit: std::time::Duration) -> bool {
        let id = loop {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            if id != 0 {
                break id;
            }
        };
        let (tx, rx) = mpsc::channel();
        self.waiters.locked().insert(id, Waiter::Once(tx));
        // Queued, not awaited: a write stuck behind a dead link is what the missed reply below reports.
        match self.writer().and_then(|w| w.post_marked(Self::encode(id, &Request::Ping)?)) {
            Ok(mark) => self.ping_mark.store(mark, Ordering::Relaxed),
            Err(_) => {
                self.waiters.locked().remove(&id);
                return false;
            }
        }
        let sent = std::time::Instant::now();
        let ok = rx.recv_timeout(limit).is_ok();
        if ok {
            // At least 1 µs, so that a measured round trip is never mistaken for "not measured".
            self.round_trip_micros.store(u64::try_from(sent.elapsed().as_micros()).unwrap_or(u64::MAX).max(1), Ordering::Relaxed);
        } else {
            self.waiters.locked().remove(&id);
        }
        ok
    }

    /// Drop an unresponsive connection: kill ssh, the reader sees EOF and reconnecting starts. ssh's own
    /// `ServerAlive` catches network loss; this catches a healthy network with a frozen agent.
    fn drop_unresponsive(&self) -> bool {
        let Some(mut c) = self.child.locked().take() else { return false };
        let _ = c.kill();
        let _ = c.wait();
        true
    }

    fn route(&self, frame: Frame<Response>) {
        if frame.id == 0 {
            match frame.body {
                Response::PtyOutput { pty, data } => match self.ptys.locked().get(&pty) {
                    Some(tx) => {
                        let _ = tx.send(PtyEvent::Output(data));
                    }
                    None => self.orphan(pty, PtyEvent::Output(data)),
                },
                Response::PtyExit { pty, code } => match self.ptys.locked().remove(&pty) {
                    Some(tx) => {
                        let _ = tx.send(PtyEvent::Exit(code));
                    }
                    None => self.orphan(pty, PtyEvent::Exit(code)),
                },
                Response::FsChanged(changes) => {
                    if let Some(tx) = self.fs.locked().as_ref() {
                        let _ = tx.send(changes);
                    }
                }
                Response::ProcOutput { proc, data } => {
                    if let Some(tx) = self.procs.locked().get(&proc) {
                        let _ = tx.send(ProcEvent::Output(data));
                    }
                }
                Response::ProcExit { proc, code } => {
                    if let Some(tx) = self.procs.locked().remove(&proc) {
                        let _ = tx.send(ProcEvent::Exit(code));
                    }
                }
                _ => {}
            }
            return;
        }
        let mut waiters = self.waiters.locked();
        let abandoned = match waiters.remove(&frame.id) {
            Some(Waiter::Once(tx)) => {
                let _ = tx.send(frame.body);
                None
            }
            Some(Waiter::Stream(tx)) => {
                let last = matches!(frame.body, Response::SearchDone { .. } | Response::HashDone { .. } | Response::Error(_));
                // Receiver is gone (search abandoned): silently drop the rest of the stream.
                if tx.send(frame.body).is_ok() && !last {
                    waiters.insert(frame.id, Waiter::Stream(tx));
                }
                None
            }
            Some(Waiter::PtySpawn(tx, events)) => {
                if let Response::PtySpawned { pty } = frame.body {
                    self.ptys.locked().insert(pty, events);
                }
                tx.send(frame.body).err().map(|error| error.0)
            }
            Some(Waiter::ProcSpawn(tx, events)) => {
                if let Response::ProcSpawned { proc } = frame.body {
                    self.procs.locked().insert(proc, events);
                }
                tx.send(frame.body).err().map(|error| error.0)
            }
            None => Some(frame.body),
        };
        drop(waiters);
        // A caller may time out before a slow spawn succeeds. Do not leave its
        // shell/language server running without an owner or event receiver.
        if let Some(response) = abandoned {
            let request = match response {
                Response::PtySpawned { pty } => {
                    self.ptys.locked().remove(&pty);
                    Request::PtyKill { pty }
                }
                Response::ProcSpawned { proc } => {
                    self.procs.locked().remove(&proc);
                    Request::ProcKill { proc }
                }
                _ => return,
            };
            if let Err(error) = self.post(0, &request)
                && error.kind() == std::io::ErrorKind::WouldBlock
            {
                self.stalled();
            }
        }
    }

    /// Connection is permanently gone: wake all waiters and terminals.
    fn fail(&self, why: String) {
        self.broken.locked().get_or_insert(why);
        self.clear_writer();
        self.waiters.locked().clear();
        for (_, tx) in self.ptys.locked().drain() {
            let _ = tx.send(PtyEvent::Exit(None));
        }
        self.end_procs();
    }

    /// Processes end with the connection (the agent terminates them too).
    fn end_procs(&self) {
        for (_, tx) in self.procs.locked().drain() {
            let _ = tx.send(ProcEvent::Exit(None));
        }
    }

    fn broken(&self) -> Option<String> {
        self.broken.locked().clone()
    }

    fn emit(&self, status: ConnStatus) {
        self.status.locked().retain(|tx| tx.send(status.clone()).is_ok());
    }

    fn stderr_tail(&self) -> String {
        self.stderr.locked().locked().trim().to_string()
    }

    fn writer(&self) -> std::io::Result<Arc<outbox::Writer>> {
        self.writer.locked().clone().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotConnected))
    }

    fn set_writer(&self, w: BufWriter<Box<dyn Write + Send>>) -> std::io::Result<()> {
        let old = self.writer.locked().replace(Arc::new(outbox::Writer::start(w, self.sent.clone())?));
        old.inspect(|o| o.close());
        Ok(())
    }

    /// The host is dropped: stop writing and end the connection, but only after what was queued went out. Closing the
    /// socket at once could cut off the `Bye` (the daemon would then keep the session and its shells) or the last
    /// keystrokes, when the writer thread had not been scheduled yet (a loaded machine). A peer that stopped reading
    /// cannot hold the connection open: it is ended after `CLOSE_LIMIT` anyway.
    fn end_connection(&self) {
        const CLOSE_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);
        let Some(close) = self.closer.locked().take() else {
            self.clear_writer();
            return;
        };
        let Some(w) = self.writer.locked().take() else {
            close();
            return;
        };
        // The writer thread signals when it is done; another thread ends the connection then, or after the limit.
        let close = Arc::new(Mutex::new(Some(close)));
        let run = |close: &Mutex<Option<Box<dyn FnOnce() + Send>>>| {
            if let Some(close) = close.locked().take() {
                close();
            }
        };
        let (done, drained) = mpsc::channel::<()>();
        let later = close.clone();
        let spawned = std::thread::Builder::new().name("host-close".into()).spawn(move || {
            let _ = drained.recv_timeout(CLOSE_LIMIT);
            run(&later);
        });
        if spawned.is_ok() {
            w.close_then(move || {
                let _ = done.send(());
            });
        } else {
            w.close();
            run(&close);
        }
    }

    fn clear_writer(&self) {
        if let Some(w) = self.writer.locked().take() {
            w.close();
        }
    }

    fn encode(id: u32, req: &Request) -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        proto::write_frame(&mut bytes, &Frame { id, body: req })?;
        Ok(bytes)
    }

    /// Write a frame and wait until it is out. Only for callers that need the outcome and are not the UI thread.
    fn send(&self, id: u32, req: &Request) -> std::result::Result<(), outbox::SendError> {
        let bytes = Self::encode(id, req).map_err(outbox::SendError::NotSent)?;
        self.writer().map_err(outbox::SendError::NotSent)?.send(bytes)
    }

    /// Queue a frame and return; never waits for the socket.
    fn post(&self, id: u32, req: &Request) -> std::io::Result<()> {
        self.writer()?.post(Self::encode(id, req)?)
    }

    /// The peer stopped reading for good: give the connection up so reconnecting (or failing) takes over.
    fn stalled(&self) {
        self.broken.locked().get_or_insert_with(|| "the connection stopped accepting data".into());
        self.clear_writer();
        if !self.drop_unresponsive() {
            self.fail("the connection stopped accepting data".into());
        }
    }
}

/// Handshake result: info, reader, writer, child process and stderr log.
type Handshake = (HostInfo, BufReader<Box<dyn Read + Send>>, BufWriter<Box<dyn Write + Send>>, Option<Child>, Arc<Mutex<String>>);

/// Longest wait for the handshake reply, so a reconnect loop can't hang forever when ssh connects but the agent
/// never answers.
const HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// [`HANDSHAKE_TIMEOUT`]; tests shorten it with `CODEYARD_HANDSHAKE_TIMEOUT_SECS`.
fn handshake_timeout() -> std::time::Duration {
    std::env::var("CODEYARD_HANDSHAKE_TIMEOUT_SECS").ok().and_then(|v| v.parse::<u64>().ok()).map_or(HANDSHAKE_TIMEOUT, std::time::Duration::from_secs)
}

/// Handshake on a new connection: (info, reader, writer). On failure the child is killed and reaped so failed
/// attempts don't leave zombie ssh processes.
fn handshake(t: Transport, session: Option<&str>) -> Result<Handshake> {
    let Transport { r, w, mut child, stderr, attach_sync } = t;
    let disconnected = |m: String| {
        let tail = stderr.locked().trim().to_string();
        HostError::Disconnected(if tail.is_empty() { m } else { format!("{m}\n{tail}") })
    };
    let mut w = BufWriter::new(w);
    let hello = Request::Hello { client_version: proto::VERSION, session: session.map(str::to_string) };
    let outcome = (|| {
        proto::write_frame(&mut w, &Frame { id: 1, body: hello }).map_err(|e| disconnected(e.to_string()))?;
        // Read on its own thread: on timeout the child is killed and the read ends with EOF.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(r);
            let frame = match attach_sync.then(|| skip_to_attach_sync(&mut r)) {
                Some(Err(e)) => Err(e),
                _ => proto::read_frame::<Response>(&mut r),
            };
            let _ = tx.send((r, frame));
        });
        let limit = handshake_timeout();
        let (r, frame) = match rx.recv_timeout(limit) {
            Ok(v) => v,
            Err(_) => return Err(disconnected(format!("the agent did not answer within {} seconds", limit.as_secs()))),
        };
        match frame {
            Ok(Some(Frame { body: Response::Hello(info), .. })) => Ok((info, r)),
            Ok(Some(Frame { body: Response::Error(e), .. })) => Err(HostError::Op(e)),
            Ok(Some(other)) => Err(disconnected(format!("unexpected response: {:?}", other.body))),
            Ok(None) => Err(disconnected("the agent closed the connection".into())),
            Err(e) => Err(disconnected(e.to_string())),
        }
    })();
    match outcome {
        Ok((info, r)) => Ok((info, r, w, child, stderr)),
        Err(e) => {
            if let Some(c) = child.as_mut() {
                let _ = c.kill();
                let _ = c.wait();
            }
            Err(e)
        }
    }
}

/// Most a remote shell may print before the `--attach` bridge starts (a login banner, `nvm` notices).
const SHELL_NOISE_LIMIT: usize = 64 * 1024;

/// Read past what the remote shell printed up to and including [`proto::ATTACH_SYNC`].
fn skip_to_attach_sync(r: &mut impl Read) -> std::io::Result<()> {
    let sync = proto::ATTACH_SYNC;
    let mut seen = Vec::new();
    let mut byte = [0u8; 1];
    while !seen.ends_with(sync) {
        if seen.len() >= SHELL_NOISE_LIMIT + sync.len() {
            let start = String::from_utf8_lossy(&seen[..seen.len().min(200)]).into_owned();
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("the server printed more than {} KB before the agent started, beginning with: {start:?}", SHELL_NOISE_LIMIT / 1024),
            ));
        }
        if r.read(&mut byte)? == 0 {
            let printed = String::from_utf8_lossy(&seen).trim().chars().take(200).collect::<String>();
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                if printed.is_empty() {
                    "the agent closed the connection".to_string()
                } else {
                    format!("the agent closed the connection after the server printed: {printed:?}")
                },
            ));
        }
        seen.push(byte[0]);
    }
    Ok(())
}

/// Framed, multiplexed connection to the agent. With a connector and a
/// session id it reconnects by itself after a drop.
pub struct RemoteHost {
    shared: Arc<Shared>,
    info: HostInfo,
    label: String,
    remote: bool,
}

/// 128 random bits as hex, for secrets (session ids, tokens): the system's random device on Unix; elsewhere keys of
/// the standard library's hasher, which it takes from the system's random source.
pub fn random_token() -> String {
    #[cfg(unix)]
    {
        let mut bytes = [0u8; 16];
        if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).is_ok() {
            return bytes.iter().map(|b| format!("{b:02x}")).collect();
        }
    }
    use std::hash::{BuildHasher, Hasher};
    let half = |n: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n);
        h.finish()
    };
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    format!("{:016x}{:016x}", half(nanos), half(!nanos))
}

/// This machine: the agent is a thread in this process, same protocol over a pipe. Running out of file descriptors or threads
/// is reported instead of panicking.
pub fn try_local() -> Result<RemoteHost> {
    let unavailable = |what: &str, e: std::io::Error| HostError::Disconnected(format!("could not start the local agent ({what}): {e}"));
    let (req_r, req_w) = std::io::pipe().map_err(|e| unavailable("request pipe", e))?;
    let (resp_r, resp_w) = std::io::pipe().map_err(|e| unavailable("response pipe", e))?;
    std::thread::Builder::new().name("agent".into()).spawn(move || agent::serve(req_r, resp_w)).map_err(|e| unavailable("thread", e))?;
    let mut host = RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "Local")?;
    host.remote = false;
    Ok(host)
}

/// `try_local` for the many callers that cannot continue without the local machine: a failure here is fd or thread exhaustion,
/// which nothing can recover from.
#[allow(clippy::expect_used)]
pub fn local() -> RemoteHost {
    try_local().expect("the local agent starts")
}

/// Start a child process as the connection (stdio + stderr capture).
pub fn spawn_transport(mut cmd: Command) -> Result<Transport> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| HostError::Disconnected(format!("could not start: {e}")))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(HostError::Disconnected("could not start: stdio was not piped".into()));
    };
    let stderr: Arc<Mutex<String>> = Arc::default();
    if let Some(mut err) = child.stderr.take() {
        let buf = stderr.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 1024];
            while let Ok(n) = err.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut b = buf.locked();
                b.push_str(&String::from_utf8_lossy(&chunk[..n]));
                // Only the last 4 KB: enough for the error message.
                if b.len() > 4096 {
                    let cut = b.len() - 4096;
                    let cut = (cut..b.len()).find(|&i| b.is_char_boundary(i)).unwrap_or(b.len());
                    b.drain(..cut);
                }
            }
        });
    }
    Ok(Transport { r: Box::new(stdout), w: Box::new(stdin), child: Some(child), stderr, attach_sync: false })
}

impl RemoteHost {
    fn request_reply(&self, req: Request, waiter: Waiter, rx: mpsc::Receiver<Response>) -> Result<Response> {
        let limit = call_timeout(&req, self.shared.call_limit_millis.load(Ordering::Relaxed));
        let changes = changes_files(&req);
        let id = self.start(req, waiter)?;
        // From here the request is out: a change may be made whether or not its answer arrives.
        match rx.recv_timeout(limit) {
            Ok(response) => Ok(response),
            Err(mpsc::RecvTimeoutError::Disconnected) if changes => Err(HostError::Uncertain(format!(
                "the connection was lost before the change was confirmed; check the files before retrying ({})",
                self.disconnected()
            ))),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(self.disconnected()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Serialize abandonment with route(): either remove the waiter
                // before the reply arrives, or accept the reply it just sent.
                let mut waiters = self.shared.waiters.locked();
                waiters.remove(&id);
                if let Ok(response) = rx.try_recv() {
                    return Ok(response);
                }
                let late = format!("the agent did not answer within {}", wait_text(limit));
                Err(if changes {
                    HostError::Uncertain(format!("{late}; the change may still be made, check the files before retrying"))
                } else {
                    HostError::Op(proto::Error::Other(late))
                })
            }
        }
    }

    /// Copies are cancellable mutations: after stopping, wait for the agent to
    /// remove its staging entry instead of reporting a completed cancellation early.
    fn copy_call(&self, req: Request, cancel: Option<&AtomicBool>) -> Result<Response> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(HostError::Op(proto::Error::Cancelled));
        }
        let limit = call_timeout(&req, self.shared.call_limit_millis.load(Ordering::Relaxed));
        let started = std::time::Instant::now();
        let (tx, rx) = mpsc::channel();
        let id = self.start(req, Waiter::Once(tx))?;
        let mut stopping = None;
        loop {
            if stopping.is_none() && (started.elapsed() >= limit || cancel.is_some_and(|c| c.load(Ordering::Acquire))) {
                self.cancel(id);
                stopping = Some(std::time::Instant::now());
            }
            match rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(response) => return Ok(response),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(HostError::Uncertain("the connection was lost during the copy; inspect the source and destination before retrying".into()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if stopping.is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(5)) {
                self.shared.waiters.locked().remove(&id);
                return Err(HostError::Uncertain("the copy has not confirmed cancellation; inspect the source and destination before retrying".into()));
            }
        }
    }

    /// Connect over any reader/writer pair (no reconnect).
    pub fn from_streams(r: Box<dyn Read + Send>, w: Box<dyn Write + Send>, label: impl Into<String>) -> Result<Self> {
        Self::open(Transport::pipes(r, w), None, None, label)
    }

    /// Start a child process (local agent binary; no reconnection).
    pub fn spawn(cmd: Command, label: impl Into<String>) -> Result<Self> {
        Self::open(spawn_transport(cmd)?, None, None, label)
    }

    /// Reconnectable connection: `connector` sets up a fresh transport per attempt,
    /// `session` finds the session (terminals) on the server.
    pub fn connect(connector: Connector, session: String, label: impl Into<String>) -> Result<Self> {
        let t = connector()?;
        Self::open(t, Some(connector), Some(session), label)
    }

    fn open(t: Transport, connector: Option<Connector>, session: Option<String>, label: impl Into<String>) -> Result<Self> {
        let (info, reader, writer, child, stderr) = handshake(t, session.as_deref())?;
        let label = label.into();
        let reconnects = connector.is_some();
        let ssh_identity = (reconnects && label.starts_with("ssh://")).then(|| (info.hostname.clone(), info.home.clone()));
        let shared = Arc::new(Shared { next_id: AtomicU32::new(2), ..Default::default() });
        shared.session.locked().clone_from(&session);
        shared.set_writer(writer).map_err(|e| HostError::Disconnected(e.to_string()))?;
        *shared.child.locked() = child;
        *shared.stderr.locked() = stderr;
        let reader_shared = shared.clone();
        std::thread::Builder::new()
            .name("host-reader".into())
            .spawn(move || {
                reader_loop(
                    reader_shared.clone(),
                    reader_shared.counted_reader(reader),
                    connector.map(|connector| Reconnect { connector, ssh_identity }),
                    session,
                )
            })
            .map_err(|e| HostError::Disconnected(e.to_string()))?;
        // Liveness probe on reconnectable (i.e. real, remote) connections: two misses in a row drop it
        // and reconnecting starts. Skipped while already down or reconnecting.
        if reconnects {
            let weak = Arc::downgrade(&shared);
            let (every, deadline) = heartbeat_timing();
            std::thread::Builder::new()
                .name("host-heartbeat".into())
                .spawn(move || {
                    let mut misses = 0;
                    let mut first = true;
                    loop {
                        // The first probe is at once: it is what the first round trip is measured by.
                        if !std::mem::take(&mut first) {
                            std::thread::sleep(every);
                        }
                        let Some(shared) = weak.upgrade() else { return };
                        if shared.closing.load(Ordering::Relaxed) {
                            return;
                        }
                        if shared.broken().is_some() {
                            misses = 0;
                            continue;
                        }
                        let before = shared.traffic();
                        // Not answered in time, but the link moved data meanwhile: the reply waits behind a big frame.
                        if shared.ping(deadline) || shared.moved_since(before) {
                            misses = 0;
                        } else {
                            misses += 1;
                            if misses >= 2 {
                                shared.drop_unresponsive();
                                misses = 0;
                            }
                        }
                    }
                })
                .ok();
        }
        Ok(RemoteHost { shared, info, label, remote: true })
    }

    fn disconnected(&self) -> HostError {
        self.disconnected_by(None)
    }

    /// [`Self::disconnected`], with the write error that showed it when the connection was not known to be down.
    fn disconnected_by(&self, cause: Option<&std::io::Error>) -> HostError {
        let why = self.shared.broken().unwrap_or_else(|| cause.map_or_else(|| "connection lost".into(), |e| format!("connection lost ({e})")));
        let tail = self.shared.stderr_tail();
        HostError::Disconnected(if tail.is_empty() { why } else { format!("{why}\n{tail}") })
    }

    fn send(&self, id: u32, req: Request) -> Result<()> {
        if self.shared.broken().is_some() {
            return Err(self.disconnected());
        }
        match self.shared.send(id, &req) {
            Ok(()) => Ok(()),
            Err(outbox::SendError::NotSent(e)) => Err(self.disconnected_by(Some(&e))),
            // The connection stopped writing: give it up (a reconnectable one comes back). The frame may still have gone out.
            Err(outbox::SendError::Stalled) => {
                self.shared.stalled();
                Err(if changes_files(&req) {
                    HostError::Uncertain(
                        "the connection stopped sending while the change was on its way; it may still reach the server, check the files before retrying".into(),
                    )
                } else {
                    self.disconnected()
                })
            }
        }
    }

    /// Send without waiting for a reply (id 0). Only queues, so it is safe on the UI thread; the writer thread does the
    /// blocking. A peer that never drains its queue ends the connection rather than losing input.
    fn notify(&self, req: Request) {
        if self.shared.broken().is_some() {
            return;
        }
        if let Err(e) = self.shared.post(0, &req)
            && e.kind() == std::io::ErrorKind::WouldBlock
        {
            self.shared.stalled();
        }
    }

    fn start(&self, req: Request, waiter: Waiter) -> Result<u32> {
        let id = loop {
            let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
            if id != 0 {
                break id; // 0 is reserved for events
            }
        };
        self.shared.waiters.locked().insert(id, waiter);
        if let Err(e) = self.send(id, req) {
            self.shared.waiters.locked().remove(&id);
            return Err(e);
        }
        Ok(id)
    }

    /// Pin the timeout of all calls (zero: per-request-type default, 2 min for file operations).
    pub fn set_call_timeout(&self, limit: std::time::Duration) {
        self.shared.call_limit_millis.store(u64::try_from(limit.as_millis()).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// Connection state changes.
    pub fn status_events(&self) -> mpsc::Receiver<ConnStatus> {
        let (tx, rx) = mpsc::channel();
        self.shared.status.locked().push(tx);
        rx
    }
}

struct Reconnect {
    connector: Connector,
    ssh_identity: Option<(String, String)>,
}

/// Reader thread: dispatch frames; after a drop reconnect (if there is a connector)
/// and keep reading on the same thread.
fn reader_loop(shared: Arc<Shared>, mut reader: BufReader<Box<dyn Read + Send>>, reconnect: Option<Reconnect>, session: Option<String>) {
    loop {
        let why = loop {
            match proto::read_frame::<Response>(&mut reader) {
                Ok(Some(frame)) => shared.route(frame),
                Ok(None) => break "the agent closed the connection".to_string(),
                Err(e) => break e.to_string(),
            }
        };
        let (Some(Reconnect { connector, ssh_identity }), false) = (&reconnect, shared.closing.load(Ordering::Relaxed)) else {
            shared.fail(why);
            return;
        };
        // Pending calls get "no connection" right away; terminals stay open.
        *shared.broken.locked() = Some(format!("reconnecting ({why})"));
        shared.clear_writer();
        shared.waiters.locked().clear();
        if let Some(mut c) = shared.child.locked().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let clock = clock::current();
        let deadline = clock.now() + reconnect_window();
        let mut delay = std::time::Duration::from_secs(1);
        let mut attempt = 0;
        let mut error = why;
        loop {
            attempt += 1;
            shared.emit(ConnStatus::Reconnecting { attempt, error: error.clone() });
            clock.sleep(delay);
            if shared.closing.load(Ordering::Relaxed) {
                shared.fail("closed".into());
                return;
            }
            match connector().and_then(|t| handshake(t, session.as_deref())) {
                Ok((info, r, w, mut child, stderr)) => {
                    // If the window closed during reconnect nobody owns the new connection: don't leak ssh or the session.
                    if shared.closing.load(Ordering::Relaxed) {
                        if let Some(c) = child.as_mut() {
                            let _ = c.kill();
                            let _ = c.wait();
                        }
                        shared.fail("closed".into());
                        return;
                    }
                    if ssh_identity.as_ref().is_some_and(|(hostname, home)| *hostname != info.hostname || *home != info.home) {
                        if let Some(c) = child.as_mut() {
                            let _ = c.kill();
                            let _ = c.wait();
                        }
                        let why = "the SSH host or account changed; reconnect explicitly to open it".to_string();
                        *shared.broken.locked() = Some(why.clone());
                        shared.fail(why.clone());
                        shared.emit(ConnStatus::Lost(why));
                        return;
                    }
                    if let Err(e) = shared.set_writer(w) {
                        if let Some(c) = child.as_mut() {
                            let _ = c.kill();
                            let _ = c.wait();
                        }
                        error = e.to_string();
                        continue;
                    }
                    *shared.child.locked() = child;
                    *shared.stderr.locked() = stderr;
                    if !info.resumed {
                        // The server lost the session: terminals are gone.
                        for (_, tx) in shared.ptys.locked().drain() {
                            let _ = tx.send(PtyEvent::Exit(None));
                        }
                    }
                    shared.end_procs();
                    *shared.broken.locked() = None;
                    if let Some(paths) = shared.last_watch.locked().clone() {
                        let _ = shared.post(0, &Request::Watch { paths });
                    }
                    shared.emit(ConnStatus::Connected { resumed: info.resumed });
                    reader = shared.counted_reader(r);
                    break;
                }
                Err(e) => {
                    error = e.to_string();
                    if clock.now() >= deadline {
                        shared.fail(format!("gave up reconnecting: {error}"));
                        shared.emit(ConnStatus::Lost(error));
                        return;
                    }
                    delay = (delay * 2).min(std::time::Duration::from_secs(15));
                }
            }
        }
    }
}

impl Host for RemoteHost {
    fn info(&self) -> &HostInfo {
        &self.info
    }
    fn round_trip(&self) -> Option<std::time::Duration> {
        Some(self.shared.round_trip_micros.load(Ordering::Relaxed)).filter(|m| *m > 0).map(std::time::Duration::from_micros)
    }
    fn pty_adopt(&self, pty: u32, instance: String, secret: String) -> Result<(Pty, u64)> {
        self.adopt(pty, instance, secret)
    }
    fn session(&self) -> Option<String> {
        self.shared.session.locked().clone()
    }
    fn keep_session(&self) {
        self.shared.keep_session.store(true, Ordering::Relaxed);
    }
    fn keep_for(&self, secs: u64) {
        self.notify(Request::KeepFor { secs });
    }
    fn label(&self) -> String {
        self.label.clone()
    }
    fn is_remote(&self) -> bool {
        self.remote
    }

    fn call(&self, req: Request) -> Result<Response> {
        if matches!(req, Request::Copy { .. }) {
            return self.copy_call(req, None);
        }
        let (tx, rx) = mpsc::channel();
        self.request_reply(req, Waiter::Once(tx), rx)
    }

    fn copy_path_cancellable(&self, from: &str, to: &str, cancel: &AtomicBool) -> Result<()> {
        match self.copy_call(Request::Copy { from: from.into(), to: to.into() }, Some(cancel))? {
            Response::Done => Ok(()),
            Response::Error(e) => Err(HostError::Op(e)),
            other => Err(unexpected(other)),
        }
    }

    fn search(&self, query: SearchQuery) -> Result<SearchStream> {
        let (tx, rx) = mpsc::channel();
        let id = self.start(Request::Search(query), Waiter::Stream(tx))?;
        Ok(SearchStream { id, rx })
    }

    fn hash_tree(&self, root: &str, ignore: Vec<String>, gitignore: bool, limit: u32, only: Option<Vec<String>>) -> Result<HashStream> {
        let (tx, rx) = mpsc::channel();
        let id = self.start(Request::HashTree { root: root.into(), ignore, gitignore, limit, only }, Waiter::Stream(tx))?;
        Ok(HashStream { id, rx })
    }

    fn cancel(&self, id: u32) {
        self.notify(Request::Cancel { id });
    }

    fn pty_spawn(&self, cols: u16, rows: u16, cwd: Option<String>, shell: Option<String>) -> Result<Pty> {
        let (tx, rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        match self.request_reply(Request::PtySpawn { cols, rows, cwd, shell }, Waiter::PtySpawn(tx, ev_tx), rx)? {
            Response::PtySpawned { pty } => Ok(Pty { id: pty, events: ev_rx }),
            other => Err(unexpected(other)),
        }
    }

    fn pty_spawn_ex(&self, spec: PtySpec) -> Result<Pty> {
        let (tx, rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        let PtySpec { cols, rows, cwd, shell, args, env, integration } = spec;
        match self.request_reply(Request::PtySpawnEx { cols, rows, cwd, shell, args, env, integration }, Waiter::PtySpawn(tx, ev_tx), rx)? {
            Response::PtySpawned { pty } => Ok(Pty { id: pty, events: ev_rx }),
            other => Err(unexpected(other)),
        }
    }

    fn pty_input(&self, pty: u32, data: Vec<u8>) {
        self.notify(Request::PtyInput { pty, data });
    }

    fn pty_resize(&self, pty: u32, cols: u16, rows: u16) {
        self.notify(Request::PtyResize { pty, cols, rows });
    }

    fn pty_kill(&self, pty: u32) {
        self.notify(Request::PtyKill { pty });
    }

    fn proc_spawn(&self, program: &str, args: Vec<String>, cwd: Option<String>) -> Result<Proc> {
        let (tx, rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        match self.request_reply(Request::ProcSpawn { program: program.into(), args, cwd }, Waiter::ProcSpawn(tx, ev_tx), rx)? {
            Response::ProcSpawned { proc } => Ok(Proc { id: proc, events: ev_rx }),
            other => Err(unexpected(other)),
        }
    }

    fn task_spawn(&self, command: proto::TaskCommand, cwd: Option<String>, env: Vec<(String, Option<String>)>) -> Result<Proc> {
        let (tx, rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        match self.request_reply(Request::TaskSpawn { command, cwd, env }, Waiter::ProcSpawn(tx, ev_tx), rx)? {
            Response::ProcSpawned { proc } => Ok(Proc { id: proc, events: ev_rx }),
            other => Err(unexpected(other)),
        }
    }

    fn proc_input(&self, proc: u32, data: Vec<u8>) {
        self.notify(Request::ProcInput { proc, data });
    }

    fn proc_kill(&self, proc: u32) {
        self.notify(Request::ProcKill { proc });
    }

    fn watch(&self, paths: Vec<String>) {
        *self.shared.last_watch.locked() = Some(paths.clone());
        self.notify(Request::Watch { paths });
    }

    fn fs_events(&self) -> mpsc::Receiver<FsChanges> {
        let (tx, rx) = mpsc::channel();
        *self.shared.fs.locked() = Some(tx);
        rx
    }

    fn status_events(&self) -> mpsc::Receiver<ConnStatus> {
        RemoteHost::status_events(self)
    }
}

/// A request that changes files: once sent, an unanswered one may still have been carried out.
fn changes_files(req: &Request) -> bool {
    matches!(
        req,
        Request::Write { .. }
            | Request::WriteNew { .. }
            | Request::CreateFile { .. }
            | Request::CreateDir { .. }
            | Request::Rename { .. }
            | Request::Delete { .. }
    )
}

/// A wait as people say it: whole seconds, or milliseconds below one.
fn wait_text(limit: std::time::Duration) -> String {
    if limit >= std::time::Duration::from_secs(1) { format!("{} seconds", limit.as_secs()) } else { format!("{} ms", limit.as_millis()) }
}

/// Longest wait per request: ordinary file ops get 2 minutes; large-output or long jobs (commands,
/// big file scans) get more, in line with the agent's own limits (10 minutes).
fn call_timeout(req: &Request, override_millis: u64) -> std::time::Duration {
    if override_millis > 0 {
        return std::time::Duration::from_millis(override_millis);
    }
    match req {
        Request::Exec { .. } | Request::LineIndex { .. } | Request::ReadLines { .. } | Request::Copy { .. } => std::time::Duration::from_secs(15 * 60),
        _ => std::time::Duration::from_secs(120),
    }
}

impl Drop for RemoteHost {
    fn drop(&mut self) {
        // Closing on purpose: tell the agent so the daemon closes shells and processes now instead of holding the session "detached" for 5 minutes.
        // (Best effort: ignored if the connection is already down.)
        self.shared.closing.store(true, Ordering::Relaxed); // first, so the reader doesn't try to reconnect when the agent closes
        // Waited for (briefly), because the child is killed right below and would take an unsent Bye with it.
        if !self.shared.keep_session.load(Ordering::Relaxed)
            && let Ok(w) = self.shared.writer()
            && let Ok(bytes) = Shared::encode(0, &Request::Bye)
        {
            let _ = w.send_within(bytes, std::time::Duration::from_secs(1));
        }
        self.shared.end_connection();
        if let Some(mut child) = self.shared.child.locked().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod copy_tests;
#[cfg(test)]
mod tests;
