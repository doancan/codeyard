//! The view's key bindings (`codeyard-extension.toml`, `when = "view == 'codeyard.database.database'"`): new query tab,
//! close query tab, refresh and apply. Each runs as the click it stands for. Run needs none: the SQL editor's own
//! submit (Cmd/Ctrl+Enter, Cmd/Ctrl+Shift+Enter at the cursor) runs it, and Escape in the view cancels.

use codeyard_extension::prelude::{Context, Result};

use crate::{Pane, SESSION, activity, finish, keep_workspace_alive, persist_query_drafts};

pub(crate) fn register(ctx: &Context) {
    ctx.command("new-query-tab", async |ctx, _| run(&ctx, "new-query-tab").await);
    ctx.command("close-query-tab", async |ctx, _| run(&ctx, "close-query-tab").await);
    ctx.command("refresh", async |ctx, _| run(&ctx, "refresh").await);
    ctx.command("apply-changes", async |ctx, _| run(&ctx, "apply").await);
}

async fn run(ctx: &Context, click: &'static str) -> Result<()> {
    let state = SESSION.with(|session| {
        let session = session.borrow();
        let workspace = session.connections.active()?;
        Some((session.diagnostics.is_some(), workspace.pane, !workspace.changes.is_empty()))
    });
    let Some((report_open, pane, staged)) = state else {
        ctx.notice("Open a connection in Database Manager first.");
        return Ok(());
    };
    if report_open {
        return Ok(());
    }
    let Some(_acting) = activity::Acting::start(ctx) else { return Ok(()) };
    // Apply confirms what it applies, so outside the review the key opens the review first.
    let click = if click == "apply" && staged && pane != Pane::Review { "review-edits" } else { click };
    finish(crate::handle_click(ctx, Some(click)).await);
    persist_query_drafts(ctx);
    keep_workspace_alive(ctx);
    Ok(())
}
