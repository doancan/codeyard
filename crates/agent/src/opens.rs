//! `codeyard FILE` in a terminal of a daemon session. The command (`remote_command.rs`) sends one request on a connection of
//! its own; the session it belongs to is found by the terminal's token, and the session's client is asked to open the file.
//!
//! A request is kept until its client says how it ended, the command goes away (Ctrl+C) or the session ends. A client that
//! comes back (a dropped connection, Reload Window) says `AcceptOpens` again and is asked again, under the same id.
//!
//! Only a session whose client has said `AcceptOpens` gives its terminals the command: a daemon on the user's own computer
//! never does, and there `codeyard` stays the app's own.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use proto::{Error, FileToOpen, Frame, OpenState, OpenToken, Response};

use crate::link::Out;
use crate::{Locked, Session, reattach, send};

/// Requests of one session that are not over yet, at most: a program in a loop must not fill the window.
const MAX_PENDING: usize = 32;
/// The longest path taken (`PATH_MAX` on Linux).
const MAX_PATH: usize = 4096;

#[derive(Default)]
pub(crate) struct Opens {
    /// The daemon's socket (`None` without a daemon: nothing could answer the command).
    socket: Option<PathBuf>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The client has said `AcceptOpens` on this connection or an earlier one.
    offered: bool,
    /// It has said so on the connection it has now.
    accepting: bool,
    /// The session ended.
    ended: bool,
    /// Each terminal's secret for the command.
    tokens: HashMap<u32, OpenToken>,
    pending: Vec<Pending>,
}

struct Pending {
    open: u64,
    pty: u32,
    file: FileToOpen,
    /// The command heard that the file is open.
    opened: bool,
    command: Command,
}

/// The connection of a waiting command.
struct Command {
    id: u32,
    output: Box<dyn Write + Send>,
}

impl Command {
    fn tell(&mut self, body: Response) -> io::Result<()> {
        proto::write_frame(&mut self.output, &Frame { id: self.id, body })
    }
}

impl Opens {
    pub(crate) fn on(socket: Option<PathBuf>) -> Self {
        Opens { socket, state: Mutex::default() }
    }

    /// The environment that gives terminal `pty` the command, or nothing when its client does not take requests.
    /// `profile`: what the terminal's own profile sets.
    pub(crate) fn environment(&self, pty: u32, profile: &[(String, String)]) -> Vec<(String, String)> {
        let Some(socket) = self.socket.as_ref().filter(|_| self.state.locked().offered) else { return Vec::new() };
        // Without a secret that nobody can guess, or without the link, the terminal starts as it always did.
        let Some(token) = reattach::secret() else { return Vec::new() };
        let env = command_environment(socket, &token, profile);
        if !env.is_empty() {
            self.state.locked().tokens.insert(pty, OpenToken(token));
        }
        env
    }

    /// Terminal `pty` has ended: its token opens nothing any more.
    pub(crate) fn forget(&self, pty: u32) {
        self.state.locked().tokens.remove(&pty);
    }

    fn terminal(&self, token: &OpenToken) -> Option<u32> {
        // Every token is compared, each without stopping early.
        self.state.locked().tokens.iter().fold(None, |found, (pty, known)| if reattach::same(&known.0, &token.0) { Some(*pty) } else { found })
    }

    /// A new connection serves the session: it has not said `AcceptOpens` yet.
    pub(crate) fn connected(&self) {
        self.state.locked().accepting = false;
    }

    /// `AcceptOpens`: everything that is not over is asked (again).
    pub(crate) fn accept(&self, out: &Out) {
        let waiting: Vec<Response> = {
            let mut state = self.state.locked();
            (state.offered, state.accepting) = (true, true);
            state.pending.iter().map(Pending::question).collect()
        };
        for question in waiting {
            let _ = send(out, 0, question);
        }
    }

    /// `OpenAnswer`: pass it on to the command. A request that is over (or never was) is said to be over.
    pub(crate) fn answer(&self, open: u64, answer: OpenState, out: &Out) {
        {
            let mut state = self.state.locked();
            if let Some(at) = state.pending.iter().position(|p| p.open == open) {
                let request = &mut state.pending[at];
                if answer == OpenState::Opened && request.file.wait {
                    if !std::mem::replace(&mut request.opened, true) {
                        let _ = request.command.tell(Response::OpenState(answer));
                    }
                    return;
                }
                let _ = state.pending.remove(at).command.tell(Response::OpenState(answer));
            }
        }
        let _ = send(out, 0, Response::OpenEnded { open });
    }

