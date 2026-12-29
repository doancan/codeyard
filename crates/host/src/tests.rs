use super::handshake::{SHELL_NOISE_LIMIT, skip_to_attach_sync};
use super::*;

#[test]
fn hard_link_names_share_save_conflicts_across_framed_agent_sessions() {
    let dir = tmp("linked-save-race");
    let target = dir.join("document.txt");
    let alias = dir.join("alias.txt");
    std::fs::write(&target, b"original").unwrap();
    std::fs::hard_link(&target, &alias).unwrap();
    let hosts = [Arc::new(piped_agent()), Arc::new(piped_agent())];
    let barrier = Arc::new(std::sync::Barrier::new(16));
    let jobs: Vec<_> = (0..16)
        .map(|index| {
            let host = hosts[index % 2].clone();
            let path = if index % 2 == 0 { &target } else { &alias }.to_string_lossy().into_owned();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let data = vec![index as u8 + 1; 1024 * 1024];
                barrier.wait();
                (host.write(&path, data.clone(), Some(proto::content_hash(b"original"))), data)
            })
        })
        .collect();
    let results: Vec<_> = jobs.into_iter().map(|job| job.join().unwrap()).collect();
    let winners: Vec<_> = results.iter().filter(|(result, _)| result.is_ok()).collect();
    assert_eq!(winners.len(), 1);
    assert_eq!(results.iter().filter(|(result, _)| matches!(result, Err(HostError::Op(proto::Error::Conflict { .. })))).count(), 15);
    assert_eq!(std::fs::read(&target).unwrap(), winners[0].1);
    assert_eq!(std::fs::read(&alias).unwrap(), winners[0].1);
}

#[test]
fn concurrent_versioned_saves_across_agent_sessions_reject_losing_writers() {
    let dir = tmp("versioned-save-race");
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    let target = dir.join("document.txt");
    std::fs::write(&target, b"original").unwrap();
    let expected = proto::content_hash(b"original");
    let hosts = [Arc::new(piped_agent()), Arc::new(piped_agent())];
    let barrier = Arc::new(std::sync::Barrier::new(16));
    let jobs: Vec<_> = (0..16)
        .map(|index| {
            let host = hosts[index % 2].clone();
            let path = if index % 2 == 0 { target.clone() } else { dir.join("nested/../document.txt") }.to_string_lossy().into_owned();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let data = vec![index as u8 + 1; 1024 * 1024];
                barrier.wait();
                (host.write(&path, data.clone(), Some(expected)), data)
            })
        })
        .collect();
    let results: Vec<_> = jobs.into_iter().map(|job| job.join().unwrap()).collect();
    let winners: Vec<_> = results.iter().filter(|(result, _)| result.is_ok()).collect();
    assert_eq!(winners.len(), 1, "the per-target guard must span sessions and canonical path aliases");
    assert_eq!(results.iter().filter(|(result, _)| matches!(result, Err(HostError::Op(proto::Error::Conflict { .. })))).count(), 15);
    assert_eq!(std::fs::read(&target).unwrap(), winners[0].1);
}

#[test]
fn write_new_round_trips_over_the_framed_agent_without_overwriting() {
    let dir = tmp("write-new");
    let path = dir.join("new.txt").to_string_lossy().into_owned();
    let host = piped_agent();
    assert_eq!(host.write_new(&path, b"original".to_vec()).unwrap(), proto::content_hash(b"original"));
    assert!(matches!(host.write_new(&path, b"replacement".to_vec()), Err(HostError::Op(proto::Error::AlreadyExists(_)))));
    assert_eq!(host.read(&path).unwrap().0, b"original");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn spawn_replies_whose_receivers_disappeared_do_not_keep_event_registrations() {
    let host = piped_agent();
    let (tx, rx) = mpsc::channel();
    let (events, _) = mpsc::channel();
    drop(rx);
    host.shared.waiters.locked().insert(900, Waiter::PtySpawn(tx, events));
    host.shared.route(Frame { id: 900, body: Response::PtySpawned { pty: 77 } });
    assert!(!host.shared.ptys.locked().contains_key(&77));

    let (tx, rx) = mpsc::channel();
    let (events, _) = mpsc::channel();
    drop(rx);
    host.shared.waiters.locked().insert(901, Waiter::ProcSpawn(tx, ProcSink::Regular(events)));
    host.shared.route(Frame { id: 901, body: Response::ProcSpawned { proc: 78 } });
    assert!(!host.shared.procs.locked().contains_key(&78));
}

#[test]
fn silent_spawn_requests_time_out_and_late_processes_are_cleaned_up() {
    for kind in 0..3 {
        let (req_r, req_w) = std::io::pipe().unwrap();
        let (resp_r, resp_w) = std::io::pipe().unwrap();
        let (release, released) = mpsc::channel();
        let (started, starting) = mpsc::channel();
        let (killed, kills) = mpsc::channel();
        let peer = std::thread::spawn(move || {
            let mut input = BufReader::new(req_r);
            let mut output = resp_w;
            while let Ok(Some(Frame { id, body })) = proto::read_frame::<Request>(&mut input) {
                let response = match body {
                    Request::Hello { .. } => agent::handle(body),
                    Request::PtySpawn { .. } | Request::PtySpawnEx { .. } | Request::ProcSpawn { .. } => {
                        started.send(()).unwrap();
                        released.recv().unwrap();
                        if kind == 2 { Response::ProcSpawned { proc: 7 } } else { Response::PtySpawned { pty: 7 } }
                    }
                    Request::PtyKill { pty } => {
                        let _ = killed.send(pty);
                        Response::Done
                    }
                    Request::ProcKill { proc } => {
                        let _ = killed.send(proc);
                        Response::Done
                    }
                    Request::Bye => break,
                    _ => Response::Done,
                };
                if proto::write_frame(&mut output, &Frame { id, body: response }).is_err() {
                    break;
                }
            }
        });
        let host = Arc::new(RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "slow spawn").unwrap());
        host.set_call_timeout(std::time::Duration::from_millis(150));
        let caller = host.clone();
        let (done, result) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let outcome = match kind {
                0 => caller.pty_spawn(80, 24, None, None).map(|_| ()),
                1 => caller.pty_spawn_ex(PtySpec { cols: 80, rows: 24, ..Default::default() }).map(|_| ()),
                _ => caller.proc_spawn("fixture", Vec::new(), None).map(|_| ()),
            };
            done.send(outcome.map_err(|e| e.to_string())).unwrap();
        });
        starting.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        let outcome = result.recv_timeout(std::time::Duration::from_secs(3));
        // Always unblock and join the caller, including when testing the old hanging code.
        release.send(()).unwrap();
        worker.join().unwrap();
        assert!(matches!(outcome, Ok(Err(ref error)) if error.contains("did not answer")), "spawn kind {kind}: {outcome:?}");
        assert_eq!(kills.recv_timeout(std::time::Duration::from_secs(3)).unwrap(), 7);
        assert!(host.shared.ptys.locked().is_empty() && host.shared.procs.locked().is_empty());
        drop(host);
        peer.join().unwrap();
    }
}

