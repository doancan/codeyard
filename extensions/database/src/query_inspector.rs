//! Read-only field access for the cached query preview.

use codeyard_extension::prelude::PickItem;

use crate::driver::{Cell, CellKind, Grid};

pub(crate) fn cell(grid: &Grid, row: usize, column: usize) -> Option<(&str, &Cell)> {
    let name = grid.columns.get(column)?;
    let value = grid.rows.get(row)?.get(column)?;
    Some((name, value))
}

pub(crate) fn visible_columns<'a>(grid: &'a Grid, row: usize, projection: Option<&'a [usize]>) -> impl Iterator<Item = usize> + 'a {
    let columns = grid.rows.get(row).map_or(0, |values| values.len().min(grid.columns.len()));
    (0..columns).filter(move |column| projection.is_none_or(|visible| visible.contains(column)))
}

pub(crate) fn field_choices(grid: &Grid, row: usize, projection: Option<&[usize]>) -> (Vec<usize>, Vec<PickItem>) {
    visible_columns(grid, row, projection)
        .map(|column| {
            let name = &grid.columns[column];
            let value = &grid.rows[row][column];
            let kind = cell_kind_label(value.kind);
            (column, PickItem { label: crate::view::label(name), detail: Some(format!("Column {} · {kind}", column + 1)), picked: false })
        })
        .unzip()
}

pub(crate) fn cell_kind_label(kind: CellKind) -> &'static str {
    match kind {
        CellKind::Text => "Text",
        CellKind::Null => "SQL NULL",
        CellKind::Blob => "Binary preview",
        CellKind::Truncated => "Truncated text preview",
    }
}

pub(crate) fn copyable_text(cell: &Cell) -> Option<&str> {
    (cell.kind != CellKind::Null).then_some(cell.text.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_choices_follow_physical_columns_without_including_values() {
        let grid = Grid {
            columns: vec!["duplicate".into(), "duplicate".into(), "missing".into()],
            rows: vec![
                vec![Cell { kind: CellKind::Text, text: "secret".into() }, Cell { kind: CellKind::Null, text: String::new() }],
                vec![Cell { kind: CellKind::Text, text: String::new() }; 4],
            ],
            more_rows: false,
            hidden_columns: 0,
        };
        let (ordinals, choices) = field_choices(&grid, 0, None);
        assert_eq!(ordinals, [0, 1]);
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].label, "duplicate");
        assert_eq!(choices[1].label, "duplicate");
        assert_eq!(choices[0].detail.as_deref(), Some("Column 1 · Text"));
        assert_eq!(choices[1].detail.as_deref(), Some("Column 2 · SQL NULL"));
        assert!(field_choices(&grid, 2, None).1.is_empty());
        let (ordinals, choices) = field_choices(&grid, 0, Some(&[1, 2]));
        assert_eq!(ordinals, [1]);
        assert_eq!(choices[0].detail.as_deref(), Some("Column 2 · SQL NULL"));
        assert_eq!(cell(&grid, 0, 0).map(|(name, value)| (name, value.text.as_str())), Some(("duplicate", "secret")));
        assert!(cell(&grid, 0, 2).is_none());
        assert!(cell(&grid, 1, 3).is_none());
        assert!(cell(&grid, 2, 0).is_none());
    }

    #[test]
    fn copies_cached_text_and_preview_exactly_except_for_null() {
        for (kind, text, copy) in [
            (CellKind::Text, "", Some("")),
            (CellKind::Text, " leading\ntext\u{202e}… ", Some(" leading\ntext\u{202e}… ")),
            (CellKind::Truncated, "prefix…", Some("prefix…")),
            (CellKind::Blob, "aabb…", Some("aabb…")),
            (CellKind::Null, "NULL", None),
        ] {
            assert_eq!(copyable_text(&Cell { kind, text: text.into() }), copy);
        }
    }
}
