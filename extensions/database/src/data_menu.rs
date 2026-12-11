//! The Data Actions menu, in groups: View, then Copy and Export, then Import, then Rows. The quick pick has no
//! separators, so the destructive items come last and carry their group's name.

use codeyard_extension::prelude::{Context, Result};

use crate::{Pane, Workspace, pick_action, query_files, table_view_source, workspace};

type Action = (&'static str, &'static str);

pub(crate) async fn data_action(ctx: &Context) -> Result<Option<&'static str>> {
    let Some(actions) = workspace(|workspace| actions(ctx, workspace)) else { return Ok(None) };
    pick_action(ctx, "Data actions", &actions).await
}

fn actions(ctx: &Context, workspace: &Workspace) -> Vec<Action> {
    let mut view = Vec::new();
    let mut export = vec![("csv", "Copy displayed page as CSV")];
    let mut import = Vec::new();
    let mut rows = Vec::new();
    let mut destructive = Vec::new();

    let writable_table = workspace.source.allows_writes() && workspace.object().is_some_and(|object| object.kind == "table");
    let data_grid = workspace.grid.as_ref().filter(|_| workspace.pane == Pane::Data);
    if data_grid.is_some_and(|grid| !grid.columns.is_empty() && workspace.data_column_indices(grid).is_none_or(|columns| !columns.is_empty()))
        && !workspace.selected_data_rows.is_empty()
    {
        export.push(("copy-selected-data-rows", "Copy selected rows as CSV"));
        if query_files::available(ctx, &workspace.source) {
            export.push(("save-selected-data-rows", "Save selected rows as CSV…"));
        }
    }
    let matching = |format| match (workspace.browse.filters.is_empty(), workspace.browse.sorts.is_empty(), format) {
        (false, _, "csv") => Some(("export-matching-csv", "Export all matching rows to CSV…")),
        (true, false, "csv") => Some(("export-matching-csv", "Export in current sort order to CSV…")),
        (false, _, _) => Some(("export-matching-jsonl", "Export all matching rows to JSON Lines…")),
        (true, false, _) => Some(("export-matching-jsonl", "Export in current sort order to JSON Lines…")),
        _ => None,
    };
    let visible_columns = workspace.columns_for_visible_export().is_some();
    export.push(("export-csv", "Export entire object to CSV…"));
    export.extend(matching("csv"));
    if visible_columns {
        export.push(("export-visible-csv", "Export visible columns to CSV…"));
    }
    export.push(("export-jsonl", "Export entire object to JSON Lines…"));
    export.extend(matching("jsonl"));
    if visible_columns {
        export.push(("export-visible-jsonl", "Export visible columns to JSON Lines…"));
    }

    if writable_table {
        if workspace.edit_enabled && workspace.changes.is_empty() {
            import.extend([("preview-import-csv", "Review CSV import…"), ("preview-import-jsonl", "Review JSON Lines import…")]);
        } else if !workspace.edit_enabled {
            rows.push(("enable-edits", "Enable row edits…"));
        }
    }
    if workspace.object().is_some() && table_view_source(ctx, &workspace.source).is_some() {
        view.push(("table-views", "Saved table views…"));
    }
    if workspace.can_edit_multiple_rows() {
        rows.push(("update-multiple-rows", "Update multiple rows…"));
        destructive.push(("delete-multiple-rows", "Rows: Delete multiple rows…"));
    }
    if let Some(grid) = data_grid {
        let projection = workspace.data_column_indices(grid);
        let shown = workspace.filtered_data_rows(grid, projection.as_deref()).as_ref().map_or(grid.rows.len(), Vec::len);
        let single_row_available = shown > 0 && workspace.selected_data_rows.len() <= 1;
        if grid.columns.len() > 1 || projection.is_some() && !grid.columns.is_empty() {
            view.push(("choose-columns", "Choose columns…"));
        }
        if projection.is_some() {
            view.push(("reset-columns", "Show all columns"));
        }
        if let Some(object) = workspace.object() {
            if object.kind == "table" && single_row_available {
                view.push(("inspect-row", "Inspect row…"));
            }
            view.push(("count-rows", "Count rows"));
            let has_draft = workspace.insert_drafts.contains_key(object);
            if workspace.editable_data_table().is_some() {
                if single_row_available {
                    rows.push(("edit-row", "Edit row…"));
                }
                rows.push(("insert-row", if has_draft { "Resume row draft…" } else { "Add row…" }));
                if single_row_available {
                    if !grid.columns.is_empty() && projection.as_ref().is_none_or(|columns| !columns.is_empty()) && !has_draft {
                        rows.push(("duplicate-row", "Duplicate row…"));
                    }
                    destructive.insert(0, ("delete-row", "Rows: Delete row…"));
                }
            }
            if has_draft {
                destructive.push(("discard-insert-draft", "Rows: Discard row draft"));
            }
        }
    }
    [view, export, import, rows, destructive].concat()
}
