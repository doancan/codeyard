//! Debug Adapter Protocol client (VS Code's debugger protocol). The process starts through `host`
//! (locally, or on the server over SSH); framing is the same as LSP
//! (`Content-Length`). This file knows only the protocol; the UI lives in `workbench_debug.rs`.
//!
//! Flow: `initialize` → `launch` (its response arrives after `configurationDone`, so don't wait for it) →
//! `initialized` event → breakpoints → `configurationDone` → `launch` response.

use crate::diagnostics::LockExt as _;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Duration;

use host::{Host, ProcEvent};
use serde_json::{Value, json};

use crate::lsp::{Decoder, encode};

#[derive(Debug, Clone, PartialEq)]
pub enum DapEvent {
    /// The adapter is ready for configuration (breakpoints are sent now).
    Initialized,
    Stopped {
        thread_id: i64,
        reason: String,
        text: Option<String>,
    },
    Continued,
    /// Output of the debuggee or the adapter: (category, text).
    Output {
        category: String,
        text: String,
    },
    /// The session ended (the program exited or the adapter closed).
    Terminated,
    /// The program ended with an exit code.
    Exited(i32),
    /// The adapter process died.
    AdapterExited(Option<i32>),
    /// The thread reading the adapter's messages died by a panic: nothing more will arrive.
    ConnectionLost,
    /// Answer to `setBreakpoints` for `path`: the 1-based lines in the order sent and the result for each.
    BreakpointsSet {
        path: String,
        sent: Vec<u32>,
        results: Vec<BpResult>,
    },
    /// Answer to `setFunctionBreakpoints` (same order as the enabled function breakpoints sent).
    FunctionBreakpointsSet(Vec<BpResult>),
    /// The adapter changed a breakpoint by itself (verified later, moved, removed).
    BreakpointChanged(BpResult),
    /// A thread started or exited.
    Thread {
        thread_id: i64,
        started: bool,
    },
    /// The adapter announced new capabilities (merged into `Session::capabilities`).
    Capabilities,
    /// The adapter asks to run the program in a terminal (`runInTerminal`; already answered).
    RunInTerminal(TerminalRequest),
}

/// What `runInTerminal` asks for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TerminalRequest {
    pub title: Option<String>,
    pub cwd: String,
    pub args: Vec<String>,
    /// `None` value: remove the variable.
    pub env: Vec<(String, Option<String>)>,
}

impl TerminalRequest {
    fn parse(a: &Value) -> Option<Self> {
        let args: Vec<String> = a["args"].as_array()?.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
        if args.is_empty() {
            return None;
        }
        let env = a["env"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string))).collect()).unwrap_or_default();
        Some(TerminalRequest { title: a["title"].as_str().map(str::to_string), cwd: a["cwd"].as_str().unwrap_or_default().to_string(), args, env })
    }
}

pub use crate::debug_model::BpResult;

/// A breakpoint on a function name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FunctionBreakpoint {
    pub name: String,
    pub condition: Option<String>,
}

impl FunctionBreakpoint {
    fn to_json(&self) -> Value {
        let mut b = json!({ "name": self.name });
        if let Some(c) = self.condition.as_ref().filter(|c| !c.trim().is_empty()) {
            b["condition"] = json!(c);
        }
        b
    }
}

/// Results of a `setBreakpoints` / `setFunctionBreakpoints` answer.
pub fn parse_bp_results(body: &Value) -> Vec<BpResult> {
    body["breakpoints"].as_array().map(|a| a.iter().map(parse_bp_result).collect()).unwrap_or_default()
}

fn parse_bp_result(b: &Value) -> BpResult {
    BpResult {
        id: b["id"].as_i64(),
        verified: b["verified"].as_bool().unwrap_or(false),
        message: b["message"].as_str().map(clip_message),
        line: b["line"].as_u64().map(|l| l as u32),
    }
}

/// A breakpoint: line (1-based) and an optional condition / log message / hit count.
/// A breakpoint with a log message (logpoint) doesn't stop; it writes the message to the console (`{expression}` is expanded).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Breakpoint {
    pub line: u32,
    pub condition: Option<String>,
    pub log_message: Option<String>,
    pub hit_condition: Option<String>,
}

impl Breakpoint {
    /// A plain breakpoint on a line (the editor builds them from its own marks, so only tests need this).
    #[cfg(test)]
    pub fn at(line: u32) -> Self {
        Breakpoint { line, ..Default::default() }
    }

