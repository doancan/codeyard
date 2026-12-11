//! The staged changes as plain rows: what happens, to which row, and what the value was and becomes.

use crate::driver::{Cell, Change};
use crate::view::grid_cell_text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReviewRow {
    pub op: &'static str,
    pub key: String,
    pub column: String,
    pub old: String,
    pub new: String,
}

/// One row per changed column. An update of several columns of one row gives several rows.
pub(crate) fn rows(changes: &[Change]) -> Vec<ReviewRow> {
    let mut rows = Vec::new();
    for change in changes {
        match change {
            Change::Update { column, original, replacement } => rows.push(ReviewRow {
                op: "Update",
                key: row_key(original, Some(column)),
                column: column.clone(),
                old: original.get(column).map(grid_cell_text).unwrap_or_default(),
                new: grid_cell_text(replacement),
            }),
            Change::Insert { values } => {
                rows.extend(values.iter().map(|(column, value)| ReviewRow {
                    op: "Insert",
                    key: "new row".into(),
                    column: column.clone(),
                    old: String::new(),
                    new: grid_cell_text(value),
                }));
            }
            Change::Delete { original } => rows.push(ReviewRow {
                op: "Delete",
                key: row_key(original, None),
                column: String::new(),
                old: original.iter().map(|(column, value)| format!("{column}={}", grid_cell_text(value))).collect::<Vec<_>>().join(", "),
                new: String::new(),
            }),
        }
    }
    rows
}

/// The row's `id` when it has one, else its first column other than the one being changed.
fn row_key(original: &std::collections::BTreeMap<String, Cell>, changed: Option<&String>) -> String {
    let key = original.iter().find(|(column, _)| column.eq_ignore_ascii_case("id")).or_else(|| original.iter().find(|(column, _)| Some(*column) != changed));
    key.map_or_else(|| "row".into(), |(column, value)| format!("{column}={}", grid_cell_text(value)))
}
