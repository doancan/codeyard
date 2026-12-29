//! Waiting for the answer to a request: how long, and what an unanswered one may have done.

use super::*;

impl RemoteHost {
    pub(super) fn request_reply(&self, req: Request, waiter: Waiter, rx: mpsc::Receiver<Response>) -> Result<Response> {
        let limit = call_timeout(&req, self.shared.call_limit_millis.load(Ordering::Relaxed));
        let changes = changes_files(&req);
        let id = self.start(req, waiter)?;
        // From here the request is out: a change may be made whether or not its answer arrives.
        match rx.recv_timeout(limit) {
            Ok(response) => Ok(response),
            Err(mpsc::RecvTimeoutError::Disconnected) if changes => Err(HostError::Uncertain(format!(
                "the connection was lost before the change was confirmed; check the files before retrying ({})",
                self.disconnected()
            ))),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(self.disconnected()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Serialize abandonment with route(): either remove the waiter
                // before the reply arrives, or accept the reply it just sent.
                let mut waiters = self.shared.waiters.locked();
                waiters.remove(&id);
                if let Ok(response) = rx.try_recv() {
                    return Ok(response);
                }
                let late = format!("the agent did not answer within {}", wait_text(limit));
                Err(if changes {
                    HostError::Uncertain(format!("{late}; the change may still be made, check the files before retrying"))
                } else {
                    HostError::Op(proto::Error::Other(late))
                })
            }
        }
    }

    /// Copies are cancellable mutations: after stopping, wait for the agent to
    /// remove its staging entry instead of reporting a completed cancellation early.
    pub(super) fn copy_call(&self, req: Request, cancel: Option<&AtomicBool>) -> Result<Response> {
        if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(HostError::Op(proto::Error::Cancelled));
        }
        let limit = call_timeout(&req, self.shared.call_limit_millis.load(Ordering::Relaxed));
        let started = std::time::Instant::now();
        let (tx, rx) = mpsc::channel();
        let id = self.start(req, Waiter::Once(tx))?;
        let mut stopping = None;
        loop {
            if stopping.is_none() && (started.elapsed() >= limit || cancel.is_some_and(|c| c.load(Ordering::Acquire))) {
                self.cancel(id);
                stopping = Some(std::time::Instant::now());
            }
            match rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(response) => return Ok(response),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(HostError::Uncertain("the connection was lost during the copy; inspect the source and destination before retrying".into()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if stopping.is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(5)) {
                self.shared.waiters.locked().remove(&id);
                return Err(HostError::Uncertain("the copy has not confirmed cancellation; inspect the source and destination before retrying".into()));
            }
        }
    }
}

/// A request that changes files: once sent, an unanswered one may still have been carried out.
pub(super) fn changes_files(req: &Request) -> bool {
    matches!(
        req,
        Request::Write { .. }
            | Request::WriteNew { .. }
            | Request::CreateFile { .. }
            | Request::CreateDir { .. }
            | Request::Rename { .. }
            | Request::Delete { .. }
            | Request::DeleteUnchanged { .. }
            | Request::SetAside { .. }
    )
}

/// A wait as people say it: whole seconds, or milliseconds below one.
pub(super) fn wait_text(limit: std::time::Duration) -> String {
    if limit >= std::time::Duration::from_secs(1) { format!("{} seconds", limit.as_secs()) } else { format!("{} ms", limit.as_millis()) }
}

/// Longest wait per request: ordinary file ops get 2 minutes; large-output or long jobs (commands,
/// big file scans) get more, in line with the agent's own limits (10 minutes).
pub(super) fn call_timeout(req: &Request, override_millis: u64) -> std::time::Duration {
    if override_millis > 0 {
        return std::time::Duration::from_millis(override_millis);
    }
    match req {
        Request::Exec { .. } | Request::LineIndex { .. } | Request::ReadLines { .. } | Request::Copy { .. } => std::time::Duration::from_secs(15 * 60),
        _ => std::time::Duration::from_secs(120),
    }
}
