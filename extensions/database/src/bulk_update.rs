use std::collections::{BTreeMap, BTreeSet};

use codeyard_extension::prelude::{Context, Error, InputOptions, PickItem, PickOptions, Result};

use crate::driver::{Cell, CellKind, Change, Grid};
use crate::view;

const MAX_VALUE_BYTES: usize = 1024;

pub(crate) struct BulkUpdate {
    pub key_columns: Vec<String>,
    pub changes: Vec<Change>,
}

struct Column<'a> {
    data_type: &'a str,
    nullable: bool,
    primary_order: Option<usize>,
    generated: bool,
}

pub(crate) async fn choose(ctx: &Context, metadata: &Grid, grid: &Grid, rows: &[usize], visible_columns: Option<&[usize]>) -> Result<Option<BulkUpdate>> {
    if rows.is_empty() {
        return Ok(None);
    }
    let metadata = column_metadata(metadata)?;
    let grid_columns: BTreeMap<_, _> = grid.columns.iter().enumerate().map(|(index, name)| (name.as_str(), index)).collect();
    if grid_columns.len() != grid.columns.len() || grid_columns.keys().any(|name| !metadata.contains_key(name)) {
        return Err(incomplete_metadata());
    }
    let mut ordered_keys: Vec<_> = metadata.iter().filter_map(|(&name, column)| column.primary_order.map(|position| (position, name))).collect();
    ordered_keys.sort_unstable();
    if ordered_keys.is_empty() {
        return Err(incomplete_primary_key());
    }
    if ordered_keys.iter().enumerate().any(|(index, &(position, _))| position != index + 1) {
        return Err(incomplete_metadata());
    }
    let keys: Vec<_> = ordered_keys
        .into_iter()
        .map(|(_, name)| grid_columns.get(name).map(|&index| (name, index)).ok_or_else(incomplete_primary_key))
        .collect::<Result<_>>()?;

    let row_indices: BTreeSet<_> = rows.iter().copied().collect();
    let mut selected = Vec::with_capacity(row_indices.len());
    let mut seen_keys = BTreeSet::new();
    for index in row_indices {
        let row = grid
            .rows
            .get(index)
            .filter(|row| row.len() == grid.columns.len())
            .ok_or_else(|| Error::Invalid("A selected row has an incomplete preview. Refresh the table and choose the rows again.".into()))?;
        if keys.iter().any(|&(_, column)| row[column].kind != CellKind::Text || !valid_text(&row[column].text)) {
            return Err(incomplete_primary_key());
        }
        let identity: Vec<_> = keys.iter().map(|&(_, column)| row[column].text.as_str()).collect();
        if !seen_keys.insert(identity) {
            return Err(Error::Invalid("Selected rows share a primary key. Refresh the table and choose the rows again.".into()));
        }
        selected.push(row);
    }

    let targets: Vec<_> = grid
        .columns
        .iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let column = metadata.get(name.as_str())?;
            (visible_columns.is_none_or(|visible| visible.contains(&index))
                && column.primary_order.is_none()
                && !column.generated
                && selected.iter().all(|row| complete_target(&row[index])))
            .then_some((index, name, column))
        })
        .collect();
    if targets.is_empty() {
        return Err(Error::Invalid("No visible writable column has a complete value in every selected row.".into()));
    }

    let items = targets.iter().map(|(_, name, column)| PickItem {
        label: view::label(name),
        detail: (!column.data_type.is_empty()).then(|| view::label(column.data_type)),
        picked: false,
    });
    let options = PickOptions { title: Some("Choose a column for the selected rows".into()), ..Default::default() };
    let Some(choice) = ctx.quick_pick(items, options).await? else { return Ok(None) };
    let Some(&(target, name, column)) = targets.get(choice) else {
        return Err(Error::Invalid("The column chosen for the change is no longer available.".into()));
    };
    let Some(replacement) = replacement_value(ctx, name, column.nullable).await? else { return Ok(None) };
    let changes = selected
        .into_iter()
        .map(|row| {
            let mut original: BTreeMap<_, _> = keys.iter().map(|&(name, index)| (name.to_owned(), row[index].clone())).collect();
            original.insert(name.clone(), row[target].clone());
            Change::Update { column: name.clone(), original, replacement: replacement.clone() }
        })
        .collect();
    let key_columns = keys.into_iter().map(|(name, _)| name.to_owned()).collect();
    Ok(Some(BulkUpdate { key_columns, changes }))
}

