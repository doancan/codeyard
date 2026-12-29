//! The `codeyard` command in the terminals of a server: `codeyard FILE[:LINE[:COLUMN]]` opens the file in the Codeyard window
//! the terminal belongs to, and with `--wait` the command returns only when the file's tab is closed. It is a link to this
//! agent, in a private folder beside it that the terminals have on their `PATH`.
//!
//! Git gets it as its editor (`GIT_EDITOR`, [`GIT_EDITOR_FLAG`]), which puts it before the user's own choice in Git's order
//! (`git help var`: `GIT_EDITOR`, `core.editor`, `VISUAL`, `EDITOR`, `vi`). So it looks for that choice itself, in the same
//! order, and runs it; only without one the file opens in Codeyard, and in `vi` when no window can be reached.

use std::ffi::OsString;
use std::io::{self, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use proto::{Error, FileToOpen, Frame, OpenState, OpenToken, Request, Response};

use crate::open_target;

/// The name the link has, and the one this program answers to as the command.
pub const NAME: &str = "codeyard";
/// `codeyard --git-editor FILE`: what `GIT_EDITOR` runs.
const GIT_EDITOR_FLAG: &str = "--git-editor";
/// The folder of the link, for the shell integration scripts (they put it back after the user's startup files).
const BIN: &str = "CODEYARD_REMOTE_BIN";
/// The daemon's socket.
const SOCKET: &str = "CODEYARD_REMOTE_SOCKET";
/// The terminal's secret for `Request::OpenFile`.
const TOKEN: &str = "CODEYARD_REMOTE_TOKEN";
/// `PATH` where the agent itself has none.
const DEFAULT_PATH: &str = "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";
/// Without `--wait`, how long the window has to show the file.
const OPEN_LIMIT: Duration = Duration::from_secs(30);

const USAGE: &str = "usage: codeyard [-w|--wait] [-g|--goto] FILE[:LINE[:COLUMN]]

Opens FILE of this server in the Codeyard window this terminal belongs to.
  -w, --wait   return only when the file's tab is closed
  -g, --goto   FILE ends with a position even if a file of that whole name exists";

/// Put the link in place, in a private folder beside this program named after it (agents of different versions live side by
/// side); its folder. `None` when that cannot be done safely.
pub(crate) fn install() -> Option<PathBuf> {
    install_beside(&std::env::current_exe().ok()?).ok()
}

fn install_beside(agent: &Path) -> io::Result<PathBuf> {
    let mut folder = agent.as_os_str().to_os_string();
    folder.push(".bin");
    let folder = PathBuf::from(folder);
    // It goes on PATH: never a folder someone else can write to.
    crate::shell_integration::private_dir(&folder)?;
    let link = folder.join(NAME);
    if std::fs::read_link(&link).is_ok_and(|target| target == agent) {
        return Ok(folder);
    }
    // Made beside it and renamed over it, so the link is always whole.
    let fresh = crate::temp_path(&folder, NAME);
    std::os::unix::fs::symlink(agent, &fresh)?;
    std::fs::rename(&fresh, &link).inspect_err(|_| {
        let _ = std::fs::remove_file(&fresh);
    })?;
    Ok(folder)
}

/// What a terminal's shell is started with so that the command works in it. `profile`: what the terminal's profile sets. Empty
/// when `folder` cannot be on a `PATH`.
pub(crate) fn environment(folder: &Path, socket: &Path, token: &str, profile: &[(String, String)]) -> Vec<(String, String)> {
    let (Some(bin), Some(socket)) = (folder.to_str().filter(|f| !f.contains(':')), socket.to_str()) else { return Vec::new() };
    let set = |name: &str| profile.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.clone()).or_else(|| std::env::var(name).ok());
    let path = set("PATH").filter(|p| !p.is_empty()).unwrap_or_else(|| DEFAULT_PATH.into());
    let mut env = vec![("PATH".into(), format!("{bin}:{path}")), (BIN.into(), bin.into()), (SOCKET.into(), socket.into()), (TOKEN.into(), token.into())];
    if set("GIT_EDITOR").is_none() {
        env.push(("GIT_EDITOR".into(), format!("{} {GIT_EDITOR_FLAG}", shell_word(&format!("{bin}/{NAME}")))));
    }
    env
}

/// `text` as one word of a shell line (Git gives `GIT_EDITOR` to a shell).
fn shell_word(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+,@".contains(c);
    if text.chars().all(plain) { text.to_string() } else { format!("'{}'", text.replace('\'', r"'\''")) }
}

