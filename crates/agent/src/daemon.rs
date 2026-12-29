//! Daemon mode: sessions (terminals, watching) outlive the ssh connection.
//! Each ssh connection is an `--attach` bridge: stdio <-> a per-user unix socket.
//! A dropped session waits `GRACE`; with no sessions left the daemon exits after `IDLE_EXIT`.
//! On Windows the same daemon listens on a named pipe only the current user can open (`daemon_windows.rs`); it keeps
//! the app's local terminals for the next start.

use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
#[cfg(any(unix, windows))]
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use proto::{Error, Frame, Request, Response};

use crate::link::Attached;
use crate::{Locked, Session, hello, opens};

/// A dropped session waits this long (terminals keep running).
pub const GRACE: Duration = Duration::from_secs(300);
/// The daemon exits this long after the last session is gone.
pub const IDLE_EXIT: Duration = Duration::from_secs(600);
/// A write to a connection that makes no progress for this long ends that connection.
const WRITE_STALL: Duration = Duration::from_secs(15);

/// The terminal daemon's socket for protocol `proto_version` (in the app's `terminals` folder): an app that speaks another
/// protocol starts a daemon of its own beside the old one instead of finding one it cannot talk to.
pub fn socket_name(proto_version: u32) -> String {
    format!("d-{proto_version}.sock")
}

/// The socket every version up to 0.14.0 used, whatever its protocol: an update from one of them finds its terminals there.
pub const LEGACY_SOCKET: &str = "d.sock";

struct Entry {
    session: Arc<Session>,
    detached_since: Option<Instant>,
    /// Connections serving the session now. A connection that took the session counts from then on, even while it waits
    /// for the session's writer; one that ends detaches the session only if it was the last.
    connections: usize,
}

pub struct Registry {
    sessions: Mutex<HashMap<String, Entry>>,
    /// How long a write to a connection may make no progress before that connection is ended (`WRITE_STALL`).
    #[cfg_attr(not(unix), allow(dead_code))]
    write_stall: Duration,
    /// Where the daemon listens, once it does: what a `codeyard` command in its terminals connects to (`opens`).
    socket: OnceLock<std::path::PathBuf>,
}

impl Default for Registry {
    fn default() -> Self {
        Registry { sessions: Mutex::default(), write_stall: WRITE_STALL, socket: OnceLock::new() }
    }
}

fn new_session_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let seed = format!("{nanos}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
    format!("{:016x}", proto::content_hash(seed.as_bytes()))
}

impl Registry {
    /// Drive one connection: the first frame must be `Hello { session }`. If the same session
    /// id exists, attach to it (`resumed`), otherwise open a new one. A `codeyard` command in a terminal sends `OpenFile`
    /// instead, never `Hello`: that would take the session from its client.
    pub fn serve_connection(self: &Arc<Self>, input: impl Read, mut output: impl Write + Send + 'static) -> io::Result<()> {
        let mut input = BufReader::new(input);
        let Some(Frame { id, body }) = proto::read_frame::<Request>(&mut input)? else { return Ok(()) };
        let body = match body {
            Request::OpenFile { token, file } => {
                let sessions: Vec<Arc<Session>> = self.sessions.locked().values().map(|e| e.session.clone()).collect();
                return opens::serve(&sessions, (id, &token, file), input, output);
            }
            other => other,
        };
        let Request::Hello { client_version, session } = body else {
            let err = Response::Error(Error::Other("expected a hello first".into()));
            return proto::write_frame(&mut output, &Frame { id, body: &err });
        };
        let mut info = match hello(client_version, false) {
            Ok(Response::Hello(info)) => info,
            Ok(other) => return proto::write_frame(&mut output, &Frame { id, body: &other }),
            Err(e) => return proto::write_frame(&mut output, &Frame { id, body: &Response::Error(e) }),
        };
        let key = session.unwrap_or_else(new_session_id);
        let mut output: Box<dyn Write + Send> = Box::new(output);
        let (sess, result) = loop {
            let mut map = self.sessions.locked();
            // One that ended on purpose stays listed until its last connection is through: whoever comes then gets a new session.
            let (sess, resumed) = match map.get_mut(&key).filter(|e| !e.session.is_stopped()) {
                // An exclusive session is not taken from a connection that is still there.
                Some(e) if key.starts_with(proto::EXCLUSIVE_SESSION) && e.connections > 0 => {
                    let refused = Response::Error(Error::PermissionDenied("the session is in use by another connection".into()));
                    return proto::write_frame(&mut output, &Frame { id, body: &refused });
                }
                Some(e) => {
                    e.detached_since = None;
                    e.connections += 1;
                    (e.session.clone(), true)
                }
                None => {
                    let s = Arc::new(Session { opens: Arc::new(opens::Opens::on(self.socket.get().cloned())), ..Session::default() });
                    map.insert(key.clone(), Entry { session: s.clone(), detached_since: None, connections: 1 });
                    (s, false)
                }
            };
            // The session's writer may be busy for long: the other sessions do not wait for it.
            drop(map);
            info.resumed = resumed;
            match sess.out.attach(output, Some(Frame { id, body: Response::Hello(info.clone()) })) {
                Ok(Attached::Generation(generation)) => {
                    let result = sess.run(&mut input, generation, None);
                    break (sess, result);
                }
                // Its client ended it (`Bye`) after it was looked up: it makes room for a new one.
                Ok(Attached::Ending(unused)) => {
                    output = unused;
                    let mut map = self.sessions.locked();
                    if map.get(&key).is_some_and(|e| Arc::ptr_eq(&e.session, &sess)) {
                        map.remove(&key);
                    }
                }
                Err(e) => break (sess, Err(e)),
            }
        };
        let mut map = self.sessions.locked();
        let Some(e) = map.get_mut(&key).filter(|e| Arc::ptr_eq(&e.session, &sess)) else { return result };
        e.connections = e.connections.saturating_sub(1);
        // A session closed with `Bye` is removed without waiting for grace (the shells are already closed).
        if sess.is_stopped() {
            map.remove(&key);
            return result;
        }
        // The last connection ended: the session is disconnected (or ends now, if its client asked not to keep it).
        if e.connections == 0 {
            if sess.keep_for.load(Ordering::Relaxed) == 0 {
                if let Some(e) = map.remove(&key) {
                    e.session.shutdown();
                }
            } else {
                e.detached_since.get_or_insert_with(Instant::now);
            }
        }
        result
    }

