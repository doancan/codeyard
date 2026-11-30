//! Inline-value insert drafts based on the native driver's column metadata.

use std::collections::{BTreeMap, BTreeSet};

use codeyard_extension::prelude::{Context, Error, InputOptions, PickItem, PickOptions, Result};

use crate::driver::{Cell, CellKind, Grid, RowInspection};
use crate::view;

const MAX_VALUE_BYTES: usize = 1024;

pub(crate) struct DuplicateValues {
    pub(crate) values: BTreeMap<String, Cell>,
    pub(crate) unavailable: usize,
}

struct Column<'a> {
    name: &'a str,
    data_type: &'a str,
    nullable: bool,
    default: &'a Cell,
    complete_type: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Form {
    Insert,
    Duplicate,
}

/// Seed an insert draft with complete, reusable values from a live row inspection.
pub(crate) fn duplicate_values(metadata: &Grid, inspection: &RowInspection) -> Result<DuplicateValues> {
    let columns = writable_columns(metadata, Form::Duplicate)?;
    let mut inspected = BTreeMap::new();
    for field in &inspection.columns {
        if inspected.insert(field.name.as_str(), field).is_some() {
            return Err(Error::Invalid("The inspected row has ambiguous column names.".into()));
        }
    }
    let mut values = BTreeMap::new();
    let mut unavailable = 0;
    for column in columns {
        let Some(field) = inspected.get(column.name) else {
            unavailable += 1;
            continue;
        };
        if field.identity {
            continue;
        }
        if field.truncated
            || field.duplicate_lossy
            || !column.complete_type
            || column.data_type != field.data_type
            || field.kind == CellKind::Null && field.bytes != 0
        {
            unavailable += 1;
            continue;
        }
        let value = Cell { kind: field.kind, text: field.text.clone() };
        if column.accepts(&value) {
            values.insert(column.name.to_owned(), value);
        } else {
            unavailable += 1;
        }
    }
    Ok(DuplicateValues { values, unavailable })
}

/// Update the draft in place. The caller can retain it after dismissal or a host error.
/// Returns true only when the user chooses to review the draft, including a default-only row.
pub(crate) async fn choose_insert(ctx: &Context, metadata: &Grid, draft: &mut BTreeMap<String, Cell>) -> Result<bool> {
    let columns = writable_columns(metadata, Form::Insert)?;
    let writable_names: BTreeSet<_> = columns.iter().map(|column| column.name).collect();
    loop {
        let unavailable: Vec<_> = draft.keys().filter(|name| !writable_names.contains(name.as_str())).cloned().collect();
        let invalid = unavailable.len() + columns.iter().filter(|column| draft.get(column.name).is_some_and(|value| !column.accepts(value))).count();
        let detail = if invalid == 0 { format!("{} explicit values", draft.len()) } else { format!("Resolve {invalid} unavailable or invalid values first") };
        let review = PickItem { label: "Review draft".into(), detail: Some(detail), picked: false };
        let available = columns.iter().map(|column| column.choice(draft.get(column.name)));
        let stale =
            unavailable.iter().map(|name| PickItem { label: view::label(name), detail: Some("Column unavailable · Remove from draft".into()), picked: false });
        let items = std::iter::once(review).chain(available).chain(stale);
        let options = PickOptions { title: Some("Insert row".into()), placeholder: Some("Choose a column or review the draft".into()), ..Default::default() };
        let Some(index) = ctx.quick_pick(items, options).await? else { return Ok(false) };
        let Some(index) = index.checked_sub(1) else {
            if invalid == 0 {
                return Ok(true);
            }
            ctx.notice("Remove or replace the unavailable or invalid values before reviewing this draft.");
            continue;
        };
        if let Some(column) = columns.get(index) {
            edit_value(ctx, column, draft).await?;
        } else if let Some(name) = unavailable.get(index - columns.len()) {
            let options = PickOptions { title: Some(format!("Remove the unavailable column {} from this draft?", view::label(name))), ..Default::default() };
            if ctx.quick_pick(["Keep in draft", "Remove value"], options).await? == Some(1) {
                draft.remove(name);
            }
        } else {
            return Ok(false);
        }
    }
}

