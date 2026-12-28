//! SSH_ASKPASS bridge: password, passphrase, 2FA and host-key prompts from `ssh` are asked in
//! the app window.
//!
//! `ssh` → `SSH_ASKPASS` (the app's own binary, client mode) → Unix socket (0700 dir) →
//! server in the app → user → reply back.
//! The reply never touches disk or an env variable.

// No bridge on Windows (no Unix socket): `serve`/`request` fail, `configure` returns `false` and ssh runs
// with `BatchMode=yes`, so only key / ssh-agent logins work and no password dialog appears.
#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use crate::Locked as _;

/// Env variable that switches on client mode (set for ssh only).
pub const SOCK_ENV: &str = "CODEYARD_ASKPASS_SOCK";
/// The attempt to connect ([`Attempt`]) an ssh was started for.
const ATTEMPT_ENV: &str = "CODEYARD_ASKPASS_ATTEMPT";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskKind {
    /// Password, key passphrase, PIN, one-time code: masked input.
    Secret,
    /// Unknown host key: the answer is "yes" or "no".
    HostKey,
    /// Confirmation only (`SSH_ASKPASS_PROMPT=confirm`, e.g. ssh-agent).
    Confirm,
    /// Plain text that is shown as typed: git asking for a user name.
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskRequest {
    pub kind: AskKind,
    pub prompt: String,
}

/// `None`: the user cancelled (ssh treats it as an auth failure).
pub type Handler = Arc<dyn Fn(AskRequest) -> Option<String> + Send + Sync>;

static SOCKET: OnceLock<PathBuf> = OnceLock::new();

/// The process-wide bridge `install` started, until `shutdown` removes its folder.
static INSTALLED: std::sync::Mutex<Option<Bridge>> = std::sync::Mutex::new(None);

/// The start of every bridge folder's name; the creating process's id and a counter follow.
#[cfg(unix)]
const DIR_PREFIX: &str = "codeyard-askpass-";

/// A running bridge: its socket, in a private folder that goes when this is dropped. The listener thread runs until the
/// process ends.
#[derive(Debug)]
pub struct Bridge {
    socket: PathBuf,
}

impl Bridge {
    pub fn socket(&self) -> &Path {
        &self.socket
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        if let Some(dir) = self.socket.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// How many background operations are running that must not interrupt the user: a prompt that arrives meanwhile is declined
/// as if the user had cancelled it, instead of opening a dialog nobody asked for.
static QUIET: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Held by a background operation (the periodic fetch) while it runs.
pub struct Quiet(());

impl Quiet {
    pub fn begin() -> Quiet {
        QUIET.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Quiet(())
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        QUIET.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Attempts to connect that go on by themselves, by number, and whether each put a question to the user.
static ATTEMPTS: std::sync::Mutex<std::collections::BTreeMap<u64, bool>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

thread_local! {
    /// The attempt this thread makes: every ssh it starts names it when it asks something.
    static CURRENT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// One attempt to connect, made on the thread that began it: it can tell whether it (and no other connection) asked the user
/// something. Something that repeats by itself must not ask again and again.
pub(crate) struct Attempt(u64);

impl Attempt {
    pub(crate) fn begin() -> Attempt {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ATTEMPTS.locked().insert(id, false);
        CURRENT.set(Some(id));
        Attempt(id)
    }

    pub(crate) fn asked(&self) -> bool {
        ATTEMPTS.locked().get(&self.0).copied().unwrap_or(false)
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        ATTEMPTS.locked().remove(&self.0);
        CURRENT.set(None);
    }
}

/// Put `request`, asked by `attempt` if one says so, to the user, unless a background operation is running.
#[cfg(unix)]
fn put(request: AskRequest, attempt: Option<u64>, handler: &(dyn Fn(AskRequest) -> Option<String> + Send + Sync)) -> Option<String> {
    if is_quiet() {
        return None;
    }
    let mut attempts = ATTEMPTS.locked();
    if let Some(asked) = attempt.and_then(|id| attempts.get_mut(&id)) {
        *asked = true;
    }
    drop(attempts);
    handler(request)
}

#[cfg(unix)]
fn is_quiet() -> bool {
    QUIET.load(std::sync::atomic::Ordering::SeqCst) > 0
}

pub fn classify(confirm_only: bool, prompt: &str) -> AskKind {
    if prompt.contains("(yes/no") {
        AskKind::HostKey
    } else if confirm_only {
        AskKind::Confirm
    } else if prompt.trim_start().to_lowercase().starts_with("username for") {
        AskKind::Text
    } else {
        AskKind::Secret
    }
}

/// Start the server and register it process-wide (once). Later `ssh` calls use it
/// instead of BatchMode.
pub fn install(handler: Handler) -> std::io::Result<&'static Path> {
    if let Some(p) = SOCKET.get() {
        return Ok(p);
    }
    let bridge = serve(handler)?;
    let socket = SOCKET.get_or_init(|| bridge.socket().to_path_buf());
    *INSTALLED.lock().unwrap_or_else(|e| e.into_inner()) = Some(bridge);
    if let Some(exe) = askpass_exe() {
        agent::proc::set_git_env(git_env(socket, &exe));
    }
    Ok(socket)
}

/// What a `git` needs to ask in the app window: the same bridge ssh uses, for the HTTPS login (`GIT_ASKPASS`) and for the
/// ssh it starts itself (a key's passphrase, an unknown host's key).
fn git_env(socket: &Path, exe: &Path) -> Vec<(String, std::ffi::OsString)> {
    let mut env = vec![
        ("GIT_ASKPASS".to_string(), exe.into()),
        ("SSH_ASKPASS".to_string(), exe.into()),
        ("SSH_ASKPASS_REQUIRE".to_string(), "force".into()),
        (SOCK_ENV.to_string(), socket.into()),
    ];
    // OpenSSH < 8.4 only uses askpass when DISPLAY is set.
    if std::env::var_os("DISPLAY").is_none() {
        env.push(("DISPLAY".to_string(), ":0".into()));
    }
    env
}

/// `CODEYARD_ASKPASS_EXE`: binary to run as the client (tests point it at the app's binary; normally itself).
fn askpass_exe() -> Option<PathBuf> {
    std::env::var_os("CODEYARD_ASKPASS_EXE").map(PathBuf::from).or_else(|| std::env::current_exe().ok())
}

pub fn installed() -> Option<&'static Path> {
    SOCKET.get().map(PathBuf::as_path)
}

/// The app is quitting: the installed bridge's folder is removed (an ssh or git still running gets no more prompts).
pub fn shutdown() {
    drop(INSTALLED.lock().unwrap_or_else(|e| e.into_inner()).take());
}

#[cfg(not(unix))]
pub fn serve(_: Handler) -> std::io::Result<Bridge> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "askpass bridge is not available on this platform"))
}

/// Listen on a private socket directory in the temporary folder; one thread per connection.
#[cfg(unix)]
pub fn serve(handler: Handler) -> std::io::Result<Bridge> {
    serve_in(&std::env::temp_dir(), handler)
}

/// `serve` in `base`. The folders that processes no longer running left there (one that crashed or was killed never
/// removed its own) are removed first.
#[cfg(unix)]
fn serve_in(base: &Path, handler: Handler) -> std::io::Result<Bridge> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    remove_stale(base);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = base.join(format!("{DIR_PREFIX}{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
    // Owner only, regardless of umask.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let path = dir.join("s");
    let listener = UnixListener::bind(&path)?;
    std::thread::Builder::new().name("askpass".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let handler = handler.clone();
            let _ = std::thread::Builder::new().name("askpass-req".into()).spawn(move || answer(stream, &*handler));
        }
    })?;
    Ok(Bridge { socket: path })
}