/// Run the command with `args` (without its name); its exit code.
pub fn run(args: impl Iterator<Item = OsString>) -> i32 {
    let mut words = Vec::new();
    for arg in args {
        match arg.into_string() {
            Ok(word) => words.push(word),
            Err(_) => return fail("a file name that is not UTF-8 cannot be opened in Codeyard"),
        }
    }
    if words.first().is_some_and(|w| w == GIT_EDITOR_FLAG) {
        return git_editor(&words[1..]);
    }
    let asked = match parse(&words) {
        Ok(Asked::Help) => {
            println!("{USAGE}");
            return 0;
        }
        Ok(Asked::Version) => {
            println!("codeyard {}", env!("CARGO_PKG_VERSION"));
            return 0;
        }
        Ok(Asked::Open(asked)) => asked,
        Err(misuse) => {
            fail(&misuse);
            return 2;
        }
    };
    match file_to_open(&asked).and_then(|file| open(file).map_err(|e| e.to_string())) {
        Ok(()) => 0,
        Err(why) => fail(&why),
    }
}

fn fail(why: &str) -> i32 {
    eprintln!("codeyard: {why}");
    1
}

#[derive(Debug, PartialEq)]
enum Asked {
    Help,
    Version,
    Open(Target),
}

/// The file as it was typed.
#[derive(Debug, PartialEq)]
struct Target {
    name: String,
    /// `-g`: the name ends with a position, whatever files there are.
    goto: bool,
    wait: bool,
}

fn parse(words: &[String]) -> Result<Asked, String> {
    let (mut names, mut goto, mut wait) = (Vec::new(), false, false);
    let mut words = words.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-w" | "--wait" => wait = true,
            "-g" | "--goto" => goto = true,
            "-h" | "--help" => return Ok(Asked::Help),
            "-V" | "--version" => return Ok(Asked::Version),
            "-" => return Err("text from standard input cannot be opened from a terminal on a server: save it to a file first".into()),
            "-d" | "--diff" => return Err("--diff is not available in a terminal on a server: use Compare in Codeyard".into()),
            // Everything after `--` is a name, even one that starts with a dash.
            "--" => names.extend(words.by_ref().cloned()),
            option if option.starts_with('-') => {
                return Err(format!(
                    "unknown option {option} in a terminal on a server (codeyard --help lists them; a file named like an option goes after --)"
                ));
            }
            name => names.push(name.to_string()),
        }
    }
    names.retain(|n| !n.is_empty());
    match <[String; 1]>::try_from(names) {
        Ok([name]) => Ok(Asked::Open(Target { name, goto, wait })),
        Err(names) if names.is_empty() => Err(format!("no file to open\n{USAGE}")),
        Err(_) => Err("only one file can be opened at a time".into()),
    }
}

/// The request for `asked`, or why there is nothing to open. What is wrong with a file is best said here, by the server.
fn file_to_open(asked: &Target) -> Result<FileToOpen, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("the folder of this shell cannot be read: {e}"))?;
    let cwd = cwd.to_str().ok_or("the name of this shell's folder is not UTF-8")?;
    file_in(Path::new(cwd), asked)
}

fn file_in(cwd: &Path, asked: &Target) -> Result<FileToOpen, String> {
    if asked.name.chars().any(char::is_control) || cwd.to_string_lossy().chars().any(char::is_control) {
        return Err(format!("a name with control characters cannot be opened: {:?}", asked.name));
    }
    let whole = !asked.goto && std::fs::symlink_metadata(cwd.join(&asked.name)).is_ok();
    let (name, goto) = if whole { (asked.name.as_str(), None) } else { open_target::split_goto(&asked.name) };
    let path = open_target::absolute(name, cwd);
    let at = Path::new(&path);
    match std::fs::metadata(at) {
        Ok(m) if m.is_dir() => return Err(format!("{path} is a folder: folders are opened in Codeyard itself (Open Folder), not from a terminal on a server")),
        Ok(m) if !m.is_file() => return Err(format!("{path} is not a regular file")),
        Ok(_) => drop(std::fs::File::open(at).map_err(|e| format!("{path}: {e}"))?),
        // A new file: Codeyard makes it when it is saved.
        Err(e) if e.kind() == io::ErrorKind::NotFound && !name.ends_with('/') => {
            if !at.parent().is_some_and(Path::is_dir) {
                return Err(format!("{path}: its folder does not exist"));
            }
        }
        Err(e) => return Err(format!("{path}: {e}")),
    }
    let number = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    Ok(FileToOpen { goto: goto.map(|(line, column)| (number(line), number(column))), wait: asked.wait, path })
}

