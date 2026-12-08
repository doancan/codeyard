//! `codeyard FILE` while Codeyard is running: the file opens in the running app instead of in a second copy of it, and with
//! `--wait` the command returns only when that file's tab is closed, so `git config core.editor "codeyard --wait"` works.
//!
//! The running app listens on a Unix socket in its state folder (`open.sock`, readable and writable by the user only); the
//! command sends one JSON line and reads the answers: `opened` once the file is open, `closed` when its tab is gone. A socket
//! that nobody answers on is what a crash left behind: the command starts the app as before, and the app takes the socket over.
//! Windows keeps starting a window per command.
// The socket is a Unix one: on Windows nothing forwards yet, and this module is only built.
#![cfg_attr(not(unix), allow(dead_code))]

use std::path::{Path, PathBuf};

/// The socket's name in the state folder.
const SOCKET: &str = "open.sock";
/// A longer path does not fit `sockaddr_un` (104 bytes on macOS, 108 on Linux): forwarding is then off.
const MAX_SOCKET_PATH: usize = 100;
/// How often a waited file is looked for among the open tabs.
pub const WAIT_POLL: std::time::Duration = std::time::Duration::from_millis(250);
/// A waited file that never shows up as a tab (it could not be read, a dialog refused it) ends the wait after this long.
pub const WAIT_FOR_TAB: std::time::Duration = std::time::Duration::from_secs(30);

/// What the command asks the running app to do.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OpenRequest {
    /// Absolute: the command's own folder is not the app's.
    pub path: String,
    /// Line and column, from 1 (`-g FILE:LINE:COL`).
    pub goto: Option<(usize, usize)>,
    /// Answer `closed` when the file's tab is closed.
    pub wait: bool,
}

/// The app's answers, one per line.
pub const OPENED: &str = "opened";
pub const CLOSED: &str = "closed";

/// The socket of the running app that keeps its state in `state_dir`.
pub fn socket_path(state_dir: &Path) -> Option<PathBuf> {
    let path = state_dir.join(SOCKET);
    (path.as_os_str().len() <= MAX_SOCKET_PATH).then_some(path)
}

/// `path` made absolute against `cwd`, without resolving links (the app shows the name the user typed).
pub fn absolute(path: &str, cwd: &Path) -> String {
    let p = Path::new(path);
    let joined = if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) };
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

/// Why the command could not hand the request over.
#[derive(Debug, PartialEq, Eq)]
pub enum ForwardError {
    /// No app answers on the socket: start one.
    NotRunning,
    /// An app answered, then went away before the file was open.
    Lost(String),
}

#[cfg(unix)]
mod unix {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::{CLOSED, ForwardError, OPENED, OpenRequest};

    /// Hand `request` to the app on `socket`. Returns once the file is open, or with `wait` once its tab is closed: `Ok(true)`
    /// then, and `Ok(false)` when the app quit with the tab still open (the edit may not be finished).
    pub fn forward(socket: &Path, request: &OpenRequest) -> Result<bool, ForwardError> {
        let Ok(mut stream) = UnixStream::connect(socket) else { return Err(ForwardError::NotRunning) };
        let line = serde_json::to_string(request).map_err(|e| ForwardError::Lost(e.to_string()))?;
        // A connection that breaks before the request is even written was no app listening (a socket a crash left, accepted for
        // a moment by a process that still held it): this command starts the app.
        stream.write_all(format!("{line}\n").as_bytes()).map_err(|_| ForwardError::NotRunning)?;
        // The app answers at once; only the wait for the tab is unbounded.
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let mut reader = BufReader::new(stream);
        let mut answer = String::new();
        match reader.read_line(&mut answer) {
            Ok(n) if n > 0 && answer.trim() == OPENED => {}
            Ok(_) => return Err(ForwardError::Lost("Codeyard closed the connection before opening the file".into())),
            Err(e) => return Err(ForwardError::Lost(e.to_string())),
        }
        if !request.wait {
            return Ok(true);
        }
        let _ = reader.get_ref().set_read_timeout(None);
        answer.clear();
        Ok(matches!(reader.read_line(&mut answer), Ok(n) if n > 0 && answer.trim() == CLOSED))
    }