fn column_metadata(metadata: &Grid) -> Result<BTreeMap<&str, Column<'_>>> {
    if metadata.more_rows
        || metadata.hidden_columns > 0
        || metadata.rows.is_empty()
        || metadata.columns.iter().collect::<BTreeSet<_>>().len() != metadata.columns.len()
    {
        return Err(incomplete_metadata());
    }
    let headers = ["Column", "Type", "Nullable", "PK order", "Generated"].map(|header| metadata.columns.iter().position(|column| column == header));
    let [Some(name), Some(data_type), Some(nullable), Some(primary), Some(generated)] = headers else {
        return Err(incomplete_metadata());
    };
    let mut columns = BTreeMap::new();
    for row in &metadata.rows {
        if row.len() != metadata.columns.len() {
            return Err(incomplete_metadata());
        }
        let fields = [name, data_type, nullable, primary, generated].map(|index| &row[index]);
        if fields.iter().any(|cell| cell.kind != CellKind::Text || cell.text.contains('\0')) {
            return Err(incomplete_metadata());
        }
        let [name, data_type, nullable, primary, generated] = fields.map(|cell| cell.text.as_str());
        if name.is_empty() || columns.contains_key(name) {
            return Err(incomplete_metadata());
        }
        let nullable = yes_or_no(nullable).ok_or_else(incomplete_metadata)?;
        let generated = if generated.is_empty() { false } else { yes_or_no(generated).ok_or_else(incomplete_metadata)? };
        let primary_order = if primary.is_empty() {
            None
        } else {
            let position = primary.parse::<usize>().ok().filter(|&value| value > 0 && value.to_string() == primary).ok_or_else(incomplete_metadata)?;
            Some(position)
        };
        columns.insert(name, Column { data_type, nullable, primary_order, generated });
    }
    Ok(columns)
}

async fn replacement_value(ctx: &Context, column: &str, nullable: bool) -> Result<Option<Cell>> {
    let choices = if nullable { &["Enter value", "Set NULL"][..] } else { &["Enter value"][..] };
    let options = PickOptions { title: Some(format!("Value for {}", view::label(column))), ..Default::default() };
    match ctx.quick_pick(choices.iter().copied(), options).await? {
        Some(0) => {
            let options = InputOptions { prompt: Some("Replacement value".into()), ..Default::default() };
            let Some(text) = ctx.input(options).await? else { return Ok(None) };
            if !valid_text(&text) {
                return Err(Error::Invalid("Enter up to 1024 UTF-8 bytes without NUL characters.".into()));
            }
            Ok(Some(Cell { kind: CellKind::Text, text }))
        }
        Some(1) if nullable => Ok(Some(Cell { kind: CellKind::Null, text: String::new() })),
        None => Ok(None),
        _ => Err(Error::Invalid("The selected replacement is no longer available.".into())),
    }
}

fn yes_or_no(value: &str) -> Option<bool> {
    if value.eq_ignore_ascii_case("yes") {
        Some(true)
    } else if value.eq_ignore_ascii_case("no") {
        Some(false)
    } else {
        None
    }
}

fn valid_text(value: &str) -> bool {
    value.len() <= MAX_VALUE_BYTES && !value.contains('\0')
}

fn complete_target(cell: &Cell) -> bool {
    match cell.kind {
        CellKind::Text => valid_text(&cell.text),
        CellKind::Null => cell.text.is_empty(),
        CellKind::Blob | CellKind::Truncated => false,
    }
}

fn incomplete_metadata() -> Error {
    Error::Invalid("Changing several rows needs complete column metadata.".into())
}

fn incomplete_primary_key() -> Error {
    Error::Invalid("Changing several rows needs a complete primary key for every selected row.".into())
}