/// Why a file was not opened, or its edit not finished.
#[derive(Debug, PartialEq)]
enum Failure {
    /// No window was asked: another editor can still take the file.
    NotAsked(String),
    /// A window was asked, so what became of the file is not known to be what the user wanted.
    Asked(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Failure::NotAsked(why) | Failure::Asked(why)) = self;
        f.write_str(why)
    }
}

/// Ask the window of this terminal to open `file`; returns when it is open, or with `wait` once its tab is closed.
fn open(file: FileToOpen) -> Result<(), Failure> {
    let not_asked = |why: &str| Failure::NotAsked(why.into());
    let set = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let (Some(socket), Some(token)) = (set(SOCKET), set(TOKEN)) else {
        return Err(not_asked("this shell does not belong to a Codeyard terminal (another ssh connection or sudo starts one that does not)"));
    };
    let mut stream = crate::daemon::connect(Path::new(&socket)).map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied => not_asked("this Codeyard terminal belongs to another user"),
        _ => not_asked("the Codeyard session of this terminal has ended"),
    })?;
    let wait = file.wait;
    let limit = (!wait).then_some(OPEN_LIMIT);
    let request = Frame { id: 1, body: Request::OpenFile { token: OpenToken(token), file } };
    stream.set_read_timeout(limit).and_then(|()| proto::write_frame(&mut stream, &request)).map_err(|e| Failure::NotAsked(e.to_string()))?;
    let mut answers = BufReader::new(stream);
    loop {
        let answer = match proto::read_frame::<Response>(&mut answers) {
            Ok(Some(frame)) => frame.body,
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                return Err(Failure::Asked(format!("Codeyard did not show the file within {} seconds (is a question open there?)", OPEN_LIMIT.as_secs())));
            }
            Ok(None) | Err(_) => return Err(Failure::Asked("the Codeyard agent on this server ended before the file was closed".into())),
        };
        return match answer {
            Response::OpenState(OpenState::Opened) if wait => continue,
            Response::OpenState(OpenState::Opened | OpenState::Closed) => Ok(()),
            Response::OpenState(OpenState::NoWindow) => Err(not_asked("no Codeyard window is connected to this terminal")),
            Response::OpenState(OpenState::NotOpened) => Err(Failure::Asked("Codeyard could not open the file".into())),
            Response::OpenState(OpenState::Quit) => Err(Failure::Asked("Codeyard quit before the file was closed".into())),
            Response::OpenState(OpenState::SessionEnded) => {
                Err(Failure::Asked("the Codeyard session of this terminal ended before the file was closed".into()))
            }
            // The original terminal is closed, but what it started lives on (tmux, nohup).
            Response::Error(Error::NotFound(_)) => Err(not_asked("the Codeyard terminal this shell was started in is closed")),
            Response::Error(e) => Err(Failure::Asked(e.to_string())),
            _ => Err(Failure::Asked("the Codeyard agent on this server gave an answer this command does not know".into())),
        };
    }
}

/// The editor Git would run without `GIT_EDITOR`, unless it is Git's own default. (`sequence.editor` comes before all of
/// these, so Git has looked at that already.)
fn users_editor() -> Option<String> {
    let config = Command::new("git").args(["config", "--get", "core.editor"]).stderr(std::process::Stdio::null()).output().ok();
    let configured = config.filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok()).map(|t| t.trim_end_matches('\n').to_string());
    let set = |name: &str| std::env::var(name).ok();
    let dumb = set("TERM").is_none_or(|t| t == "dumb");
    [configured, set("VISUAL").filter(|_| !dumb), set("EDITOR")].into_iter().flatten().find(|e| !e.trim().is_empty())
}

/// `GIT_EDITOR`: the user's own editor, else Codeyard, else `vi`.
fn git_editor(files: &[String]) -> i32 {
    if let Some(editor) = users_editor() {
        // As Git runs it.
        let line = format!("{editor} \"$@\"");
        let error = Command::new("/bin/sh").args(["-c", &line, &editor]).args(files).exec();
        return fail(&format!("could not start the editor {editor}: {error}"));
    }
    let [file] = files else { return fail("Git named no file to edit, or more than one") };
    let asked = Target { name: file.clone(), goto: false, wait: true };
    match file_to_open(&asked).map_err(Failure::Asked).and_then(open) {
        Ok(()) => 0,
        Err(Failure::NotAsked(why)) => {
            eprintln!("codeyard: {why}; starting vi");
            fail(&format!("could not start vi: {}", Command::new("vi").args(files).exec()))
        }
        Err(why) => fail(&why.to_string()),
    }
}

#[cfg(test)]
#[path = "remote_command_tests.rs"]
mod tests;