    /// A request that arrived, with the connection to answer on.
    pub struct Incoming {
        pub request: OpenRequest,
        pub reply: UnixStream,
    }

    impl Incoming {
        /// Say `opened` (or `closed`). A command that went away (Ctrl-C) is no error.
        pub fn answer(&mut self, word: &str) {
            let _ = self.reply.write_all(format!("{word}\n").as_bytes());
        }
    }

    /// Listen on `socket`, unless another app already answers there. Each request that parses arrives on the receiver.
    pub fn listen(socket: &Path) -> Result<mpsc::Receiver<Incoming>, String> {
        if UnixStream::connect(socket).is_ok() {
            return Err(format!("{} is served by another Codeyard", socket.display()));
        }
        // What a crash left behind; nobody answers on it.
        let _ = std::fs::remove_file(socket);
        if let Some(dir) = socket.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let listener = UnixListener::bind(socket).map_err(|e| e.to_string())?;
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("cli-open".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut line = String::new();
                    let read = stream.try_clone().map(|s| BufReader::new(std::io::Read::take(s, 64 * 1024)).read_line(&mut line));
                    let Ok(Ok(_)) = read else { continue };
                    let Ok(request) = serde_json::from_str::<OpenRequest>(line.trim()) else { continue };
                    let _ = stream.set_read_timeout(None);
                    if tx.send(Incoming { request, reply: stream }).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(rx)
    }
}

#[cfg(unix)]
pub use unix::{Incoming, forward, listen};

/// The running app's side: listen for the command line (once per process; not in tests, which never own the user's socket).
#[cfg(unix)]
pub fn serve(cx: &mut gpui::App) {
    use futures::StreamExt;
    if cfg!(test) {
        return;
    }
    let Some(socket) = crate::workbench::state_path().and_then(|p| p.parent().and_then(socket_path)) else { return };
    let rx = match listen(&socket) {
        Ok(rx) => rx,
        Err(e) => return crate::diagnostics::log::info("cli", format_args!("command-line opening is off: {e}")),
    };
    let mut incoming = crate::ui::bridge(rx);
    cx.spawn(async move |cx| {
        while let Some(request) = incoming.next().await {
            if cx.update(|cx| open(request, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// Open what the command asked for in the window in front (a new one when there is none), and with `wait`, keep the connection
/// until no window shows the file any more.
#[cfg(unix)]
fn open(mut incoming: Incoming, cx: &mut gpui::App) {
    let request = incoming.request.clone();
    if !Path::new(&request.path).is_absolute() {
        return;
    }
    // A folder has no tab to wait for: it opens as a project (in the rail, in the place of the window in front).
    if Path::new(&request.path).is_dir() {
        let target = cx
            .active_window()
            .and_then(|w| w.downcast::<crate::workbench::Workbench>())
            .or_else(|| cx.windows().into_iter().filter_map(|w| w.downcast::<crate::workbench::Workbench>()).next());
        match target {
            Some(target) => {
                target.update(cx, |wb, window, cx| wb.open_from_command_line(&request.path, None, false, window, cx)).ok();
            }
            None => crate::sysopen::open_urls(vec![request.path.clone()], cx),
        }
        cx.activate(true);
        incoming.answer(OPENED);
        return;
    }
    let windows = || cx.windows().into_iter().filter_map(|w| w.downcast::<crate::workbench::Workbench>()).collect::<Vec<_>>();
    let all = windows();
    let target = cx.active_window().and_then(|w| w.downcast::<crate::workbench::Workbench>()).or_else(|| all.first().copied());
    let Some(target) = target.or_else(|| crate::open_workbench_window(cx)) else { return };
    let opened = target.update(cx, |wb, window, cx| {
        wb.open_from_command_line(&request.path, request.goto, request.wait, window, cx);
        window.activate_window();
    });
    if opened.is_err() {
        return;
    }
    cx.activate(true);
    incoming.answer(OPENED);
    if !request.wait {
        return;
    }
    cx.spawn(async move |cx| {
        let started = std::time::Instant::now();
        let mut seen = false;
        loop {
            cx.background_executor().timer(WAIT_POLL).await;
            let shown = cx.update(|cx| {
                cx.windows()
                    .into_iter()
                    .filter_map(|w| w.downcast::<crate::workbench::Workbench>())
                    .any(|w| w.read(cx).is_ok_and(|wb| wb.shows_local_file(&request.path, cx)))
            });
            match shown {
                Ok(true) => seen = true,
                Ok(false) if seen => break incoming.answer(CLOSED),
                // Never opened (unreadable, refused): no `closed`, so the command fails rather than say the edit is done.
                Ok(false) if started.elapsed() > WAIT_FOR_TAB => break,
                Ok(false) => {}
                // The app is quitting.
                Err(_) => break,
            }
        }
    })
    .detach();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn paths_are_made_absolute_against_the_command_folder() {
        let cwd = Path::new("/work/repo");
        assert_eq!(absolute(".git/COMMIT_EDITMSG", cwd), "/work/repo/.git/COMMIT_EDITMSG");
        assert_eq!(absolute("../other/a.rs", cwd), "/work/other/a.rs");
        assert_eq!(absolute("./a.rs", cwd), "/work/repo/a.rs");
        assert_eq!(absolute("/etc/hosts", cwd), "/etc/hosts");
    }

    #[test]
    fn a_long_state_folder_turns_forwarding_off() {
        assert!(socket_path(Path::new("/Users/me/Library/Application Support/Codeyard")).is_some());
        assert!(socket_path(&Path::new("/").join("x".repeat(120))).is_none());
    }

    /// The command and the app over a real socket: open, then the tab closes; a second app does not take a live socket over,
    /// and a socket nobody answers on is taken over.
    #[test]
    fn a_request_is_answered_when_opened_and_again_when_closed() {
        let dir = tempfile::tempdir().unwrap();
        let socket = socket_path(dir.path()).unwrap();
        assert_eq!(forward(&socket, &OpenRequest { path: "/x".into(), goto: None, wait: false }), Err(ForwardError::NotRunning));
        let rx = listen(&socket).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777, 0o600, "the user's own");
        assert!(listen(&socket).is_err(), "a live socket stays with its app");
        let app = std::thread::spawn(move || {
            let mut first = rx.recv().unwrap();
            assert_eq!(first.request, OpenRequest { path: "/work/a.rs".into(), goto: Some((3, 1)), wait: false });
            first.answer(OPENED);
            let mut second = rx.recv().unwrap();
            assert!(second.request.wait);
            second.answer(OPENED);
            std::thread::sleep(std::time::Duration::from_millis(100));
            second.answer(CLOSED);
            // The third one's tab is still open when the app goes away.
            let mut third = rx.recv().unwrap();
            third.answer(OPENED);
        });
        assert_eq!(forward(&socket, &OpenRequest { path: "/work/a.rs".into(), goto: Some((3, 1)), wait: false }), Ok(true));
        let started = std::time::Instant::now();
        assert_eq!(forward(&socket, &OpenRequest { path: "/work/b".into(), goto: None, wait: true }), Ok(true));
        assert!(started.elapsed() >= std::time::Duration::from_millis(100), "returned only when the tab closed");
        assert_eq!(forward(&socket, &OpenRequest { path: "/work/c".into(), goto: None, wait: true }), Ok(false));
        app.join().unwrap();
    }

    #[test]
    fn a_socket_left_by_a_crash_is_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let socket = socket_path(dir.path()).unwrap();
        drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        assert_eq!(forward(&socket, &OpenRequest { path: "/x".into(), goto: None, wait: false }), Err(ForwardError::NotRunning));
        assert!(listen(&socket).is_ok());
    }
}
