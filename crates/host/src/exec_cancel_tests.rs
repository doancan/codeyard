//! Cancelling an exec: the agent is told, the caller is not kept waiting, and an agent that cannot stop it is handled.

use super::*;

fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("codeyard-host-exec-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// What an agent that was not told about exec cancellation does: it answers the cancel and the exec when the command ends.
struct OldAgent {
    host: RemoteHost,
    execs: mpsc::Receiver<u32>,
    cancels: mpsc::Receiver<u32>,
    finish: mpsc::Sender<()>,
}

fn old_agent() -> OldAgent {
    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    let (execs_tx, execs) = mpsc::channel();
    let (cancels_tx, cancels) = mpsc::channel();
    let (finish, finished) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut input = BufReader::new(req_r);
        let mut output = resp_w;
        let mut running = Vec::new();
        while let Ok(Some(Frame { id, body })) = proto::read_frame::<Request>(&mut input) {
            let answer = match body {
                Request::Hello { client_version, .. } => {
                    let info =
                        proto::HostInfo { version: client_version, os: "t".into(), arch: "t".into(), home: "/".into(), hostname: "t".into(), resumed: false };
                    Some(Response::Hello(info))
                }
                Request::Exec { .. } => {
                    execs_tx.send(id).unwrap();
                    running.push(id);
                    None
                }
                Request::Cancel { id: target } => {
                    cancels_tx.send(target).unwrap();
                    (id != 0).then_some(Response::Done)
                }
                Request::Bye => break,
                _ => Some(Response::Done),
            };
            if let Some(body) = answer
                && proto::write_frame(&mut output, &Frame { id, body }).is_err()
            {
                break;
            }
            if finished.try_recv().is_ok() {
                for id in running.drain(..) {
                    let body = Response::Exited { code: Some(0), stdout: Vec::new(), stderr: Vec::new() };
                    let _ = proto::write_frame(&mut output, &Frame { id, body });
                }
            }
        }
    });
    OldAgent { host: RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "old agent").unwrap(), execs, cancels, finish }
}

fn cancel_after(millis: u64) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let setter = flag.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(millis));
        setter.store(true, Ordering::Release);
    });
    flag
}

