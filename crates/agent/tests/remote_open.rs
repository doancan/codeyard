//! `codeyard FILE` in the terminals of a daemon, with the real daemon, shells and command: who is asked to open the file, what
//! becomes of a command that waits when its client goes away and comes back, which editor Git gets, and who is refused.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

test_home::isolate!();

use std::collections::HashMap;
use std::io::BufReader;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use proto::{FileToOpen, Frame, OpenState, OpenToken, Request, Response};

const LIMIT: Duration = Duration::from_secs(20);

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "waited for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A copy that can be started at once. Another test's thread may fork while this process has a file open for writing, and the
/// child keeps it open until it execs: starting that file then fails with "Text file busy". So another process writes it.
fn copy_program(from: &Path, to: &Path) {
    let copied = Command::new("/bin/sh").args(["-c", r#"cp "$1" "$2" && chmod 755 "$2""#, "sh"]).arg(from).arg(to).status().unwrap();
    assert!(copied.success(), "could not copy {} to {}", from.display(), to.display());
}

struct Daemon {
    child: Child,
    dir: PathBuf,
}

impl Daemon {
    fn start(name: &str) -> Daemon {
        Self::with_grace(name, 300)
    }

    fn with_grace(name: &str, grace: u64) -> Daemon {
        let dir = std::env::temp_dir().join(format!("cy open [{name}] {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("work")).unwrap();
        let dir = std::fs::canonicalize(dir).unwrap();
        // Named as on a server; the command's link lies beside it.
        let built = Path::new(env!("CARGO_BIN_EXE_codeyard-agent"));
        std::fs::hard_link(built, dir.join("agent-v19-test")).unwrap_or_else(|_| copy_program(built, &dir.join("agent-v19-test")));
        let child = Command::new(dir.join("agent-v19-test"))
            .arg("--daemon")
            .arg(dir.join("d.sock"))
            .env("CODEYARD_DAEMON_GRACE", grace.to_string())
            .env_remove("GIT_EDITOR")
            .env_remove("VISUAL")
            .env_remove("EDITOR")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Daemon { child, dir }
    }

    fn work(&self) -> PathBuf {
        self.dir.join("work")
    }

    fn bin(&self) -> PathBuf {
        self.dir.join("agent-v19-test.bin")
    }

    /// A program of this name that is found first on the PATH of `env`: it writes `text` into its last argument.
    fn fake_editor(&self, name: &str, text: &str) -> PathBuf {
        let folder = self.dir.join("editors");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        let script = folder.join(format!("{name}.text"));
        std::fs::write(&script, format!("#!/bin/sh\nfor f; do :; done\nprintf '%s\\n' '{text}' > \"$f\"\n")).unwrap();
        copy_program(&script, &file);
        file
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A window's connection.
struct Client {
    w: UnixStream,
    frames: mpsc::Receiver<Response>,
    output: Arc<Mutex<String>>,
}

impl Drop for Client {
    /// The reader thread has the connection too.
    fn drop(&mut self) {
        let _ = self.w.shutdown(std::net::Shutdown::Both);
    }
}

impl Client {
    /// Connected like an app that does not know the command.
    fn older(daemon: &Daemon, session: &str) -> Client {
        let mut stream = None;
        wait_for("the daemon", || {
            stream = UnixStream::connect(daemon.dir.join("d.sock")).ok();
            stream.is_some()
        });
        let mut w = stream.unwrap();
        proto::write_frame(&mut w, &Frame { id: 1, body: Request::Hello { client_version: proto::VERSION, session: Some(session.into()) } }).unwrap();
        let mut r = BufReader::new(w.try_clone().unwrap());
        let (tx, frames) = mpsc::channel();
        let output = Arc::new(Mutex::new(String::new()));
        let shown = output.clone();
        std::thread::spawn(move || {
            while let Ok(Some(frame)) = proto::read_frame::<Response>(&mut r) {
                match frame.body {
                    Response::PtyOutput { data, .. } => shown.lock().unwrap().push_str(&String::from_utf8_lossy(&data)),
                    other => {
                        if tx.send(other).is_err() {
                            return;
                        }
                    }
                }
            }
        });
        Client { w, frames, output }
    }

    fn connect(daemon: &Daemon, session: &str) -> Client {
        let mut client = Self::older(daemon, session);
        client.say(Request::AcceptOpens);
        client
    }

    fn say(&mut self, body: Request) {
        proto::write_frame(&mut self.w, &Frame { id: 0, body }).unwrap();
    }

    /// The next answer or event that `pick` takes; the others are passed over.
    fn next<T>(&self, what: &str, pick: impl Fn(Response) -> Option<T>) -> T {
        let deadline = Instant::now() + LIMIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.frames.recv_timeout(left) {
                Ok(frame) => {
                    if let Some(found) = pick(frame) {
                        return found;
                    }
                }
                Err(e) => panic!("waited for {what} ({e}); the terminal shows {:?}", self.output.lock().unwrap()),
            }
        }
    }

    fn asked(&self) -> (u64, u32, FileToOpen) {
        self.next("a request to open a file", |r| match r {
            Response::OpenFile { open, pty, file } => Some((open, pty, file)),
            _ => None,
        })
    }

    fn ended(&self, id: u64) {
        self.next("the end of the request", |r| matches!(r, Response::OpenEnded { open } if open == id).then_some(()));
    }

    /// Nothing asks for a file for a moment.
    fn is_left_alone(&self) {
        std::thread::sleep(Duration::from_millis(300));
        while let Ok(frame) = self.frames.try_recv() {
            assert!(!matches!(frame, Response::OpenFile { .. }), "{frame:?}");
        }
    }

    fn answer(&mut self, open: u64, state: OpenState) {
        self.say(Request::OpenAnswer { open, state });
    }

    fn shell(&mut self, shell: &str, integration: bool, cwd: &Path, env: &[(&str, &str)]) -> u32 {
        let spawn = Request::PtySpawnEx {
            cols: 200,
            rows: 24,
            cwd: Some(cwd.to_string_lossy().into_owned()),
            shell: Some(shell.into()),
            args: None,
            env: env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            integration,
        };
        proto::write_frame(&mut self.w, &Frame { id: 9, body: spawn }).unwrap();
        self.next("a terminal", |r| match r {
            Response::PtySpawned { pty } => Some(pty),
            _ => None,
        })
    }

    fn type_line(&mut self, pty: u32, line: &str) {
        self.say(Request::PtyInput { pty, data: format!("{line}\n").into_bytes() });
    }

    /// The environment of the programs in a new terminal of this session.
    fn environment(&mut self, daemon: &Daemon) -> Env {
        let pty = self.shell("/bin/sh", false, &daemon.work(), &[]);
        self.environment_in(daemon, pty)
    }

    fn environment_in(&mut self, daemon: &Daemon, pty: u32) -> Env {
        let file = daemon.dir.join(format!("env-{pty}"));
        self.type_line(pty, &format!("env > '{0}.part' && mv '{0}.part' '{0}'", file.display()));
        let deadline = Instant::now() + LIMIT;
        while !file.exists() {
            assert!(Instant::now() < deadline, "waited for the terminal's environment; the terminal shows {:?}", self.output.lock().unwrap());
            std::thread::sleep(Duration::from_millis(20));
        }
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
}

type Env = HashMap<String, String>;

/// `codeyard` started by a program of a terminal that does not end with it, as in tmux.
fn start(env: &Env, cwd: &Path, args: &[&str]) -> Child {
    let command = Path::new(&env["CODEYARD_REMOTE_BIN"]).join("codeyard");
    Command::new(command).args(args).env_clear().envs(env).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
}

fn finish(mut child: Child) -> Output {
    wait_for("the command to end", || child.try_wait().unwrap().is_some());
    child.wait_with_output().unwrap()
}

fn said(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn still_runs(child: &mut Child) {
    std::thread::sleep(Duration::from_millis(300));
    assert!(child.try_wait().unwrap().is_none(), "the command waits");
}

/// Startup files that set PATH from scratch, as many dotfiles do.
fn path_after_startup(name: &str, shell: &str, files: &[(&str, &str)]) {
    let daemon = Daemon::start(name);
    let home = daemon.dir.join("home");
    // Ubuntu's own zshrc sets completion up and asks a question first where others can write to its folders, as on GitHub's runners.
    for (file, text) in [&[(".zshenv", "skip_global_compinit=1\n")], files].concat() {
        let file = home.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let mut client = Client::connect(&daemon, "s");
    let home = home.to_string_lossy().into_owned();
    let pty = client.shell(
        shell,
        true,
        &daemon.work(),
        &[("HOME", &home), ("ZDOTDIR", &home), ("CODEYARD_USER_ZDOTDIR", &home), ("XDG_CONFIG_HOME", &format!("{home}/.config"))],
    );
    let env = client.environment_in(&daemon, pty);
    let bin = daemon.bin().to_string_lossy().into_owned();
    let path: Vec<&str> = env["PATH"].split(':').collect();
    assert_eq!(path.first(), Some(&bin.as_str()), "{path:?}");
    assert_eq!(path.iter().filter(|p| **p == bin).count(), 1, "{path:?}");
    assert!(path.contains(&"/from/the/user") && path.contains(&"/usr/bin"), "{path:?}");
}

/// Where the shell `name` is; if it is not here, a SKIPPED line (a failure when `CODEYARD_REQUIRE_TOOLS` names it).
fn installed(name: &str) -> Option<String> {
    let found = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|dir| dir.join(name)).find(|shell| shell.is_file());
    if found.is_none() {
        let required = std::env::var("CODEYARD_REQUIRE_TOOLS").is_ok_and(|r| r == "1" || r.split(',').any(|tool| tool == name));
        assert!(!required, "{name} is not installed");
        eprintln!("SKIPPED {name} is not installed (set CODEYARD_REQUIRE_TOOLS=1 to make this an error)");
    }
    found.map(|shell| shell.to_string_lossy().into_owned())
}

const RESET: &str = "export PATH=/from/the/user:/usr/bin:/bin\n";

#[test]
fn zsh_finds_the_command_after_a_zshrc_that_resets_path() {
    let Some(zsh) = installed("zsh") else { return };
    path_after_startup("zshrc", &zsh, &[(".zshrc", RESET)]);
}

#[test]
fn zsh_finds_the_command_after_a_zlogin_that_resets_path() {
    let Some(zsh) = installed("zsh") else { return };
    path_after_startup("zlogin", &zsh, &[(".zlogin", RESET)]);
}

/// Options that change what an array and a pattern are.
#[test]
fn zsh_keeps_the_users_path_under_other_options() {
    let Some(zsh) = installed("zsh") else { return };
    path_after_startup("zsh-ksh", &zsh, &[(".zshrc", &format!("{RESET}setopt ksh_arrays glob_subst\n"))]);
    path_after_startup("zsh-sh", &zsh, &[(".zlogin", &format!("{RESET}emulate sh\n"))]);
}

#[test]
fn bash_finds_the_command_after_a_profile_that_resets_path() {
    path_after_startup("bash", "/bin/bash", &[(".bash_profile", RESET)]);
}

#[test]
fn fish_finds_the_command_after_a_config_that_resets_path() {
    let Some(fish) = installed("fish") else { return };
    path_after_startup("fish", &fish, &[(".config/fish/config.fish", "set -gx PATH /from/the/user /usr/bin /bin\n")]);
}

#[test]
fn a_file_is_asked_for_with_its_line_and_column() {
    let daemon = Daemon::start("goto");
    let mut client = Client::connect(&daemon, "s");
    std::fs::write(daemon.work().join("ığ ü.rs"), "").unwrap();
    let pty = client.shell("/bin/sh", false, &daemon.work(), &[]);
    client.type_line(pty, "codeyard 'ığ ü.rs:3:7'; echo \"ended-$?\"");
    let (open, asked_in, file) = client.asked();
    let path = daemon.work().join("ığ ü.rs").to_string_lossy().into_owned();
    assert_eq!((asked_in, file), (pty, FileToOpen { path, goto: Some((3, 7)), wait: false }));
    client.answer(open, OpenState::Opened);
    client.ended(open);
    wait_for("the command to end", || client.output.lock().unwrap().contains("ended-0"));
}

#[test]
fn waiting_ends_when_the_tab_is_closed() {
    let daemon = Daemon::start("wait");
    let mut client = Client::connect(&daemon, "s");
    let env = client.environment(&daemon);
    let mut command = start(&env, &daemon.work(), &["--wait", "new.txt"]);
    let (open, _, file) = client.asked();
    assert!(file.wait);
    client.answer(open, OpenState::Opened);
    still_runs(&mut command);
    client.answer(open, OpenState::Closed);
    client.ended(open);
    assert_eq!(finish(command).status.code(), Some(0));
}

/// What the client says instead of `Closed` makes the command fail, so Git does not take the file as it is.
#[test]
fn a_wait_that_cannot_end_well_fails() {
    let daemon = Daemon::start("fails");
    let mut client = Client::connect(&daemon, "s");
    let env = client.environment(&daemon);
    for (state, says) in [(OpenState::NotOpened, "could not open"), (OpenState::Quit, "quit before")] {
        let command = start(&env, &daemon.work(), &["--wait", "new.txt"]);
        let (open, ..) = client.asked();
        client.answer(open, state);
        let output = finish(command);
        assert!(output.status.code() == Some(1) && said(&output).contains(says), "{state:?}: {output:?}");
    }
}

#[test]
fn ctrl_c_takes_the_request_back() {
    let daemon = Daemon::start("ctrl-c");
    let mut client = Client::connect(&daemon, "s");
    let pty = client.shell("/bin/sh", false, &daemon.work(), &[]);
    client.type_line(pty, "codeyard --wait a.txt");
    let (open, ..) = client.asked();
    client.answer(open, OpenState::Opened);
    client.say(Request::PtyInput { pty, data: vec![3] });
    client.ended(open);
    client.type_line(pty, "echo \"ended-$?\"");
    wait_for("the prompt", || client.output.lock().unwrap().contains("ended-130"));
    // A late answer about it changes nothing, and is answered so the client forgets it.
    client.answer(open, OpenState::Closed);
    client.ended(open);
}

/// The connection drops while the command waits: whoever connects to the session again is asked again, under the same number.
#[test]
fn a_client_that_comes_back_is_asked_again() {
    let daemon = Daemon::start("again");
    let mut client = Client::connect(&daemon, "s");
    let env = client.environment(&daemon);
    let mut command = start(&env, &daemon.work(), &["--wait", "a.txt"]);
    let first = client.asked();
    client.answer(first.0, OpenState::Opened);
    drop(client);
    still_runs(&mut command);

    let mut client = Client::connect(&daemon, "s");
    assert_eq!(client.asked(), first);
    client.answer(first.0, OpenState::Opened);
    still_runs(&mut command);
    client.answer(first.0, OpenState::Closed);
    assert_eq!(finish(command).status.code(), Some(0));
    // Nothing is left for the next one.
    let client = Client::connect(&daemon, "s");
    client.is_left_alone();
}

#[test]
fn a_session_that_ends_fails_the_wait() {
    for (name, bye) in [("bye", true), ("expired", false)] {
        let daemon = Daemon::with_grace(name, 1);
        let mut client = Client::connect(&daemon, "s");
        let env = client.environment(&daemon);
        let command = start(&env, &daemon.work(), &["--wait", "a.txt"]);
        let (open, ..) = client.asked();
        client.answer(open, OpenState::Opened);
        if bye {
            client.say(Request::Bye);
        }
        drop(client);
        let output = finish(command);
        assert!(output.status.code() == Some(1) && said(&output).contains("session"), "{name}: {output:?}");
    }
}

#[test]
fn a_daemon_that_dies_fails_the_wait() {
    let mut daemon = Daemon::start("dies");
    let mut client = Client::connect(&daemon, "s");
    let env = client.environment(&daemon);
    let command = start(&env, &daemon.work(), &["--wait", "a.txt"]);
    client.asked();
    daemon.child.kill().unwrap();
    assert_eq!(finish(command).status.code(), Some(1));
}

#[test]
fn only_the_window_of_the_terminal_is_asked() {
    let daemon = Daemon::start("two");
    let (mut a, mut b) = (Client::connect(&daemon, "a"), Client::connect(&daemon, "b"));
    let (env_a, env_b) = (a.environment(&daemon), b.environment(&daemon));
    assert_ne!(env_a["CODEYARD_REMOTE_TOKEN"], env_b["CODEYARD_REMOTE_TOKEN"]);
    let mut command = start(&env_a, &daemon.work(), &["--wait", "a.txt"]);
    let (open, ..) = a.asked();
    b.is_left_alone();
    // The other window cannot answer for it either.
    b.answer(open, OpenState::Closed);
    b.ended(open);
    still_runs(&mut command);
    a.answer(open, OpenState::Closed);
    assert_eq!(finish(command).status.code(), Some(0));
}

#[test]
fn a_wrong_or_missing_token_opens_nothing() {
    let daemon = Daemon::start("token");
    let mut client = Client::connect(&daemon, "s");
    let env = client.environment(&daemon);
    let token = env["CODEYARD_REMOTE_TOKEN"].clone();
    assert_eq!(token.len(), 32, "128 random bits");
    let mut wrong = env.clone();
    wrong.insert("CODEYARD_REMOTE_TOKEN".into(), "0".repeat(32));
    let mut missing = env.clone();
    missing.remove("CODEYARD_REMOTE_TOKEN");
    for (env, says) in [(&wrong, "is closed"), (&missing, "does not belong to a Codeyard terminal")] {
        let output = finish(start(env, &daemon.work(), &["a.txt"]));
        assert!(output.status.code() == Some(1) && said(&output).contains(says), "{output:?}");
        assert!(!said(&output).contains(&token) && !said(&output).contains("0000"), "no token is printed: {output:?}");
    }
    client.is_left_alone();
}

#[test]
fn a_closed_terminals_token_opens_nothing() {
    let daemon = Daemon::start("closed");
    let mut client = Client::connect(&daemon, "s");
    let pty = client.shell("/bin/sh", false, &daemon.work(), &[]);
    let env = client.environment_in(&daemon, pty);
    client.say(Request::PtyKill { pty });
    client.next("its end", |r| matches!(r, Response::PtyExit { .. }).then_some(()));
    let output = finish(start(&env, &daemon.work(), &["a.txt"]));
    assert!(output.status.code() == Some(1) && said(&output).contains("is closed"), "{output:?}");
}

/// What a hostile program with the token could send without the command.
#[test]
fn the_daemon_checks_the_path_itself_and_never_gives_the_session_away() {
    let daemon = Daemon::start("hostile");
    let mut client = Client::connect(&daemon, "s");
    let env = client.environment(&daemon);
    for path in ["relative.txt", "/a\nb", "/\u{1b}]0;x\u{7}", &format!("/{}", "x".repeat(5000))] {
        let mut stream = UnixStream::connect(daemon.dir.join("d.sock")).unwrap();
        let file = FileToOpen { path: path.to_string(), goto: None, wait: false };
        let request = Request::OpenFile { token: OpenToken(env["CODEYARD_REMOTE_TOKEN"].clone()), file };
        proto::write_frame(&mut stream, &Frame { id: 1, body: request }).unwrap();
        let answer = proto::read_frame::<Response>(&mut stream).unwrap().unwrap().body;
        assert!(matches!(answer, Response::Error(_)), "{answer:?}");
        // The connection is no client's: whatever follows is not carried out.
        let typed = Request::PtyInput { pty: 1, data: b"touch pwned\n".to_vec() };
        let _ = proto::write_frame(&mut stream, &Frame { id: 0, body: typed });
    }
    client.is_left_alone();
    assert!(!daemon.work().join("pwned").exists());
    let _ = client.environment(&daemon);
}

#[test]
fn a_program_in_a_loop_is_stopped() {
    let daemon = Daemon::start("loop");
    let mut client = Client::connect(&daemon, "s");
    let env = client.environment(&daemon);
    let mut waiting: Vec<Child> = (0..32).map(|i| start(&env, &daemon.work(), &["--wait", &format!("{i}.txt")])).collect();
    let mut open: Vec<u64> = waiting.iter().map(|_| client.asked().0).collect();
    let output = finish(start(&env, &daemon.work(), &["--wait", "more.txt"]));
    assert!(output.status.code() == Some(1) && said(&output).contains("32 files"), "{output:?}");
    // One that is over makes room.
    client.answer(open.pop().unwrap(), OpenState::Closed);
    wait_for("one to end", || waiting.iter_mut().any(|c| c.try_wait().unwrap().is_some()));
    let last = start(&env, &daemon.work(), &["more.txt"]);
    client.answer(client.asked().0, OpenState::Opened);
    assert_eq!(finish(last).status.code(), Some(0));
    for mut command in waiting {
        let _ = command.kill();
        let _ = command.wait();
    }
}

/// An app that never says it opens files (a local terminal daemon's, which may be older or newer than the daemon).
#[test]
fn a_client_that_does_not_open_files_gets_plain_terminals() {
    let daemon = Daemon::start("plain");
    let mut client = Client::older(&daemon, "s");
    let env = client.environment(&daemon);
    let ours: Vec<&String> = env.keys().filter(|k| k.starts_with("CODEYARD_REMOTE") || *k == "GIT_EDITOR").collect();
    assert!(ours.is_empty(), "{ours:?}");
    assert!(!env["PATH"].contains("agent-v19-test") && !daemon.bin().exists());
}

#[test]
fn without_a_window_nothing_waits() {
    let daemon = Daemon::start("nobody");
    let mut client = Client::connect(&daemon, "s");
    let env = client.environment(&daemon);
    drop(client);
    wait_for("the daemon to see it go", || {
        let output = finish(start(&env, &daemon.work(), &["a.txt"]));
        output.status.code() == Some(1) && said(&output).contains("no Codeyard window")
    });
    assert_eq!(finish(start(&env, &daemon.work(), &["--wait", "a.txt"])).status.code(), Some(1));
}

/// A repository with one staged file, and the environment of a terminal in it with Git's own settings files out of the way.
fn repository(daemon: &Daemon, client: &mut Client, config: &str) -> Env {
    let mut env = client.environment(daemon);
    std::fs::write(daemon.dir.join("gitconfig"), format!("[user]\nname = T\nemail = t@example.com\n[commit]\ngpgsign = false\n{config}")).unwrap();
    env.insert("GIT_CONFIG_GLOBAL".into(), daemon.dir.join("gitconfig").to_string_lossy().into_owned());
    env.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
    env.insert("PATH".into(), format!("{}:{}", daemon.dir.join("editors").display(), env["PATH"]));
    let made = git(&env, &daemon.work(), &["init", "-q"]).success();
    std::fs::write(daemon.work().join("a.txt"), "a\n").unwrap();
    assert!(made && git(&env, &daemon.work(), &["add", "a.txt"]).success());
    env
}

fn git(env: &Env, cwd: &Path, args: &[&str]) -> ExitStatus {
    finish(start_git(env, cwd, args)).status
}

fn start_git(env: &Env, cwd: &Path, args: &[&str]) -> Child {
    Command::new("git").args(args).env_clear().envs(env).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
}

fn last_message(env: &Env, cwd: &Path) -> String {
    String::from_utf8(finish(start_git(env, cwd, &["log", "-1", "--format=%s"])).stdout).unwrap().trim().to_string()
}

#[test]
fn git_commit_waits_for_the_message() {
    let daemon = Daemon::start("commit");
    let mut client = Client::connect(&daemon, "s");
    let env = repository(&daemon, &mut client, "");
    let work = daemon.work();
    // Saved and closed.
    let mut commit = start_git(&env, &work, &["commit"]);
    let (open, _, file) = client.asked();
    assert_eq!((file.path.as_str(), file.wait), (work.join(".git/COMMIT_EDITMSG").to_str().unwrap(), true));
    client.answer(open, OpenState::Opened);
    still_runs(&mut commit);
    std::fs::write(&file.path, "ilk değişiklik\n").unwrap();
    client.answer(open, OpenState::Closed);
    assert!(finish(commit).status.success());
    assert_eq!(last_message(&env, &work), "ilk değişiklik");
    // Closed without a message, and an edit that was not finished.
    for state in [OpenState::Closed, OpenState::Quit] {
        let commit = start_git(&env, &work, &["commit", "--allow-empty"]);
        let (open, ..) = client.asked();
        client.answer(open, state);
        let output = finish(commit);
        assert!(!output.status.success(), "{state:?}: {output:?}");
        assert_eq!(last_message(&env, &work), "ilk değişiklik", "{state:?}");
    }
}

/// The user's own editor wins, in Git's order; `git -c` counts too.
#[test]
fn git_gets_the_users_own_editor() {
    let daemon = Daemon::start("editors");
    let mut client = Client::connect(&daemon, "s");
    let env = repository(&daemon, &mut client, "");
    let own = |name: &str| format!("'{}'", daemon.fake_editor(name, &format!("from {name}")).display());
    let (core, visual, editor) = (own("core editor"), own("visual"), own("editor"));
    let with = |set: &[(&str, &String)]| {
        let mut env = env.clone();
        env.extend(set.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        env
    };
    let core_flag = format!("core.editor={core}");
    let everything = with(&[("VISUAL", &visual), ("EDITOR", &editor)]);
    let dumb = "dumb".to_string();
    for (env, args, by) in [
        (&everything, vec!["-c", core_flag.as_str()], "from core editor"),
        (&everything, vec![], "from visual"),
        (&with(&[("EDITOR", &editor)]), vec![], "from editor"),
        (&with(&[("VISUAL", &visual), ("EDITOR", &editor), ("TERM", &dumb)]), vec![], "from editor"),
    ] {
        let args: Vec<&str> = args.into_iter().chain(["commit", "--allow-empty"]).collect();
        let output = finish(start_git(env, &daemon.work(), &args));
        assert!(output.status.success(), "{by}: {output:?}");
        assert_eq!(last_message(env, &daemon.work()), by);
    }
    // The same choice Git makes without us.
    let mut without = everything.clone();
    without.remove("GIT_EDITOR");
    assert!(finish(start_git(&without, &daemon.work(), &["commit", "--allow-empty"])).status.success());
    assert_eq!(last_message(&without, &daemon.work()), "from visual");
    client.is_left_alone();
}

#[test]
fn git_gets_vi_when_no_window_can_be_reached() {
    let daemon = Daemon::start("vi");
    let mut client = Client::connect(&daemon, "s");
    let env = repository(&daemon, &mut client, "");
    daemon.fake_editor("vi", "from vi");
    let mut elsewhere = env.clone();
    elsewhere.remove("CODEYARD_REMOTE_TOKEN");
    assert!(git(&elsewhere, &daemon.work(), &["commit", "--allow-empty"]).success(), "a shell that lost the token");
    assert_eq!(last_message(&env, &daemon.work()), "from vi");
    drop(client);
    wait_for("the daemon to see it go", || said(&finish(start(&env, &daemon.work(), &["a.txt"]))).contains("no Codeyard window"));
    daemon.fake_editor("vi", "again");
    assert!(git(&env, &daemon.work(), &["commit", "--allow-empty"]).success());
    assert_eq!(last_message(&env, &daemon.work()), "again");
}

#[test]
fn a_git_editor_the_profile_sets_is_kept() {
    let daemon = Daemon::start("profile");
    let mut client = Client::connect(&daemon, "s");
    let pty = client.shell("/bin/sh", false, &daemon.work(), &[("GIT_EDITOR", "ed")]);
    assert_eq!(client.environment_in(&daemon, pty)["GIT_EDITOR"], "ed");
}

/// The socket and the command's folder are the user's alone.
#[test]
fn others_on_the_server_reach_nothing() {
    let daemon = Daemon::start("others");
    let mut client = Client::connect(&daemon, "s");
    let env = client.environment(&daemon);
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(Path::new(&env["CODEYARD_REMOTE_SOCKET"])), 0o600);
    assert_eq!((mode(&daemon.dir), mode(&daemon.bin())), (0o700, 0o700));
}
