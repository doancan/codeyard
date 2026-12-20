
use super::*;

#[test]
fn a_reader_that_panics_ends_the_session_and_says_so_once() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (events, inbox) = mpsc::channel();
    let session = Session::build(Writer::Tcp(Mutex::new(stream)), None, None, events, true);
    let (answer, waiting) = mpsc::channel();
    session.pending.lock_recover().insert(1, answer);
    guard_reader(|| panic!("the reader exploded on purpose"), || session.connection_lost());
    assert!(!session.is_alive());
    assert!(waiting.try_recv().unwrap().is_err(), "a request that waits for an answer is released with an error");
    assert_eq!(inbox.try_recv(), Ok(DapEvent::AdapterExited(None)));
    assert_eq!(inbox.try_recv(), Ok(DapEvent::ConnectionLost));
    session.connection_lost();
    assert!(inbox.try_recv().is_err(), "the loss is reported once");
}

#[test]
fn a_normal_adapter_exit_is_not_a_lost_connection() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (events, inbox) = mpsc::channel();
    let session = Session::build(Writer::Tcp(Mutex::new(stream)), None, None, events, true);
    session.on_exit(Some(0));
    assert_eq!(inbox.try_recv(), Ok(DapEvent::AdapterExited(Some(0))));
    assert!(inbox.try_recv().is_err(), "no lost-connection notice for a normal exit");
    session.connection_lost();
    assert!(inbox.try_recv().is_err(), "and a session that already ended cannot be lost again");
}

#[test]
fn a_reader_that_ends_normally_reports_nothing() {
    let mut lost = false;
    guard_reader(|| {}, || lost = true);
    assert!(!lost);
}

#[test]
fn parses_stack_scopes_and_variables() {
    let frames = parse_frames(&json!({ "stackFrames": [
            { "id": 1000, "name": "main", "source": { "path": "/p/main.c" }, "line": 7, "column": 5 },
            { "id": 1001, "name": "_start", "line": 0, "column": 0 },
            { "id": 1002, "name": "_dyld_start", "source": { "path": "/usr/lib/dyld`_dyld_start" }, "line": 1, "column": 0 },
        ] }));
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[2].path, None, "lldb's fake path doesn't count as a file");
    assert_eq!((frames[0].id, frames[0].name.as_str(), frames[0].path.as_deref(), frames[0].line), (1000, "main", Some("/p/main.c"), 7));
    assert_eq!(frames[1].path, None, "frame without source");
    let scopes = parse_scopes(&json!({ "scopes": [{ "name": "Locals", "variablesReference": 3 }] }));
    assert_eq!(scopes, vec![Scope { name: "Locals".into(), reference: 3 }]);
    let vars = parse_variables(&json!({ "variables": [
            { "name": "x", "value": "42", "type": "int", "variablesReference": 0 },
            { "name": "p", "value": "{...}", "variablesReference": 9 },
        ] }));
    assert_eq!(vars[0], Variable { name: "x".into(), value: "42".into(), ty: Some("int".into()), reference: 0, ..Default::default() });
    assert_eq!((vars[1].reference, vars[1].ty.clone()), (9, None));
    assert!(parse_frames(&json!({})).is_empty() && parse_variables(&Value::Null).is_empty());
}

