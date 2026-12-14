use super::*;

fn scripted_agent(mut copy: impl FnMut(u32, Request, &mut std::io::PipeWriter) -> bool + Send + 'static) -> RemoteHost {
    let (req_r, req_w) = std::io::pipe().unwrap();
    let (resp_r, resp_w) = std::io::pipe().unwrap();
    std::thread::spawn(move || {
        let mut r = BufReader::new(req_r);
        let mut w = resp_w;
        while let Ok(Some(Frame { id, body })) = proto::read_frame::<Request>(&mut r) {
            if let Request::Hello { client_version, .. } = body {
                proto::write_frame(
                    &mut w,
                    &Frame {
                        id,
                        body: Response::Hello(HostInfo {
                            version: client_version,
                            os: "test".into(),
                            arch: "test".into(),
                            home: "/".into(),
                            hostname: "test".into(),
                            resumed: false,
                        }),
                    },
                )
                .unwrap();
            } else if !copy(id, body, &mut w) {
                break;
            }
        }
    });
    RemoteHost::from_streams(Box::new(resp_r), Box::new(req_w), "copy-test").unwrap()
}

#[test]
fn copy_cancellation_waits_for_the_agents_cleanup_acknowledgement() {
    let (started_tx, started_rx) = mpsc::channel();
    let mut copy_id = None;
    let host = Arc::new(scripted_agent(move |id, request, writer| {
        match request {
            Request::Copy { .. } => {
                copy_id = Some(id);
                started_tx.send(()).unwrap();
            }
            Request::Cancel { id } => {
                assert_eq!(Some(id), copy_id);
                proto::write_frame(writer, &Frame { id, body: Response::Error(proto::Error::Cancelled) }).unwrap();
            }
            Request::Bye => return false,
            _ => {}
        }
        true
    }));
    let cancel = Arc::new(AtomicBool::new(false));
    let (worker_host, worker_cancel) = (host.clone(), cancel.clone());
    let worker = std::thread::spawn(move || worker_host.copy_path_cancellable("/source", "/target", &worker_cancel));
    started_rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    cancel.store(true, Ordering::Release);
    assert!(matches!(worker.join().unwrap(), Err(HostError::Op(proto::Error::Cancelled))));
    assert!(host.shared.waiters.locked().is_empty());
}

#[test]
fn copy_connection_loss_has_an_explicit_uncertain_outcome() {
    let host = scripted_agent(|_, request, _| !matches!(request, Request::Copy { .. }));
    assert!(matches!(host.copy_path("/source", "/target"), Err(HostError::Uncertain(_))));
    assert!(host.shared.waiters.locked().is_empty());
}

#[test]
fn copy_cancelled_before_start_never_sends_a_mutating_request() {
    let mutated = Arc::new(AtomicBool::new(false));
    let observed = mutated.clone();
    let host = scripted_agent(move |_, request, _| {
        if matches!(request, Request::Copy { .. }) {
            observed.store(true, Ordering::Release);
        }
        !matches!(request, Request::Bye)
    });
    let cancel = AtomicBool::new(true);
    assert!(matches!(host.copy_path_cancellable("/source", "/target", &cancel), Err(HostError::Op(proto::Error::Cancelled))));
    assert!(!mutated.load(Ordering::Acquire));
}

/// A change that the agent was sent but did not confirm in time may still happen (or have happened): the caller is told
/// the outcome is unknown, never that it failed. A read that times out is an ordinary failure.
#[test]
fn an_unconfirmed_change_is_uncertain_not_failed() {
    let host = scripted_agent(|_, request, _| !matches!(request, Request::Bye));
    host.set_call_timeout(std::time::Duration::from_millis(100));
    let changes: [(&str, Result<()>); 6] = [
        ("write", host.write("/f", b"x".to_vec(), None).map(drop)),
        ("write_new", host.write_new("/g", b"x".to_vec()).map(drop)),
        ("create_file", host.create_file("/h")),
        ("create_dir", host.create_dir("/d")),
        ("rename", host.rename("/a", "/b")),
        ("delete", host.delete("/c")),
    ];
    for (what, result) in changes {
        assert!(matches!(result, Err(HostError::Uncertain(_))), "{what}: {result:?}");
    }
    assert!(matches!(host.stat("/"), Err(HostError::Op(_))), "a read that timed out failed");
    assert!(host.shared.waiters.locked().is_empty());
}

/// The connection drops after a change was sent and before its answer: the change may have been made.
#[test]
fn a_change_whose_answer_was_lost_with_the_connection_is_uncertain() {
    let host = scripted_agent(|_, request, _| !matches!(request, Request::Delete { .. }));
    let result = host.delete("/c");
    assert!(matches!(result, Err(HostError::Uncertain(_))), "{result:?}");
}

/// Starting a task waits for the agent's answer no longer than any other call.
#[test]
fn starting_a_task_on_an_agent_that_does_not_answer_gives_up() {
    let host = Arc::new(scripted_agent(|_, request, _| !matches!(request, Request::Bye)));
    host.set_call_timeout(std::time::Duration::from_millis(100));
    let (tx, rx) = mpsc::channel();
    let caller = host.clone();
    std::thread::spawn(move || {
        let _ = tx.send(caller.task_spawn(proto::TaskCommand::Process { program: "true".into(), args: Vec::new() }, None, Vec::new()).map(|p| p.id));
    });
    let result = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("task_spawn must not wait for ever");
    assert!(matches!(result, Err(HostError::Op(_))), "{result:?}");
    assert!(host.shared.waiters.locked().is_empty());
}