/// Removes the bridge folders in `base` whose process is gone.
#[cfg(unix)]
fn remove_stale(base: &Path) {
    let Ok(entries) = std::fs::read_dir(base) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.strip_prefix(DIR_PREFIX)).and_then(|rest| rest.split('-').next()?.parse::<i32>().ok()) else {
            continue;
        };
        if pid > 0 && !process_alive(pid) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Whether process `pid` exists (one of another user counts: it is alive, only not ours to signal).
#[cfg(unix)]
fn process_alive(pid: i32) -> bool {
    // SAFETY: signal 0 sends nothing; it only checks that the process exists.
    let signalled = unsafe { libc::kill(pid, 0) == 0 };
    signalled || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Wire format: client sends `ask\n` or `confirm\n` (either may name its attempt: `ask 7\n`) + prompt and closes its write side;
/// server answers `ok\n<reply>` or `cancel\n`.
#[cfg(unix)]
fn answer(mut stream: UnixStream, handler: &(dyn Fn(AskRequest) -> Option<String> + Send + Sync)) {
    let mut buf = Vec::new();
    if (&mut stream).take(64 * 1024).read_to_end(&mut buf).is_err() {
        return;
    }
    let text = String::from_utf8_lossy(&buf);
    let (head, prompt) = text.split_once('\n').unwrap_or(("ask", &text));
    let (head, attempt) = head.split_once(' ').map_or((head, None), |(head, attempt)| (head, attempt.parse().ok()));
    let request = AskRequest { kind: classify(head == "confirm", prompt), prompt: prompt.trim_end().to_string() };
    let reply = match put(request, attempt, handler) {
        Some(answer) => format!("ok\n{answer}"),
        None => "cancel\n".to_string(),
    };
    let _ = stream.write_all(reply.as_bytes());
}

#[cfg(not(unix))]
pub fn request(_: &Path, _: bool, _: &str) -> std::io::Result<Option<String>> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "askpass bridge is not available on this platform"))
}

