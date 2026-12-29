//! Protocol between the UI and the agent. The same messages are used in-process locally and
//! remotely over `ssh` stdio.
//!
//! Frame: 4-byte little-endian length + `Frame` encoded with postcard.
//!
//! Multiplexing: each request has an `id`; replies carry the same `id` (repeatedly for
//! streams like search). `id == 0` is special: agent → client it's an unsolicited
//! event (terminal output), client → agent it means "no reply wanted"
//! (terminal input, so a keystroke doesn't wait for a round trip).
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

#[cfg(test)]
test_home::isolate!();

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

/// Prefix of a daemon session id that only one live connection may hold (a window's terminals on the local terminal
/// daemon): a second `Hello` for it is refused while the first connection lives. Other sessions are taken over by the
/// newest connection (an SSH reconnect while the old connection is still half-open).
pub const EXCLUSIVE_SESSION: &str = "x-";

/// What the `--attach` bridge prints on stdout before the daemon's first frame. The remote user's startup files
/// (`~/.zshenv`, `~/.bashrc`) run before the bridge and may print to stdout; the client skips everything up to this.
pub const ATTACH_SYNC: &[u8] = b"\0codeyard-attach\0";

/// Terminal output an agent may have on its way to a client: once this much of one terminal has not been confirmed by receipts,
/// the agent stops reading that terminal, so its program waits as it would for a slow screen. What is on its way sits ahead
/// of every other terminal's echo in the connection's buffers (ssh alone takes 2 MB), so this is what bounds that wait.
pub const PTY_WINDOW: usize = 256 * 1024;
/// Output one receipt confirms: a `PtyStatus` with id 0, which asks nothing (no one waits for the answer). An agent from
/// before receipts ignores it, and an agent holds output back only on a connection that has given one (for terminal 0, which
/// does not exist, when it opens), so neither side needs the other to know them (docs/decisions/0004-terminal-output-receipts.md).
pub const PTY_RECEIPT: usize = 64 * 1024;

/// Compared in the handshake; on mismatch the agent is reinstalled, and the terminals an older release's local daemon keeps are
/// lost to this one. Raised only when old messages change. A new variant goes to the end of its enum and is sent only to agents
/// of this build: the one in this process, and those installed under the hash of their binary (SSH, containers, WSL).
pub const VERSION: u32 = 19;

/// Max size of one frame. Larger files are read in chunks.
pub const MAX_FRAME: usize = 64 * 1024 * 1024;

