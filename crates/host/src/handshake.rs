//! The first exchange on a new connection: say hello, wait (bounded) for the agent's reply, and clean up the ssh child when
//! it never comes.

use std::io::{BufReader, BufWriter, Read, Write};
use std::process::Child;
use std::sync::{Arc, Mutex, mpsc};

use proto::{Frame, HostInfo, Request, Response};

use crate::{HostError, Locked, Result, Transport};

/// Handshake result: info, reader, writer, child process and stderr log.
type Handshake = (HostInfo, BufReader<Box<dyn Read + Send>>, BufWriter<Box<dyn Write + Send>>, Option<Child>, Arc<Mutex<String>>);

/// Longest wait for the handshake reply, so a reconnect loop can't hang forever when ssh connects but the agent
/// never answers.
const HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Longest wait for what ssh says when it ends: its output closes a moment before the reason has been read.
const REASON_LAG: std::time::Duration = std::time::Duration::from_millis(200);

/// [`HANDSHAKE_TIMEOUT`]; tests shorten it with `CODEYARD_HANDSHAKE_TIMEOUT_SECS`.
fn handshake_timeout() -> std::time::Duration {
    std::env::var("CODEYARD_HANDSHAKE_TIMEOUT_SECS").ok().and_then(|v| v.parse::<u64>().ok()).map_or(HANDSHAKE_TIMEOUT, std::time::Duration::from_secs)
}

/// Handshake on a new connection: (info, reader, writer). On failure the child is killed and reaped so failed
/// attempts don't leave zombie ssh processes.
pub(crate) fn handshake(t: Transport, session: Option<&str>) -> Result<Handshake> {
    let Transport { r, w, mut child, stderr, attach_sync } = t;
    let disconnected = |m: String| {
        let tail = stderr.locked().trim().to_string();
        HostError::Disconnected(if tail.is_empty() { m } else { format!("{m}\n{tail}") })
    };
    let has_child = child.is_some();
    let ended = |m: String| {
        let started = std::time::Instant::now();
        while has_child && stderr.locked().trim().is_empty() && started.elapsed() < REASON_LAG {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        disconnected(m)
    };
    let mut w = BufWriter::new(w);
    let hello = Request::Hello { client_version: proto::VERSION, session: session.map(str::to_string) };
    let outcome = (|| {
        proto::write_frame(&mut w, &Frame { id: 1, body: hello }).map_err(|e| disconnected(e.to_string()))?;
        // Read on its own thread: on timeout the child is killed and the read ends with EOF.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(r);
            let frame = match attach_sync.then(|| skip_to_attach_sync(&mut r)) {
                Some(Err(e)) => Err(e),
                _ => proto::read_frame::<Response>(&mut r),
            };
            let _ = tx.send((r, frame));
        });
        let limit = handshake_timeout();
        let (r, frame) = match rx.recv_timeout(limit) {
            Ok(v) => v,
            Err(_) => return Err(disconnected(format!("the agent did not answer within {} seconds", limit.as_secs()))),
        };
        match frame {
            Ok(Some(Frame { body: Response::Hello(info), .. })) => Ok((info, r)),
            Ok(Some(Frame { body: Response::Error(e), .. })) => Err(HostError::Op(e)),
            Ok(Some(other)) => Err(disconnected(format!("unexpected response: {:?}", other.body))),
            Ok(None) => Err(ended("the agent closed the connection".into())),
            Err(e) => Err(ended(e.to_string())),
        }
    })();
    match outcome {
        Ok((info, r)) => Ok((info, r, w, child, stderr)),
        Err(e) => {
            if let Some(c) = child.as_mut() {
                let _ = c.kill();
                let _ = c.wait();
            }
            Err(e)
        }
    }
}

/// Most a remote shell may print before the `--attach` bridge starts (a login banner, `nvm` notices).
pub(crate) const SHELL_NOISE_LIMIT: usize = 64 * 1024;

/// Read past what the remote shell printed up to and including [`proto::ATTACH_SYNC`].
pub(crate) fn skip_to_attach_sync(r: &mut impl Read) -> std::io::Result<()> {
    let sync = proto::ATTACH_SYNC;
    let mut seen = Vec::new();
    let mut byte = [0u8; 1];
    while !seen.ends_with(sync) {
        if seen.len() >= SHELL_NOISE_LIMIT + sync.len() {
            let start = String::from_utf8_lossy(&seen[..seen.len().min(200)]).into_owned();
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("the server printed more than {} KB before the agent started, beginning with: {start:?}", SHELL_NOISE_LIMIT / 1024),
            ));
        }
        if r.read(&mut byte)? == 0 {
            let printed = String::from_utf8_lossy(&seen).trim().chars().take(200).collect::<String>();
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                if printed.is_empty() {
                    "the agent closed the connection".to_string()
                } else {
                    format!("the agent closed the connection after the server printed: {printed:?}")
                },
            ));
        }
        seen.push(byte[0]);
    }
    Ok(())
}