/// Client side: send the question, wait for the reply.
#[cfg(unix)]
pub fn request(socket: &Path, confirm_only: bool, prompt: &str) -> std::io::Result<Option<String>> {
    let mut stream = UnixStream::connect(socket)?;
    let head = if confirm_only { "confirm" } else { "ask" };
    let attempt = std::env::var(ATTEMPT_ENV).map(|id| format!(" {id}")).unwrap_or_default();
    stream.write_all(format!("{head}{attempt}\n{prompt}").as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    Ok(reply.strip_prefix("ok\n").map(str::to_string))
}

/// If ssh invoked this binary as askpass, ask the question and return the exit code;
/// otherwise `None` (normal start).
pub fn client_main() -> Option<i32> {
    let socket = std::env::var_os(SOCK_ENV)?;
    let prompt = std::env::args().nth(1).unwrap_or_default();
    let confirm_only = std::env::var("SSH_ASKPASS_PROMPT").is_ok_and(|v| v == "confirm");
    Some(match request(Path::new(&socket), confirm_only, &prompt) {
        Ok(Some(answer)) => {
            println!("{answer}");
            0
        }
        Ok(None) => 1,
        Err(e) => {
            eprintln!("codeyard askpass: {e}");
            1
        }
    })
}

/// Wire the ssh command to the bridge; `false` if none is installed (caller uses BatchMode).
pub fn configure(cmd: &mut Command) -> bool {
    let (Some(socket), Some(exe)) = (installed(), askpass_exe()) else { return false };
    configure_with(cmd, socket, &exe);
    true
}

/// `exe`: binary that runs as the askpass client (normally the app itself).
pub fn configure_with(cmd: &mut Command, socket: &Path, exe: &Path) {
    cmd.env("SSH_ASKPASS", exe).env("SSH_ASKPASS_REQUIRE", "force").env(SOCK_ENV, socket);
    if let Some(attempt) = CURRENT.get() {
        cmd.env(ATTEMPT_ENV, attempt.to_string());
    }
    // OpenSSH < 8.4 only uses askpass when DISPLAY is set.
    if std::env::var_os("DISPLAY").is_none() {
        cmd.env("DISPLAY", ":0");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::sync::Mutex;

    /// `Quiet` is process-wide, so the tests that ask through the bridge take turns.
    #[cfg(unix)]
    static BRIDGE: Mutex<()> = Mutex::new(());

    #[test]
    fn classifies_prompts() {
        assert_eq!(classify(false, "deploy@10.0.0.5's password: "), AskKind::Secret);
        assert_eq!(classify(false, "Enter passphrase for key '/home/a/.ssh/id_ed25519': "), AskKind::Secret);
        assert_eq!(
            classify(false, "The authenticity of host 'x' can't be established.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? "),
            AskKind::HostKey
        );
        assert_eq!(classify(true, "Allow use of key?"), AskKind::Confirm);
        // git's two questions: the name is shown as typed, the password is masked.
        assert_eq!(classify(false, "Username for 'https://github.com': "), AskKind::Text);
        assert_eq!(classify(false, "Password for 'https://ayse@github.com': "), AskKind::Secret);
    }

    #[cfg(unix)]
    #[test]
    fn a_background_operation_declines_prompts_instead_of_opening_a_dialog() {
        let _turn = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        let bridge = serve(Arc::new(move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some("x".into())
        }))
        .unwrap();
        let socket = bridge.socket();
        {
            let _quiet = Quiet::begin();
            assert_eq!(request(socket, false, "Password: ").unwrap(), None, "declined");
            assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 0, "the user was not asked");
        }
        assert_eq!(request(socket, false, "Password: ").unwrap().as_deref(), Some("x"), "asked again once it is over");
    }

    #[test]
    fn git_gets_the_bridge_for_its_login_and_for_the_ssh_it_starts() {
        let env = git_env(Path::new("/tmp/s"), Path::new("/app/codeyard"));
        let get = |k: &str| env.iter().find(|(key, _)| key == k).map(|(_, v)| v.to_string_lossy().into_owned());
        assert_eq!(get("GIT_ASKPASS").as_deref(), Some("/app/codeyard"));
        assert_eq!(get("SSH_ASKPASS").as_deref(), Some("/app/codeyard"));
        assert_eq!(get("SSH_ASKPASS_REQUIRE").as_deref(), Some("force"));
        assert_eq!(get(SOCK_ENV).as_deref(), Some("/tmp/s"));
    }

    #[cfg(unix)]
    #[test]
    fn round_trips_over_socket() {
        let _turn = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let bridge = serve(Arc::new(move |req: AskRequest| {
            log.lock().unwrap().push(req.clone());
            match req.kind {
                AskKind::Secret => Some("gizli şifre".into()),
                AskKind::HostKey => Some("yes".into()),
                AskKind::Confirm => None,
                AskKind::Text => Some("ayşe".into()),
            }
        }))
        .unwrap();
        let socket = bridge.socket();
        assert_eq!(request(socket, false, "Username for 'https://github.com': ").unwrap().as_deref(), Some("ayşe"));
        assert_eq!(request(socket, false, "Password: ").unwrap().as_deref(), Some("gizli şifre"));
        assert_eq!(request(socket, false, "continue connecting (yes/no)? ").unwrap().as_deref(), Some("yes"));
        assert_eq!(request(socket, true, "Allow?").unwrap(), None, "cancelled");
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0], AskRequest { kind: AskKind::Text, prompt: "Username for 'https://github.com':".into() });
        assert_eq!(seen[1], AskRequest { kind: AskKind::Secret, prompt: "Password:".into() });
        assert_eq!(seen[3].kind, AskKind::Confirm);

        // Socket dir is owner-only.
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(socket.parent().unwrap()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    /// A bridge's folder goes with it, and a folder a crashed or killed process left behind goes when the next one starts;
    /// a live process's folder stays.
    #[cfg(unix)]
    #[test]
    fn bridge_folders_do_not_outlive_their_process() {
        let base = std::env::temp_dir().join(format!("cyap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let mut gone = Command::new("true").spawn().unwrap();
        let dead = gone.id();
        gone.wait().unwrap();
        let stale = base.join(format!("{DIR_PREFIX}{dead}-0"));
        let live = base.join(format!("{DIR_PREFIX}1-0"));
        let other = base.join("codeyard-other-1");
        for d in [&stale, &live, &other] {
            std::fs::create_dir_all(d).unwrap();
        }
        let bridge = serve_in(&base, Arc::new(|_| None)).unwrap();
        let own = bridge.socket().parent().unwrap().to_path_buf();
        assert!(!stale.exists(), "the dead process's folder is removed");
        assert!(live.exists() && other.exists(), "a live process's folder and other folders stay");
        assert!(own.exists());
        drop(bridge);
        assert!(!own.exists(), "the bridge's own folder goes with it");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Two windows connect at the same time and one of them asks for a password: only that attempt has asked.
    #[cfg(unix)]
    #[test]
    fn a_question_belongs_to_the_attempt_that_asked_it() {
        let _turn = BRIDGE.lock().unwrap_or_else(|e| e.into_inner());
        let bridge = serve(Arc::new(|_| None)).unwrap();
        let (began_tx, began) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || {
            let attempt = Attempt::begin();
            began_tx.send(()).unwrap();
            wait.recv().unwrap();
            attempt.asked()
        });
        began.recv().unwrap();
        let mine = Attempt::begin();
        let mut ssh = Command::new("ssh");
        configure_with(&mut ssh, bridge.socket(), Path::new("/bin/true"));
        let named = ssh.get_envs().find(|(k, _)| *k == ATTEMPT_ENV).and_then(|(_, v)| v).unwrap().to_str().unwrap().to_string();
        assert!(!mine.asked());
        let mut stream = UnixStream::connect(bridge.socket()).unwrap();
        stream.write_all(format!("ask {named}\nayse@db's password: ").as_bytes()).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert_eq!(reply, "cancel\n");
        go.send(()).unwrap();
        assert!(mine.asked() && !other.join().unwrap());
    }
}