async fn edit_value(ctx: &Context, column: &Column<'_>, draft: &mut BTreeMap<String, Cell>) -> Result<()> {
    let choices = ["Enter value", "Use database default", "Set NULL"];
    let choices = if column.nullable { &choices[..] } else { &choices[..2] };
    let options = PickOptions { title: Some(format!("Value for {}", view::label(column.name))), ..Default::default() };
    let choice = ctx.quick_pick(choices.iter().copied(), options).await?;
    if choice == Some(1) {
        draft.remove(column.name);
        return Ok(());
    }
    if !matches!(choice, Some(0) | Some(2)) || (choice == Some(2) && !column.nullable) {
        return Ok(());
    }
    let value = if choice == Some(2) {
        Cell { kind: CellKind::Null, text: String::new() }
    } else {
        let value = draft.get(column.name).filter(|cell| cell.kind == CellKind::Text).map(|cell| cell.text.clone());
        let options = InputOptions { prompt: Some(format!("Enter a value for {}", view::label(column.name))), value, ..Default::default() };
        let Some(text) = ctx.input(options).await? else { return Ok(()) };
        if !valid_text(&text) {
            ctx.notice(format!("Enter up to {MAX_VALUE_BYTES} UTF-8 bytes without NUL characters."));
            return Ok(());
        }
        Cell { kind: CellKind::Text, text }
    };
    draft.insert(column.name.to_owned(), value);
    Ok(())
}

fn valid_text(text: &str) -> bool {
    text.len() <= MAX_VALUE_BYTES && !text.contains('\0')
}

impl Column<'_> {
    fn accepts(&self, value: &Cell) -> bool {
        match value.kind {
            CellKind::Text => valid_text(&value.text),
            CellKind::Null => self.nullable && value.text.is_empty(),
            CellKind::Blob | CellKind::Truncated => false,
        }
    }

    fn choice(&self, value: Option<&Cell>) -> PickItem {
        let state = match value {
            Some(cell) if !self.accepts(cell) => "Value no longer valid · Replace or use database default".to_owned(),
            Some(cell) if cell.kind == CellKind::Null => "NULL".to_owned(),
            Some(cell) if cell.text.is_empty() => "Empty text".to_owned(),
            Some(cell) => format!("Text {:?}", view::label(&cell.text)),
            None if self.default.kind == CellKind::Null => "Database default".to_owned(),
            None => format!("Database default ({})", view::label(&self.default.text)),
        };
        let detail = if self.data_type.is_empty() { state } else { format!("{} · {state}", view::label(self.data_type)) };
        PickItem { label: view::label(self.name), detail: Some(detail), picked: false }
    }
}

fn writable_columns(metadata: &Grid, form: Form) -> Result<Vec<Column<'_>>> {
    let duplicate = form == Form::Duplicate;
    if duplicate && (metadata.more_rows || metadata.hidden_columns != 0 || metadata.columns.iter().collect::<BTreeSet<_>>().len() != metadata.columns.len()) {
        return Err(invalid_duplicate_metadata());
    }
    let headers = ["Column", "Type", "Nullable", "Default", "PK order", "Generated"].map(|header| metadata.columns.iter().position(|column| column == header));
    let [Some(name), Some(data_type), Some(nullable), Some(default), Some(primary), Some(generated)] = headers else {
        return Err(Error::Invalid("Column metadata is missing fields needed to prepare a row insert.".into()));
    };
    let mut result = Vec::new();
    let mut names = BTreeSet::new();
    for row in &metadata.rows {
        let [Some(name), Some(data_type), Some(nullable), Some(default), Some(primary), Some(generated)] =
            [name, data_type, nullable, default, primary, generated].map(|index| row.get(index))
        else {
            return Err(Error::Invalid("Column metadata is incomplete for this table.".into()));
        };
        let non_key = primary.kind == CellKind::Text && primary.text.is_empty();
        let writable = generated.kind == CellKind::Text && (generated.text.is_empty() || generated.text.eq_ignore_ascii_case("no"));
        let nullable_yes = nullable.text.eq_ignore_ascii_case("yes");
        if duplicate {
            let key_order = primary.kind == CellKind::Text
                && primary.text.bytes().all(|byte| byte.is_ascii_digit())
                && primary.text.parse::<usize>().is_ok_and(|ordinal| ordinal != 0);
            if row.len() != metadata.columns.len()
                || name.kind != CellKind::Text
                || name.text.contains('\0')
                || !names.insert(name.text.as_str())
                || !(non_key || key_order)
                || !(writable || generated.kind == CellKind::Text && generated.text.eq_ignore_ascii_case("yes"))
                || nullable.kind != CellKind::Text
                || !(nullable_yes || nullable.text.eq_ignore_ascii_case("no"))
                || !matches!(data_type.kind, CellKind::Text | CellKind::Truncated)
            {
                return Err(invalid_duplicate_metadata());
            }
        }
        if name.kind == CellKind::Text && writable && (!duplicate || non_key) {
            result.push(Column {
                name: &name.text,
                data_type: &data_type.text,
                nullable: nullable_yes && non_key,
                default,
                complete_type: data_type.kind == CellKind::Text,
            });
        }
    }
    Ok(result)
}