    fn to_json(&self) -> Value {
        let mut b = json!({ "line": self.line });
        for (key, v) in [("condition", &self.condition), ("logMessage", &self.log_message), ("hitCondition", &self.hit_condition)] {
            if let Some(v) = v.as_ref().filter(|v| !v.trim().is_empty()) {
                b[key] = json!(v);
            }
        }
        b
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Frame {
    pub id: i64,
    pub name: String,
    pub path: Option<String>,
    /// 1-based.
    pub line: u32,
    pub column: u32,
    /// The adapter can restart the program from this frame.
    pub can_restart: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scope {
    pub name: String,
    pub reference: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub ty: Option<String>,
    /// > 0: has children (requested with `variables`).
    pub reference: i64,
    /// Expression that evaluates to this value (for watches and copying).
    pub evaluate_name: Option<String>,
    /// Number of indexed children (array elements), when the adapter says: those are loaded a page at a time.
    pub indexed: usize,
}

type Pending = Arc<Mutex<HashMap<i64, mpsc::Sender<Result<Value, String>>>>>;

/// Run a reader thread's body; if it panics, the session is not left waiting for answers that can no longer come.
fn guard_reader(body: impl FnOnce(), lost: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).is_err() {
        crate::diagnostics::log::error("debug", format_args!("the debug adapter reader stopped after a panic"));
        lost();
    }
}

/// Where messages go: the adapter process's stdin or a TCP connection.
enum Writer {
    Proc { host: Arc<dyn Host>, id: u32 },
    Tcp(Mutex<TcpStream>),
}

impl Writer {
    fn send(&self, msg: &Value) {
        if std::env::var_os("CODEYARD_DAP_TRACE").is_some() {
            eprintln!("dap-> {}", msg.to_string().chars().take(400).collect::<String>());
        }
        let bytes = encode(msg);
        match self {
            Writer::Proc { host, id } => host.proc_input(*id, bytes),
            Writer::Tcp(s) => {
                let _ = s.lock_recover().write_all(&bytes);
            }
        }
    }
}

/// How the adapter talks: stdin/stdout (lldb-dap, debugpy), or TCP: if the arguments contain
/// `${port}` the adapter listens on that port and we connect (js-debug); with `${clientAddr}` we
/// listen and the adapter connects to us (delve: `dlv dap --client-addr`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Stdio,
    Connect,
    Accept,
}

pub fn transport_of(args: &[String]) -> Transport {
    if args.iter().any(|a| a.contains("${port}")) {
        Transport::Connect
    } else if args.iter().any(|a| a.contains("${clientAddr}")) {
        Transport::Accept
    } else {
        Transport::Stdio
    }
}

fn substitute(args: &[String], port: u16) -> Vec<String> {
    args.iter().map(|a| a.replace("${port}", &port.to_string()).replace("${clientAddr}", &format!("127.0.0.1:{port}"))).collect()
}

/// Longest error text (characters) taken from an adapter: it ends up in a toast or the console.
const MAX_MESSAGE_CHARS: usize = 2000;

/// How long a request sent during a session without waiting (breakpoints, a step) is waited for in the background.
const ASYNC_ANSWER: Duration = Duration::from_secs(15);

/// The debug console line for a request sent without waiting that the adapter refused or did not answer within `wait`;
/// `None` when it succeeded, or when the session had ended by then (`alive` is false): the adapter stopping fails every
/// request still waiting, and the end of the session is told on its own.
fn failure_text(answer: &mpsc::Receiver<Result<Value, String>>, command: &str, wait: Duration, alive: &AtomicBool) -> Option<String> {
    let reason = match answer.recv_timeout(wait) {
        Ok(Ok(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => return None,
        Ok(Err(reason)) => crate::i18n::tf("{0} failed: {1}", &[&command, &reason]),
        Err(mpsc::RecvTimeoutError::Timeout) => crate::i18n::tf("{}: no answer from the debug adapter", &[&command]),
    };
    alive.load(Ordering::Relaxed).then(|| format!("{reason}\n"))
}

/// The verdicts on `sent` breakpoints of a request made during a session. A request the adapter refused as a whole, or did
/// not answer in time, leaves each of them not set with the reason (else they would wait for a verdict that never comes);
/// `None` when the session ended first.
fn breakpoint_answer(answer: &mpsc::Receiver<Result<Value, String>>, command: &str, sent: usize, wait: Duration) -> Option<Vec<BpResult>> {
    let reason = match answer.recv_timeout(wait) {
        Ok(Ok(body)) => return Some(parse_bp_results(&body)),
        Ok(Err(reason)) => reason,
        Err(mpsc::RecvTimeoutError::Timeout) => crate::i18n::tf("{}: no answer from the debug adapter", &[&command]),
        Err(mpsc::RecvTimeoutError::Disconnected) => return None,
    };
    Some(vec![BpResult { verified: false, message: Some(clip_message(&reason)), ..BpResult::default() }; sent])
}

fn clip_message(text: &str) -> String {
    crate::lsp::clip_text(text, MAX_MESSAGE_CHARS)
}

pub struct Session {
    writer: Arc<Writer>,
    /// Adapter process (to shut it down); absent on attached child sessions.
    proc: Option<(Arc<dyn Host>, u32)>,
    next_seq: AtomicI64,
    pending: Pending,
    alive: Arc<AtomicBool>,
    initialized: Arc<(Mutex<bool>, Condvar)>,
    pub capabilities: Mutex<Value>,
    /// Address of the TCP adapter: `startDebugging` child sessions connect here.
    addr: Option<SocketAddr>,
    events: mpsc::Sender<DapEvent>,
    /// Adapters like js-debug run the real program in a child session; all later
    /// requests (step, stack, breakpoints) go to the child.
    child: Mutex<Option<Arc<Session>>>,
    adapter_id: Mutex<String>,
    breakpoints: Mutex<BTreeMap<String, Vec<Breakpoint>>>,
    functions: Mutex<Vec<FunctionBreakpoint>>,
    /// Project root: lldb compares source paths without resolving symlinks (the build uses `/tmp/x`,
    /// the editor knows `/private/tmp/x`); the root-relative path is sent too and matches by that suffix.
    root: Mutex<Option<String>>,
    /// Exception filters picked by the user (`None`: never chose, use the adapter's defaults).
    exception_pref: Mutex<Option<Vec<String>>>,
    /// For `attach` the program isn't killed on close (we just detach).
    attached: AtomicBool,
    /// The client offered `runInTerminal` (the configuration asked for a terminal); a request is refused otherwise.
    terminal: AtomicBool,
    /// In a direct connection where we didn't start the process, a dropped connection also ends the session.
    direct: bool,
    me: Weak<Session>,
    /// SSH port forwarding (removed on close): (alias, kind, server port, local port).
    forward: Mutex<Option<Forward>>,
}

type Forward = (String, Transport, u16, u16);

/// Set up (`cancel = false`) or remove (`cancel = true`) the SSH forwarding of the debug port.
fn ssh_forward(forward: &Forward, cancel: bool) -> host::Result<()> {
    let (alias, transport, remote, local) = forward;
    match transport {
        Transport::Connect => host::ssh::forward_port(alias, *local, *remote, cancel),
        _ => host::ssh::forward_port_reverse(alias, *remote, *local, cancel),
    }
}

fn release_forward(f: &Option<Forward>) {
    if let Some(forward) = f {
        let _ = ssh_forward(forward, true);
    }
}

const FORWARD_PROBE_TIMEOUT: Duration = Duration::from_millis(500);
const ATTACH_PROBE_TIMEOUT: Duration = Duration::from_millis(400);

/// Whether the peer closes the connection within `wait` (an SSH `-L` forward does this when the remote
/// service isn't listening yet). Restores the blocking read mode afterwards.
fn closed_soon(stream: &TcpStream, wait: Duration) -> bool {
    let _ = stream.set_read_timeout(Some(wait));
    let closed = match stream.peek(&mut [0u8; 1]) {
        Ok(n) => n == 0,
        Err(e) => !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
    };
    let _ = stream.set_read_timeout(None);
    closed
}

/// How much of the adapter's own output is kept for the error message when it fails to start.
const OUTPUT_TAIL_BYTES: usize = 2000;

/// Append adapter output to `tail`, keeping only the last `OUTPUT_TAIL_BYTES` (cut on a char boundary).
fn push_output_tail(tail: &mut String, data: &[u8]) {
    tail.push_str(&String::from_utf8_lossy(data));
    let extra = tail.len().saturating_sub(OUTPUT_TAIL_BYTES);
    if extra > 0 {
        let cut = (extra..tail.len()).find(|&i| tail.is_char_boundary(i)).unwrap_or(tail.len());
        tail.drain(..cut);
    }
}

/// A random port on the server for the adapter (40000–59999; if taken, the adapter reports a clear error).
fn remote_port() -> u16 {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) as u64;
    40000 + ((n ^ (std::process::id() as u64).wrapping_mul(7919)) % 20000) as u16
}

/// A free local port (listen, then release immediately; the adapter takes it later).
fn free_port() -> Result<u16, String> {
    let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    l.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

impl Session {
    fn build(writer: Writer, proc: Option<(Arc<dyn Host>, u32)>, addr: Option<SocketAddr>, events: mpsc::Sender<DapEvent>, direct: bool) -> Arc<Session> {
        Arc::new_cyclic(|me| Session {
            writer: Arc::new(writer),
            proc,
            next_seq: AtomicI64::new(1),
            pending: Arc::default(),
            alive: Arc::new(AtomicBool::new(true)),
            initialized: Arc::new((Mutex::new(false), Condvar::new())),
            capabilities: Mutex::new(Value::Null),
            addr,
            events,
            child: Mutex::new(None),
            adapter_id: Mutex::new(String::new()),
            breakpoints: Mutex::new(BTreeMap::new()),
            functions: Mutex::new(Vec::new()),
            root: Mutex::new(None),
            exception_pref: Mutex::new(None),
            attached: AtomicBool::new(false),
            terminal: AtomicBool::new(false),
            direct,
            me: me.clone(),
            forward: Mutex::new(None),
        })
    }

    /// Start the adapter. Error if the command isn't found; the handshake is done by `begin`.
    pub fn start(host: Arc<dyn Host>, command: &str, args: Vec<String>, cwd: Option<String>, events: mpsc::Sender<DapEvent>) -> Result<Arc<Session>, String> {
        let transport = transport_of(&args);
        // TCP: pick the port now, start the process, then connect / accept the connection. Over SSH the adapter
        // runs on the server: to connect, the local port is forwarded to the server's (`ssh -L`), and the reverse
        // for adapters that connect to us (`ssh -R`); both go through the open ControlMaster.
        let remote = host.is_remote();
        let alias = host.label().trim_start_matches("ssh://").to_string();
        let (adapter_port, port, listener) = match transport {
            Transport::Stdio => (0, 0, None),
            Transport::Connect => {
                let local = free_port()?;
                (if remote { remote_port() } else { local }, local, None)
            }
            Transport::Accept => {
                let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
                l.set_nonblocking(true).map_err(|e| e.to_string())?;
                let local = l.local_addr().map_err(|e| e.to_string())?.port();
                (if remote { remote_port() } else { local }, local, Some(l))
            }
        };
        let forward = (remote && transport != Transport::Stdio).then(|| (alias.clone(), transport, adapter_port, port));
        if let Some(forward) = &forward {
            ssh_forward(forward, false).map_err(|e| crate::i18n::tf("Could not forward the debug port over SSH: {}", &[&e]))?;
        }
        let args = if transport == Transport::Stdio { args } else { substitute(&args, adapter_port) };
        let proc = host.service_spawn(command, args, cwd).map_err(|e| e.to_string())?;
        let id = proc.id;
        let slot: Arc<Mutex<Weak<Session>>> = Arc::default();
        let exited = Arc::new(AtomicBool::new(false));
        let tail: Arc<Mutex<String>> = Arc::default();
        let session_for_stdio = Arc::new(Mutex::new(Decoder::default()));
        {
            let (slot, exited, tail, dec) = (slot.clone(), exited.clone(), tail.clone(), session_for_stdio.clone());
            std::thread::Builder::new()
                .name("dap-proc".into())
                .spawn(move || {
                    let lost_slot = slot.clone();
                    guard_reader(
                        move || {
                            while let Ok(ev) = proc.events.recv() {
                                match ev {
                                    ProcEvent::Output(data) => {
                                        if transport == Transport::Stdio {
                                            let msgs = dec.lock_recover().push(&data);
                                            if let Some(s) = slot.lock_recover().upgrade() {
                                                for m in msgs {
                                                    s.route(m);
                                                }
                                            }
                                        } else {
                                            // Output of the TCP adapter itself (build error, crash): keep the tail for the error message.
                                            push_output_tail(&mut tail.lock_recover(), &data);
                                        }
                                    }
                                    ProcEvent::Exit(code) => {
                                        exited.store(true, Ordering::Relaxed);
                                        if let Some(s) = slot.lock_recover().upgrade() {
                                            s.on_exit(code);
                                        }
                                        return;
                                    }
                                }
                            }
                            exited.store(true, Ordering::Relaxed);
                            if let Some(s) = slot.lock_recover().upgrade() {
                                s.connection_lost();
                            }
                        },
                        move || lost_slot.lock_recover().upgrade().iter().for_each(|s| s.connection_lost()),
                    );
                })
                .map_err(|e| {
                    host.proc_kill(id);
                    e.to_string()
                })?;
        }
        let session = match transport {
            Transport::Stdio => Session::build(Writer::Proc { host: host.clone(), id }, Some((host.clone(), id)), None, events, false),
            Transport::Connect | Transport::Accept => {
                let started = std::time::Instant::now();
                let fail = |why: &str| {
                    host.proc_kill(id);
                    release_forward(&forward);
                    let out = tail.lock_recover().trim().to_string();
                    Err(if out.is_empty() { why.to_string() } else { format!("{why}: {out}") })
                };
                let stream = loop {
                    let attempt = match &listener {
                        Some(l) => l.accept().map(|(s, _)| s),
                        None => TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(250)),
                    };
                    match attempt {
                        // SSH `-L` accepts the local port before the remote service is ready, then closes right away:
                        // if the connection didn't stay open for a short while the service isn't listening yet, retry.
                        Ok(s) if forward.is_some() && transport == Transport::Connect => {
                            if !closed_soon(&s, FORWARD_PROBE_TIMEOUT) {
                                break s;
                            }
                            if exited.load(Ordering::Relaxed) {
                                return fail(crate::i18n::t("The debug adapter exited before it started listening"));
                            }
                            if started.elapsed() > Duration::from_secs(30) {
                                return fail(crate::i18n::t("The debug adapter did not start listening"));
                            }
                            std::thread::sleep(Duration::from_millis(150));
                        }
                        Ok(s) => break s,
                        Err(_) if exited.load(Ordering::Relaxed) => return fail(crate::i18n::t("The debug adapter exited before connecting")),
                        Err(_) if started.elapsed() > Duration::from_secs(30) => return fail(crate::i18n::t("The debug adapter did not accept a connection")),
                        Err(_) => std::thread::sleep(Duration::from_millis(100)),
                    }
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_nodelay(true);
                let reader = match stream.try_clone() {
                    Ok(r) => r,
                    Err(e) => return fail(&e.to_string()),
                };
                let s =
                    Session::build(Writer::Tcp(Mutex::new(stream)), Some((host.clone(), id)), Some(SocketAddr::from(([127, 0, 0, 1], port))), events, false);
                *s.forward.lock_recover() = forward;
                *slot.lock_recover() = Arc::downgrade(&s);
                s.spawn_tcp_reader(reader);
                return Ok(s);
            }
        };
        *slot.lock_recover() = Arc::downgrade(&session);
        Ok(session)
    }

    /// Connect directly to an already running DAP server (starts no process): `debugpy --listen`,
    /// `dlv --headless`… Over SSH the server port is forwarded to a local port.
    pub fn attach_socket(host: Arc<dyn Host>, remote_host: &str, port: u16, events: mpsc::Sender<DapEvent>) -> Result<Arc<Session>, String> {
        let remote = host.is_remote();
        let alias = host.label().trim_start_matches("ssh://").to_string();
        let local = if remote { free_port()? } else { port };
        let target: SocketAddr = if remote {
            host::ssh::forward_port(&alias, local, port, false).map_err(|e| crate::i18n::tf("Could not forward the debug port over SSH: {}", &[&e]))?;
            SocketAddr::from(([127, 0, 0, 1], local))
        } else {
            use std::net::ToSocketAddrs;
            (remote_host, port)
                .to_socket_addrs()
                .map_err(|e| format!("{remote_host}:{port}: {e}"))?
                .next()
                .ok_or_else(|| crate::i18n::tf("{}:{}: no address", &[&remote_host, &port]))?
        };
        let started = std::time::Instant::now();
        let stream = loop {
            if let Ok(s) = TcpStream::connect_timeout(&target, Duration::from_millis(500)) {
                if !remote {
                    break s;
                }
                // SSH `-L` accepts a remote port that isn't ready and then closes: the connection must stay open.
                if !closed_soon(&s, ATTACH_PROBE_TIMEOUT) {
                    break s;
                }
            }
            if started.elapsed() > Duration::from_secs(10) {
                if remote {
                    let _ = host::ssh::forward_port(&alias, local, port, true);
                }
                return Err(crate::i18n::tf(
                    "Nothing is listening on {0}:{1} (start the program with its debug server first, e.g. `python -m debugpy --listen {1} --wait-for-client app.py`).",
                    &[&remote_host, &port],
                ));
            }
            std::thread::sleep(Duration::from_millis(150));
        };
        let _ = stream.set_nodelay(true);
        let reader = stream.try_clone().map_err(|e| e.to_string())?;
        let s = Session::build(Writer::Tcp(Mutex::new(stream)), None, Some(target), events, true);
        *s.forward.lock_recover() = remote.then_some((alias, Transport::Connect, port, local));
        s.spawn_tcp_reader(reader);
        Ok(s)
    }

    /// Child session: a second connection to the same TCP adapter (starts no process).
    fn connect_child(&self) -> Result<Arc<Session>, String> {
        let addr = self.addr.ok_or("this adapter cannot open child sessions")?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|e| e.to_string())?;
        let _ = stream.set_nodelay(true);
        let reader = stream.try_clone().map_err(|e| e.to_string())?;
        let child = Session::build(Writer::Tcp(Mutex::new(stream)), None, Some(addr), self.events.clone(), false);
        child.spawn_tcp_reader(reader);
        Ok(child)
    }

    fn spawn_tcp_reader(&self, mut stream: TcpStream) {
        let me = self.me.clone();
        let _ = std::thread::Builder::new().name("dap-tcp".into()).spawn(move || {
            let lost = me.clone();
            guard_reader(
                move || {
                    let (mut dec, mut buf) = (Decoder::default(), [0u8; 16 * 1024]);
                    loop {
                        match stream.read(&mut buf) {
                            Ok(n) if n > 0 => {
                                let Some(s) = me.upgrade() else { break };
                                for m in dec.push(&buf[..n]) {
                                    s.route(m);
                                }
                            }
                            _ => {
                                if let Some(s) = me.upgrade() {
                                    s.on_exit(None);
                                }
                                break;
                            }
                        }
                    }
                },
                move || lost.upgrade().iter().for_each(|s| s.connection_lost()),
            );
        });
    }

    /// The reader thread died by a panic: end the session the way a closed connection does and tell the workbench once.
    fn connection_lost(&self) {
        if self.alive.load(Ordering::Relaxed) {
            self.on_exit(None);
            let _ = self.events.send(DapEvent::ConnectionLost);
        }
    }

    fn on_exit(&self, code: Option<i32>) {
        if !self.alive.swap(false, Ordering::Relaxed) {
            return;
        }
        for (_, tx) in self.pending.lock_recover().drain() {
            let _ = tx.send(Err(crate::i18n::t("the debug adapter stopped").into()));
        }
        // Wake any pending `wait_initialized`.
        *self.initialized.0.lock_recover() = true;
        self.initialized.1.notify_all();
        // A child session's connection closing isn't the end of the whole session; the parent reports that.
        if self.proc.is_some() || self.direct {
            let _ = self.events.send(DapEvent::AdapterExited(code));
        }
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    fn child(&self) -> Option<Arc<Session>> {
        self.child.lock_recover().clone().filter(|c| c.is_alive())
    }

    /// Send on this connection without routing to the child session (for the handshake).
    fn raw_async(&self, command: &str, arguments: Value) -> mpsc::Receiver<Result<Value, String>> {
        let (tx, rx) = mpsc::channel();
        if !self.is_alive() {
            let _ = tx.send(Err(crate::i18n::t("the debug adapter is not running").into()));
            return rx;
        }
        let seq = self.next_seq.fetch_add(1, Ordering::Relaxed);
        self.pending.lock_recover().insert(seq, tx);
        self.writer.send(&json!({ "seq": seq, "type": "request", "command": command, "arguments": arguments }));
        rx
    }

    /// Send the request and return the response channel immediately (for late responses like `launch`).
    /// Goes to the child session if one was opened.
    pub fn request_async(&self, command: &str, arguments: Value) -> mpsc::Receiver<Result<Value, String>> {
        match self.child() {
            Some(c) => c.raw_async(command, arguments),
            None => self.raw_async(command, arguments),
        }
    }

    /// Send a request and wait for the response (called on a background thread).
    pub fn request(&self, command: &str, arguments: Value, timeout: Duration) -> Result<Value, String> {
        self.request_async(command, arguments).recv_timeout(timeout).map_err(|_| crate::i18n::tf("{}: no answer from the debug adapter", &[&command]))?
    }

    fn raw_request(&self, command: &str, arguments: Value, timeout: Duration) -> Result<Value, String> {
        self.raw_async(command, arguments).recv_timeout(timeout).map_err(|_| crate::i18n::tf("{}: no answer from the debug adapter", &[&command]))?
    }

    fn wait_initialized(&self, timeout: Duration) -> Result<(), String> {
        let (lock, cv) = &*self.initialized;
        let guard = lock.lock_recover();
        let (guard, res) = cv.wait_timeout_while(guard, timeout, |ready| !*ready).unwrap();
        if res.timed_out() || !*guard {
            return Err(crate::i18n::t("the debug adapter did not report that it is ready").into());
        }
        if !self.is_alive() {
            return Err(crate::i18n::t("the debug adapter stopped while starting").into());
        }
        Ok(())
    }

    /// Handshake and start: `launch_args` go straight to the adapter (`program`, `args`, `cwd`…).
    /// Breakpoints (absolute path → 1-based lines) are sent before `launch`.
    pub fn begin(
        &self,
        adapter_id: &str,
        request: &str,
        launch_args: Value,
        breakpoints: &BTreeMap<String, Vec<Breakpoint>>,
        functions: &[FunctionBreakpoint],
    ) -> Result<(), String> {
        *self.adapter_id.lock_recover() = adapter_id.to_string();
        *self.breakpoints.lock_recover() = breakpoints.clone();
        *self.functions.lock_recover() = functions.to_vec();
        self.attached.store(request == "attach", Ordering::Relaxed);
        // Only a configuration that asks for a terminal gets one: some adapters change how they start the program
        // as soon as the client says it can.
        let terminal = matches!(launch_args["console"].as_str(), Some("integratedTerminal" | "externalTerminal"));
        self.terminal.store(terminal, Ordering::Relaxed);
        let init = self.raw_request(
            "initialize",
            json!({
                "clientID": "codeyard", "clientName": "Codeyard", "adapterID": adapter_id,
                "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path",
                "supportsVariableType": true, "supportsVariablePaging": true, "supportsRunInTerminalRequest": terminal,
                "supportsStartDebuggingRequest": true,
            }),
            Duration::from_secs(30),
        )?;
        *self.capabilities.lock_recover() = init;
        // The `launch` / `attach` response comes after `configurationDone`: carry on without waiting.
        let launched = self.raw_async(request, launch_args);
        self.wait_initialized(Duration::from_secs(60))?;
        for (path, list) in breakpoints {
            for (i, args) in self.breakpoint_requests(path, list).into_iter().enumerate() {
                let answer = self.raw_request("setBreakpoints", args, Duration::from_secs(15))?;
                // The first request carries the editor's path; a second one (lldb's relative path) is not reported.
                if i == 0 {
                    let sent = list.iter().map(|b| b.line).collect();
                    let _ = self.events.send(DapEvent::BreakpointsSet { path: path.clone(), sent, results: parse_bp_results(&answer) });
                }
            }
        }
        if !functions.is_empty() && self.supports("supportsFunctionBreakpoints") {
            let answer = self.raw_request("setFunctionBreakpoints", Self::function_args(functions), Duration::from_secs(15))?;
            let _ = self.events.send(DapEvent::FunctionBreakpointsSet(parse_bp_results(&answer)));
        }
        // Exception breakpoints: the preference (else the adapter's default), intersected with what the adapter offers.
        let available = self.exception_filters();
        if !available.is_empty() {
            let pref = self.exception_pref.lock_recover().clone();
            let chosen: Vec<String> = match pref {
                Some(p) => p.into_iter().filter(|f| available.iter().any(|(id, ..)| id == f)).collect(),
                None => available.iter().filter(|(.., d)| *d).map(|(id, ..)| id.clone()).collect(),
            };
            self.raw_request("setExceptionBreakpoints", json!({ "filters": chosen }), Duration::from_secs(15))?;
        }
        let supports_done = self.capabilities.lock_recover()["supportsConfigurationDoneRequest"].as_bool().unwrap_or(true);
        if supports_done {
            self.raw_request("configurationDone", json!({}), Duration::from_secs(30))?;
        }
        launched.recv_timeout(Duration::from_secs(120)).map_err(|_| crate::i18n::tf("{}: the program did not start", &[&request]))??;
        Ok(())
    }

    /// Exception filters the adapter offers: (id, name, enabled by default).
    pub fn exception_filters(&self) -> Vec<(String, String, bool)> {
        self.capabilities.lock_recover()["exceptionBreakpointFilters"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|f| {
                        Some((
                            f["filter"].as_str()?.to_string(),
                            f["label"].as_str().unwrap_or_else(|| f["filter"].as_str().unwrap_or("")).to_string(),
                            f["default"].as_bool().unwrap_or(false),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The user's preference before start (`begin` intersects it with what the adapter has and sends it).
    pub fn set_exception_pref(&self, pref: Option<Vec<String>>) {
        *self.exception_pref.lock_recover() = pref;
    }

    /// Change while running: no response awaited (reaches the adapter before the next `continue`).
    pub fn set_exception_filters(&self, filters: &[String]) {
        *self.exception_pref.lock_recover() = Some(filters.to_vec());
        self.report_failure("setExceptionBreakpoints", self.request_async("setExceptionBreakpoints", json!({ "filters": filters })));
    }

    pub fn set_root(&self, root: &str) {
        *self.root.lock_recover() = Some(root.trim_end_matches('/').to_string());
    }

    /// `setBreakpoints` requests for a file: the absolute path, plus the root-relative path for lldb.
    fn breakpoint_requests(&self, path: &str, bps: &[Breakpoint]) -> Vec<Value> {
        let mut out = vec![Self::breakpoints_args(path, bps)];
        let lldb = self.adapter_id.lock_recover().as_str() == "lldb-dap";
        let rel = self.root.lock_recover().as_deref().and_then(|r| path.strip_prefix(&format!("{r}/")).map(str::to_string));
        if let (true, Some(rel)) = (lldb, rel) {
            out.push(Self::breakpoints_args(&rel, bps));
        }
        out
    }

    /// The adapter asked for `startDebugging` (js-debug runs the real program in a child session):
    /// open a new connection to the same adapter, start it with the same breakpoints; later requests go to it.
    fn adopt_child(&self, request: String, configuration: Value) {
        let child = match self.connect_child() {
            Ok(c) => c,
            Err(e) => {
                let _ = self.events.send(DapEvent::Output {
                    category: "stderr".into(),
                    text: format!("{}\n", crate::i18n::tf("Could not open the debug session: {}", &[&e])),
                });
                return;
            }
        };
        *self.child.lock_recover() = Some(child.clone());
        let (id, bps, functions) = (self.adapter_id.lock_recover().clone(), self.breakpoints.lock_recover().clone(), self.functions.lock_recover().clone());
        if let Err(e) = child.begin(&id, &request, configuration, &bps, &functions) {
            let _ = self
                .events
                .send(DapEvent::Output { category: "stderr".into(), text: format!("{}\n", crate::i18n::tf("Could not start the debug session: {}", &[&e])) });
            let _ = self.events.send(DapEvent::Terminated);
        }
    }

    /// Send without awaiting a response: the request reaches the adapter before commands that follow it,
    /// like `continue` (sending from a background thread doesn't guarantee the order).
    /// The answer to the first request is reported as `BreakpointsSet` from a short-lived thread.
    pub fn set_breakpoints_async(&self, path: &str, bps: &[Breakpoint]) {
        self.remember(path, bps);
        let mut answers = self.breakpoint_requests(path, bps).into_iter().map(|args| self.request_async("setBreakpoints", args)).collect::<Vec<_>>();
        if answers.is_empty() {
            return;
        }
        let first = answers.swap_remove(0);
        let (events, path, sent) = (self.events.clone(), path.to_string(), bps.iter().map(|b| b.line).collect::<Vec<_>>());
        let _ = std::thread::Builder::new().name("dap-bp".into()).spawn(move || {
            let Some(results) = breakpoint_answer(&first, "setBreakpoints", sent.len(), ASYNC_ANSWER) else { return };
            let _ = events.send(DapEvent::BreakpointsSet { path, sent, results });
        });
    }

    /// Replace the function breakpoints while running (answer reported as `FunctionBreakpointsSet`).
    pub fn set_function_breakpoints_async(&self, functions: &[FunctionBreakpoint]) {
        *self.functions.lock_recover() = functions.to_vec();
        if !self.supports("supportsFunctionBreakpoints") {
            return;
        }
        let answer = self.request_async("setFunctionBreakpoints", Self::function_args(functions));
        let (events, sent) = (self.events.clone(), functions.len());
        let _ = std::thread::Builder::new().name("dap-fbp".into()).spawn(move || {
            let Some(results) = breakpoint_answer(&answer, "setFunctionBreakpoints", sent, ASYNC_ANSWER) else { return };
            let _ = events.send(DapEvent::FunctionBreakpointsSet(results));
        });
    }

    fn function_args(functions: &[FunctionBreakpoint]) -> Value {
        json!({ "breakpoints": functions.iter().map(FunctionBreakpoint::to_json).collect::<Vec<_>>() })
    }

    /// A capability flag of the adapter (of the child session when there is one).
    pub fn supports(&self, flag: &str) -> bool {
        match self.child() {
            Some(c) => c.supports(flag),
            None => self.capabilities.lock_recover()[flag].as_bool().unwrap_or(false),
        }
    }

    fn remember(&self, path: &str, bps: &[Breakpoint]) {
        let mut all = self.breakpoints.lock_recover();
        if bps.is_empty() {
            all.remove(path);
        } else {
            all.insert(path.to_string(), bps.to_vec());
        }
    }

    fn breakpoints_args(path: &str, bps: &[Breakpoint]) -> Value {
        // `lines` is for old adapters (deprecated but harmless).
        json!({ "source": { "path": path }, "breakpoints": bps.iter().map(Breakpoint::to_json).collect::<Vec<_>>(), "lines": bps.iter().map(|b| b.line).collect::<Vec<_>>() })
    }

    /// Threads of the program: (id, name).
    pub fn threads(&self) -> Vec<(i64, String)> {
        self.request("threads", json!({}), Duration::from_secs(10))
            .ok()
            .and_then(|r| {
                r["threads"].as_array().map(|a| a.iter().map(|t| (t["id"].as_i64().unwrap_or(0), t["name"].as_str().unwrap_or("thread").to_string())).collect())
            })
            .unwrap_or_default()
    }

    /// Data breakpoint info: (dataId, description). `reference`: the scope or object containing the variable.
    pub fn data_breakpoint_info(&self, reference: i64, name: &str) -> Result<(String, String), String> {
        let r = self.request("dataBreakpointInfo", json!({ "variablesReference": reference, "name": name }), Duration::from_secs(10))?;
        match r["dataId"].as_str() {
            Some(id) => Ok((id.to_string(), r["description"].as_str().unwrap_or(name).to_string())),
            None => Err(clip_message(r["description"].as_str().unwrap_or(crate::i18n::t("this value cannot be watched")))),
        }
    }

    /// Replace data breakpoints (the whole list): the program stops when the value changes.
    pub fn set_data_breakpoints(&self, data_ids: &[String]) -> Result<(), String> {
        let list: Vec<Value> = data_ids.iter().map(|id| json!({ "dataId": id, "accessType": "write" })).collect();
        let r = self.request("setDataBreakpoints", json!({ "breakpoints": list }), Duration::from_secs(10))?;
        if let Some(bad) = r["breakpoints"].as_array().and_then(|a| a.iter().find(|b| b["verified"].as_bool() == Some(false))) {
            return Err(clip_message(bad["message"].as_str().unwrap_or(crate::i18n::t("the debugger could not set the data breakpoint"))));
        }
        Ok(())
    }

    /// Without awaiting a response (order is kept: reaches the adapter before the next `continue`).
    pub fn set_data_breakpoints_async(&self, data_ids: &[String]) {
        let list: Vec<Value> = data_ids.iter().map(|id| json!({ "dataId": id, "accessType": "write" })).collect();
        self.report_failure("setDataBreakpoints", self.request_async("setDataBreakpoints", json!({ "breakpoints": list })));
    }

    pub fn supports_data_breakpoints(&self) -> bool {
        self.capabilities.lock_recover()["supportsDataBreakpoints"].as_bool().unwrap_or(false)
    }

    #[cfg(test)]
    pub fn stack_trace(&self, thread_id: i64) -> Result<Vec<Frame>, String> {
        Ok(self.stack_page(thread_id, 0, 50)?.0)
    }

    /// A page of a thread's stack and the total depth when the adapter knows it.
    pub fn stack_page(&self, thread_id: i64, start: usize, levels: usize) -> Result<(Vec<Frame>, Option<usize>), String> {
        let r = self.request("stackTrace", json!({ "threadId": thread_id, "startFrame": start, "levels": levels }), Duration::from_secs(15))?;
        Ok((parse_frames(&r), r["totalFrames"].as_u64().map(|n| n as usize)))
    }

    /// The places on `line` (1-based) of the file at `path` the program can be moved to (`gotoTargets`).
    pub fn goto_targets(&self, path: &str, line: u32) -> Result<Vec<i64>, String> {
        let r = self.request("gotoTargets", json!({ "source": { "path": path }, "line": line }), Duration::from_secs(15))?;
        Ok(r["targets"].as_array().map(|a| a.iter().filter_map(|t| t["id"].as_i64()).collect()).unwrap_or_default())
    }

    /// Move the paused thread to a target of `goto_targets` without running the code between (`goto`; the adapter then
    /// reports a stop).
    pub fn goto(&self, thread_id: i64, target_id: i64) -> Result<(), String> {
        self.request("goto", json!({ "threadId": thread_id, "targetId": target_id }), Duration::from_secs(15)).map(|_| ())
    }

    /// Restart the program from a frame (`restartFrame`; the adapter then reports a stop).
    pub fn restart_frame(&self, frame_id: i64) {
        self.report_failure("restartFrame", self.request_async("restartFrame", json!({ "frameId": frame_id })));
    }

    /// Change a variable in a scope or object; returns the value as the adapter shows it now.
    pub fn set_variable(&self, container: i64, name: &str, value: &str) -> Result<String, String> {
        let r = self.request("setVariable", json!({ "variablesReference": container, "name": name, "value": value }), Duration::from_secs(15))?;
        Ok(r["value"].as_str().unwrap_or(value).to_string())
    }

    /// Assign to an expression in a frame (adapters without `setVariable`).
    pub fn set_expression(&self, frame_id: Option<i64>, expression: &str, value: &str) -> Result<String, String> {
        let mut args = json!({ "expression": expression, "value": value });
        if let Some(f) = frame_id {
            args["frameId"] = json!(f);
        }
        let r = self.request("setExpression", args, Duration::from_secs(15))?;
        Ok(r["value"].as_str().unwrap_or(value).to_string())
    }

    /// Completions for the console input (`column` is the 1-based cursor column).
    pub fn completions(&self, frame_id: Option<i64>, text: &str, column: usize) -> Result<Vec<String>, String> {
        let mut args = json!({ "text": text, "column": column });
        if let Some(f) = frame_id {
            args["frameId"] = json!(f);
        }
        let r = self.request("completions", args, Duration::from_secs(5))?;
        Ok(r["targets"]
            .as_array()
            .map(|a| a.iter().filter_map(|t| t["text"].as_str().or(t["label"].as_str()).map(str::to_string)).collect())
            .unwrap_or_default())
    }

    pub fn scopes(&self, frame_id: i64) -> Result<Vec<Scope>, String> {
        Ok(parse_scopes(&self.request("scopes", json!({ "frameId": frame_id }), Duration::from_secs(15))?))
    }

    pub fn variables(&self, reference: i64) -> Result<Vec<Variable>, String> {
        Ok(parse_variables(&self.request("variables", json!({ "variablesReference": reference }), Duration::from_secs(15))?))
    }

    /// Only the named children (`filter: named`), for values whose elements are paged.
    pub fn named_variables(&self, reference: i64) -> Result<Vec<Variable>, String> {
        Ok(parse_variables(&self.request("variables", json!({ "variablesReference": reference, "filter": "named" }), Duration::from_secs(15))?))
    }

    /// A page of indexed children (array elements `start..start + count`).
    pub fn indexed_variables(&self, reference: i64, start: usize, count: usize) -> Result<Vec<Variable>, String> {
        let args = json!({ "variablesReference": reference, "filter": "indexed", "start": start, "count": count });
        Ok(parse_variables(&self.request("variables", args, Duration::from_secs(15))?))
    }

    /// Evaluate an expression (`context`: "repl", "watch", "hover"): (result, child reference).
    pub fn evaluate(&self, frame_id: Option<i64>, expression: &str, context: &str) -> Result<(String, i64), String> {
        let mut args = json!({ "expression": expression, "context": context });
        if let Some(f) = frame_id {
            args["frameId"] = json!(f);
        }
        let r = self.request("evaluate", args, Duration::from_secs(15))?;
        Ok((r["result"].as_str().unwrap_or_default().to_string(), r["variablesReference"].as_i64().unwrap_or(0)))
    }

    /// `continue`, `next`, `stepIn`, `stepOut`, `pause`.
    pub fn control(&self, command: &str, thread_id: i64) {
        self.report_failure(command, self.request_async(command, json!({ "threadId": thread_id })));
    }

    /// A request sent without waiting (a step, Continue, Pause): if the adapter refuses it or does not answer, the debug
    /// console says so, instead of the button seeming to do nothing.
    fn report_failure(&self, command: &str, answer: mpsc::Receiver<Result<Value, String>>) {
        let (events, name, alive) = (self.events.clone(), command.to_string(), self.alive.clone());
        let watcher = std::thread::Builder::new().name("dap-answer".into()).spawn(move || {
            if let Some(text) = failure_text(&answer, &name, ASYNC_ANSWER, &alive) {
                let _ = events.send(DapEvent::Output { category: "stderr".into(), text });
            }
        });
        if let Err(e) = watcher {
            crate::diagnostics::log::warn("debug", format_args!("cannot watch the answer to {command}: {e}"));
        }
    }

    /// Close the session: the program ends too; the adapter is killed if it doesn't exit shortly.
    pub fn stop(&self) {
        if let Some(c) = self.child.lock_recover().take() {
            c.stop();
        }
        if self.is_alive() {
            // `attach`: just detach, the program keeps running; `launch`: the program ends too.
            let _ = self.raw_request("disconnect", json!({ "terminateDebuggee": !self.attached.load(Ordering::Relaxed) }), Duration::from_secs(2));
        }
        if let Writer::Tcp(s) = &*self.writer {
            let _ = s.lock_recover().shutdown(std::net::Shutdown::Both);
        }
        if let Some((host, id)) = &self.proc {
            host.proc_kill(*id);
        }
        release_forward(&self.forward.lock_recover().take());
    }

    fn route(&self, msg: Value) {
        if std::env::var_os("CODEYARD_DAP_TRACE").is_some() {
            eprintln!("dap<- {}", msg.to_string().chars().take(400).collect::<String>());
        }
        match msg["type"].as_str() {
            Some("response") => {
                let Some(seq) = msg["request_seq"].as_i64() else { return };
                if let Some(tx) = self.pending.lock_recover().remove(&seq) {
                    let result = if msg["success"].as_bool().unwrap_or(false) {
                        Ok(msg.get("body").cloned().unwrap_or(Value::Null))
                    } else {
                        Err(clip_message(msg["message"].as_str().or(msg["body"]["error"]["format"].as_str()).unwrap_or(crate::i18n::t("request failed"))))
                    };
                    let _ = tx.send(result);
                }
            }
            Some("event") => {
                let b = &msg["body"];
                let ev = match msg["event"].as_str() {
                    Some("initialized") => {
                        *self.initialized.0.lock_recover() = true;
                        self.initialized.1.notify_all();
                        DapEvent::Initialized
                    }
                    Some("stopped") => DapEvent::Stopped {
                        thread_id: b["threadId"].as_i64().unwrap_or(0),
                        reason: b["reason"].as_str().unwrap_or("stopped").to_string(),
                        text: b["text"].as_str().or(b["description"].as_str()).map(str::to_string),
                    },
                    Some("continued") => DapEvent::Continued,
                    Some("output") => DapEvent::Output {
                        category: b["category"].as_str().unwrap_or("console").to_string(),
                        text: b["output"].as_str().unwrap_or_default().to_string(),
                    },
                    Some("terminated") => DapEvent::Terminated,
                    Some("exited") => DapEvent::Exited(b["exitCode"].as_i64().unwrap_or(0) as i32),
                    Some("breakpoint") => DapEvent::BreakpointChanged(parse_bp_result(&b["breakpoint"])),
                    Some("thread") => DapEvent::Thread { thread_id: b["threadId"].as_i64().unwrap_or(0), started: b["reason"].as_str() == Some("started") },
                    Some("capabilities") => {
                        if let (Some(new), Value::Object(caps)) = (b["capabilities"].as_object(), &mut *self.capabilities.lock_recover()) {
                            caps.extend(new.clone());
                        }
                        DapEvent::Capabilities
                    }
                    _ => return,
                };
                let _ = self.events.send(ev);
            }
            // Request from the adapter: `startDebugging` and `runInTerminal` are supported; others don't go unanswered.
            Some("request") => {
                let command = msg["command"].as_str().unwrap_or_default();
                // Only when it was offered: whatever is on the other end of the adapter's connection must not be able to
                // run a program by asking (a TCP adapter's port is reachable by other users of the machine).
                let offered = self.terminal.load(Ordering::Relaxed);
                let terminal = (command == "runInTerminal" && offered).then(|| TerminalRequest::parse(&msg["arguments"])).flatten();
                let ok = (command == "startDebugging" && self.addr.is_some()) || terminal.is_some();
                if let Some(t) = terminal {
                    let _ = self.events.send(DapEvent::RunInTerminal(t));
                }
                self.writer.send(&json!({
                    "seq": 0, "type": "response", "request_seq": msg["seq"], "success": ok, "command": command,
                    "message": if ok { Value::Null } else { json!("not supported") },
                }));
                if ok && command == "startDebugging" {
                    let (request, configuration) =
                        (msg["arguments"]["request"].as_str().unwrap_or("launch").to_string(), msg["arguments"]["configuration"].clone());
                    if let Some(me) = self.me.upgrade() {
                        let _ = std::thread::Builder::new().name("dap-child".into()).spawn(move || me.adopt_child(request, configuration));
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn parse_frames(body: &Value) -> Vec<Frame> {
    body["stackFrames"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|f| Frame {
                    id: f["id"].as_i64().unwrap_or(0),
                    name: f["name"].as_str().unwrap_or("?").to_string(),
                    // Frames without source give a fake path ("/usr/lib/dyld`_dyld_start") or keep the content
                    // in the adapter (sourceReference > 0): neither is an openable file.
                    path: f["source"]["path"]
                        .as_str()
                        .filter(|p| {
                            (p.starts_with('/') || p.as_bytes().get(1) == Some(&b':'))
                                && !p.contains('`')
                                && f["source"]["sourceReference"].as_i64().unwrap_or(0) == 0
                        })
                        .map(str::to_string),
                    line: f["line"].as_u64().unwrap_or(0) as u32,
                    column: f["column"].as_u64().unwrap_or(1) as u32,
                    can_restart: f["canRestart"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_scopes(body: &Value) -> Vec<Scope> {
    body["scopes"]
        .as_array()
        .map(|a| {
            a.iter().map(|s| Scope { name: s["name"].as_str().unwrap_or("?").to_string(), reference: s["variablesReference"].as_i64().unwrap_or(0) }).collect()
        })
        .unwrap_or_default()
}

pub fn parse_variables(body: &Value) -> Vec<Variable> {
    body["variables"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| Variable {
                    name: v["name"].as_str().unwrap_or("?").to_string(),
                    value: v["value"].as_str().unwrap_or_default().to_string(),
                    ty: v["type"].as_str().map(str::to_string),
                    reference: v["variablesReference"].as_i64().unwrap_or(0),
                    evaluate_name: v["evaluateName"].as_str().map(str::to_string),
                    indexed: v["indexedVariables"].as_u64().unwrap_or(0) as usize,
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "dap_tests.rs"]
pub(crate) mod tests;
