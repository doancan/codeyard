//! `Host::exec_cancellable` for a connection: the command is stopped on the agent when the caller gives up on it.

use super::*;

/// How often a waiting call looks at its cancel flag.
const CANCEL_POLL: std::time::Duration = std::time::Duration::from_millis(50);

impl RemoteHost {
    /// `request_reply` for an exec that also ends when `cancel` is set. Ending it (by the flag, or by the call's time limit)
    /// tells the agent to stop the command and returns at once, without waiting for its answer. An agent from before exec
    /// could be cancelled answers the cancel and keeps the command running until it ends by itself; its late answer finds no
    /// waiter and is dropped.
    pub(super) fn exec_call(&self, req: Request, cancel: &AtomicBool) -> Result<Response> {
        if cancel.load(Ordering::Acquire) {
            return Err(HostError::Op(proto::Error::Cancelled));
        }
        let limit = call_timeout(&req, self.shared.call_limit_millis.load(Ordering::Relaxed));
        let started = std::time::Instant::now();
        let (tx, rx) = mpsc::channel();
        let id = self.start(req, Waiter::Once(tx))?;
        loop {
            match rx.recv_timeout(CANCEL_POLL) {
                Ok(response) => return Ok(response),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(self.disconnected()),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let cancelled = cancel.load(Ordering::Acquire);
            if !cancelled && started.elapsed() < limit {
                continue;
            }
            self.cancel(id);
            // Serialize with route(): either the waiter goes before the answer arrives, or the answer that just came is used.
            let mut waiters = self.shared.waiters.locked();
            waiters.remove(&id);
            if let Ok(response) = rx.try_recv() {
                return Ok(response);
            }
            return Err(if cancelled {
                HostError::Op(proto::Error::Cancelled)
            } else {
                HostError::Op(proto::Error::Other(format!("the agent did not answer within {}", wait_text(limit))))
            });
        }
    }
}