    /// The session ends: nobody can answer any more.
    pub(crate) fn end(&self) {
        let mut state = self.state.locked();
        state.ended = true;
        state.tokens.clear();
        for mut request in state.pending.drain(..) {
            let _ = request.command.tell(Response::OpenState(OpenState::SessionEnded));
        }
    }

    /// Keep the request and ask the client. `None`: it is not kept, and the command was told why.
    fn ask(&self, pty: u32, file: FileToOpen, mut command: Command, out: &Out) -> io::Result<Option<u64>> {
        let attached = out.is_attached();
        let Some(open) = reattach::secret().and_then(|s| u64::from_str_radix(&s[..16], 16).ok()) else {
            command.tell(Response::Error(Error::Other("this server has no random numbers to give".into())))?;
            return Ok(None);
        };
        let question = {
            let mut state = self.state.locked();
            let refused = if state.ended {
                Some(Response::OpenState(OpenState::SessionEnded))
            } else if !attached {
                Some(Response::OpenState(OpenState::NoWindow))
            } else if state.pending.len() >= MAX_PENDING {
                Some(Response::Error(Error::Other(format!("{MAX_PENDING} files are waiting to be opened or closed already"))))
            } else {
                None
            };
            if let Some(refused) = refused {
                drop(state);
                command.tell(refused)?;
                return Ok(None);
            }
            let request = Pending { open, pty, file, opened: false, command };
            let question = request.question();
            state.pending.push(request);
            // A client that is only just connecting is asked once it accepts.
            state.accepting.then_some(question)
        };
        if let Some(question) = question {
            let _ = send(out, 0, question);
        }
        Ok(Some(open))
    }

    /// The command went away.
    fn take_back(&self, open: u64, out: &Out) {
        let mut state = self.state.locked();
        let before = state.pending.len();
        state.pending.retain(|p| p.open != open);
        let tell = state.pending.len() < before && state.accepting;
        drop(state);
        if tell {
            let _ = send(out, 0, Response::OpenEnded { open });
        }
    }
}

#[cfg(unix)]
fn command_environment(socket: &Path, token: &str, profile: &[(String, String)]) -> Vec<(String, String)> {
    crate::remote_command::install().map(|folder| crate::remote_command::environment(&folder, socket, token, profile)).unwrap_or_default()
}

/// No daemon runs on a Windows server.
#[cfg(not(unix))]
fn command_environment(_: &Path, _: &str, _: &[(String, String)]) -> Vec<(String, String)> {
    Vec::new()
}

impl Pending {
    fn question(&self) -> Response {
        Response::OpenFile { open: self.open, pty: self.pty, file: self.file.clone() }
    }
}

/// Why `path` is not one to open. The command checks it too; anything that has the token can send a request.
fn refusal(path: &str) -> Option<Error> {
    if path.len() > MAX_PATH {
        return Some(Error::Other("the path is too long".into()));
    }
    if path.chars().any(char::is_control) {
        return Some(Error::Unsupported("a file name with control characters".into()));
    }
    (!Path::new(path).is_absolute()).then(|| Error::Other("the path is not absolute".into()))
}

/// Serve the connection of a `codeyard` command whose first frame asked for `file`, until the command goes away. `sessions`
/// are the daemon's.
pub(crate) fn serve(
    sessions: &[std::sync::Arc<Session>],
    (id, token, file): (u32, &OpenToken, FileToOpen),
    mut input: impl Read,
    output: impl Write + Send + 'static,
) -> io::Result<()> {
    let mut command = Command { id, output: Box::new(output) };
    let Some((session, pty)) = sessions.iter().find_map(|s| Some((s, s.opens.terminal(token)?))) else {
        return command.tell(Response::Error(Error::NotFound("the terminal this shell was started in".into())));
    };
    if let Some(refused) = refusal(&file.path) {
        return command.tell(Response::Error(refused));
    }
    let Some(open) = session.opens.ask(pty, file, command, &session.out)? else { return Ok(()) };
    // It says nothing more; its end takes the request back.
    let mut rest = [0u8; 64];
    while matches!(input.read(&mut rest), Ok(1..)) {}
    session.opens.take_back(open, &session.out);
    Ok(())
}
