//! Background loading of the active workspace's SQL completion metadata.

use codeyard_extension::prelude::Context;

use crate::driver::{self, Object, Request, Source, SqlCatalog};
use crate::query_control::QueryControl;
use crate::{VIEW, workspace};

#[derive(Debug, Default)]
pub(crate) struct CatalogCache {
    cached: Option<Cached>,
    pending: Option<Pending>,
    next_ticket: u64,
}

#[derive(Debug)]
struct Cached {
    priority: Option<Object>,
    metadata: SqlCatalog,
}

#[derive(Debug)]
struct Pending {
    ticket: u64,
    priority: Option<Object>,
    control: QueryControl,
}

impl CatalogCache {
    pub(crate) fn metadata(&self) -> Option<&SqlCatalog> {
        self.cached.as_ref().map(|cached| &cached.metadata)
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.control.cancel();
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.cancel();
        self.cached = None;
    }

    fn begin(&mut self, priority: Option<&Object>, force: bool) -> Option<(u64, QueryControl)> {
        if self.pending.as_ref().is_some_and(|pending| pending.priority.as_ref() == priority) {
            return None;
        }
        self.cancel();
        if !force && self.cached.as_ref().is_some_and(|cached| !cached.metadata.truncated || cached.priority.as_ref() == priority) {
            return None;
        }

        let ticket = self.next_ticket;
        self.next_ticket = self.next_ticket.wrapping_add(1);
        let control = QueryControl::default();
        self.pending = Some(Pending { ticket, priority: priority.cloned(), control: control.clone() });
        Some((ticket, control))
    }

    fn take(&mut self, ticket: u64) -> Option<Pending> {
        if self.pending.as_ref()?.ticket == ticket { self.pending.take() } else { None }
    }
}

impl Drop for CatalogCache {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Queue a read-only catalog load and leave the current suggestions available.
pub(crate) fn schedule(ctx: &Context, force: bool) -> bool {
    let Some((job, loading_changed)) = workspace(|active| {
        let priority = active.object().cloned();
        let cache = &mut active.completion_catalog;
        let was_loading = cache.is_loading();
        let job = cache.begin(priority.as_ref(), force).map(|(ticket, control)| Load {
            generation: active.generation,
            source: active.source.clone(),
            priority,
            ticket,
            control,
        });
        (job, was_loading != cache.is_loading())
    }) else {
        return false;
    };

    if loading_changed || job.is_some() {
        ctx.invalidate(VIEW);
    }
    let Some(job) = job else { return false };
    let context = *ctx;
    ctx.background(async move { job.complete(&context, force).await });
    true
}

struct Load {
    generation: u64,
    source: Source,
    priority: Option<Object>,
    ticket: u64,
    control: QueryControl,
}

impl Load {
    async fn complete(self, ctx: &Context, manual: bool) {
        let request = Request::new("sql-catalog").background();
        let request = if let Some(priority) = &self.priority { request.object(priority) } else { request };
        let metadata = self.control.run(driver::run(ctx, &self.source, request)).await.ok().and_then(|response| response.sql_catalog);
        let finished = workspace(|active| {
            if active.generation != self.generation || !same_source(&active.source, &self.source) {
                return None;
            }
            let applicable = active.object() == self.priority.as_ref();
            let cache = &mut active.completion_catalog;
            let pending = cache.take(self.ticket)?;
            let ready = metadata.is_some();
            if applicable && let Some(metadata) = metadata {
                cache.cached = Some(Cached { priority: pending.priority, metadata });
            }
            Some((applicable, ready))
        })
        .flatten();
        if let Some((applicable, ready)) = finished {
            ctx.invalidate(VIEW);
            if manual && applicable {
                ctx.notice(if ready { "SQL completion catalog refreshed." } else { "Could not refresh the SQL completion catalog." });
            }
        }
    }
}

fn same_source(left: &Source, right: &Source) -> bool {
    match (left, right) {
        (Source::Server(left), Source::Server(right)) => left == right,
        (
            Source::File { uri: left_uri, root: left_root, remote: left_remote, host_id: left_host },
            Source::File { uri: right_uri, root: right_root, remote: right_remote, host_id: right_host },
        ) => (left_uri, left_root, left_remote, left_host) == (right_uri, right_root, right_remote, right_host),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(name: &str) -> Object {
        Object { schema: "public".into(), name: name.into(), kind: "table".into() }
    }

    #[test]
    fn superseded_tickets_cannot_replace_metadata_after_a_priority_round_trip() {
        let mut cache = CatalogCache::default();
        let a = object("a");
        let b = object("b");
        let (first, _) = cache.begin(Some(&a), false).unwrap();
        assert!(cache.begin(Some(&a), true).is_none());
        let (second, _) = cache.begin(Some(&b), false).unwrap();
        let (third, _) = cache.begin(Some(&a), false).unwrap();
        assert!(cache.take(first).is_none());
        assert!(cache.take(second).is_none());
        assert!(cache.take(third).is_some());
        assert!(!cache.is_loading());
    }

    #[test]
    fn preserves_completed_metadata_during_refresh_failure_and_cancel() {
        let a = object("a");
        let b = object("b");
        let mut cache = CatalogCache::default();
        cache.cached = Some(Cached { priority: Some(a.clone()), metadata: SqlCatalog::default() });
        assert!(cache.begin(Some(&b), false).is_none());
        let (refresh, _) = cache.begin(Some(&b), true).unwrap();
        assert!(cache.take(refresh).is_some());
        assert!(cache.metadata().is_some());
        let (cancelled, _) = cache.begin(Some(&a), true).unwrap();
        cache.cancel();
        assert!(cache.take(cancelled).is_none());
        assert!(cache.metadata().is_some());
        cache.invalidate();
        assert!(cache.metadata().is_none());
        let (fresh, _) = cache.begin(Some(&a), false).unwrap();
        assert_ne!(cancelled, fresh);
    }
}