fn invalid_duplicate_metadata() -> Error {
    Error::Invalid("Column metadata is incomplete or ambiguous for duplicating this row.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::InspectedColumn;

    fn text(text: &str) -> Cell {
        Cell { kind: CellKind::Text, text: text.into() }
    }

    fn null() -> Cell {
        Cell { kind: CellKind::Null, text: String::new() }
    }

    fn metadata(columns: &[(&str, &str, &str, &str)]) -> Grid {
        Grid {
            columns: ["Column", "Type", "Nullable", "Default", "PK order", "Generated"].map(str::to_owned).to_vec(),
            rows: columns
                .iter()
                .map(|&(name, nullable, primary, generated)| vec![text(name), text("TEXT"), text(nullable), null(), text(primary), text(generated)])
                .collect(),
            more_rows: false,
            hidden_columns: 0,
        }
    }

    fn field(name: &str, value: Cell) -> InspectedColumn {
        InspectedColumn {
            name: name.into(),
            data_type: "TEXT".into(),
            kind: value.kind,
            bytes: value.text.len() as u64,
            text: value.text,
            truncated: false,
            identity: false,
            duplicate_lossy: false,
        }
    }

    #[test]
    fn duplicate_preserves_only_complete_safe_non_key_values() {
        let metadata = metadata(&[
            ("first_key", "No", "1", ""),
            ("second_key", "No", "2", ""),
            ("generated", "Yes", "", "Yes"),
            ("sequence", "No", "", ""),
            ("empty", "No", "", ""),
            ("optional", "Yes", "", ""),
            ("utf16", "No", "", ""),
            ("limit", "No", "", ""),
            ("oversize", "Yes", "", ""),
            ("required", "No", "", ""),
            ("binary", "Yes", "", ""),
            ("partial", "Yes", "", ""),
            ("wrong_type", "Yes", "", ""),
            ("lossy", "Yes", "", ""),
            ("missing", "Yes", "", ""),
        ]);
        let limit = "é".repeat(512);
        let inspection = RowInspection {
            columns: vec![
                field("first_key", text("alpha")),
                field("second_key", text("beta")),
                field("generated", text("value")),
                InspectedColumn { identity: true, ..field("sequence", text("42")) },
                field("empty", text("")),
                field("optional", null()),
                InspectedColumn { bytes: 2, ..field("utf16", text("猫")) },
                field("limit", text(&limit)),
                field("oversize", text(&format!("{limit}x"))),
                field("required", null()),
                field("binary", Cell { kind: CellKind::Blob, text: "ab".into() }),
                InspectedColumn { truncated: true, ..field("partial", text("prefix")) },
                InspectedColumn { data_type: "INTEGER".into(), ..field("wrong_type", text("42")) },
                InspectedColumn { duplicate_lossy: true, ..field("lossy", text("42")) },
            ],
            hidden_columns: 1,
        };
        let draft = duplicate_values(&metadata, &inspection).unwrap();
        assert_eq!(
            draft.values,
            BTreeMap::from([("empty".into(), text("")), ("optional".into(), null()), ("utf16".into(), text("猫")), ("limit".into(), text(&limit))])
        );
        assert_eq!(draft.unavailable, 7);
    }

    #[test]
    fn duplicate_rejects_ambiguous_or_malformed_metadata() {
        let empty = RowInspection { columns: vec![], hidden_columns: 0 };
        let good = metadata(&[("id", "No", "1", ""), ("body", "Yes", "", "")]);
        let unknown_pk = metadata(&[("body", "Yes", "?", "")]);
        let duplicate_name = metadata(&[("body", "Yes", "", "Yes"), ("body", "Yes", "", "")]);
        let mut duplicate_header = good.clone();
        duplicate_header.columns[2] = "Column".into();
        for metadata in [duplicate_name, duplicate_header, unknown_pk] {
            assert!(duplicate_values(&metadata, &empty).is_err());
        }
        let inspection = RowInspection { columns: vec![field("body", text("first")), field("body", text("second"))], hidden_columns: 0 };
        assert!(duplicate_values(&good, &inspection).is_err());
    }
}