/// Largest file the agent returns in one go.
pub const MAX_FILE: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Frame<T> {
    pub id: u32,
    pub body: T,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// `session`: ID of the previous session when reconnecting (in daemon mode
    /// terminals and watches resume where they were). A session id that starts with [`EXCLUSIVE_SESSION`] is refused
    /// with `PermissionDenied` while another connection is attached to it, instead of being taken over.
    Hello {
        client_version: u32,
        session: Option<String>,
    },
    /// Client is leaving on purpose (window closed): the daemon ends the session without waiting `GRACE`; shells and processes stop at once.
    Bye,
    /// Liveness probe: the dispatch thread answers `Done` at once (independent of the pool and processes).
    Ping,
    ReadDir {
        path: String,
    },
    Stat {
        path: String,
    },
    Read {
        path: String,
    },
    /// `expect_hash`: hash of the version the user started editing.
    /// If the file on disk differs nothing is written and `Conflict` comes back. `None`: new file
    /// or deliberate overwrite.
    Write {
        path: String,
        data: Vec<u8>,
        expect_hash: Option<u64>,
    },
    /// Files under the root (relative paths), honouring .gitignore. For quick open.
    ListFiles {
        root: String,
        limit: u32,
    },
    /// New empty file; `AlreadyExists` if present (never overwrites).
    CreateFile {
        path: String,
    },
    CreateDir {
        path: String,
    },
    /// `AlreadyExists` if the target exists.
    Rename {
        from: String,
        to: String,
    },
    /// File or folder (with its contents). The root and the home directory are refused.
    Delete {
        path: String,
    },
    /// Search in files: `SearchChunk` parts, then `SearchDone`.
    Search(SearchQuery),
    /// Stop a running request: a stream (search, folder walk), a copy, or an exec (the command and what it started; it is answered
    /// with `Cancelled`). An id the agent does not know (finished, or never started) is a no-op that is answered with `Done`.
    Cancel {
        id: u32,
    },
    /// Open a shell. `shell`: the user's shell (`$SHELL`) if unset.
    PtySpawn {
        cols: u16,
        rows: u16,
        cwd: Option<String>,
        shell: Option<String>,
    },
    PtyInput {
        pty: u32,
        data: Vec<u8>,
    },
    PtyResize {
        pty: u32,
        cols: u16,
        rows: u16,
    },
    PtyKill {
        pty: u32,
    },
    /// Change the watched path set (open files, folders expanded in the tree).
    /// Changes arrive as `FsChanged` events.
    Watch {
        paths: Vec<String>,
    },
    /// Run the command, `Exited` when done (git). A bare program name is looked up with the login shell.
    Exec {
        program: String,
        args: Vec<String>,
        cwd: Option<String>,
        stdin: Option<Vec<u8>>,
    },
    /// Long-running process over pipes (language server). Output as `ProcOutput` events.
    /// Processes are terminated if the connection drops; the client restarts them.
    ProcSpawn {
        program: String,
        args: Vec<String>,
        cwd: Option<String>,
    },
    ProcInput {
        proc: u32,
        data: Vec<u8>,
    },
    ProcKill {
        proc: u32,
    },
    /// Large file: line count and size (`LineIndex`); the index is cached in the agent.
    LineIndex {
        path: String,
    },
    /// Range of lines from a large file (`Lines`).
    ReadLines {
        path: String,
        start: u64,
        count: u32,
    },
    /// Folder comparison. `only: None` walks the root and streams a record per entry without hashing (`HashChunk`, then
    /// `HashDone`); `only: Some(paths)` hashes exactly those files (relative to the root, never `..` or absolute) and
    /// streams the same records with `hash` set. Symlinks are never followed. `ignore`: globs (gitignore syntax) to skip;
    /// `gitignore`: also honour `.gitignore` files. `limit` caps the number of entries walked.
    HashTree {
        root: String,
        ignore: Vec<String>,
        gitignore: bool,
        limit: u32,
        only: Option<Vec<String>>,
    },
    /// Open a terminal with a chosen program: `args` replace the default login flag, `env` is added to the environment;
    /// `integration` sets up shell integration (prompt and folder marks) for zsh, bash and fish started as login shells.
    /// Answered with `PtySpawned` like `PtySpawn`.
    PtySpawnEx {
        cols: u16,
        rows: u16,
        cwd: Option<String>,
        shell: Option<String>,
        args: Option<Vec<String>>,
        env: Vec<(String, String)>,
        integration: bool,
    },
    /// Is a program running in the foreground of this terminal, and where is its shell? (`PtyStatus`)
    PtyStatus {
        pty: u32,
    },
    /// The shells this machine offers (`Shells`).
    ListShells,
    /// Read one regular file beneath `root` through directory handles, without following symlinks.
    /// `path` is a nonempty '/'-separated relative path; hidden and special components are refused.
    /// Answers `File`, or `Error` (including `IsDirectory` and `TooLarge`).
    ReadPreview {
        root: String,
        path: String,
    },
    /// Copy a file, directory or symlink without following links. Publishes atomically;
    /// `AlreadyExists` if the destination is occupied. Failed copies leave no destination.
    /// Answers the copy's `Fingerprint`, taken before it had its name.
    Copy {
        from: String,
        to: String,
    },
    /// Run a task: answered with `ProcSpawned`, then `ProcOutput` (stdout and stderr in one stream, as written) and
    /// `ProcExit`. It leads its own process group (a job object on Windows), so `ProcKill` stops what it started too;
    /// the `ProcExit` after a kill has `code: None`. Standard input is closed.
    TaskSpawn {
        command: TaskCommand,
        cwd: Option<String>,
        /// Set (`Some`) or remove (`None`) variables, in order, on top of the agent's environment.
        env: Vec<(String, Option<String>)>,
    },
    /// The token a client keeps to attach to this terminal again after it restarts (`PtyToken`): the agent process's
    /// random instance id and a random secret of this terminal. Never a process id.
    PtyToken {
        pty: u32,
    },
    /// Take this session's terminal `pty` back after a restart, proving it with its token (`PtyAttached`). Refused with
    /// `NotFound` when the terminal has ended, and with `PermissionDenied` when the instance or secret is not the one this
    /// agent gave (another agent process, a guessed or stale token).
    PtyAttach {
        pty: u32,
        instance: String,
        secret: String,
    },
    /// The session's open terminals (`PtyList`), so a client can close the ones it did not take back.
    PtyList,
    /// Daemon mode: keep this session (its terminals) this many seconds after its connection ends, instead of the
    /// daemon's default; 0 ends it as soon as the connection ends. No reply.
    KeepFor {
        secs: u64,
    },
    /// Where each path really is (`RealPaths`): every symbolic link followed, the link at the end too when its target
    /// does not exist, and missing parts appended to their nearest existing folder, so a check on the answer holds for
    /// what reading or writing the path would reach. One result per path, in order.
    RealPaths {
        paths: Vec<String>,
    },
    /// Metadata for the entry itself, without following a final symlink or directory junction.
    Lstat {
        path: String,
    },
    /// Atomically publish a complete new file. Never overwrites or follows an existing destination entry.
    WriteNew {
        path: String,
        data: Vec<u8>,
    },
    /// A value that changes with anything at the path: an entry added, removed, written, replaced or linked elsewhere
    /// (`Fingerprint`). Contents are not read.
    Fingerprint {
        path: String,
    },
    /// Take the path away if its `Fingerprint` is still this one: into the folder of `SetAside` (which is also the answer). Where it
    /// cannot be moved there, `for_good` deletes it (`Done`); without that nothing is changed (`Unsupported`, with the reason). If
    /// it is another one, `Conflict` with the path where it is now: its own, or another if that
    /// was taken meanwhile.
    DeleteUnchanged {
        path: String,
        fingerprint: u64,
        for_good: bool,
    },
    /// Move the path to this machine's folder of deleted files, where it can be moved back from (`SetAside`), instead of
    /// deleting it. Refused where `Delete` is; fails with nothing changed when the folder is on another disk.
    SetAside {
        path: String,
    },
    /// Remove what that folder has kept for too long, or too much of.
    CleanSetAside,
    /// `codeyard FILE` in a terminal of this daemon: the first and only frame of a connection of its own, never on a client's.
    /// Answered with `OpenState` (one, or with `wait` a second one when the tab is closed) or `Error`. The connection ending
    /// before that takes the request back.
    OpenFile {
        token: OpenToken,
        file: FileToOpen,
    },
    /// This connection's client answers `Response::OpenFile`: the session's new terminals get the `codeyard` command, and the
    /// requests nobody has answered yet are sent (again). No reply. Sent on ssh connections only: an agent that does not know
    /// it ends the connection, and a daemon on the user's own computer can be older than the app.
    AcceptOpens,
    /// What became of request `open`. No reply.
    OpenAnswer {
        open: u64,
        state: OpenState,
    },
}

