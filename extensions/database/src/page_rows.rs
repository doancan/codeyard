use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use codeyard_extension::prelude::{Context, Error, PickItem, PickOptions, Result};

use crate::driver::{Cell, CellKind, Grid};
use crate::view;

pub(crate) async fn select(
    ctx: &Context,
    grid: &Grid,
    page_offset: usize,
    selected: &[usize],
    visible_rows: Option<&[usize]>,
    visible_columns: Option<&[usize]>,
    title: &str,
) -> Result<Option<Vec<usize>>> {
    let rows: Cow<'_, [usize]> = match visible_rows {
        Some(rows) => {
            let mut seen = BTreeSet::new();
            if rows.iter().any(|&row| row >= grid.rows.len() || !seen.insert(row)) {
                return Err(invalid_selection());
            }
            Cow::Borrowed(rows)
        }
        None => Cow::Owned((0..grid.rows.len()).collect()),
    };
    if rows.is_empty() {
        return Ok(None);
    }
    if page_offset.checked_add(grid.rows.len()).is_none() {
        return Err(invalid_selection());
    }
    let columns: Vec<_> = visible_columns.map_or_else(|| (0..grid.columns.len().min(3)).collect(), |columns| columns.iter().take(3).copied().collect());
    if columns.is_empty() || columns.iter().any(|&column| column >= grid.columns.len()) {
        return Err(invalid_selection());
    }
    let items = rows.iter().map(|&index| {
        let row = &grid.rows[index];
        let detail = columns
            .iter()
            .filter_map(|&column| {
                let cell = row.get(column)?;
                let name = preview_label(&grid.columns[column], 24);
                let value = match cell.kind {
                    CellKind::Null => "NULL".into(),
                    CellKind::Blob => "BLOB".into(),
                    CellKind::Truncated => format!("{} (truncated)", preview_label(&cell.text, 32)),
                    CellKind::Text if cell.text.is_empty() => "\"\"".into(),
                    CellKind::Text => preview_label(&cell.text, 32),
                };
                Some(format!("{name} = {value}"))
            })
            .collect::<Vec<_>>()
            .join(" · ");
        PickItem { label: format!("Row {}", page_offset + index + 1), detail: (!detail.is_empty()).then_some(detail), picked: selected.contains(&index) }
    });
    let options = PickOptions { title: Some(title.into()), ..Default::default() };
    let mut indices = ctx.quick_pick_many(items, options).await?;
    if indices.is_empty() {
        return Ok(None);
    }
    indices.sort_unstable();
    indices.dedup();
    let physical = indices.into_iter().map(|index| rows.get(index).copied().ok_or_else(invalid_selection)).collect::<Result<_>>()?;
    Ok(Some(physical))
}

fn invalid_selection() -> Error {
    Error::Invalid("Choose rows from the currently displayed page.".into())
}

pub(crate) fn matching_rows(grid: &Grid, columns: Option<&[usize]>, phrase: &str) -> Option<Vec<usize>> {
    matching_rows_literal(grid, columns, phrase.trim())
}

/// Query filters keep intentional whitespace in otherwise nonblank search phrases.
pub(crate) fn matching_rows_literal(grid: &Grid, columns: Option<&[usize]>, phrase: &str) -> Option<Vec<usize>> {
    if phrase.trim().is_empty() {
        return None;
    }
    let search = phrase.to_lowercase();
    let matches_cell = |cell: &Cell| view::grid_cell_text(cell).to_lowercase().contains(&search);
    let matches = grid
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, cells)| {
            let cells = &cells[..cells.len().min(grid.columns.len())];
            match columns {
                Some(visible) => visible.iter().filter_map(|&column| cells.get(column)).any(matches_cell),
                None => cells.iter().any(matches_cell),
            }
            .then_some(index)
        })
        .collect();
    Some(matches)
}

pub(crate) fn complete_row(grid: &Grid, index: usize) -> Result<BTreeMap<String, Cell>> {
    let row = grid.rows.get(index).ok_or_else(incomplete_row)?;
    if grid.hidden_columns > 0
        || grid.columns.is_empty()
        || row.len() != grid.columns.len()
        || grid.columns.iter().any(String::is_empty)
        || row.iter().any(|cell| !matches!(cell.kind, CellKind::Text | CellKind::Null))
    {
        return Err(incomplete_row());
    }
    let original: BTreeMap<_, _> = grid.columns.iter().cloned().zip(row.iter().cloned()).collect();
    if original.len() != grid.columns.len() {
        return Err(incomplete_row());
    }
    Ok(original)
}

fn incomplete_row() -> Error {
    Error::Invalid("Deleting a row requires a complete preview of all its values.".into())
}

fn preview_label(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let mut result: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    view::label(&result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_filter_trims_search_and_matches_only_rendered_visible_cells() {
        let text = |value: &str| Cell { kind: CellKind::Text, text: value.into() };
        let grid = Grid {
            columns: vec!["visible".into(), "hidden".into()],
            rows: vec![
                vec![text("no"), text("Café")],
                vec![text("CAFÉ"), text("other"), text("surplus")],
                vec![text("café 10%"), text("other")],
                vec![Cell { kind: CellKind::Null, text: String::new() }],
            ],
            more_rows: true,
            hidden_columns: 1,
        };
        assert_eq!(matching_rows(&grid, Some(&[0, 2]), " café "), Some(vec![1, 2]));
        assert_eq!(matching_rows(&grid, None, " café "), Some(vec![0, 1, 2]));
        assert_eq!(matching_rows(&grid, Some(&[0]), "10%"), Some(vec![2]));
        assert_eq!(matching_rows(&grid, None, "NULL"), Some(vec![3]));
        assert_eq!(matching_rows(&grid, None, "surplus"), Some(vec![]));
        assert_eq!(matching_rows(&grid, None, " \t"), None);
    }

    #[test]
    fn complete_snapshot_requires_one_exact_cell_for_each_column() {
        let complete = Grid {
            columns: vec!["id".into(), "memo".into()],
            rows: vec![vec![Cell { kind: CellKind::Text, text: String::new() }, Cell { kind: CellKind::Null, text: String::new() }]],
            more_rows: false,
            hidden_columns: 0,
        };
        let snapshot = complete_row(&complete, 0).unwrap();
        assert_eq!(snapshot["id"], complete.rows[0][0]);
        assert_eq!(snapshot["memo"], complete.rows[0][1]);
        assert!(complete_row(&complete, 1).is_err());

        let mut duplicate = complete.clone();
        duplicate.columns = vec!["id".into(), "id".into()];
        let hidden = Grid { hidden_columns: 1, ..complete.clone() };
        let mut ragged = complete.clone();
        ragged.rows[0].pop();
        let mut unprovable = complete;
        for kind in [CellKind::Blob, CellKind::Truncated] {
            unprovable.rows[0][0].kind = kind;
            assert!(complete_row(&unprovable, 0).is_err());
        }
        for malformed in [duplicate, hidden, ragged] {
            assert!(complete_row(&malformed, 0).is_err());
        }
    }
}