    /// Whether no session is left.
    pub fn is_empty(&self) -> bool {
        self.sessions.locked().is_empty()
    }

    /// Whether any session has a connection attached right now.
    pub fn any_attached(&self) -> bool {
        self.sessions.locked().values().any(|e| e.session.out.is_attached())
    }

    /// Close disconnected sessions whose grace (their own `KeepFor`, else `grace`) has expired. Returns whether any
    /// session is left.
    pub fn reap(&self, grace: Duration) -> bool {
        let mut map = self.sessions.locked();
        map.retain(|_, e| match e.detached_since {
            Some(t) if t.elapsed() >= Some(e.session.keep_for.load(Ordering::Relaxed)).filter(|s| *s != u64::MAX).map_or(grace, Duration::from_secs) => {
                e.session.shutdown();
                false
            }
            _ => true,
        });
        !map.is_empty()
    }
}

/// End sessions whose grace has expired, and the daemon itself once it has had no sessions for `IDLE_EXIT` (`at_exit`
/// runs first). Tests can shorten the durations (seconds): CODEYARD_DAEMON_GRACE / CODEYARD_DAEMON_IDLE.
#[cfg(any(unix, windows))]
fn start_reaper(registry: Arc<Registry>, at_exit: impl FnOnce() + Send + 'static) {
    let secs = |name: &str, default: Duration| std::env::var(name).ok().and_then(|v| v.parse().ok()).map_or(default, Duration::from_secs);
    let (grace, idle) = (secs("CODEYARD_DAEMON_GRACE", GRACE), secs("CODEYARD_DAEMON_IDLE", IDLE_EXIT));
    let tick = Duration::from_secs(10).min(grace.max(Duration::from_secs(1)));
    std::thread::spawn(move || {
        let mut empty_since: Option<Instant> = None;
        loop {
            std::thread::sleep(tick);
            if registry.reap(grace) {
                empty_since = None;
            } else if empty_since.get_or_insert_with(Instant::now).elapsed() >= idle {
                at_exit();
                #[cfg(unix)]
                crate::pty::wait_for_endings();
                std::process::exit(0);
            }
        }
    });
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    use super::*;

    /// Unix socket paths are limited to ~104 bytes (macOS 104, Linux 108). A long path is reached through a short link to
    /// its folder, in a folder of this user's own under `/tmp`; the socket itself stays where it is (a daemon of an older
    /// version may be listening there). Never changes the working directory, which is the whole process's.
    fn short<T>(socket: &Path, f: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
        if socket.as_os_str().len() < 100 {
            return f(socket);
        }
        let (Some(dir), Some(name)) = (socket.parent(), socket.file_name()) else { return f(socket) };
        f(&short_link(dir, name.len())?.join(name))
    }

    /// A symbolic link to `dir` with a short path, in the first of the user's runtime folder, its temporary folder (macOS
    /// gives each user one) and `/tmp` that can hold a private folder of this user's.
    fn short_link(dir: &Path, name_len: usize) -> io::Result<std::path::PathBuf> {
        let bases: Vec<std::path::PathBuf> =
            ["XDG_RUNTIME_DIR", "TMPDIR"].iter().filter_map(std::env::var_os).map(std::path::PathBuf::from).chain([std::path::PathBuf::from("/tmp")]).collect();
        short_link_in(&bases, dir, name_len)
    }

    /// `<base>/cy-sock-<uid>/<hash of dir>` for the first base where that works and a name of `name_len` bytes in it stays
    /// short enough for a socket.
    pub(super) fn short_link_in(bases: &[std::path::PathBuf], dir: &Path, name_len: usize) -> io::Result<std::path::PathBuf> {
        // `/cy-sock-<uid>` (at most 10 digits), `/<16 hex>`, `/<name>`.
        let fits = |base: &std::path::PathBuf| base.as_os_str().len() + 19 + 17 + 1 + name_len < 100;
        let mut last = io::Error::new(io::ErrorKind::NotFound, "no folder for short socket links");
        for base in bases.iter().filter(|b| b.is_absolute() && fits(b)) {
            match link_in(base, dir) {
                Ok(link) => return Ok(link),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn link_in(base: &Path, dir: &Path) -> io::Result<std::path::PathBuf> {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        static FRESH: AtomicU64 = AtomicU64::new(0);
        // SAFETY: geteuid has no preconditions and cannot fail.
        let uid = unsafe { libc::geteuid() };
        let links = base.join(format!("cy-sock-{uid}"));
        match std::fs::DirBuilder::new().mode(0o700).create(&links) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        // The base may be everyone's (`/tmp`): use the folder only if it is a real folder of ours that nobody else can write to.
        let meta = std::fs::symlink_metadata(&links)?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{} is not a private folder of this user", links.display())));
        }
        let hash = proto::content_hash(dir.as_os_str().as_bytes());
        let link = links.join(format!("{hash:016x}"));
        if std::fs::read_link(&link).is_ok_and(|target| target == dir) {
            return Ok(link);
        }
        // Made beside it and renamed over it, so a link that is there is always whole.
        let fresh = links.join(format!("{hash:016x}.{}.{}", std::process::id(), FRESH.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_file(&fresh);
        std::os::unix::fs::symlink(dir, &fresh)?;
        std::fs::rename(&fresh, &link)?;
        Ok(link)
    }

    /// A connection to the daemon on `socket`, if one answers; never starts one.
    pub fn connect(socket: &Path) -> io::Result<UnixStream> {
        short(socket, |p| UnixStream::connect(p))
    }

    /// The pid of the process at the other end of `stream` (the daemon), as the kernel reports it.
    pub fn peer_pid(stream: &UnixStream) -> Option<u32> {
        use std::os::fd::AsRawFd;
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            let mut pid: libc::pid_t = 0;
            let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
            // SAFETY: `pid` and `len` are live locals of the sizes passed; the fd is owned by `stream` for the call.
            let ok = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID, (&raw mut pid).cast(), &mut len) } == 0;
            (ok && pid > 0).then_some(pid as u32)
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
            let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            // SAFETY: as above, with a `ucred` of the size passed.
            let ok = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len) } == 0;
            (ok && cred.pid > 0).then_some(cred.pid as u32)
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux", target_os = "android")))]
        {
            let _ = stream.as_raw_fd();
            None
        }
    }

    /// Daemon: listen on the socket. Returns immediately if a daemon is already running.
    pub fn run(socket: &Path) -> io::Result<()> {
        run_with(socket, Arc::new(Registry::default()))
    }

    /// [`run`] over a registry the caller keeps, so it can look at the sessions (tests wait for a detach with it).
    pub fn run_with(socket: &Path, registry: Arc<Registry>) -> io::Result<()> {
        if let Some(dir) = socket.parent() {
            std::fs::create_dir_all(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        // If two bridges start for the first time at once, one must not take the other's new socket for dead and delete it: the "alive? / delete / bind"
        // steps are serialized with a lock file (held until `listener` exists).
        let _lock = SocketLock::acquire(socket)?;
        if socket.exists() {
            if connect(socket).is_ok() {
                return Ok(());
            }
            let _ = std::fs::remove_file(socket); // stale, dead socket
        }
        let listener = short(socket, |p| UnixListener::bind(p))?;
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
        let _ = registry.socket.set(std::path::absolute(socket)?);
        let sock = socket.to_path_buf();
        start_reaper(registry.clone(), move || {
            let _ = std::fs::remove_file(&sock);
        });

        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let registry = registry.clone();
            std::thread::spawn(move || {
                if let Ok(reader) = stream.try_clone()
                    && stream.set_write_timeout(Some(registry.write_stall)).is_ok()
                {
                    let _ = registry.serve_connection(reader, Peer(stream));
                }
            });
        }
        Ok(())
    }

    /// The daemon's end of a connection. A write that makes no progress for the registry's `write_stall` (the far end stopped
    /// reading: a bridge stuck behind a dead ssh channel) fails and closes the socket. The session's writer is held under its
    /// lock, so a write that blocked for good would hold every terminal of the session and refuse the client's next
    /// connection to it; failing lets the session keep its output for that connection, and the old one sees its end.
    struct Peer(UnixStream);

    impl Write for Peer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf).inspect_err(|e| self.end(e))
        }

        fn flush(&mut self) -> io::Result<()> {
            self.0.flush().inspect_err(|e| self.end(e))
        }
    }

    /// The session lets go of its writer when a newer connection takes it over (or this one ended): the socket closes then,
    /// not when the far end does. A client whose network died says nothing for hours, and its connection would count as serving
    /// the session all that time.
    impl Drop for Peer {
        fn drop(&mut self) {
            let _ = self.0.shutdown(std::net::Shutdown::Both);
        }
    }

    impl Peer {
        fn end(&self, error: &io::Error) {
            if error.kind() != io::ErrorKind::Interrupted {
                let _ = self.0.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    /// `flock` on `<socket>.lock` (the OS releases it when the process dies).
    pub(super) struct SocketLock {
        _file: std::fs::File,
    }

    impl SocketLock {
        pub(super) fn acquire(socket: &Path) -> io::Result<Self> {
            use std::os::fd::AsRawFd;
            let mut name = socket.as_os_str().to_os_string();
            name.push(".lock");
            let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).mode_600().open(Path::new(&name))?;
            // SAFETY: `file` owns the fd and lives past the call. flock touches no memory; the lock is kept for as long as the
            // open file description lives (`SocketLock` holds it) and the kernel drops it when the process dies.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(SocketLock { _file: file })
        }
    }

    trait Mode600 {
        fn mode_600(&mut self) -> &mut Self;
    }
    impl Mode600 for std::fs::OpenOptions {
        fn mode_600(&mut self) -> &mut Self {
            use std::os::unix::fs::OpenOptionsExt;
            self.mode(0o600)
        }
    }

    /// A connection to the daemon on `socket`, started first (this executable with `--daemon`, a detached process) if
    /// none answers.
    pub fn connect_or_start(socket: &Path) -> io::Result<UnixStream> {
        if let Ok(s) = connect(socket) {
            return Ok(s);
        }
        spawn_daemon(socket)?;
        let mut last = None;
        for _ in 0..100 {
            match connect(socket) {
                Ok(s) => return Ok(s),
                Err(e) => last = Some(e),
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        Err(last.unwrap_or_else(|| io::Error::other("daemon did not start")))
    }

    /// Bridge: stdio <-> socket. Starts the daemon if missing (detached process, doesn't die with ssh).
    pub fn attach(socket: &Path) -> io::Result<()> {
        let stream = connect_or_start(socket)?;
        let mut from_daemon = stream.try_clone()?;
        // Whatever the login shell printed before this process started is on stdout ahead of us: the client skips up to here.
        {
            let mut out = io::stdout().lock();
            out.write_all(proto::ATTACH_SYNC)?;
            out.flush()?;
        }
        std::thread::spawn(move || {
            // stdout is line-buffered: flush after every chunk for binary frames.
            let mut out = io::stdout().lock();
            let mut buf = vec![0u8; 64 * 1024];
            while let Ok(n) = from_daemon.read(&mut buf) {
                if n == 0 || out.write_all(&buf[..n]).and_then(|_| out.flush()).is_err() {
                    break;
                }
            }
            std::process::exit(0);
        });
        let mut to_daemon = stream;
        let mut input = io::stdin().lock();
        let mut buf = vec![0u8; 64 * 1024];
        while let Ok(n) = input.read(&mut buf) {
            if n == 0 || to_daemon.write_all(&buf[..n]).is_err() {
                break;
            }
        }
        // ssh dropped (stdin closed): the daemon side marks the session disconnected, shells live on.
        let _ = to_daemon.shutdown(std::net::Shutdown::Both);
        Ok(())
    }

    fn spawn_daemon(socket: &Path) -> io::Result<()> {
        let exe = std::env::current_exe()?;
        let mut cmd = Command::new(exe);
        cmd.arg("--daemon").arg(socket).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // SAFETY: the closure runs between fork and exec, where only async-signal-safe calls are allowed. It makes just
        // setsid, signal, sigemptyset and sigprocmask, captures nothing, and allocates nothing (the set is on the stack).
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                // "Ignore" dispositions are inherited across exec: a daemon started
                // from a background job ignored SIGTERM and `kill` didn't stop it.
                libc::signal(libc::SIGTERM, libc::SIG_DFL);
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                // So is the signal mask of the thread that starts it. The app starts the terminal daemon from a
                // background thread, and on macOS those are dispatch threads with SIGTERM and SIGINT blocked: the daemon
                // then never saw a SIGTERM, and only SIGKILL stopped it.
                let mut none: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut none);
                libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
                Ok(())
            });
        }
        cmd.spawn().map(|_| ())
    }
}

