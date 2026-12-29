//! The byte streams of an agent connection: a pipe, or the stdio of a child process (`ssh`).

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use super::{HostError, Locked, Result};

/// The two ends of an agent connection (ssh process or pipe).
pub struct Transport {
    pub r: Box<dyn Read + Send>,
    pub w: Box<dyn Write + Send>,
    pub child: Option<Child>,
    pub stderr: Arc<Mutex<String>>,
    /// The other end is the agent's `--attach` bridge started by a remote shell: what the shell printed comes first, then
    /// [`proto::ATTACH_SYNC`], then the frames.
    pub attach_sync: bool,
}

impl Transport {
    pub fn pipes(r: Box<dyn Read + Send>, w: Box<dyn Write + Send>) -> Self {
        Transport { r, w, child: None, stderr: Arc::default(), attach_sync: false }
    }

    /// This transport's reader starts with what a remote shell printed and [`proto::ATTACH_SYNC`] (the `--attach` bridge).
    pub fn bridged(self) -> Self {
        Transport { attach_sync: true, ..self }
    }
}

/// Establishes a new connection (called again on reconnect).
pub type Connector = Arc<dyn Fn() -> Result<Transport> + Send + Sync>;

/// Start a child process as the connection (stdio + stderr capture).
pub fn spawn_transport(mut cmd: Command) -> Result<Transport> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| HostError::Disconnected(format!("could not start: {e}")))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(HostError::Disconnected("could not start: stdio was not piped".into()));
    };
    let stderr: Arc<Mutex<String>> = Arc::default();
    if let Some(mut err) = child.stderr.take() {
        let buf = stderr.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 1024];
            while let Ok(n) = err.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut b = buf.locked();
                b.push_str(&String::from_utf8_lossy(&chunk[..n]));
                // Only the last 4 KB: enough for the error message.
                if b.len() > 4096 {
                    let cut = b.len() - 4096;
                    let cut = (cut..b.len()).find(|&i| b.is_char_boundary(i)).unwrap_or(b.len());
                    b.drain(..cut);
                }
            }
        });
    }
    Ok(Transport { r: Box::new(stdout), w: Box::new(stdin), child: Some(child), stderr, attach_sync: false })
}