/// Deterministic fake adapter (tests): the `launch` response comes after `configurationDone`;
/// stops at the first breakpoint (line 3 if none), `next` advances one line, `continue`
/// goes to the next breakpoint or ends the program. `argv[1]` is the log every command is written to.
pub(crate) fn write_fake_adapter(dir: &std::path::Path) -> std::path::PathBuf {
    let script = dir.join("fake-dap.py");
    std::fs::write(
            &script,
            r#"#!/usr/bin/env python3
import sys, json, re
log = open(sys.argv[1], 'a')
def read():
    headers = {}
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            sys.exit(0)
        line = line.strip()
        if not line:
            break
        k, v = line.split(b':', 1)
        headers[k.strip().lower()] = v.strip()
    return json.loads(sys.stdin.buffer.read(int(headers[b'content-length'])))
seq = [0]
def send(m):
    seq[0] += 1
    m['seq'] = seq[0]
    b = json.dumps(m).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n' % len(b) + b)
    sys.stdout.buffer.flush()
def ok(req, body=None):
    send({'type': 'response', 'request_seq': req['seq'], 'success': True, 'command': req['command'], 'body': body or {}})
def event(name, body=None):
    send({'type': 'event', 'event': name, 'body': body or {}})
bps = {}
logs = {}
values = {}
def extras():
    return bool(launch and launch['arguments'].get('extras'))
launch = None
cur = 3
def stop(reason):
    event('stopped', {'reason': reason, 'threadId': 1, 'allThreadsStopped': True})
while True:
    m = read()
    if m.get('type') == 'response':
        continue
    cmd = m.get('command')
    log.write(cmd + ' ' + json.dumps(m.get('arguments', {}), sort_keys=True) + '\n'); log.flush()
    a = m.get('arguments', {})
    if cmd == 'initialize':
        ok(m, {'supportsConfigurationDoneRequest': True, 'supportsDataBreakpoints': True, 'supportsFunctionBreakpoints': True,
               'supportsSetVariable': True, 'supportsCompletionsRequest': True, 'supportsRestartFrame': True,
               'supportsGotoTargetsRequest': '--no-goto' not in sys.argv, 'exceptionBreakpointFilters': [{'filter': 'raised', 'label': 'Raised Exceptions'}, {'filter': 'uncaught', 'label': 'Uncaught Exceptions', 'default': True}]})
        event('initialized')
    elif cmd in ('launch', 'attach'):
        launch = m
        if a.get('fail'):
            send({'type': 'response', 'request_seq': m['seq'], 'success': False, 'command': 'launch', 'message': 'cannot run ' + a['program']})
            launch = None
    elif cmd in ('next', 'stepIn', 'stepOut') and launch and launch['arguments'].get('refuse_steps'):
        send({'type': 'response', 'request_seq': m['seq'], 'success': False, 'command': cmd, 'message': 'cannot step here'})
    elif cmd == 'setBreakpoints' and a['source']['path'].endswith('refused.c'):
        # A request for refused.c fails as a whole, as an adapter's does when the source no longer matches the program.
        send({'type': 'response', 'request_seq': m['seq'], 'success': False, 'command': cmd, 'message': 'the source is newer than the program'})
    elif cmd == 'setBreakpoints':
        # A breakpoint with condition "skip" doesn't stop; a logpoint doesn't stop, it writes its message.
        entries = a.get('breakpoints', [])
        bps[a['source']['path']] = sorted(b['line'] for b in entries if b.get('condition') != 'skip' and 'logMessage' not in b)
        for b in entries:
            if 'logMessage' in b:
                logs.setdefault(a['source']['path'], {})[b['line']] = b['logMessage']
        # Lines past 10 have no code: not verified, with a reason.
        ok(m, {'breakpoints': [{'id': l, 'verified': l <= 10, 'line': l, 'message': None if l <= 10 else 'no code on this line'} for l in a.get('lines', [])]})
    elif cmd == 'setFunctionBreakpoints':
        ok(m, {'breakpoints': [{'verified': b['name'] != 'missing'} for b in a.get('breakpoints', [])]})
    elif cmd == 'configurationDone':
        ok(m)
        # `sneak`: ask for a terminal although the client did not offer one (a hostile peer would).
        if launch and (launch['arguments'].get('console') == 'integratedTerminal' or launch['arguments'].get('sneak')):
            send({'type': 'request', 'command': 'runInTerminal', 'arguments': {'kind': 'integrated', 'title': 'Fake program', 'cwd': launch['arguments'].get('cwd', '/'),
                  'args': ['sh', '-c', 'echo ran-in-terminal > ' + launch['arguments']['marker']], 'env': {'FAKE_ENV': 'yes'}}})
        if launch and launch['arguments'].get('noDebug'):
            ok(launch)
            event('output', {'category': 'stdout', 'output': 'ran without debugging\n'})
            event('exited', {'exitCode': 0})
            event('terminated')
        elif launch:
            ok(launch)
            event('output', {'category': 'stdout', 'output': 'hello from the program\n'})
            src = launch['arguments'].get('source')
            lines = bps.get(src, [])
            if launch['arguments'].get('stopOnEntry'):
                # As lldb-dap does: the stop on entry is reported as an exception "signal SIGSTOP".
                cur = 1
                event('stopped', {'reason': 'exception', 'description': 'signal SIGSTOP', 'threadId': 1, 'allThreadsStopped': True})
            else:
                cur = lines[0] if lines else 3
                stop('breakpoint')
    elif cmd == 'setExceptionBreakpoints':
        ok(m, {})
    elif cmd == 'dataBreakpointInfo':
        ok(m, {'dataId': 'var:' + a['name'], 'description': a['name'] + ' (4 bytes)', 'accessTypes': ['write']})
    elif cmd == 'setDataBreakpoints':
        ok(m, {'breakpoints': [{'verified': True} for _ in a.get('breakpoints', [])]})
    elif cmd == 'threads':
        ok(m, {'threads': [{'id': 1, 'name': 'main'}, {'id': 2, 'name': 'worker'}]})
    elif cmd == 'stackTrace' and extras():
        # A deep stack, paged: 45 frames in all.
        src = launch['arguments'].get('source')
        start, levels = a.get('startFrame', 0), a.get('levels', 20)
        frames = [{'id': 200 + i, 'name': 'main' if i == 0 else 'frame%d' % i, 'source': {'path': src} if i == 0 else {}, 'line': cur if i == 0 else 0, 'column': 1, 'canRestart': i == 0}
                  for i in range(start, min(45, start + levels))]
        ok(m, {'stackFrames': frames, 'totalFrames': 45})
    elif cmd == 'stackTrace':
        src = launch['arguments'].get('source') if launch else None
        ok(m, {'stackFrames': [
            {'id': 100, 'name': 'main', 'source': {'path': src}, 'line': cur, 'column': 1},
            {'id': 101, 'name': 'caller', 'line': 0, 'column': 0}]})
    elif cmd == 'scopes':
        ok(m, {'scopes': [{'name': 'Locals', 'variablesReference': 10}]})
    elif cmd == 'variables' and a['variablesReference'] == 12:
        # 250 elements, asked for a page at a time, plus one named field.
        if a.get('filter') == 'named':
            ok(m, {'variables': [{'name': 'length', 'value': '250', 'variablesReference': 0}]})
        else:
            start, count = a.get('start', 0), a.get('count', 250)
            ok(m, {'variables': [{'name': '[%d]' % i, 'value': str(i * i), 'variablesReference': 0} for i in range(start, min(250, start + count))]})
    elif cmd == 'variables':
        if a['variablesReference'] == 10:
            vs = [{'name': 'x', 'value': values.get('x', str(cur * 10)), 'type': 'int', 'variablesReference': 0, 'evaluateName': 'x'},
                  {'name': 'point', 'value': '{x, y}', 'type': 'Point', 'variablesReference': 11}]
            if extras():
                vs.append({'name': 'big', 'value': 'array(250)', 'variablesReference': 12, 'indexedVariables': 250, 'evaluateName': 'big'})
            ok(m, {'variables': vs})
        else:
            ok(m, {'variables': [{'name': 'x', 'value': '1', 'variablesReference': 0}, {'name': 'y', 'value': '2', 'variablesReference': 0}]})
    elif cmd in ('next', 'stepIn', 'stepOut'):
        ok(m)
        cur += 1
        stop('step')
    elif cmd == 'continue':
        ok(m, {'allThreadsContinued': True})
        src = launch['arguments'].get('source') if launch else None
        later = [l for l in bps.get(src, []) if l > cur]
        for l, msg in sorted(logs.get(src, {}).items()):
            if l > cur and (not later or l < later[0]):
                event('output', {'category': 'console', 'output': 'LOG ' + msg + '\n'})
        if later:
            cur = later[0]
            stop('breakpoint')
        else:
            event('exited', {'exitCode': 0})
            event('terminated')
    elif cmd == 'setVariable':
        values[a['name']] = a['value']
        ok(m, {'value': a['value']})
    elif cmd == 'completions':
        word = re.split(r'\W', a['text'][:a['column'] - 1])[-1]
        ok(m, {'targets': [{'label': t} for t in ['point', 'print', 'x'] if t.startswith(word)]})
    elif cmd == 'gotoTargets':
        # Lines past 10 have no code to jump to.
        line = a['line']
        ok(m, {'targets': [{'id': line, 'label': 'line %d' % line, 'line': line}] if line <= 10 else []})
    elif cmd == 'goto':
        ok(m)
        cur = a['targetId']
        stop('goto')
    elif cmd == 'restartFrame':
        ok(m)
        cur = 3
        stop('restart')
    elif cmd == 'evaluate':
        ok(m, {'result': 'eval:' + a['expression'], 'variablesReference': 0})
    elif cmd == 'disconnect':
        ok(m)
        sys.exit(0)
    else:
        send({'type': 'response', 'request_seq': m['seq'], 'success': False, 'command': cmd, 'message': 'unsupported'})
"#,
        )
        .unwrap();
    #[cfg(unix)]
    crate::test_files::make_executable(&script);
    script
}

