//! What the view shows while the extension works: `Acting` while a click, submit or command is being handled (a second one is ignored), and `Busy` only while a database request runs, never while a picker or confirmation waits.

use codeyard_extension::prelude::Context;

use crate::{SESSION, VIEW};

/// Held for the whole of one user action. Pickers and confirmations open inside it without showing progress.
pub(crate) struct Acting<'a>(&'a Context);

impl<'a> Acting<'a> {
    /// `None` while another action is still being handled.
    pub(crate) fn start(ctx: &'a Context) -> Option<Self> {
        SESSION.with(|session| {
            let mut session = session.borrow_mut();
            if session.acting || session.busy {
                return None;
            }
            session.acting = true;
            session.fresh_action = true;
            session.status_from_action = false;
            Some(Self(ctx))
        })
    }
}

impl Drop for Acting<'_> {
    fn drop(&mut self) {
        SESSION.with(|session| {
            let mut session = session.borrow_mut();
            session.acting = false;
            session.fresh_action = false;
            session.active_query = None;
            session.cancelling = false;
        });
        self.0.invalidate(VIEW);
    }
}

/// Held while one database request runs inside an action. The first in an action clears the previous error and status.
pub(crate) struct Busy<'a>(Option<&'a Context>);

impl<'a> Busy<'a> {
    pub(crate) fn start(ctx: &'a Context, operation: &'static str) -> Self {
        let started = SESSION.with(|session| {
            let mut session = session.borrow_mut();
            if !session.acting || session.busy {
                return false;
            }
            if session.fresh_action {
                session.fresh_action = false;
                session.error = None;
                session.failed = false;
                if !session.status_from_action {
                    session.status = None;
                }
            }
            session.busy = true;
            session.operation = operation;
            #[cfg(test)]
            {
                session.busy_starts += 1;
            }
            true
        });
        if started {
            ctx.invalidate(VIEW);
        }
        Self(started.then_some(ctx))
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let Some(ctx) = self.0 else { return };
        SESSION.with(|session| session.borrow_mut().busy = false);
        ctx.invalidate(VIEW);
    }
}

/// The progress label for a driver operation.
pub(crate) fn progress_label(operation: &str) -> &'static str {
    match operation {
        "data" => "Loading rows…",
        "query" | "explain" => "Running query…",
        "apply" | "import-csv" | "import-jsonl" => "Applying changes…",
        _ => "Working…",
    }
}

/// Stop the running query: the button says so at once and cannot be pressed again. Without a running query it does nothing.
pub(crate) fn cancel_query(ctx: &Context) {
    let Some(query) = SESSION.with(|session| {
        let mut session = session.borrow_mut();
        let query = session.active_query.as_ref().map(|(query, _)| query.clone())?;
        session.cancelling = true;
        Some(query)
    }) else {
        return;
    };
    ctx.invalidate(VIEW);
    query.cancel();
}

/// Hide the error banner. A failed load keeps its Retry.
pub(crate) fn dismiss_error(ctx: &Context) {
    if SESSION.with(|session| session.borrow_mut().error.take()).is_some() {
        ctx.invalidate(VIEW);
    }
}
