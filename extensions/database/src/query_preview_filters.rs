//! Picker workflow for filtering a loaded SQL result preview.

use codeyard_extension::prelude::{Context, InputOptions, PickItem, PickOptions, Result};

use crate::query_tabs::{MAX_PREVIEW_FILTERS, PreviewFilter, PreviewFilterOperator};
use crate::{pick_action, view};

pub(crate) async fn choose(ctx: &Context, columns: &[(usize, String)], current: &[PreviewFilter]) -> Result<Option<Vec<PreviewFilter>>> {
    let mut next = current.to_vec();
    let mut edit = None;
    if !current.is_empty() {
        let mut actions = Vec::with_capacity(4);
        if current.len() < MAX_PREVIEW_FILTERS {
            actions.push(("add", "Add"));
        }
        actions.extend([("edit", "Edit"), ("remove", "Remove"), ("clear", "Clear all")]);
        match pick_action(ctx, "Filter preview rows", &actions).await? {
            Some("add") => {}
            Some("edit") => {
                let Some(index) = pick_filter(ctx, "Choose a preview filter to edit", columns, current).await? else { return Ok(None) };
                edit = Some(index);
            }
            Some("remove") => {
                let Some(index) = pick_filter(ctx, "Choose a preview filter to remove", columns, current).await? else { return Ok(None) };
                next.remove(index);
                return Ok(Some(next));
            }
            Some("clear") => return Ok(Some(Vec::new())),
            _ => return Ok(None),
        }
    }
    let previous = edit.map(|index| &current[index]);
    let Some(filter) = choose_filter(ctx, columns, previous).await? else { return Ok(None) };
    if let Some(index) = edit {
        next[index] = filter;
    } else {
        next.push(filter);
    }
    Ok(Some(next))
}

fn picker(title: &str) -> PickOptions {
    PickOptions { title: Some(title.into()), ..Default::default() }
}

async fn pick_filter(ctx: &Context, title: &str, columns: &[(usize, String)], filters: &[PreviewFilter]) -> Result<Option<usize>> {
    let entries = filters
        .iter()
        .enumerate()
        .filter_map(|(position, filter)| {
            let (_, name) = columns.iter().find(|(index, _)| *index == filter.column)?;
            let duplicate = columns.iter().filter(|(_, other)| other == name).nth(1).is_some();
            Some((
                position,
                PickItem {
                    label: summary(filter, name, duplicate),
                    detail: Some(format!("Filter {} · Column {}", position + 1, filter.column + 1)),
                    ..Default::default()
                },
            ))
        })
        .collect::<Vec<_>>();
    Ok(ctx.quick_pick(entries.iter().map(|(_, item)| item.clone()), picker(title)).await?.and_then(|index| entries.get(index)).map(|(position, _)| *position))
}

async fn choose_filter(ctx: &Context, columns: &[(usize, String)], previous: Option<&PreviewFilter>) -> Result<Option<PreviewFilter>> {
    let columns_picker =
        columns.iter().map(|(index, name)| PickItem { label: view::label(name), detail: Some(format!("Column {}", index + 1)), ..Default::default() });
    let Some((column, name)) = ctx.quick_pick(columns_picker, picker("Filter preview column")).await?.and_then(|index| columns.get(index)) else {
        return Ok(None);
    };
    let operators = PreviewFilterOperator::ALL;
    let Some(operator) = ctx
        .quick_pick(operators.iter().map(|operator| operator.label()), picker("Preview filter operator"))
        .await?
        .and_then(|index| operators.get(index).copied())
    else {
        return Ok(None);
    };
    let term = if operator.needs_term() {
        let value = previous.filter(|filter| filter.column == *column && filter.operator == operator).and_then(|filter| filter.term.clone());
        let options = InputOptions {
            title: Some("Preview filter value".into()),
            prompt: Some(format!("Value for {} · Column {}", view::label(name), column + 1)),
            value,
            ..Default::default()
        };
        let Some(value) = ctx.input(options).await? else { return Ok(None) };
        Some(value)
    } else {
        None
    };
    operator.validate_term(term.as_deref())?;
    Ok(Some(PreviewFilter { column: *column, operator, term }))
}

pub(crate) fn summary(filter: &PreviewFilter, column: &str, duplicate: bool) -> String {
    fn clipped(value: &str) -> String {
        value.char_indices().nth(47).map_or_else(|| value.into(), |(end, _)| format!("{}…", &value[..end]))
    }
    let name = clipped(&view::label(column));
    let name = if duplicate { format!("{name} (column {})", filter.column + 1) } else { name };
    let operator = filter.operator.label().to_ascii_lowercase();
    match filter.term.as_deref() {
        Some(term) => {
            let visible = if term.trim().is_empty() { clipped(term) } else { clipped(&view::label(term)) };
            format!("{name} {operator} {visible:?}")
        }
        None => format!("{name} {operator}"),
    }
}
