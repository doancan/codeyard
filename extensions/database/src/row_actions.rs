//! Row actions within reach: Add, Edit and Delete in the data toolbar while row edits are on, and the same actions in
//! each row's menu (right click or Shift+F10), which sends `row-action` with the rows it applies to.

use std::collections::BTreeSet;

use codeyard_extension::prelude::{Context, Result, Tone, Value, ui};

use crate::{Pane, SESSION, Workspace};

const READ_ONLY: &str = "Read-only. Turn on row edits from the access menu to change rows.";
const SELECT_ONE: &str = "Select one row.";

/// Add Row…, Edit Row… and Delete Row while the table takes row edits; otherwise, where row edits can be turned on, how to do it.
pub(crate) fn toolbar(workspace: &Workspace, busy: bool, api14: bool) -> Option<ui::Node> {
    let object = workspace.object().filter(|object| object.kind == "table")?;
    if workspace.editable_data_table().is_none() {
        return (workspace.source.allows_writes() && !workspace.edit_enabled).then(|| ui::text(READ_ONLY).tone(Tone::Muted).into());
    }
    let has_draft = workspace.insert_drafts.contains_key(object);
    let one_row = workspace.selected_data_rows.len() == 1;
    let needs_one = |button: ui::El<ui::kind::Button>| {
        let button = button.disabled(busy || !one_row);
        if api14 && !one_row { button.hint(SELECT_ONE) } else { button }
    };
    Some(
        ui::row()
            .gap(1)
            .child(ui::button("insert-row", if has_draft { "Resume Row Draft…" } else { "Add Row…" }).icon("plus").disabled(busy))
            .child(needs_one(ui::button("edit-row", "Edit Row…")))
            .child(needs_one(ui::button("delete-row", "Delete Row").tone(Tone::Danger)))
            .into(),
    )
}

/// The actions in each row's menu of the data table. Send them only to a host with API 1.4. The host sends an action for
/// every selected row, so while more than one row is selected only Copy Rows (which copies them all) is offered: Inspect,
/// Edit and Delete act on one row.
pub(crate) fn declared(workspace: &Workspace) -> Vec<ui::Choice> {
    let Some(object) = workspace.object() else { return Vec::new() };
    if workspace.selected_data_rows.len() > 1 {
        return vec![ui::Choice::new("copy-row", "Copy Rows")];
    }
    let mut actions = Vec::new();
    if object.kind == "table" {
        actions.push(ui::Choice::new("inspect", "Inspect Row"));
    }
    actions.push(ui::Choice::new("copy-row", "Copy Row"));
    if workspace.editable_data_table().is_some() {
        actions.extend([ui::Choice::new("edit-row", "Edit Row…"), ui::Choice::new("delete-row", "Delete Row")]);
    }
    actions
}

/// The rows of the data grid that `keys` name and that are shown (a find on the page hides some). A key that names no such row is left out.
pub(crate) fn shown_rows(workspace: &Workspace, keys: &[Value]) -> BTreeSet<usize> {
    let Some(grid) = &workspace.grid else { return BTreeSet::new() };
    let columns = workspace.data_column_indices(grid);
    let visible = workspace.filtered_data_rows(grid, columns.as_deref());
    keys.iter()
        .filter_map(|key| {
            let key = key.as_str()?;
            let index = key.parse::<usize>().ok()?;
            (index < grid.rows.len() && key == index.to_string() && visible.as_ref().is_none_or(|rows| rows.binary_search(&index).is_ok())).then_some(index)
        })
        .collect()
}

/// A `row-action` on the data table `table`: its rows become the selection, then the action runs as its toolbar or menu item does.
/// An event for a table no longer on screen, or for rows no longer shown, does nothing.
pub(crate) async fn run(ctx: &Context, table: &str, event: &Value) -> Result<()> {
    let click = match event.pointer("/row-action/action").and_then(Value::as_str) {
        Some("inspect") => "inspect-row",
        Some("copy-row") => "copy-selected-data-rows",
        Some("edit-row") => "edit-row",
        Some("delete-row") => "delete-row",
        _ => return Ok(()),
    };
    let keys = event.pointer("/row-action/rows").and_then(Value::as_array).cloned().unwrap_or_default();
    let selected = SESSION.with(|session| {
        let mut session = session.borrow_mut();
        if table != format!("grid-{}", session.table_key) {
            return false;
        }
        let Some(workspace) = session.connections.active_mut() else { return false };
        if workspace.pane != Pane::Data {
            return false;
        }
        let rows = shown_rows(workspace, &keys);
        if rows.is_empty() {
            return false;
        }
        workspace.selected_data_rows = rows.into_iter().collect();
        workspace.row = match workspace.selected_data_rows.as_slice() {
            [index] => Some(*index),
            _ => None,
        };
        true
    });
    if !selected {
        return Ok(());
    }
    crate::handle_click(ctx, Some(click)).await
}