/// The heartbeat primitive: a live agent answers `Ping`, a silent one does not (and its waiter is removed again).
#[test]
fn ping_tells_a_live_agent_from_a_silent_one() {
    let live = piped_agent();
    assert_eq!(live.round_trip(), None, "nothing is known before the first probe");
    assert!(live.shared.ping(std::time::Duration::from_secs(5)));
    let measured = live.round_trip().expect("a probe that was answered measures the round trip");
    assert!(measured > std::time::Duration::ZERO && measured < std::time::Duration::from_secs(5), "{measured:?}");
    assert!(live.shared.waiters.lock().unwrap().is_empty());

    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    std::thread::spawn(move || {
        let mut r = BufReader::new(req_r);
        let mut w = resp_w;
        while let Ok(Some(Frame { id, body })) = proto::read_frame::<Request>(&mut r) {
            if let Request::Hello { client_version, .. } = body {
                let info =
                    proto::HostInfo { version: client_version, os: "t".into(), arch: "t".into(), home: "/".into(), hostname: "t".into(), resumed: false };
                let _ = proto::write_frame(&mut w, &Frame { id, body: Response::Hello(info) });
            }
        }
    });
    let silent = RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "silent").unwrap();
    // Never answered, so any wait ends the same way.
    assert!(!silent.shared.ping(std::time::Duration::from_millis(1)));
    assert_eq!(silent.round_trip(), None, "a probe nobody answered measures nothing");
    assert!(silent.shared.waiters.lock().unwrap().is_empty(), "no waiter is leaked by a missed ping");
}

/// An agent that answers the handshake and then goes silent: the call returns an error instead of hanging forever,
/// and the connection is still usable afterwards.
#[test]
fn a_silent_agent_makes_a_call_fail_instead_of_hanging() {
    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    std::thread::spawn(move || {
        let mut r = BufReader::new(req_r);
        let mut w = resp_w;
        while let Ok(Some(Frame { id, body })) = proto::read_frame::<Request>(&mut r) {
            // Answers Hello and Stat of "/ok"; swallows everything else.
            match body {
                Request::Hello { client_version, .. } => {
                    let _ = proto::write_frame(
                        &mut w,
                        &Frame {
                            id,
                            body: Response::Hello(proto::HostInfo {
                                version: client_version,
                                os: "test".into(),
                                arch: "test".into(),
                                home: "/".into(),
                                hostname: "t".into(),
                                resumed: false,
                            }),
                        },
                    );
                }
                Request::Stat { path } if path == "/ok" => {
                    let meta = proto::Meta { kind: proto::Kind::File, size: 1, mtime_ms: 0, readonly: false, file_id: 0, created_ms: 0 };
                    let _ = proto::write_frame(&mut w, &Frame { id, body: Response::Stat(meta) });
                }
                _ => {}
            }
        }
    });
    let host = RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "silent").unwrap();
    host.set_call_timeout(std::time::Duration::from_millis(150));
    let err = host.call(Request::ReadDir { path: "/hang".into() }).unwrap_err();
    assert!(err.to_string().contains("did not answer"), "{err}");
    assert!(host.shared.waiters.lock().unwrap().is_empty(), "the abandoned waiter was removed");
    // The short limit was only for the call that never gets an answer: a busy machine must not fail the one that does.
    host.set_call_timeout(std::time::Duration::from_secs(10));
    assert!(matches!(host.call(Request::Stat { path: "/ok".into() }), Ok(Response::Stat(_))), "the connection still works");
}

/// Closing a host tells the agent (`Bye`): its session ends at once.
// Unix only: it opens a pty running `/bin/sh`. The ConPTY side has its own tests below.
#[cfg(unix)]
#[test]
fn dropping_a_host_ends_the_agent_session_immediately() {
    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    let (ended, session_ended) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = agent::serve(req_r, resp_w);
        let _ = ended.send(());
    });
    let host = RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "bye").unwrap();
    let pty = host.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap();
    drop(pty);
    drop(host);
    session_ended.recv_timeout(std::time::Duration::from_secs(5)).expect("the agent session did not end after the host was dropped");
}

/// Two pipes and a thread instead of a real process: end-to-end protocol test.
pub(crate) fn piped_agent() -> RemoteHost {
    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    std::thread::spawn(move || agent::serve(req_r, resp_w));
    RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "test").unwrap()
}

fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("codeyard-host-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
#[cfg(any(unix, windows))]
fn lstat_reports_links_even_when_their_targets_disappear() {
    let root = tmp("lstat-links");
    let target = root.join("target");
    let link = root.join("link");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(root.join("file.txt"), "hello").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    {
        let output = Command::new("cmd.exe").args(["/D", "/C", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }
    let hosts = [local(), piped_agent()];
    for host in &hosts {
        assert_eq!(host.stat(&link.to_string_lossy()).unwrap().kind, proto::Kind::Dir);
        assert_eq!(host.lstat(&link.to_string_lossy()).unwrap().kind, proto::Kind::Symlink);
        let file = host.lstat(&root.join("file.txt").to_string_lossy()).unwrap();
        assert_eq!((file.kind, file.size), (proto::Kind::File, 5));
    }
    std::fs::remove_dir(target).unwrap();
    for host in &hosts {
        assert!(matches!(host.stat(&link.to_string_lossy()), Err(HostError::Op(proto::Error::NotFound(_)))));
        assert_eq!(host.lstat(&link.to_string_lossy()).unwrap().kind, proto::Kind::Symlink);
        assert!(matches!(host.lstat(&root.join("missing").to_string_lossy()), Err(HostError::Op(proto::Error::NotFound(_)))));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn remote_and_local_behave_the_same() {
    let dir = tmp("same");
    let path = dir.join("a.rs").to_string_lossy().into_owned();

    let remote = piped_agent();
    let local = local();
    assert_eq!(remote.info().version, proto::VERSION);
    assert!(!local.is_remote());

    let h1 = remote.write(&path, b"fn main() {}\n".to_vec(), None).unwrap();
    let (data, h2) = local.read(&path).unwrap();
    assert_eq!((data.as_slice(), h1), (&b"fn main() {}\n"[..], h2));

    // Modify locally, then try writing remotely with the old hash: conflict.
    local.write(&path, b"// degisti\n".to_vec(), Some(h2)).unwrap();
    let err = remote.write(&path, b"x".to_vec(), Some(h1)).unwrap_err();
    assert!(matches!(err, HostError::Op(proto::Error::Conflict { .. })), "{err}");

    let names: Vec<_> = remote.read_dir(&dir.to_string_lossy()).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(names, ["a.rs"]);
}

#[test]
fn concurrent_calls_are_matched_by_id() {
    let dir = tmp("concurrent");
    for i in 0..20 {
        std::fs::write(dir.join(format!("{i}.txt")), i.to_string()).unwrap();
    }
    let host = Arc::new(piped_agent());
    let handles: Vec<_> = (0..20)
        .map(|i| {
            let host = host.clone();
            let p = dir.join(format!("{i}.txt")).to_string_lossy().into_owned();
            std::thread::spawn(move || host.read(&p).unwrap().0)
        })
        .collect();
    for (i, h) in handles.into_iter().enumerate() {
        assert_eq!(h.join().unwrap(), i.to_string().into_bytes(), "replies must not get mixed up");
    }
}

#[test]
fn search_streams_while_other_calls_proceed() {
    let dir = tmp("search");
    std::fs::write(dir.join("a.txt"), "iğne\n").unwrap();
    std::fs::write(dir.join("b.txt"), "saman İĞNE\n").unwrap();
    let host = local();
    let stream = host
        .search(SearchQuery {
            root: dir.to_string_lossy().into_owned(),
            pattern: "iğne".into(),
            regex: false,
            case_sensitive: false,
            whole_word: false,
            include: vec![],
            exclude: vec![],
            max_results: 100,
        })
        .unwrap();
    // Another call runs while a search is in progress.
    assert!(host.stat(&dir.to_string_lossy()).is_ok());
    let mut files = Vec::new();
    for r in stream.rx.iter() {
        match r {
            Response::SearchChunk(fm) => files.extend(fm.into_iter().map(|f| f.path)),
            Response::SearchDone { matches, .. } => {
                assert_eq!(matches, 2);
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    files.sort();
    assert_eq!(files, ["a.txt", "b.txt"]);
}

#[test]
fn hash_tree_streams_records_then_done_and_hashes_on_request() {
    let dir = tmp("hashtree");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/a.txt"), "iğne").unwrap();
    let root = dir.to_string_lossy().into_owned();
    let host = local();
    let collect = |only: Option<Vec<String>>| {
        let stream = host.hash_tree(&root, vec![], true, 100, only).unwrap();
        let mut records = Vec::new();
        loop {
            match stream.next().expect("the stream must end with Done") {
                HashEvent::Records(r) => records.extend(r),
                HashEvent::Done { entries, .. } => return (records, entries),
                HashEvent::Failed(e) => panic!("{e}"),
            }
        }
    };
    let (listing, entries) = collect(None);
    assert_eq!((listing.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(), entries), (vec!["sub", "sub/a.txt"], 2));
    assert!(listing.iter().all(|r| r.hash.is_none()));
    let (hashed, _) = collect(Some(vec!["sub/a.txt".into()]));
    assert_eq!(hashed[0].hash, Some(proto::content_hash("iğne".as_bytes())));
    let stream = host.hash_tree("/definitely/not/here", vec![], true, 10, None).unwrap();
    assert!(matches!(stream.next(), Some(HashEvent::Failed(proto::Error::NotFound(_)))));
}

#[cfg(unix)]
#[test]
fn pty_roundtrip_through_host() {
    let host = local();
    let pty = host.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap();
    host.pty_input(pty.id, b"printf 'merhaba\\n'; exit 0\n".to_vec());
    let mut out = Vec::new();
    loop {
        match pty.events.recv_timeout(std::time::Duration::from_secs(10)).expect("output expected") {
            PtyEvent::Output(d) => out.extend(d),
            PtyEvent::Exit(code) => {
                assert_eq!(code, Some(0));
                break;
            }
        }
    }
    assert!(String::from_utf8_lossy(&out).contains("merhaba"));
}

#[test]
fn watch_reports_external_changes() {
    let dir = tmp("watch");
    let f = dir.join("a.txt");
    std::fs::write(&f, "1").unwrap();
    let host = local();
    let events = host.fs_events();
    let key = f.to_string_lossy().into_owned();
    host.watch(vec![key.clone()]);
    // The agent handles requests in order: once this answers, the watch (and its baseline) is in place.
    host.stat(&key).unwrap();
    std::fs::write(&f, "dışarıdan").unwrap();
    let batch = events.recv_timeout(std::time::Duration::from_secs(5)).expect("change event");
    assert_eq!(batch, vec![(key, ChangeKind::Modified)]);
}

/// Server-side writer: writes fail once the switch is off (network drop).
#[cfg(unix)]
struct Killable {
    inner: std::io::PipeWriter,
    dead: Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(unix)]
impl Write for Killable {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if self.dead.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.inner.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(unix)]
#[test]
fn reconnects_and_terminal_continues() {
    crate::use_skipping_clock(); // the reconnect backoff is not waited through
    let registry = Arc::new(agent::daemon::Registry::default());
    let switch: Arc<Mutex<Arc<std::sync::atomic::AtomicBool>>> = Arc::default();
    let attempts = Arc::new(AtomicU32::new(0));
    // Held while the network is down: without it the reconnect can win the race against the call that must fail.
    let network = Arc::new(Mutex::new(()));
    let (reg, sw, att, net) = (registry.clone(), switch.clone(), attempts.clone(), network.clone());
    let connector: Connector = Arc::new(move || {
        att.fetch_add(1, Ordering::Relaxed);
        drop(net.lock().unwrap());
        let (req_r, req_w) = std::io::pipe().unwrap();
        let (resp_r, resp_w) = std::io::pipe().unwrap();
        let dead = Arc::new(std::sync::atomic::AtomicBool::new(false));
        *sw.lock().unwrap() = dead.clone();
        let reg = reg.clone();
        std::thread::spawn(move || reg.serve_connection(req_r, Killable { inner: resp_w, dead }));
        Ok(Transport::pipes(Box::new(resp_r), Box::new(req_w)))
    });
    let host = RemoteHost::connect(connector, "pencere-1".into(), "ssh://fixture").unwrap();
    let status = host.status_events();
    let pty = host.pty_spawn(80, 24, None, Some("/bin/sh".into())).unwrap();
    // Piped process like a language server: can't survive a drop, gets terminated.
    let lsp = host.proc_spawn("cat", Vec::new(), None).unwrap();

    // Network drops; then a command that produces output (the write error triggers the drop).
    let down = network.lock().unwrap();
    switch.lock().unwrap().store(true, Ordering::Relaxed);
    host.pty_input(pty.id, b"echo koptuktan-sonra\n".to_vec());

    let wait = std::time::Duration::from_secs(15);
    assert!(matches!(status.recv_timeout(wait).unwrap(), ConnStatus::Reconnecting { .. }));
    assert!(matches!(host.stat("/"), Err(HostError::Disconnected(_))), "call must not hang while disconnected");
    drop(down);
    assert_eq!(status.recv_timeout(wait).unwrap(), ConnStatus::Connected { resumed: true });
    assert!(attempts.load(Ordering::Relaxed) >= 2);

    // Same terminal channel: output produced while disconnected and the new command arrive.
    host.pty_input(pty.id, b"echo yeniden-bagli\n".to_vec());
    let mut out = String::new();
    let deadline = std::time::Instant::now() + wait;
    while !(out.contains("koptuktan-sonra") && out.contains("yeniden-bagli")) {
        assert!(std::time::Instant::now() < deadline, "terminal output: {out}");
        if let Ok(PtyEvent::Output(d)) = pty.events.recv_timeout(std::time::Duration::from_millis(200)) {
            out.push_str(&String::from_utf8_lossy(&d));
        }
    }
    assert!(host.stat("/").is_ok(), "connection works again");

    // The piped process was reported as exited (the client restarts it); the new one runs.
    let mut exited = false;
    while let Ok(ev) = lsp.events.recv_timeout(std::time::Duration::from_millis(500)) {
        if ev == PtyEvent::Exit(None) {
            exited = true;
        }
    }
    assert!(exited, "dropped process must get Exit(None)");
    let again = host.proc_spawn("cat", Vec::new(), None).unwrap();
    host.proc_input(again.id, b"tekrar\n".to_vec());
    assert_eq!(again.events.recv_timeout(wait).unwrap(), PtyEvent::Output(b"tekrar\n".to_vec()));
}

#[test]
fn automatic_ssh_reconnect_refuses_changed_hostname_or_home() {
    crate::use_skipping_clock();
    for (label, hostname, home, rejected) in [
        ("ssh://fixture", "replacement", "/accounts/example", true),
        ("ssh://fixture", "original", "/accounts/other", true),
        ("docker://fixture", "replacement", "/accounts/other", false),
    ] {
        let (drop_first, first_closed) = mpsc::channel();
        let first_closed = Mutex::new(Some(first_closed));
        let connector: Connector = Arc::new(move || {
            let first = first_closed.lock().unwrap().take();
            let (req_r, req_w) = std::io::pipe().unwrap();
            let (resp_r, mut resp_w) = std::io::pipe().unwrap();
            std::thread::spawn(move || {
                let mut req = BufReader::new(req_r);
                let hello: Frame<Request> = proto::read_frame(&mut req).unwrap().unwrap();
                assert!(matches!(hello.body, Request::Hello { .. }));
                let info = HostInfo {
                    version: proto::VERSION,
                    os: "linux".into(),
                    arch: "test".into(),
                    home: if first.is_some() { "/accounts/example" } else { home }.into(),
                    hostname: if first.is_some() { "original" } else { hostname }.into(),
                    resumed: false,
                };
                proto::write_frame(&mut resp_w, &Frame { id: hello.id, body: Response::Hello(info) }).unwrap();
                if let Some(first) = first {
                    first.recv().unwrap();
                } else {
                    while let Ok(Some(Frame { id, body })) = proto::read_frame::<Request>(&mut req) {
                        if proto::write_frame(&mut resp_w, &Frame { id, body: agent::handle(body) }).is_err() {
                            break;
                        }
                    }
                }
            });
            Ok(Transport::pipes(Box::new(resp_r), Box::new(req_w)))
        });
        let host = RemoteHost::connect(connector, "workspace".into(), label).unwrap();
        let status = host.status_events();
        drop_first.send(()).unwrap();
        let wait = std::time::Duration::from_secs(10);
        assert!(matches!(status.recv_timeout(wait).unwrap(), ConnStatus::Reconnecting { .. }));
        let result = status.recv_timeout(wait).unwrap();
        if rejected {
            assert!(matches!(result, ConnStatus::Lost(ref why) if why.contains("host or account changed")), "{result:?}");
            assert!(host.stat("/").unwrap_err().to_string().contains("host or account changed"));
        } else {
            assert_eq!(result, ConnStatus::Connected { resumed: false });
            assert!(host.stat("/").is_ok());
        }
    }
}

#[test]
fn dead_agent_reports_disconnected() {
    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    let t = std::thread::spawn(move || {
        // Only answer the handshake, then die.
        let mut r = BufReader::new(req_r);
        let mut w = resp_w;
        let f: Frame<Request> = proto::read_frame(&mut r).unwrap().unwrap();
        proto::write_frame(&mut w, &Frame { id: f.id, body: agent::handle(f.body) }).unwrap();
    });
    let host = RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "test").unwrap();
    t.join().unwrap();
    let err = host.read_dir("/").unwrap_err();
    assert!(matches!(err, HostError::Disconnected(_)), "{err}");
    // Later calls must fail the same way right away, not hang.
    assert!(matches!(host.stat("/"), Err(HostError::Disconnected(_))));
}

#[test]
#[cfg(unix)]
fn exec_and_piped_process() {
    let h = piped_agent();
    let dir = tmp("exec");
    // stdin + cwd; the program name is looked up with the login shell.
    let out = h.exec("cat", &[], Some(&dir.to_string_lossy()), Some("merhaba\n".into())).unwrap();
    assert!(out.ok());
    assert_eq!(out.stdout_str(), "merhaba\n");
    let out = h.exec("pwd", &[], Some(&dir.to_string_lossy()), None).unwrap();
    assert!(out.stdout_str().trim().ends_with(dir.file_name().unwrap().to_str().unwrap()));
    let out = h.exec("codeyard-boyle-bir-program-yok", &[], None, None).unwrap();
    assert_eq!(out.code, Some(127), "shell could not find it: {}", out.stderr_str());
    let out = h.exec("/yok/program", &[], None, None);
    assert!(matches!(out, Err(HostError::Op(proto::Error::NotFound(_)))));

    // Long-running process: write, read, close.
    let p = h.proc_spawn("cat", Vec::new(), None).unwrap();
    h.proc_input(p.id, b"ping\n".to_vec());
    match p.events.recv_timeout(std::time::Duration::from_secs(5)).unwrap() {
        ProcEvent::Output(d) => assert_eq!(d, b"ping\n"),
        other => panic!("{other:?}"),
    }
    h.proc_kill(p.id);
    loop {
        match p.events.recv_timeout(std::time::Duration::from_secs(5)).unwrap() {
            ProcEvent::Exit(_) => break,
            ProcEvent::Output(_) => {}
        }
    }
}

/// Fault injection, slow consumer of a process (this is what a language server or debug adapter is): nothing may be
/// dropped and nothing may be reordered, and the connection reader must keep serving every other call, because it is
/// shared by all calls, terminals, searches and the heartbeat. Blocking it to bound the queue would stall all of those.
#[test]
#[cfg(unix)]
fn a_stalled_process_consumer_loses_nothing_and_does_not_block_other_calls() {
    const TOTAL: usize = 4 * 1024 * 1024;
    let h = piped_agent();
    let p = h.proc_spawn("cat", Vec::new(), None).unwrap();
    let pattern = |i: usize| (i % 251) as u8;
    let mut sent = 0;
    while sent < TOTAL {
        let n = (64 * 1024).min(TOTAL - sent);
        h.proc_input(p.id, (sent..sent + n).map(pattern).collect());
        sent += n;
    }
    // Nothing reads the echo while it piles up; other calls must be served meanwhile (a blocked reader would hit the limit).
    h.set_call_timeout(std::time::Duration::from_secs(10));
    for _ in 0..20 {
        assert!(h.stat("/").is_ok(), "a stat failed behind a stalled process consumer");
    }
    h.set_call_timeout(std::time::Duration::ZERO);
    // The slow consumer finally reads: every byte, in order.
    let mut got = 0usize;
    while got < TOTAL {
        match p.events.recv_timeout(std::time::Duration::from_secs(20)).expect("output keeps coming") {
            ProcEvent::Output(d) => {
                assert!(d.iter().enumerate().all(|(i, b)| *b == pattern(got + i)), "bytes reordered or damaged at {got}");
                got += d.len();
            }
            ProcEvent::Exit(c) => panic!("cat exited early: {c:?}"),
        }
    }
    assert_eq!(got, TOTAL);
    h.proc_kill(p.id);
}

#[cfg(windows)]
#[test]
fn windows_local_exec_and_piped_process() {
    let h = piped_agent();
    let dir = tmp("exec-şablon boşluk");
    let out = h.exec("git", &["--version"], Some(&dir.to_string_lossy()), None).unwrap();
    assert!(out.ok(), "{}", out.stderr_str());
    assert!(out.stdout_str().starts_with("git version"));
    assert!(matches!(h.exec("codeyard-no-such-program", &[], None, None), Err(HostError::Op(proto::Error::NotFound(_)))));
    let p = h.proc_spawn("cmd.exe", vec!["/d".into(), "/q".into(), "/c".into(), "more".into()], Some(dir.to_string_lossy().into_owned())).unwrap();
    h.proc_input(p.id, b"pipe-marker\r\n".to_vec());
    let mut output = Vec::new();
    while !String::from_utf8_lossy(&output).contains("pipe-marker") {
        match p.events.recv_timeout(std::time::Duration::from_secs(5)).expect("piped output") {
            ProcEvent::Output(data) => output.extend(data),
            other => panic!("{other:?}"),
        }
    }
    h.proc_kill(p.id);
    while !matches!(p.events.recv_timeout(std::time::Duration::from_secs(5)).expect("process exit"), ProcEvent::Exit(_)) {}
}

#[cfg(windows)]
#[test]
fn windows_conpty_roundtrip_resize_and_exit() {
    let h = piped_agent();
    let dir = tmp("terminal-şablon boşluk");
    let p = h.pty_spawn(80, 24, Some(dir.to_string_lossy().into_owned()), Some("cmd.exe".into())).unwrap();
    h.pty_resize(p.id, 120, 35);
    let mut output = Vec::new();
    let mut sent = false;
    loop {
        match p
            .events
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap_or_else(|e| panic!("ConPTY output/exit: {e}: {}", String::from_utf8_lossy(&output)))
        {
            PtyEvent::Output(data) => {
                output.extend(data);
                // ConPTY asks the terminal emulator for its initial cursor position.
                if !sent && output.windows(4).any(|s| s == b"\x1b[6n") {
                    h.pty_input(p.id, b"\x1b[1;1R".to_vec());
                    h.pty_input(p.id, "chcp 65001 >nul\r\necho __CY_%TERM_PROGRAM%__\r\necho Türkçe: ıİşğüöç\r\necho %CD%\r\nexit 7\r\n".as_bytes().to_vec());
                    sent = true;
                }
            }
            PtyEvent::Exit(code) => {
                assert_eq!(code, Some(7), "{}", String::from_utf8_lossy(&output));
                break;
            }
        }
    }
    let text = String::from_utf8_lossy(&output);
    assert!(text.contains("__CY_codeyard__"), "{text}");
    assert!(text.contains("Türkçe: ıİşğüöç"), "{text}");
    assert!(text.contains(&*dir.to_string_lossy()), "{text}");
}

#[test]
fn fs_changes_of_a_stalled_consumer_merge_per_path() {
    use ChangeKind::*;
    let mut pending: FsChanges = Vec::new();
    merge_fs_changes(&mut pending, vec![("a".into(), Created), ("b".into(), Modified), ("c".into(), Removed)]);
    merge_fs_changes(&mut pending, vec![("a".into(), Modified), ("b".into(), Removed), ("c".into(), Created), ("d".into(), Created)]);
    assert_eq!(pending, vec![("a".into(), Created), ("b".into(), Removed), ("c".into(), Modified), ("d".into(), Created)]);

    // Fault injection: the consumer never reads while the agent keeps reporting its 2048 watched paths every second
    // for hours. The backlog is the watched set, not the number of reports.
    let mut stalled: FsChanges = Vec::new();
    for round in 0..20_000u32 {
        let kind = if round % 2 == 0 { Modified } else { Removed };
        merge_fs_changes(&mut stalled, (0..64).map(|i| (format!("/w/{i}"), kind)).collect());
    }
    assert_eq!(stalled.len(), 64);
    assert!(stalled.iter().all(|(_, k)| *k == Removed), "the last report wins");
}

/// A writer that blocks in `write` until the gate opens, then forwards to `inner`; `fail` makes later writes error.
struct Gated {
    inner: Box<dyn Write + Send>,
    gate: Arc<(Mutex<bool>, std::sync::Condvar)>,
    fail: Arc<std::sync::atomic::AtomicBool>,
    /// Told each time a write has to wait for the gate.
    stuck: mpsc::Sender<()>,
}

impl Write for Gated {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let (open, cv) = &*self.gate;
        let mut open = open.locked();
        while !*open {
            let _ = self.stuck.send(());
            open = cv.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        drop(open);
        if self.fail.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.inner.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

type Gate = Arc<(Mutex<bool>, std::sync::Condvar)>;

fn open_gate(gate: &Gate) {
    *gate.0.locked() = true;
    gate.1.notify_all();
}

/// A host over a real agent whose request pipe goes through a gate (open for the handshake, closed afterwards).
fn gated_agent() -> (RemoteHost, Gate, Arc<std::sync::atomic::AtomicBool>, mpsc::Receiver<()>) {
    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    std::thread::spawn(move || agent::serve(req_r, resp_w));
    let gate: Gate = Arc::new((Mutex::new(true), std::sync::Condvar::new()));
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (stuck, writer_stuck) = mpsc::channel();
    let w = Gated { inner: Box::new(req_w), gate: gate.clone(), fail: fail.clone(), stuck };
    let host = RemoteHost::from_streams(Box::new(resp_r), Box::new(w), "gated").unwrap();
    *gate.0.locked() = false;
    (host, gate, fail, writer_stuck)
}

/// The UI thread only queues: with a 2 MB write stuck in the pipe, notifications return at once, and everything goes out
/// in order once the peer reads again.
#[test]
fn notify_does_not_wait_for_a_stuck_write() {
    let dir = tmp("notify-stuck");
    let path = dir.join("big.bin").to_string_lossy().into_owned();
    let (host, gate, _, writer_stuck) = gated_agent();
    let host = Arc::new(host);
    let big = {
        let host = host.clone();
        std::thread::spawn(move || host.write(&path, vec![7u8; 2 * 1024 * 1024], None))
    };
    writer_stuck.recv_timeout(std::time::Duration::from_secs(10)).expect("the big write reaches the pipe");

    // The gate stays closed until the end, so a call that waited for the write could never return: finishing is the proof.
    let queued = {
        let host = host.clone();
        let (done, finished) = mpsc::channel();
        std::thread::spawn(move || {
            host.pty_resize(1, 80, 24);
            host.proc_input(1, b"didChange".to_vec());
            host.cancel(99);
            // The heartbeat probe must not wait on the stuck write either.
            let answered = host.shared.ping(std::time::Duration::from_millis(1));
            let _ = done.send(answered);
        });
        finished
    };
    assert_eq!(queued.recv_timeout(std::time::Duration::from_secs(10)), Ok(false), "notifications waited for the stuck write");

    open_gate(&gate);
    assert!(big.join().unwrap().is_ok());
    assert!(host.stat(&dir.to_string_lossy()).is_ok(), "the connection works after the stall");
}

/// Frames reach the peer in the order they were queued, notifications and requests alike.
#[test]
fn queued_frames_keep_their_order() {
    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    let (seen_tx, seen_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut r = BufReader::new(req_r);
        let mut w = resp_w;
        while let Ok(Some(Frame { id, body })) = proto::read_frame::<Request>(&mut r) {
            match body {
                Request::Hello { client_version, .. } => {
                    let info =
                        proto::HostInfo { version: client_version, os: "t".into(), arch: "t".into(), home: "/".into(), hostname: "t".into(), resumed: false };
                    let _ = proto::write_frame(&mut w, &Frame { id, body: Response::Hello(info) });
                }
                Request::PtyInput { data, .. } => {
                    let _ = seen_tx.send(data);
                }
                Request::Stat { .. } => {
                    let _ = seen_tx.send(b"stat".to_vec());
                    let meta = proto::Meta { kind: proto::Kind::File, size: 0, mtime_ms: 0, readonly: false, file_id: 0, created_ms: 0 };
                    let _ = proto::write_frame(&mut w, &Frame { id, body: Response::Stat(meta) });
                }
                _ => {}
            }
        }
    });
    let host = RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "order").unwrap();
    for i in 0..200u32 {
        host.pty_input(1, i.to_le_bytes().to_vec());
    }
    host.stat("/x").unwrap();
    for i in 200..210u32 {
        host.pty_input(1, i.to_le_bytes().to_vec());
    }
    let wait = std::time::Duration::from_secs(5);
    for i in 0..200u32 {
        assert_eq!(seen_rx.recv_timeout(wait).unwrap(), i.to_le_bytes().to_vec());
    }
    assert_eq!(seen_rx.recv_timeout(wait).unwrap(), b"stat".to_vec());
    for i in 200..210u32 {
        assert_eq!(seen_rx.recv_timeout(wait).unwrap(), i.to_le_bytes().to_vec());
    }
}

/// A write error reaches the caller that waited for it as `Disconnected`, and later calls fail the same way.
#[test]
fn a_write_error_surfaces_as_disconnected() {
    let (host, gate, fail, _) = gated_agent();
    fail.store(true, Ordering::Relaxed);
    open_gate(&gate);
    let err = host.stat("/").unwrap_err();
    assert!(matches!(err, HostError::Disconnected(_)), "{err}");
    assert!(matches!(host.stat("/"), Err(HostError::Disconnected(_))));
    host.pty_input(1, b"x".to_vec()); // does not panic or block
}

/// Input is never dropped quietly: when the peer has not read for far longer than the queue holds, the connection is
/// given up on and callers see `Disconnected`.
#[test]
fn a_peer_that_never_reads_fails_the_host_instead_of_dropping_input() {
    let (host, gate, fail, _) = gated_agent();
    for _ in 0..40 {
        host.proc_input(1, vec![0u8; 2 * 1024 * 1024]);
    }
    assert!(host.shared.broken().is_some());
    assert!(matches!(host.stat("/"), Err(HostError::Disconnected(_))));
    // Let the stuck writer thread go (and fail) instead of leaving it parked.
    fail.store(true, Ordering::Relaxed);
    open_gate(&gate);
}

/// Dropping the host ends the writer thread: the stream it owns is dropped with it.
#[test]
fn the_writer_thread_ends_with_the_host() {
    struct Sink(mpsc::Sender<()>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Drop for Sink {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let (released, stream_dropped) = mpsc::channel();
    let w = outbox::Writer::start(BufWriter::new(Box::new(Sink(released))), Arc::default()).unwrap();
    w.send(vec![1, 2, 3]).unwrap();
    assert!(stream_dropped.try_recv().is_err());
    drop(w);
    stream_dropped.recv_timeout(std::time::Duration::from_secs(5)).expect("writer thread still alive");
}

/// One direction of a link the test holds in its hands: while it is closed a write waits, and each piece let through is at most 16 KB.
#[cfg(unix)]
#[derive(Default)]
struct Valve {
    state: Mutex<ValveState>,
    changed: std::sync::Condvar,
}

#[cfg(unix)]
#[derive(Default)]
struct ValveState {
    closed: bool,
    /// Writes that may pass although it is closed.
    pieces: usize,
    waiting: bool,
}

#[cfg(unix)]
impl Valve {
    fn set(&self, change: impl FnOnce(&mut ValveState)) {
        change(&mut self.state.locked());
        self.changed.notify_all();
    }

    fn wait_until_a_write_waits(&self) {
        let limit = std::time::Duration::from_secs(20);
        let (state, _) = self.changed.wait_timeout_while(self.state.locked(), limit, |s| !s.waiting).unwrap();
        assert!(state.waiting, "the big frame is on its way");
    }
}

#[cfg(unix)]
struct Valved<W> {
    inner: W,
    valve: Arc<Valve>,
}

#[cfg(unix)]
impl<W: Write> Write for Valved<W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let mut state = self.valve.state.locked();
        while state.closed && state.pieces == 0 {
            state.waiting = true;
            self.valve.changed.notify_all();
            state = self.valve.changed.wait(state).unwrap();
        }
        state.waiting = false;
        state.pieces = state.pieces.saturating_sub(1);
        drop(state);
        self.inner.write(&b[..b.len().min(16 * 1024)])
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Lets everything through when the test is over, also when it failed: a thread in the middle of a transfer can end then.
#[cfg(unix)]
struct OpenAtEnd<'a>(&'a Valve);

#[cfg(unix)]
impl Drop for OpenAtEnd<'_> {
    fn drop(&mut self) {
        self.0.set(|valve| valve.closed = false);
    }
}

#[cfg(unix)]
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done() {
        assert!(std::time::Instant::now() < deadline, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// A connection to an agent of its own over valves (to the agent, to the client). Its `child` stands for ssh: the heartbeat
/// ends it when it drops the connection.
#[cfg(unix)]
fn valved_host(name: &str) -> (RemoteHost, Arc<Valve>, Arc<Valve>) {
    let (to_agent, to_client) = (Arc::new(Valve::default()), Arc::new(Valve::default()));
    let valves = (to_agent.clone(), to_client.clone());
    let connector: Connector = Arc::new(move || {
        let (req_r, req_w) = std::io::pipe().unwrap();
        let (resp_r, resp_w) = std::io::pipe().unwrap();
        let (to_agent, to_client) = valves.clone();
        std::thread::spawn(move || agent::serve(req_r, Valved { inner: resp_w, valve: to_client }));
        let ssh = Command::new("sleep").arg("60").spawn().unwrap();
        Ok(Transport { child: Some(ssh), ..Transport::pipes(Box::new(resp_r), Box::new(Valved { inner: req_w, valve: to_agent })) })
    });
    let host = RemoteHost::connect(connector, name.into(), "ssh://valve").unwrap();
    // The heartbeat's own first probe is through; its next one is 15 seconds away.
    eventually("the first round trip", || host.shared.round_trip_micros.load(Ordering::Relaxed) > 0);
    (host, to_agent, to_client)
}

/// Runs the heartbeat while a big frame waits at `valve`: during each of several probes one piece of the frame gets through,
/// and only then the probe's time is up. `moved` counts the bytes in the direction of `valve`. The test ends a probe by taking
/// its waiter away, so no clock decides.
#[cfg(unix)]
fn heartbeat_behind_a_big_frame(shared: &Arc<Shared>, valve: &Valve, moved: &AtomicU64) {
    valve.wait_until_a_write_waits();
    let transfer: Vec<u32> = shared.waiters.locked().keys().copied().collect();
    let connection = Arc::downgrade(shared);
    let never = std::time::Duration::from_secs(600);
    std::thread::spawn(move || heartbeat(&connection, std::time::Duration::from_millis(1), never));
    let next_probe = || {
        let mut probe = None;
        eventually("a probe", || {
            probe = shared.waiters.locked().keys().copied().find(|id| !transfer.contains(id));
            probe.is_some()
        });
        probe.unwrap()
    };
    for _ in 0..3 {
        let probe = next_probe();
        let before = moved.load(Ordering::Relaxed);
        valve.set(|valve| valve.pieces = 1);
        eventually("one piece of the frame gets through", || moved.load(Ordering::Relaxed) > before);
        shared.waiters.locked().remove(&probe);
    }
    // The next probe shows that the heartbeat has judged the ones before it.
    next_probe();
    assert!(shared.child.locked().is_some(), "a busy connection is not dropped");
}

/// A big transfer on a slow link keeps the heartbeat's reply waiting behind it, in both directions: the link is busy,
/// not dead, so the unanswered probe is not a miss.
#[cfg(unix)]
#[test]
fn the_heartbeat_keeps_a_connection_that_is_busy_with_a_big_transfer() {
    let dir = tmp("heartbeat-busy");
    let file = dir.join("big.bin").to_string_lossy().into_owned();
    let data: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    std::fs::write(&file, &data).unwrap();

    let (host, _, to_client) = valved_host("heartbeat-download");
    to_client.set(|valve| valve.closed = true);
    std::thread::scope(|scope| {
        let _open = OpenAtEnd(&to_client);
        let download = scope.spawn(|| host.read(&file).unwrap().0);
        heartbeat_behind_a_big_frame(&host.shared, &to_client, &host.shared.received);
        to_client.set(|valve| valve.closed = false);
        assert!(download.join().unwrap() == data, "the download arrives whole");
    });

    let (host, to_agent, _) = valved_host("heartbeat-upload");
    to_agent.set(|valve| valve.closed = true);
    std::thread::scope(|scope| {
        let _open = OpenAtEnd(&to_agent);
        let upload = scope.spawn(|| host.write(&file, data.iter().rev().copied().collect(), None).unwrap());
        heartbeat_behind_a_big_frame(&host.shared, &to_agent, &host.shared.sent);
        to_agent.set(|valve| valve.closed = false);
        upload.join().unwrap();
    });
    assert!(std::fs::read(&file).unwrap().iter().eq(data.iter().rev()), "the upload arrives whole");
}

/// An agent that stops answering (no byte comes back) is still dropped by the heartbeat, also while the user keeps typing:
/// what this side writes into the connection says nothing about whether the agent is alive.
#[cfg(unix)]
#[test]
fn the_heartbeat_drops_a_connection_that_stays_silent() {
    let (stop, stopped) = mpsc::channel::<()>();
    let stopped = Arc::new(Mutex::new(stopped));
    let connector: Connector = Arc::new(move || {
        let (req_r, req_w) = std::io::pipe().unwrap();
        let (resp_r, mut resp_w) = std::io::pipe().unwrap();
        let stopped = stopped.clone();
        std::thread::spawn(move || {
            let mut req = BufReader::new(req_r);
            let hello: Frame<Request> = proto::read_frame(&mut req).unwrap().unwrap();
            let info =
                HostInfo { version: proto::VERSION, os: "test".into(), arch: "test".into(), home: "/".into(), hostname: "frozen".into(), resumed: false };
            proto::write_frame(&mut resp_w, &Frame { id: hello.id, body: Response::Hello(info) }).unwrap();
            // Frozen: answers nothing more. What arrives is taken in (as ssh's buffers would) but never acted on.
            std::thread::spawn(move || while let Ok(Some(_)) = proto::read_frame::<Request>(&mut req) {});
            let _ = stopped.lock().unwrap().recv();
            drop(resp_w);
        });
        let ssh = Command::new("sleep").arg("60").spawn().unwrap();
        Ok(Transport { child: Some(ssh), ..Transport::pipes(Box::new(resp_r), Box::new(req_w)) })
    });
    // SAFETY: read once by the heartbeat thread `connect` starts; a test that opens a host meanwhile only probes more often.
    unsafe { std::env::set_var("CODEYARD_HEARTBEAT_MILLIS", "300") };
    let host = RemoteHost::connect(connector, "heartbeat-silent".into(), "ssh://frozen").unwrap();
    // SAFETY: as above.
    unsafe { std::env::remove_var("CODEYARD_HEARTBEAT_MILLIS") };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while host.shared.child.locked().is_some() {
        assert!(std::time::Instant::now() < deadline, "a silent agent must be dropped");
        host.pty_input(1, b"typing".to_vec());
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    drop(stop);
}

/// What a remote shell prints before the `--attach` bridge is skipped up to the bridge's marker; a shell that prints too much,
/// or a connection that ends before the marker, is an error that shows what was printed.
#[test]
fn the_bridge_marker_is_found_after_what_the_shell_printed() {
    let mut noisy = b"Welcome!\nnvm: using node 20\n".to_vec();
    noisy.extend_from_slice(proto::ATTACH_SYNC);
    noisy.extend_from_slice(b"FRAME");
    let mut r = &noisy[..];
    skip_to_attach_sync(&mut r).unwrap();
    assert_eq!(r, b"FRAME", "the frames start right after the marker");

    let mut ended = &b"Welcome!\n"[..];
    let error = skip_to_attach_sync(&mut ended).unwrap_err();
    assert!(error.to_string().contains("Welcome!"), "{error}");

    let flood = vec![b'x'; SHELL_NOISE_LIMIT + proto::ATTACH_SYNC.len() + 10];
    let error = skip_to_attach_sync(&mut &flood[..]).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn stalled_service_disconnects_without_losing_other_streams() {
    let shared = Shared::default();
    let (a, stalled) = mpsc::sync_channel(1);
    let (b, live) = mpsc::sync_channel(1);
    shared.procs.locked().insert(3, ProcSink::Service(a));
    shared.procs.locked().insert(4, ProcSink::Service(b));
    for proc in [3, 3, 4] {
        shared.route(Frame { id: 0, body: Response::ProcOutput { proc, data: vec![1] } });
    }
    assert!(matches!(stalled.recv(), Ok(ProcEvent::Output(_))));
    assert!(matches!(stalled.try_recv(), Err(mpsc::TryRecvError::Disconnected)));
    assert!(matches!(live.recv(), Ok(ProcEvent::Output(_))));
    shared.route(Frame { id: 0, body: Response::ProcExit { proc: 4, code: Some(0) } });
    assert!(matches!(live.recv(), Ok(ProcEvent::Exit(Some(0)))));
    assert!(shared.procs.locked().is_empty());
}

#[test]
fn a_service_rejects_oversized_frames_and_never_blocks_on_exit() {
    let (tx, rx) = mpsc::sync_channel(1);
    let sink = ProcSink::Service(tx);
    assert!(!sink.send(ProcEvent::Output(vec![1; 65537])));
    assert!(sink.send(ProcEvent::Output(vec![1; 65536])));
    assert!(!sink.send(ProcEvent::Exit(Some(0))));
    drop(sink);
    assert!(matches!(rx.recv(), Ok(ProcEvent::Output(_))));
    assert!(rx.recv().is_err());
}