#[cfg(unix)]
pub use unix::{attach, connect, connect_or_start, peer_pid, run, run_with};

#[cfg(windows)]
#[path = "daemon_windows.rs"]
mod windows;
#[cfg(windows)]
pub use windows::{Pipe, connect, connect_or_start, pipe_name, run};

#[cfg(test)]
mod tests {
    use super::*;

    struct Conn {
        w: io::PipeWriter,
        r: BufReader<io::PipeReader>,
    }

    fn connect(reg: &Arc<Registry>, session: Option<&str>) -> (Conn, proto::HostInfo) {
        let (req_r, req_w) = io::pipe().unwrap();
        let (resp_r, resp_w) = io::pipe().unwrap();
        let reg = reg.clone();
        std::thread::spawn(move || reg.serve_connection(req_r, resp_w));
        let mut c = Conn { w: req_w, r: BufReader::new(resp_r) };
        let hello = Request::Hello { client_version: proto::VERSION, session: session.map(str::to_string) };
        proto::write_frame(&mut c.w, &Frame { id: 1, body: hello }).unwrap();
        let Some(Frame { body: Response::Hello(info), .. }) = proto::read_frame::<Response>(&mut c.r).unwrap() else { panic!("hello") };
        (c, info)
    }

    #[cfg(unix)]
    #[test]
    fn terminal_survives_a_dropped_connection_and_output_is_replayed() {
        let reg = Arc::new(Registry::default());
        let (mut c, info) = connect(&reg, Some("oturum-1"));
        assert!(!info.resumed);
        proto::write_frame(&mut c.w, &Frame { id: 2, body: Request::PtySpawn { cols: 80, rows: 24, cwd: None, shell: Some("/bin/sh".into()) } }).unwrap();
        let pty = loop {
            match proto::read_frame::<Response>(&mut c.r).unwrap().unwrap().body {
                Response::PtySpawned { pty } => break pty,
                _ => continue,
            }
        };
        // A command whose output arrives only after the connection is lost.
        proto::write_frame(&mut c.w, &Frame { id: 0, body: Request::PtyInput { pty, data: b"sleep 0.4; echo sonra-geldi\n".to_vec() } }).unwrap();
        drop(c); // ssh dropped
        std::thread::sleep(Duration::from_millis(900));

        let (mut c2, info) = connect(&reg, Some("oturum-1"));
        assert!(info.resumed, "must resume the same session");
        let mut out = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !String::from_utf8_lossy(&out).contains("sonra-geldi") {
            assert!(Instant::now() < deadline, "buffered output did not arrive: {}", String::from_utf8_lossy(&out));
            if let Response::PtyOutput { data, .. } = proto::read_frame::<Response>(&mut c2.r).unwrap().unwrap().body {
                out.extend(data);
            }
        }
        // The shell is still alive: new input works.
        proto::write_frame(&mut c2.w, &Frame { id: 0, body: Request::PtyInput { pty, data: b"echo hala-burada\n".to_vec() } }).unwrap();
        let mut out = Vec::new();
        while !String::from_utf8_lossy(&out).contains("hala-burada") {
            if let Response::PtyOutput { data, .. } = proto::read_frame::<Response>(&mut c2.r).unwrap().unwrap().body {
                out.extend(data);
            }
        }

        let (_c3, other) = connect(&reg, Some("baska"));
        assert!(!other.resumed, "different id: new session");
    }