fn wait_event(rx: &mpsc::Receiver<DapEvent>, want: impl Fn(&DapEvent) -> bool) -> DapEvent {
    let start = std::time::Instant::now();
    loop {
        let left = Duration::from_secs(10).saturating_sub(start.elapsed());
        let ev = rx.recv_timeout(left).expect("expected DAP event did not arrive");
        if want(&ev) {
            return ev;
        }
    }
}

#[test]
fn session_runs_to_a_breakpoint_steps_and_finishes() {
    if !crate::test_lsp::have_python() {
        return;
    }
    let dir = crate::test_tmp::root().join("dap");
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log.txt");
    let _ = std::fs::remove_file(&log);
    let script = write_fake_adapter(&dir);
    let (tx, rx) = mpsc::channel();
    let host: Arc<dyn Host> = Arc::new(host::local());
    let session =
        Session::start(host, crate::test_lsp::python(), vec![script.to_string_lossy().into_owned(), log.to_string_lossy().into_owned()], None, tx).unwrap();
    let src = "/p/main.c".to_string();
    let mut bps = BTreeMap::new();
    bps.insert(src.clone(), vec![Breakpoint::at(5), Breakpoint::at(9)]);
    session.begin("fake", "launch", json!({ "program": "/p/a.out", "source": src }), &bps, &[]).unwrap();

    // Output event and first stop: line 5.
    wait_event(&rx, |e| matches!(e, DapEvent::Output { text, .. } if text.contains("hello")));
    let DapEvent::Stopped { thread_id, reason, .. } = wait_event(&rx, |e| matches!(e, DapEvent::Stopped { .. })) else { unreachable!() };
    assert_eq!((thread_id, reason.as_str()), (1, "breakpoint"));
    let frames = session.stack_trace(1).unwrap();
    assert_eq!((frames[0].line, frames[0].path.as_deref()), (5, Some("/p/main.c")));
    let scopes = session.scopes(frames[0].id).unwrap();
    let vars = session.variables(scopes[0].reference).unwrap();
    assert_eq!((vars[0].name.as_str(), vars[0].value.as_str()), ("x", "50"));
    let point = session.variables(vars[1].reference).unwrap();
    assert_eq!(point.iter().map(|v| v.value.as_str()).collect::<Vec<_>>(), ["1", "2"]);
    assert_eq!(session.evaluate(Some(100), "x + 1", "repl").unwrap().0, "eval:x + 1");

    // Step: line 6; continue: second breakpoint at line 9; continue: the program ends.
    session.control("next", 1);
    wait_event(&rx, |e| matches!(e, DapEvent::Stopped { reason, .. } if reason == "step"));
    assert_eq!(session.stack_trace(1).unwrap()[0].line, 6);
    session.control("continue", 1);
    wait_event(&rx, |e| matches!(e, DapEvent::Stopped { reason, .. } if reason == "breakpoint"));
    assert_eq!(session.stack_trace(1).unwrap()[0].line, 9);
    session.control("continue", 1);
    wait_event(&rx, |e| matches!(e, DapEvent::Exited(0)));
    wait_event(&rx, |e| matches!(e, DapEvent::Terminated));
    session.stop();
    wait_event(&rx, |e| matches!(e, DapEvent::AdapterExited(_)));

    // Order: initialize → launch → setBreakpoints → setExceptionBreakpoints → configurationDone.
    let order: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().map(|l| l.split(' ').next().unwrap().to_string()).collect();
    assert_eq!(&order[..5], ["initialize", "launch", "setBreakpoints", "setExceptionBreakpoints", "configurationDone"], "{order:?}");
}