/// What a terminal's `codeyard` command proves itself with: random, one per terminal, in the terminal's environment only.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenToken(pub String);

impl std::fmt::Debug for OpenToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OpenToken(…)")
    }
}

/// The file a terminal's `codeyard` command asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileToOpen {
    /// Absolute, on the machine the terminal runs on.
    pub path: String,
    /// Line and column, from 1.
    pub goto: Option<(u32, u32)>,
    /// The command returns only when the file's tab is closed.
    pub wait: bool,
}

/// How a `codeyard` command's request goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpenState {
    Opened,
    /// Its tab was closed (after `Opened`, with `wait`).
    Closed,
    /// The client could not show the file.
    NotOpened,
    /// The app quit with the tab still open.
    Quit,
    /// The session ended with the tab still open.
    SessionEnded,
    /// No client is connected to the terminal's session.
    NoWindow,
}

/// The shell a Windows host runs when a request names none: a terminal (`PtySpawn`, found through `%COMSPEC%`, which names
/// it) and a shell task (`TaskCommand::Shell`) both start it, so a client quotes for cmd what it types or sends to them.
pub const WINDOWS_DEFAULT_SHELL: &str = "cmd.exe";

/// What `TaskSpawn` runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TaskCommand {
    /// `program` with exactly these arguments; a bare name is looked up on the user's PATH (login shell on Unix).
    Process { program: String, args: Vec<String> },
    /// `line` passed to a shell as one argument: `shell` (default: the user's login shell, `WINDOWS_DEFAULT_SHELL` on Windows) with
    /// `args` before it (default: `-l -c`, `/d /s /c` for cmd.exe).
    Shell { shell: Option<String>, args: Option<Vec<String>>, line: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ChangeKind {
    Created,
    Modified,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchQuery {
    pub root: String,
    pub pattern: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    /// Globs (gitignore syntax): everything if empty.
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub max_results: u32,
}

/// One entry of a `HashTree` stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HashRecord {
    /// Relative to the root, '/' separated.
    pub path: String,
    pub kind: Kind,
    pub size: u64,
    /// Unix epoch milliseconds.
    pub mtime_ms: i64,
    /// `content_hash` of the file; `None` when it was not asked for or could not be read (see `error`).
    pub hash: Option<u64>,
    /// Target of a symlink, as stored in the link.
    pub link: Option<String>,
    /// Why this entry could not be read (permission denied...); the walk went on.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileMatches {
    /// Relative to the root.
    pub path: String,
    pub matches: Vec<LineMatch>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LineMatch {
    /// 1-based; the first line of a match that spans several.
    pub line: u32,
    /// Preview of the line (long lines are truncated). For a query that spans lines, the lines its matches cover, with `\n`
    /// between them whatever the file uses.
    pub preview: String,
    /// Matches within the preview (bytes). A match that spans lines and is longer than the preview is cut at its end.
    pub ranges: Vec<(u32, u32)>,
    /// Column of the first match in the line (characters, 0-based), to scroll to it.
    pub column: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Response {
    Hello(HostInfo),
    Entries(Vec<DirEntry>),
    Stat(Meta),
    File {
        data: Vec<u8>,
        hash: u64,
    },
    Written {
        hash: u64,
    },
    Files {
        paths: Vec<String>,
        truncated: bool,
    },
    Done,
    SearchChunk(Vec<FileMatches>),
    SearchDone {
        files: u32,
        matches: u32,
        truncated: bool,
        cancelled: bool,
    },
    HashChunk(Vec<HashRecord>),
    HashDone {
        entries: u32,
        truncated: bool,
        cancelled: bool,
    },
    PtySpawned {
        pty: u32,
    },
    /// Event (id 0).
    PtyOutput {
        pty: u32,
        data: Vec<u8>,
    },
    /// Event (id 0).
    PtyExit {
        pty: u32,
        code: Option<i32>,
    },
    /// Event (id 0): change in the watched paths.
    FsChanged(Vec<(String, ChangeKind)>),
    Error(Error),
    Exited {
        code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    ProcSpawned {
        proc: u32,
    },
    /// Event (id 0).
    ProcOutput {
        proc: u32,
        data: Vec<u8>,
    },
    /// Event (id 0).
    ProcExit {
        proc: u32,
        code: Option<i32>,
    },
    LineIndex {
        lines: u64,
        size: u64,
    },
    Lines(Vec<String>),
    PtyStatus {
        /// A program other than the shell holds the terminal (`None`: cannot tell here).
        busy: Option<bool>,
        /// Its name.
        name: Option<String>,
        /// The shell's working folder.
        cwd: Option<String>,
    },
    Shells(Vec<String>),
    PtyToken {
        instance: String,
        secret: String,
    },
    PtyAttached {
        pty: u32,
        /// Bytes the terminal has written since it started (its output sequence number).
        sequence: u64,
        /// Bytes of its output lost while no client was attached (the backlog keeps the last 256 KB).
        dropped: u64,
    },
    PtyList(Vec<u32>),
    RealPaths(Vec<std::result::Result<String, Error>>),
    Fingerprint(u64),
    SetAside {
        /// Where the entry is now.
        path: String,
    },
    /// Event: a `codeyard` command in terminal `pty` asks for a file. Comes again after `AcceptOpens` until `open` is answered
    /// for good, so a client that knows `open` already only says how it stands.
    OpenFile {
        /// Random: never used twice, also across sessions.
        open: u64,
        pty: u32,
        file: FileToOpen,
    },
    /// Event: request `open` is over, answered or taken back; nothing said about it is read any more.
    OpenEnded {
        open: u64,
    },
    /// To the command that sent `Request::OpenFile`.
    OpenState(OpenState),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostInfo {
    pub version: u32,
    pub os: String,
    pub arch: String,
    pub home: String,
    pub hostname: String,
    /// Reconnected to the previous session (terminals are alive).
    pub resumed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub kind: Kind,
    /// If a symlink, the type of the target (broken link: `None`).
    pub target_kind: Option<Kind>,
}

impl DirEntry {
    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Dir || self.target_kind == Some(Kind::Dir)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub kind: Kind,
    pub size: u64,
    /// Unix epoch milliseconds.
    pub mtime_ms: i64,
    pub readonly: bool,
    /// The file's identity on its filesystem (Unix: device and inode mixed into one value); 0 where unknown.
    /// Writing to a file or into a folder keeps it; deleting and creating the path again changes it.
    pub file_id: u64,
    /// Creation time in Unix epoch milliseconds; 0 where the filesystem does not keep it, and in an `Lstat` on Windows, whose
    /// `file_id` identifies the entry (`Stat` has none there).
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Error {
    NotFound(String),
    PermissionDenied(String),
    IsDirectory(String),
    AlreadyExists(String),
    TooLarge {
        path: String,
        size: u64,
        limit: u64,
    },
    /// The disk differs from the version the edit started from.
    Conflict {
        path: String,
        current_hash: u64,
    },
    VersionMismatch {
        agent: u32,
        client: u32,
    },
    InvalidPattern(String),
    Unsupported(String),
    Other(String),
    Cancelled,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Cancelled => write!(f, "operation cancelled"),
            Error::NotFound(p) => write!(f, "not found: {p}"),
            Error::PermissionDenied(p) => write!(f, "permission denied: {p}"),
            Error::IsDirectory(p) => write!(f, "is a folder: {p}"),
            Error::AlreadyExists(p) => write!(f, "already exists: {p}"),
            Error::TooLarge { path, size, limit } => {
                write!(f, "file too large ({} MB, limit {} MB): {path}", size >> 20, limit >> 20)
            }
            Error::Conflict { path, .. } => write!(f, "changed on disk: {path}"),
            Error::VersionMismatch { agent, client } => {
                write!(f, "protocol version mismatch (agent {agent}, client {client})")
            }
            Error::InvalidPattern(m) => write!(f, "invalid search pattern: {m}"),
            Error::Unsupported(m) => write!(f, "not supported here: {m}"),
            Error::Other(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for Error {}

/// Hash of the file contents: for conflict detection (not cryptographic).
pub fn content_hash(data: &[u8]) -> u64 {
    xxhash_rust::xxh3::xxh3_64(data)
}

/// `content_hash` of a stream, for files too big to hold in memory (same value as hashing the bytes at once).
pub fn content_hash_reader(r: &mut impl Read) -> io::Result<u64> {
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        match r.read(&mut buf) {
            Ok(0) => return Ok(hasher.digest()),
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

pub fn write_frame<T: Serialize>(w: &mut impl Write, frame: &Frame<T>) -> io::Result<()> {
    // `InvalidData`: rejected before any byte was written, so the connection is intact (oversized reply or unserializable
    // body). Real write errors use other kinds.
    let bytes = postcard::to_stdvec(frame).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if bytes.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("frame too large: {} bytes", bytes.len())));
    }
    w.write_all(&(bytes.len() as u32).to_le_bytes())?;
    w.write_all(&bytes)?;
    w.flush()
}

/// `Ok(None)` if the stream closed cleanly.
pub fn read_frame<T: for<'de> Deserialize<'de>>(r: &mut impl Read) -> io::Result<Option<Frame<T>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len[..1]) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    r.read_exact(&mut len[1..])?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::other(format!("frame too large: {len} bytes")));
    }
    // Grow with what actually arrives: a peer that announces a huge frame and stalls must not pin `len` bytes.
    let mut buf = Vec::new();
    r.take(len as u64).read_to_end(&mut buf)?;
    if buf.len() < len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    postcard::from_bytes(&buf).map(Some).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file_to_open() -> FileToOpen {
        FileToOpen { path: "/proje/ığüş.rs".into(), goto: Some((3, 7)), wait: true }
    }

    #[test]
    fn frame_roundtrip() {
        let req = Frame { id: 7, body: Request::Write { path: "a/ğüş.rs".into(), data: vec![1, 2, 3], expect_hash: Some(9) } };
        let mut buf = Vec::new();
        write_frame(&mut buf, &req).unwrap();
        write_frame(&mut buf, &Frame { id: 8, body: Request::Hello { client_version: VERSION, session: None } }).unwrap();
        let mut r = buf.as_slice();
        let a: Frame<Request> = read_frame(&mut r).unwrap().unwrap();
        let b: Frame<Request> = read_frame(&mut r).unwrap().unwrap();
        assert_eq!((a.id, a.body), (7, req.body));
        assert_eq!(b.id, 8);
        assert!(read_frame::<Request>(&mut r).unwrap().is_none());
    }

    #[test]
    fn hash_tree_messages_roundtrip() {
        let req = Request::HashTree {
            root: "~/src".into(),
            ignore: vec![".git".into(), "target".into()],
            gitignore: true,
            limit: 50_000,
            only: Some(vec!["a/b.rs".into()]),
        };
        let rec =
            HashRecord { path: "ğ/x".into(), kind: Kind::Symlink, size: 3, mtime_ms: -5, hash: None, link: Some("../y".into()), error: Some("denied".into()) };
        let mut buf = Vec::new();
        write_frame(&mut buf, &Frame { id: 4, body: req.clone() }).unwrap();
        write_frame(&mut buf, &Frame { id: 4, body: Response::HashChunk(vec![rec.clone()]) }).unwrap();
        write_frame(&mut buf, &Frame { id: 4, body: Response::HashDone { entries: 1, truncated: true, cancelled: false } }).unwrap();
        let mut r = buf.as_slice();
        assert_eq!(read_frame::<Request>(&mut r).unwrap().unwrap().body, req);
        assert_eq!(read_frame::<Response>(&mut r).unwrap().unwrap().body, Response::HashChunk(vec![rec]));
        assert_eq!(read_frame::<Response>(&mut r).unwrap().unwrap().body, Response::HashDone { entries: 1, truncated: true, cancelled: false });
    }

    #[test]
    fn streamed_hash_equals_one_shot_hash() {
        let data: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(content_hash_reader(&mut data.as_slice()).unwrap(), content_hash(&data));
        assert_eq!(content_hash_reader(&mut [].as_slice()).unwrap(), content_hash(&[]));
    }

    #[test]
    fn truncated_header_is_an_error_not_a_clean_close() {
        assert!(read_frame::<Request>(&mut [].as_slice()).unwrap().is_none());
        for count in 1..4 {
            let bytes = [1u8, 0, 0];
            let err = read_frame::<Request>(&mut &bytes[..count]).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof, "header length {count}");
        }
    }

    #[test]
    fn truncated_body_is_an_error_not_a_clean_close() {
        let mut bytes = (MAX_FRAME as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(&[1, 2, 3]);
        let err = read_frame::<Request>(&mut bytes.as_slice()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    }

    /// Records the largest single allocation made by the current thread, so a test can see a buffer sized from an untrusted length prefix.
    struct Biggest;
    thread_local! { static BIGGEST: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
    // SAFETY: forwards every call unchanged to the system allocator; the bookkeeping touches only a const-initialised thread-local.
    unsafe impl std::alloc::GlobalAlloc for Biggest {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            let _ = BIGGEST.try_with(|b| b.set(b.get().max(layout.size())));
            unsafe { std::alloc::System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
            unsafe { std::alloc::System.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
            let _ = BIGGEST.try_with(|b| b.set(b.get().max(new_size)));
            unsafe { std::alloc::System.realloc(ptr, layout, new_size) }
        }
    }
    #[global_allocator]
    static ALLOC: Biggest = Biggest;

    /// Prefix says `MAX_FRAME`, then 10 body bytes arrive and the peer stalls. The call must fail on the stalled read without ever having
    /// allocated a buffer the size of the prefix (a `vec![0; len]` or `with_capacity(len)` would pin 64 MiB per connection).
    #[test]
    fn announced_length_is_not_preallocated() {
        struct Stalled {
            data: Vec<u8>,
            at: usize,
        }
        impl Read for Stalled {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.at < self.data.len() {
                    buf[0] = self.data[self.at];
                    self.at += 1;
                    return Ok(1);
                }
                Err(io::ErrorKind::TimedOut.into())
            }
        }
        let mut data = (MAX_FRAME as u32).to_le_bytes().to_vec();
        data.extend_from_slice(&[7; 10]);
        BIGGEST.with(|b| b.set(0));
        let err = read_frame::<Request>(&mut Stalled { data, at: 0 }).unwrap_err();
        let biggest = BIGGEST.with(|b| b.get());
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(biggest < 1024 * 1024, "read_frame allocated {biggest} bytes for a frame that never arrived (MAX_FRAME is {MAX_FRAME})");
    }

    /// Valid frames of both directions with bytes flipped, cut short or stretched: decoding returns an error or a value,
    /// never panics or allocates without bound (the agent decodes what the app sends, the app what a server's agent sends).
    #[test]
    fn mutated_frames_never_panic() {
        let mut seed = 0x2545F4914F6CDD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut samples: Vec<Vec<u8>> = Vec::new();
        let requests = [
            Request::Write { path: "a/ğüş.rs".into(), data: vec![1, 2, 3], expect_hash: Some(9) },
            Request::ListFiles { root: "/".into(), limit: 10 },
            Request::Hello { client_version: VERSION, session: None },
            Request::ReadPreview { root: "/preview".into(), path: "assets/style.css".into() },
            Request::Copy { from: "/source".into(), to: "/copy".into() },
            Request::Lstat { path: "/entry".into() },
            Request::WriteNew { path: "/new-file".into(), data: vec![1, 2, 3] },
            Request::OpenFile { token: OpenToken("0123".into()), file: file_to_open() },
            Request::OpenAnswer { open: u64::MAX, state: OpenState::Closed },
        ];
        for body in requests {
            let mut b = Vec::new();
            write_frame(&mut b, &Frame { id: 1, body }).unwrap();
            samples.push(b);
        }
        let responses = [
            Response::Files { paths: vec!["a".into(), "b/c".into()], truncated: true },
            Response::Error(Error::NotFound("x".into())),
            Response::Done,
            Response::OpenFile { open: u64::MAX, pty: 3, file: file_to_open() },
        ];
        for body in responses {
            let mut b = Vec::new();
            write_frame(&mut b, &Frame { id: 2, body }).unwrap();
            samples.push(b);
        }
        for _ in 0..20_000 {
            let mut b = samples[(next() % samples.len() as u64) as usize].clone();
            for _ in 0..(1 + next() % 4) {
                if b.len() <= 4 {
                    break;
                }
                let at = 4 + (next() as usize) % (b.len() - 4);
                match next() % 4 {
                    0 => b[at] = next() as u8,
                    1 => b.truncate(at),
                    2 => b.splice(at..at, (0..(next() % 9)).map(|_| 0xff)).for_each(drop),
                    _ => b[at] ^= 0x80,
                }
            }
            // Keep the length header honest half of the time, so the body itself is decoded.
            if next() % 2 == 0 && b.len() >= 4 {
                let n = (b.len() - 4) as u32;
                b[..4].copy_from_slice(&n.to_le_bytes());
            }
            BIGGEST.with(|c| c.set(0));
            let _ = read_frame::<Request>(&mut b.as_slice());
            let _ = read_frame::<Response>(&mut b.as_slice());
            assert!(BIGGEST.with(|c| c.get()) < 16 * 1024 * 1024, "a mutated frame made the decoder allocate {} bytes", BIGGEST.with(|c| c.get()));
        }
    }

    #[test]
    fn garbage_body_is_an_error() {
        let mut bytes = 5u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0xff; 5]);
        assert!(read_frame::<Request>(&mut bytes.as_slice()).is_err());
    }

    #[test]
    fn rejects_oversized_frame_header() {
        let mut r: &[u8] = &(u32::MAX).to_le_bytes();
        // Without the cap this also fails (the body is missing), but as `UnexpectedEof` after trying to read 4 GiB: check it is the cap.
        BIGGEST.with(|b| b.set(0));
        let err = read_frame::<Request>(&mut r).unwrap_err();
        assert!(err.to_string().contains("too large"), "{err}");
        assert_ne!(err.kind(), io::ErrorKind::UnexpectedEof);
        assert!(BIGGEST.with(|b| b.get()) < 1024 * 1024, "the header alone must not cause a big allocation");
    }
    #[test]
    fn new_requests_append_without_reordering_existing_tags() {
        for (request, tag) in [
            (Request::ReadPreview { root: "/root".into(), path: "file.txt".into() }, 29),
            (Request::Copy { from: "/from".into(), to: "/to".into() }, 30),
            (Request::TaskSpawn { command: TaskCommand::Shell { shell: None, args: None, line: "true".into() }, cwd: None, env: Vec::new() }, 31),
            (Request::RealPaths { paths: vec!["/a".into()] }, 36),
            (Request::Lstat { path: "/entry".into() }, 37),
            (Request::WriteNew { path: "/new-file".into(), data: vec![1, 2, 3] }, 38),
            (Request::Fingerprint { path: "/entry".into() }, 39),
            (Request::DeleteUnchanged { path: "/entry".into(), fingerprint: 7, for_good: false }, 40),
            (Request::SetAside { path: "/entry".into() }, 41),
            (Request::CleanSetAside, 42),
            (Request::OpenFile { token: OpenToken("0123".into()), file: file_to_open() }, 43),
            (Request::AcceptOpens, 44),
            (Request::OpenAnswer { open: 7, state: OpenState::Opened }, 45),
        ] {
            let bytes = postcard::to_stdvec(&request).unwrap();
            assert_eq!(bytes[0], tag);
            assert_eq!(postcard::from_bytes::<Request>(&bytes).unwrap(), request);
        }
        for (response, tag) in [(Response::Fingerprint(7), 28), (Response::SetAside { path: "/kept".into() }, 29)] {
            let bytes = postcard::to_stdvec(&response).unwrap();
            assert_eq!(bytes[0], tag);
            assert_eq!(postcard::from_bytes::<Response>(&bytes).unwrap(), response);
        }
    }

    /// Frames as the released 0.25.0 wrote them. Its local daemon keeps people's terminals through an update, so what this build
    /// exchanges with it must stay the same to the byte for as long as `VERSION` is 19.
    #[test]
    fn frames_of_the_daemon_of_0_25_0_are_unchanged() {
        fn check<T: Serialize + for<'de> Deserialize<'de> + PartialEq + std::fmt::Debug>(id: u32, body: T, bytes: &[u8]) {
            let mut written = Vec::new();
            write_frame(&mut written, &Frame { id, body: &body }).unwrap();
            assert_eq!(written, bytes, "{body:?}");
            let read = read_frame::<T>(&mut &bytes[..]).unwrap().unwrap();
            assert_eq!((read.id, read.body), (id, body));
        }
        let info = HostInfo { version: 19, os: "macos".into(), arch: "aarch64".into(), home: "/h".into(), hostname: "m".into(), resumed: true };
        check(1, Response::Hello(info), b"\x17\0\0\0\x01\x00\x13\x05macos\x07aarch64\x02/h\x01m\x01");
        check(0, Response::PtyOutput { pty: 7, data: b"hi".to_vec() }, &[6, 0, 0, 0, 0, 12, 7, 2, 104, 105]);
        check(0, Response::PtyExit { pty: 7, code: Some(3) }, &[5, 0, 0, 0, 0, 13, 7, 1, 6]);
        check(2, Response::Error(Error::PermissionDenied("t".into())), &[5, 0, 0, 0, 2, 15, 1, 1, 116]);
        let status = Response::PtyStatus { busy: Some(true), name: Some("vim".into()), cwd: None };
        check(3, status, &[10, 0, 0, 0, 3, 22, 1, 1, 1, 3, 118, 105, 109, 0]);
        check(4, Response::PtyToken { instance: "i".into(), secret: "s".into() }, &[6, 0, 0, 0, 4, 24, 1, 105, 1, 115]);
        check(5, Response::PtyAttached { pty: 7, sequence: 300, dropped: 1 }, &[6, 0, 0, 0, 5, 25, 7, 172, 2, 1]);
        check(6, Response::PtyList(vec![7, 9]), &[5, 0, 0, 0, 6, 26, 2, 7, 9]);
        check(7, Response::RealPaths(vec![Ok("/a".into())]), &[7, 0, 0, 0, 7, 27, 1, 0, 2, 47, 97]);

        check(1, Request::Hello { client_version: 19, session: Some("w".into()) }, &[6, 0, 0, 0, 1, 0, 19, 1, 1, 119]);
        check(1, Request::Bye, &[2, 0, 0, 0, 1, 1]);
        check(1, Request::PtyInput { pty: 7, data: b"x".to_vec() }, &[5, 0, 0, 0, 1, 15, 7, 1, 120]);
        check(1, Request::PtyKill { pty: 7 }, &[3, 0, 0, 0, 1, 17, 7]);
        check(1, Request::PtyStatus { pty: 7 }, &[3, 0, 0, 0, 1, 27, 7]);
        check(1, Request::PtyToken { pty: 7 }, &[3, 0, 0, 0, 1, 32, 7]);
        check(1, Request::PtyAttach { pty: 7, instance: "i".into(), secret: "s".into() }, &[7, 0, 0, 0, 1, 33, 7, 1, 105, 1, 115]);
        check(1, Request::PtyList, &[2, 0, 0, 0, 1, 34]);
        check(1, Request::KeepFor { secs: 300 }, &[4, 0, 0, 0, 1, 35, 172, 2]);
    }

    #[test]
    fn new_responses_append_without_reordering_existing_tags() {
        for (response, tag) in [
            (Response::RealPaths(Vec::new()), 27),
            (Response::OpenFile { open: 7, pty: 1, file: file_to_open() }, 30),
            (Response::OpenEnded { open: 7 }, 31),
            (Response::OpenState(OpenState::NoWindow), 32),
        ] {
            let bytes = postcard::to_stdvec(&response).unwrap();
            assert_eq!(bytes[0], tag, "{response:?}");
            assert_eq!(postcard::from_bytes::<Response>(&bytes).unwrap(), response);
        }
    }

    #[test]
    fn a_printed_request_does_not_show_its_token() {
        let request = Request::OpenFile { token: OpenToken("s3cret".into()), file: file_to_open() };
        assert!(!format!("{request:?}").contains("s3cret"), "{request:?}");
    }
}