/// The agent is told which request to stop, the caller gets `Cancelled` without waiting for the command, and the connection
/// goes on: an agent from before exec could be cancelled keeps running the command and answers it late, which is dropped.
#[test]
fn a_cancelled_exec_tells_the_agent_and_returns_at_once() {
    let agent = old_agent();
    agent.host.set_call_timeout(std::time::Duration::from_secs(20));
    let cancel = cancel_after(150);
    let started = std::time::Instant::now();
    let result = agent.host.exec_cancellable("sleep", &["30"], None, None, &cancel);
    assert!(matches!(result, Err(HostError::Op(proto::Error::Cancelled))), "{result:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "waited {:?}", started.elapsed());
    let exec = agent.execs.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
    assert_eq!(agent.cancels.recv_timeout(std::time::Duration::from_secs(3)).unwrap(), exec, "the cancel names the exec");
    assert!(agent.host.shared.waiters.locked().is_empty(), "nobody waits for the answer any more");
    // The command ends on its own later and the agent answers it: nothing breaks.
    agent.finish.send(()).unwrap();
    assert!(agent.host.shared.ping(std::time::Duration::from_secs(5)));
    assert!(agent.host.shared.ping(std::time::Duration::from_secs(5)));
}

/// A flag that is set before the call sends nothing.
#[test]
fn an_exec_that_is_cancelled_before_it_starts_is_not_sent() {
    let agent = old_agent();
    let cancel = AtomicBool::new(true);
    assert!(matches!(agent.host.exec_cancellable("sleep", &["30"], None, None, &cancel), Err(HostError::Op(proto::Error::Cancelled))));
    assert!(agent.execs.recv_timeout(std::time::Duration::from_millis(300)).is_err());
}

/// The call's own time limit also cancels the exec, so it does not outlive the wait for its answer.
#[test]
fn an_exec_that_outlasts_the_call_limit_is_cancelled_too() {
    let agent = old_agent();
    agent.host.set_call_timeout(std::time::Duration::from_millis(150));
    let result = agent.host.exec_cancellable("sleep", &["30"], None, None, &AtomicBool::new(false));
    assert!(matches!(result, Err(HostError::Op(proto::Error::Other(ref late))) if late.contains("did not answer")), "{result:?}");
    let exec = agent.execs.recv_timeout(std::time::Duration::from_secs(3)).unwrap();
    assert_eq!(agent.cancels.recv_timeout(std::time::Duration::from_secs(3)).unwrap(), exec);
}

/// Whether a process still runs (a zombie that was not reaped yet does not count as running).
#[cfg(unix)]
fn running(pid: i32) -> bool {
    let state =
        std::process::Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    state.is_ok_and(|state| !state.is_empty() && !state.starts_with('Z'))
}

/// End to end through the local host (the in-process agent): the command and the program it started are both gone shortly
/// after the caller gave up, which the process list shows.
#[cfg(unix)]
#[test]
fn giving_up_on_a_local_exec_ends_the_command_and_its_child() {
    let pids = tmp("local").join("pids");
    let script = format!("echo $$ > '{0}'; sleep 30 & echo $! >> '{0}'; wait", pids.display());
    let host = Arc::new(local());
    let cancel = Arc::new(AtomicBool::new(false));
    let (call_host, call_cancel) = (host.clone(), cancel.clone());
    let call = std::thread::spawn(move || call_host.exec_cancellable("/bin/sh", &["-c", &script], None, None, &call_cancel));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::fs::read_to_string(&pids).map_or(0, |text| text.lines().count()) < 2 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let pids: Vec<i32> = std::fs::read_to_string(&pids).unwrap().lines().filter_map(|line| line.trim().parse().ok()).collect();
    assert_eq!(pids.len(), 2, "the command did not start: {pids:?}");
    assert!(pids.iter().all(|pid| running(*pid)), "both run before the cancel: {pids:?}");
    cancel.store(true, Ordering::Release);
    assert!(matches!(call.join().unwrap(), Err(HostError::Op(proto::Error::Cancelled))));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while pids.iter().any(|pid| running(*pid)) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let alive: Vec<_> = pids.iter().filter(|pid| running(**pid)).collect();
    assert!(alive.is_empty(), "still running after the cancel: {alive:?}");
}

/// Run by hand against a real agent from an older release (an agent that does not stop an exec on `Cancel`):
/// `CODEYARD_OLD_AGENT=<path of its codeyard-agent> cargo test -p host --lib -- --ignored an_older_agent`. The caller is released
/// without an error, the connection stays usable, and the command ends by itself later.
#[cfg(unix)]
#[test]
#[ignore = "needs CODEYARD_OLD_AGENT, the path of an agent binary from an older release"]
fn an_older_agent_runs_a_cancelled_exec_to_its_end_and_keeps_the_connection() {
    let path = std::env::var("CODEYARD_OLD_AGENT").expect("CODEYARD_OLD_AGENT names an agent binary");
    let mut command = Command::new(path);
    command.arg("--stdio");
    let host = RemoteHost::spawn(command, "older agent").unwrap();
    let marker = tmp("older").join("pid");
    let script = format!("echo $$ > '{}'; sleep 6", marker.display());
    let cancel = cancel_after(1500);
    let started = std::time::Instant::now();
    let result = host.exec_cancellable("/bin/sh", &["-c", &script], None, None, &cancel);
    assert!(matches!(result, Err(HostError::Op(proto::Error::Cancelled))), "{result:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(4), "returned after {:?}", started.elapsed());
    let pid: i32 = std::fs::read_to_string(&marker).unwrap().trim().parse().unwrap();
    assert!(running(pid), "an older agent does not stop the command at the cancel");
    assert!(host.shared.ping(std::time::Duration::from_secs(5)), "the connection is usable after the cancel");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while running(pid) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(!running(pid), "the command is reaped when it ends by itself");
    assert!(host.shared.ping(std::time::Duration::from_secs(5)), "its late answer was dropped without harm");
}