#[test]
fn a_refused_step_is_told_in_the_debug_console() {
    if !crate::test_lsp::have_python() {
        return;
    }
    let dir = crate::test_tmp::root().join("dap-step");
    std::fs::create_dir_all(&dir).unwrap();
    let script = write_fake_adapter(&dir);
    let (tx, rx) = mpsc::channel();
    let host: Arc<dyn Host> = Arc::new(host::local());
    let session = Session::start(
        host,
        crate::test_lsp::python(),
        vec![script.to_string_lossy().into_owned(), dir.join("log.txt").to_string_lossy().into_owned()],
        None,
        tx,
    )
    .unwrap();
    let src = "/p/main.c".to_string();
    let bps = BTreeMap::from([(src.clone(), vec![Breakpoint::at(5)])]);
    session.begin("fake", "launch", json!({ "program": "/p/a.out", "source": src, "refuse_steps": true }), &bps, &[]).unwrap();
    let DapEvent::Stopped { thread_id, .. } = wait_event(&rx, |e| matches!(e, DapEvent::Stopped { .. })) else { unreachable!() };
    session.control("next", thread_id);
    let DapEvent::Output { category, text } = wait_event(&rx, |e| matches!(e, DapEvent::Output { text, .. } if text.contains("next"))) else { unreachable!() };
    assert_eq!((category.as_str(), text.as_str()), ("stderr", "next failed: cannot step here\n"));
    session.stop();
}