    #[cfg(unix)]
    #[test]
    fn bye_closes_the_session_at_once_instead_of_waiting_for_the_grace_period() {
        let reg = Arc::new(Registry::default());
        let (mut c, _) = connect(&reg, Some("kapanacak"));
        proto::write_frame(&mut c.w, &Frame { id: 2, body: Request::PtySpawn { cols: 80, rows: 24, cwd: None, shell: Some("/bin/sh".into()) } }).unwrap();
        loop {
            if let Response::PtySpawned { .. } = proto::read_frame::<Response>(&mut c.r).unwrap().unwrap().body {
                break;
            }
        }
        proto::write_frame(&mut c.w, &Frame { id: 0, body: Request::Bye }).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !reg.sessions.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "the session was not removed after Bye");
            std::thread::sleep(Duration::from_millis(10));
        }
        // The same id is a brand-new session now (nothing to resume).
        let (_c, info) = connect(&reg, Some("kapanacak"));
        assert!(!info.resumed);
    }

    /// A client that opens a session again right after closing it: the closed one may still be listed. Joining it would give
    /// terminals that nobody keeps when the connection drops.
    #[test]
    fn a_session_that_is_being_closed_is_not_resumed() {
        let reg = Arc::new(Registry::default());
        let (old, _) = connect(&reg, Some("s"));
        // What `Bye` does, before the connection it came on is over.
        reg.sessions.lock().unwrap()["s"].session.shutdown();
        let (new, info) = connect(&reg, Some("s"));
        assert!(!info.resumed, "a session of its own");
        let session = reg.sessions.lock().unwrap()["s"].session.clone();
        drop(old);
        drop(new);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !reg.sessions.lock().unwrap().get("s").is_some_and(|e| e.detached_since.is_some()) {
            assert!(Instant::now() < deadline, "the new session is kept, whatever happens to the closed one's connection");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(Arc::ptr_eq(&reg.sessions.lock().unwrap()["s"].session, &session));
        assert!(!session.is_stopped());
    }

    /// The session ends after a new client was given it and before that client is attached: seen here as one that ends without
    /// being marked as over yet.
    #[test]
    fn a_client_whose_session_ends_before_it_is_attached_gets_a_new_one() {
        let reg = Arc::new(Registry::default());
        let (_old, _) = connect(&reg, Some("s"));
        let ending = reg.sessions.lock().unwrap()["s"].session.clone();
        ending.out.stop_waiting();
        let (_new, info) = connect(&reg, Some("s"));
        assert!(!info.resumed, "a session of its own");
        assert!(!Arc::ptr_eq(&reg.sessions.lock().unwrap()["s"].session, &ending), "the new one is listed");
    }

    /// No reaper runs here: only the end of the connection can end the session.
    #[test]
    fn a_session_that_is_not_kept_ends_with_its_connection() {
        let reg = Arc::new(Registry::default());
        let (mut c, _) = connect(&reg, Some("s"));
        let session = reg.sessions.lock().unwrap()["s"].session.clone();
        proto::write_frame(&mut c.w, &Frame { id: 0, body: Request::KeepFor { secs: 0 } }).unwrap();
        drop(c);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !reg.is_empty() {
            assert!(Instant::now() < deadline, "the session is still there");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(session.is_stopped());
    }

    #[cfg(unix)]
    #[test]
    fn the_socket_lock_serialises_two_starters() {
        let dir = std::env::temp_dir().join(format!("codeyard-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("d.sock");
        let first = unix::SocketLock::acquire(&sock).unwrap();
        let s2 = sock.clone();
        let started = Instant::now();
        let second = std::thread::spawn(move || {
            let _l = unix::SocketLock::acquire(&s2).unwrap();
            started.elapsed()
        });
        std::thread::sleep(Duration::from_millis(300));
        assert!(!second.is_finished(), "the second starter must wait for the first");
        drop(first);
        assert!(second.join().unwrap() >= Duration::from_millis(250));
    }

    /// Reaching a socket whose path is too long for `sun_path` never changes the process's working directory: the app
    /// does it from background threads while other threads start programs, which would inherit the wrong folder.
    #[cfg(unix)]
    #[test]
    fn a_long_socket_path_is_reached_without_changing_the_working_directory() {
        let mut dir = std::env::temp_dir().join(format!("codeyard-long-{}", std::process::id()));
        while dir.as_os_str().len() < 120 {
            dir.push("a-folder-with-a-long-name");
        }
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("d.sock");
        let before = std::env::current_dir().unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watch = stop.clone();
        let watcher = std::thread::spawn(move || {
            let mut seen = None;
            while !watch.load(Ordering::Relaxed) && seen.is_none() {
                seen = std::env::current_dir().ok().filter(|now| *now != before);
            }
            seen
        });
        for _ in 0..2000 {
            assert!(unix::connect(&sock).is_err(), "no daemon listens there");
        }
        stop.store(true, Ordering::Relaxed);
        assert_eq!(watcher.join().unwrap(), None, "the working directory changed while connecting");
        // And the long path works: a daemon binds it and a client reaches it.
        let s2 = sock.clone();
        std::thread::spawn(move || run(&s2));
        let deadline = Instant::now() + Duration::from_secs(5);
        while unix::connect(&sock).is_err() {
            assert!(Instant::now() < deadline, "the daemon must listen on the long path");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A folder for the short links that someone else made first (or that is not a folder) is passed over for the next
    /// place, so reaching a long socket path does not depend on one guessable name in a shared folder.
    #[cfg(unix)]
    #[test]
    fn a_taken_place_for_short_links_is_passed_over() {
        let root = Path::new("/tmp").join(format!("cy-test-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (taken, free) = (root.join("taken"), root.join("free"));
        std::fs::create_dir_all(&taken).unwrap();
        std::fs::create_dir_all(&free).unwrap();
        // SAFETY: geteuid has no preconditions and cannot fail.
        let uid = unsafe { libc::geteuid() };
        std::fs::write(taken.join(format!("cy-sock-{uid}")), b"not a folder").unwrap();
        let target = root.join("far-away");
        std::fs::create_dir_all(&target).unwrap();
        let link = unix::short_link_in(&[taken, free.clone()], &target, 9).unwrap();
        assert!(link.starts_with(&free), "{}", link.display());
        assert_eq!(std::fs::canonicalize(&link).unwrap(), std::fs::canonicalize(&target).unwrap());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn expired_sessions_are_reaped() {
        let reg = Arc::new(Registry::default());
        let (c, _) = connect(&reg, Some("gecici"));
        drop(c);
        std::thread::sleep(Duration::from_millis(100));
        assert!(reg.reap(GRACE), "must stay until the grace expires");
        assert!(!reg.reap(Duration::ZERO), "must be reaped once the grace expires");
        let (_c, info) = connect(&reg, Some("gecici"));
        assert!(!info.resumed);
    }

    #[test]
    fn socket_names_carry_the_protocol_version() {
        assert_eq!(socket_name(19), "d-19.sock");
        assert_eq!(socket_name(proto::VERSION), format!("d-{}.sock", proto::VERSION));
        assert_ne!(socket_name(19), socket_name(20), "two protocols never share a socket");
        assert_ne!(socket_name(proto::VERSION), LEGACY_SOCKET);
    }

    /// The pid of the process listening on a socket: the daemon of a test is this process.
    #[cfg(unix)]
    #[test]
    fn the_peer_of_a_socket_is_the_daemons_process() {
        let dir = std::env::temp_dir().join(format!("codeyard-peer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sock = dir.join(socket_name(proto::VERSION));
        assert!(unix::connect(&sock).is_err(), "connecting alone never starts a daemon");
        let s2 = sock.clone();
        std::thread::spawn(move || run(&s2));
        let deadline = Instant::now() + Duration::from_secs(5);
        let stream = loop {
            if let Ok(s) = unix::connect(&sock) {
                break s;
            }
            assert!(Instant::now() < deadline, "daemon must listen");
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(peer_pid(&stream), Some(std::process::id()));
    }

    /// A daemon on a socket of its own whose writes give up after `stall` without progress.
    #[cfg(unix)]
    struct StallDaemon {
        dir: std::path::PathBuf,
        sock: std::path::PathBuf,
        reg: Arc<Registry>,
    }

    #[cfg(unix)]
    impl StallDaemon {
        fn start(name: &str, stall: Duration) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!("codeyard-{name}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::remove_dir_all(&dir);
            let sock = dir.join("s.sock");
            let reg = Arc::new(Registry { write_stall: stall, ..Registry::default() });
            let (s2, r2) = (sock.clone(), reg.clone());
            std::thread::spawn(move || run_with(&s2, r2));
            StallDaemon { dir, sock, reg }
        }

        /// A connection that has sent its `Hello` for `session`.
        fn open(&self, session: &str) -> SocketClient {
            // Readiness poll: on a loaded machine the listener can come up late, as in the other helpers.
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                if let Ok(s) = std::os::unix::net::UnixStream::connect(&self.sock) {
                    break s;
                }
                assert!(Instant::now() < deadline, "daemon must listen");
                std::thread::sleep(Duration::from_millis(20));
            };
            let hello = Request::Hello { client_version: proto::VERSION, session: Some(session.into()) };
            proto::write_frame(&mut stream, &Frame { id: 1, body: hello }).unwrap();
            let reader = BufReader::new(stream.try_clone().unwrap());
            SocketClient { stream, reader }
        }

        fn has_live(&self, session: &str) -> bool {
            self.sessions_have(session, |e| !e.session.is_stopped())
        }

        fn sessions_have(&self, session: &str, f: impl Fn(&Entry) -> bool) -> bool {
            self.reg.sessions.lock().unwrap().get(session).is_some_and(f)
        }
    }

    #[cfg(unix)]
    impl Drop for StallDaemon {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Terminal output that shows the flood of [`SocketClient::flood_and_stop_reading`] is running.
    #[cfg(unix)]
    const FLOODING: &[u8] = b"flood\r\nflood";

    /// How long a test waits for the shell of the flood to start before it fails instead of hanging.
    #[cfg(unix)]
    const FLOOD_START_LIMIT: Duration = Duration::from_secs(30);

    /// A test client's connection. Everything it gets is read through `reader`, its only reader: a second one would miss
    /// what the first had read ahead, and on a resume the session's backlog follows its `Hello` at once.
    #[cfg(unix)]
    struct SocketClient {
        stream: std::os::unix::net::UnixStream,
        reader: BufReader<std::os::unix::net::UnixStream>,
    }

    #[cfg(unix)]
    impl SocketClient {
        /// The `Hello` answered within `limit`, or `None`: a session that never answers fails the test instead of hanging it.
        fn hello_within(&mut self, limit: Duration) -> Option<proto::HostInfo> {
            self.stream.set_read_timeout(Some(limit)).unwrap();
            let hello = proto::read_frame::<Response>(&mut self.reader);
            self.stream.set_read_timeout(None).unwrap();
            match hello {
                Ok(Some(Frame { body: Response::Hello(info), .. })) => Some(info),
                _ => None,
            }
        }

        /// Opens a terminal on the session that prints a bounded flood, and stops reading once the flood has begun: the
        /// socket buffers fill and the daemon's write blocks. `keep_for` is sent first when given.
        fn flood_and_stop_reading(&mut self, keep_for: Option<u64>) {
            self.stream.set_read_timeout(Some(FLOOD_START_LIMIT)).unwrap();
            if let Some(secs) = keep_for {
                proto::write_frame(&mut self.stream, &Frame { id: 0, body: Request::KeepFor { secs } }).unwrap();
            }
            let spawn = Request::PtySpawn { cols: 80, rows: 24, cwd: None, shell: Some("/bin/sh".into()) };
            proto::write_frame(&mut self.stream, &Frame { id: 2, body: spawn }).unwrap();
            let pty = loop {
                let frame = proto::read_frame::<Response>(&mut self.reader).expect("the session answers the spawn in time").expect("the connection stays open");
                if let Response::PtySpawned { pty } = frame.body {
                    break pty;
                }
            };
            let flood = b"yes flood | head -c 2000000\n".to_vec();
            proto::write_frame(&mut self.stream, &Frame { id: 0, body: Request::PtyInput { pty, data: flood } }).unwrap();
            // The prompt and the echoed command come first; two lines of output mean `yes` is running, however slowly the
            // shell started.
            let mut output = Vec::new();
            while !output.windows(FLOODING.len()).any(|part| part == FLOODING) {
                let frame = proto::read_frame::<Response>(&mut self.reader).expect("the shell prints its output in time").expect("the connection stays open");
                if let Response::PtyOutput { data, .. } = frame.body {
                    output.extend(data);
                }
            }
            self.stream.set_read_timeout(None).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        }

        /// Reads and drops everything the connection gets from now on, so the daemon's writes to it never stall; the
        /// stream is left for writing.
        fn drain(self) -> std::os::unix::net::UnixStream {
            let mut reader = self.reader;
            std::thread::spawn(move || while let Ok(Some(_)) = proto::read_frame::<Response>(&mut reader) {});
            self.stream
        }
    }

    /// Closes the session on purpose: its terminal ends now.
    #[cfg(unix)]
    fn bye(stream: &mut std::os::unix::net::UnixStream) {
        let _ = proto::write_frame(stream, &Frame { id: 0, body: Request::Bye });
    }

    /// A connection whose far end stopped reading (a bridge stuck behind a dead ssh channel) while its terminal kept writing
    /// must not hold the session: the client's next connection to it is answered and resumes it, and other sessions of the
    /// daemon are answered meanwhile.
    #[cfg(unix)]
    #[test]
    fn a_connection_that_stopped_reading_does_not_hold_its_session() {
        let daemon = StallDaemon::start("stall", Duration::from_millis(500));
        let mut stuck = daemon.open("stuck");
        assert!(stuck.hello_within(Duration::from_secs(5)).is_some());
        stuck.flood_and_stop_reading(None);

        let mut other = daemon.open("other");
        assert!(other.hello_within(Duration::from_secs(5)).is_some(), "another session is answered");
        let mut again = daemon.open("stuck");
        let info = again.hello_within(Duration::from_secs(5)).expect("the stuck session is answered to its next connection");
        assert!(info.resumed, "and resumed, its terminal kept");
        bye(&mut again.drain());
    }

    /// A client whose network died without a word leaves a quiet connection behind: it ends as soon as the client's next
    /// connection takes the session over, so the session is detached when that one ends.
    #[cfg(unix)]
    #[test]
    fn a_quiet_connection_ends_when_a_newer_one_takes_its_session() {
        let daemon = StallDaemon::start("quiet", Duration::from_secs(60));
        let mut old = daemon.open("s");
        assert!(old.hello_within(Duration::from_secs(5)).is_some());
        // Before the socket closes: macOS refuses it afterwards.
        old.stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut new = daemon.open("s");
        assert!(new.hello_within(Duration::from_secs(5)).expect("answered").resumed);
        let wait_for = |what: &str, f: &dyn Fn(&Entry) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !daemon.sessions_have("s", f) {
                assert!(Instant::now() < deadline, "{what}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait_for("the old connection ends", &|e| e.connections == 1 && e.detached_since.is_none());
        assert!(matches!(proto::read_frame::<Response>(&mut old.reader), Ok(None)), "its far end is told");
        drop(new);
        wait_for("the session is detached with its last connection", &|e| e.connections == 0 && e.detached_since.is_some());
    }

    /// The old connection of a session resumed after a stall ends after the new one took the session (its socket is closed
    /// when its write gives up, or with the takeover): the session stays the new connection's. It is not marked detached, so reaping leaves it and
    /// its terminal alone; with `KeepFor 0` (end with the connection) it is not ended either. The two connections race for the
    /// session when the write gives up, so it is tried a few times. With `KeepFor 0` the old connection may still give up
    /// before the new one arrives on a very slow machine: the session has then ended with it, as asked, and the new connection gets a new one, so
    /// such a round shows nothing (at least one round must resume).
    #[cfg(unix)]
    #[test]
    fn a_session_resumed_after_a_stall_outlives_its_old_connection() {
        for keep_for in [None, Some(0)] {
            // Well past the time the new connection takes to come, even on a slow machine, so it takes the session before
            // the old one gives up.
            const STALL: Duration = Duration::from_millis(1500);
            let mut resumed_rounds = 0;
            for round in 0..4 {
                let daemon = StallDaemon::start("stall-resume", STALL);
                let mut old = daemon.open("s");
                assert!(old.hello_within(Duration::from_secs(5)).is_some());
                old.flood_and_stop_reading(keep_for);
                let mut new = daemon.open("s");
                let info = new.hello_within(Duration::from_secs(5)).expect("the new connection is answered");
                if !info.resumed {
                    assert_eq!(keep_for, Some(0), "round {round}: a kept session is resumed");
                    bye(&mut new.stream);
                    continue;
                }
                resumed_rounds += 1;
                let mut new = new.drain();
                // The old connection ends once its write gives up.
                let deadline = Instant::now() + STALL + Duration::from_secs(10);
                while !daemon.sessions_have("s", |e| e.connections == 1) {
                    assert!(Instant::now() < deadline, "keep_for {keep_for:?}, round {round}: the old connection ends, the new one stays");
                    std::thread::sleep(Duration::from_millis(10));
                }
                daemon.reg.reap(Duration::ZERO);
                assert!(daemon.has_live("s"), "keep_for {keep_for:?}, round {round}: the session lives on with its new connection");
                assert!(daemon.sessions_have("s", |e| e.detached_since.is_none()), "keep_for {keep_for:?}, round {round}: not detached");
                bye(&mut new);
                drop(old);
            }
            assert!(resumed_rounds > 0, "keep_for {keep_for:?}: no round resumed");
        }
    }

    #[cfg(unix)]
    #[test]
    fn real_unix_socket() {
        use std::os::unix::net::UnixStream;
        let dir = std::env::temp_dir().join(format!("codeyard-sock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sock = dir.join("a.sock");
        let s2 = sock.clone();
        std::thread::spawn(move || run(&s2));
        let mut stream = None;
        for _ in 0..100 {
            if let Ok(s) = UnixStream::connect(&sock) {
                stream = Some(s);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut s = stream.expect("daemon must listen");
        let hello = Request::Hello { client_version: proto::VERSION, session: None };
        proto::write_frame(&mut s, &Frame { id: 7, body: hello }).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        let f: Frame<Response> = proto::read_frame(&mut r).unwrap().unwrap();
        assert!(matches!(f.body, Response::Hello(_)));
        // bind() makes the socket connectable before the daemon applies its mode.
        // The handshake is the readiness barrier; the parent is already owner-only.
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777, 0o600, "owner only");
    }
}
