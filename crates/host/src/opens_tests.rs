//! Files that a server's terminals want opened, against a real agent daemon.

use std::os::unix::net::UnixStream;
use std::time::Duration;

use proto::{FileToOpen, OpenState, OpenToken};

use super::reconnect_tests::{Daemon, Network, wait_for};
use super::*;

const LIMIT: Duration = Duration::from_secs(20);

fn connect(daemon: &Daemon, network: &Arc<Network>) -> RemoteHost {
    RemoteHost::connect(network.connector(&daemon.sock), "w".into(), "ssh://fixture").unwrap()
}

/// A shell, and the token its programs have.
fn terminal(host: &RemoteHost) -> (Pty, OpenToken) {
    let pty = host.pty_spawn(200, 24, None, Some("/bin/sh".into())).unwrap();
    host.pty_input(pty.id, b"echo \"token=<$CODEYARD_REMOTE_TOKEN>\"\n".to_vec());
    let mut text = String::new();
    loop {
        match pty.events.recv_timeout(LIMIT).expect("the token") {
            PtyEvent::Output(data) => text.push_str(&String::from_utf8_lossy(&data)),
            PtyEvent::Exit(code) => panic!("ended ({code:?}): {text}"),
        }
        // What was typed is shown too.
        let mut tokens = text.split("token=<").skip(1).filter_map(|t| t.split_once('>')).map(|(t, _)| t);
        if let Some(token) = tokens.find(|t| !t.contains('$')) {
            return (pty, OpenToken(token.into()));
        }
    }
}

/// The command's connection, which waits.
fn ask(daemon: &Daemon, token: &OpenToken) -> (UnixStream, FileToOpen) {
    let file = FileToOpen { path: "/tmp/ığ ü.rs".into(), goto: Some((3, 7)), wait: true };
    let mut command = UnixStream::connect(&daemon.sock).unwrap();
    command.set_read_timeout(Some(LIMIT)).unwrap();
    proto::write_frame(&mut command, &Frame { id: 1, body: Request::OpenFile { token: token.clone(), file: file.clone() } }).unwrap();
    (command, file)
}

fn answer(command: &mut UnixStream) -> Response {
    proto::read_frame(command).unwrap().unwrap().body
}

#[test]
fn a_request_comes_again_after_a_drop_and_is_answered_then() {
    let daemon = Daemon::start("opens");
    let network = Arc::new(Network::default());
    let host = connect(&daemon, &network).offering_opens();
    let events = host.open_requests().unwrap();
    let (pty, token) = terminal(&host);
    let (mut command, file) = ask(&daemon, &token);
    let first = events.recv_timeout(LIMIT).unwrap();
    let OpenEvent::Asked { open, .. } = first else { panic!("{first:?}") };
    assert_eq!(first, OpenEvent::Asked { open, pty: pty.id, file });
    // Said while nobody can hear it: lost, and asked again.
    network.drop_while(&host, || host.answer_open(open, OpenState::Closed));
    assert_eq!(events.recv_timeout(LIMIT).unwrap(), first);
    host.answer_open(open, OpenState::Closed);
    assert_eq!(answer(&mut command), Response::OpenState(OpenState::Closed));
    assert_eq!(events.recv_timeout(LIMIT).unwrap(), OpenEvent::Ended { open });
}

/// The next session numbers its terminals from 1 again; the request names the one this client knows by another number.
#[test]
fn a_request_of_the_next_session_names_its_own_terminal() {
    let daemon = Daemon::start("opens-next");
    let network = Arc::new(Network::default());
    let host = connect(&daemon, &network).offering_opens();
    let events = host.open_requests().unwrap();
    let status = host.status_events();
    host.keep_through_drop(0);
    let (old, token) = terminal(&host);
    let (mut command, _) = ask(&daemon, &token);
    assert!(matches!(events.recv_timeout(LIMIT).unwrap(), OpenEvent::Asked { .. }));
    network.drop_while(&host, || {});
    assert_eq!(answer(&mut command), Response::OpenState(OpenState::SessionEnded));
    assert_eq!(events.recv_timeout(LIMIT).unwrap(), OpenEvent::AllEnded);
    wait_for("a new session", || matches!(status.try_recv(), Ok(ConnStatus::Connected { resumed: false })));
    let (new, token) = terminal(&host);
    let _command = ask(&daemon, &token);
    let asked = events.recv_timeout(LIMIT).unwrap();
    assert!(matches!(asked, OpenEvent::Asked { pty, .. } if pty == new.id && pty != old.id), "{asked:?}");
}

/// Reload Window: another connection takes the session, and is asked instead.
#[test]
fn a_newer_connection_is_asked_what_the_old_one_was() {
    let daemon = Daemon::start("opens-reload");
    let network = Arc::new(Network::default());
    let old = connect(&daemon, &network).offering_opens();
    let events = old.open_requests().unwrap();
    let (_pty, token) = terminal(&old);
    let _command = ask(&daemon, &token);
    let first = events.recv_timeout(LIMIT).unwrap();
    let hold = old.hold_reconnect();
    let new = connect(&daemon, &network).offering_opens();
    old.retire();
    drop(hold);
    assert_eq!(new.open_requests().unwrap().recv_timeout(LIMIT).unwrap(), first);
}

/// A daemon of another version (the terminal daemon on this computer) would end the connection at a frame it does not know.
#[test]
fn an_agent_that_may_be_older_never_hears_of_it() {
    let (theirs, ours) = UnixStream::pair().unwrap();
    let heard = std::thread::spawn(move || {
        let (mut reader, mut writer) = (BufReader::new(theirs.try_clone().unwrap()), theirs);
        let mut heard = Vec::new();
        while let Ok(Some(frame)) = proto::read_frame::<Request>(&mut reader) {
            let body = match &frame.body {
                Request::Hello { .. } => Response::Hello(local().info().clone()),
                _ => Response::Done,
            };
            if frame.id != 0 {
                let _ = proto::write_frame(&mut writer, &Frame { id: frame.id, body });
            }
            heard.push(format!("{:?}", frame.body));
        }
        heard
    });
    let host = RemoteHost::from_streams(Box::new(ours.try_clone().unwrap()), Box::new(ours.try_clone().unwrap()), "daemon").unwrap();
    assert!(host.open_requests().is_none());
    host.answer_open(1, OpenState::Closed);
    host.shared.take_opens_again();
    host.watch(vec!["/marker".into()]);
    drop(host);
    let _ = ours.shutdown(std::net::Shutdown::Both);
    let heard = heard.join().unwrap();
    assert!(heard.iter().any(|r| r.contains("/marker")), "{heard:?}");
    assert!(!heard.iter().any(|r| r.contains("Open")), "{heard:?}");
}