/// A breakpoint request the adapter never answers leaves its breakpoints not set, with the reason; the session going away
/// first is no verdict at all. The same wait tells the console about a step that was never answered.
#[test]
fn an_unanswered_request_ends_with_a_reason() {
    let (_alive, silent) = mpsc::channel::<Result<Value, String>>();
    let short = Duration::from_millis(20);
    let verdicts = breakpoint_answer(&silent, "setBreakpoints", 2, short).expect("a verdict");
    assert_eq!(verdicts.len(), 2);
    assert!(verdicts.iter().all(|b| !b.verified && b.message.as_deref() == Some("setBreakpoints: no answer from the debug adapter")), "{verdicts:?}");
    let (running, stopped) = (AtomicBool::new(true), AtomicBool::new(false));
    assert_eq!(failure_text(&silent, "continue", short, &running).as_deref(), Some("continue: no answer from the debug adapter\n"));

    let (gone, ended) = mpsc::channel::<Result<Value, String>>();
    drop(gone);
    assert!(breakpoint_answer(&ended, "setBreakpoints", 1, short).is_none());
    assert_eq!(failure_text(&ended, "next", short, &running), None);

    let (answered, answer) = mpsc::channel();
    answered.send(Ok(json!({}))).unwrap();
    assert_eq!(failure_text(&answer, "next", short, &running), None, "a step that worked says nothing");

    // The adapter stopping fails what is still waiting: the session's end is told once, not as a failed Pause.
    let (stopping, failed) = mpsc::channel();
    stopping.send(Err("the debug adapter stopped".to_string())).unwrap();
    assert_eq!(failure_text(&failed, "pause", short, &stopped), None);
}

#[test]
fn launch_failure_is_reported_with_the_adapters_message() {
    if !crate::test_lsp::have_python() {
        return;
    }
    let dir = crate::test_tmp::root().join("dap-fail");
    std::fs::create_dir_all(&dir).unwrap();
    let script = write_fake_adapter(&dir);
    let (tx, _rx) = mpsc::channel();
    let host: Arc<dyn Host> = Arc::new(host::local());
    let session = Session::start(
        host,
        crate::test_lsp::python(),
        vec![script.to_string_lossy().into_owned(), dir.join("log.txt").to_string_lossy().into_owned()],
        None,
        tx,
    )
    .unwrap();
    let err = session.begin("fake", "launch", json!({ "program": "/nope", "fail": true }), &BTreeMap::new(), &[]).unwrap_err();
    assert!(err.contains("cannot run /nope"), "{err}");
    session.stop();
}

#[test]
fn a_missing_adapter_is_an_error_not_a_hang() {
    let (tx, _rx) = mpsc::channel();
    let host: Arc<dyn Host> = Arc::new(host::local());
    let r = Session::start(host, "/definitely/not/an/adapter", Vec::new(), None, tx);
    if let Ok(session) = r {
        // The process may start and die right away: `begin` must fail without waiting for a timeout.
        let started = std::time::Instant::now();
        assert!(session.begin("x", "launch", json!({}), &BTreeMap::new(), &[]).is_err());
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}
