//! CSV serialization of the native Database Manager's loaded preview.

use database::{Cell, Preview};

pub(super) fn preview_csv(preview: &Preview) -> String {
    let mut output = String::new();
    if preview.columns.is_empty() {
        return output;
    }
    for (index, name) in preview.columns.iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        field(&mut output, name, true);
    }
    for row in &preview.rows {
        output.push_str("\r\n");
        for index in 0..preview.columns.len() {
            if index > 0 {
                output.push(',');
            }
            match row.get(index) {
                Some(Cell::Text { value, complete: true }) => field(&mut output, value, true),
                Some(Cell::Text { value, complete: false }) => field(&mut output, &format!("{value}…"), true),
                Some(cell) => field(&mut output, &super::cell_text(cell), matches!(cell, Cell::Real(value) if !value.is_finite())),
                None => field(&mut output, "", false),
            }
        }
    }
    output
}

fn field(output: &mut String, value: &str, untrusted: bool) {
    // Quotes delimit a CSV field, but spreadsheet applications can still execute a formula inside it.
    output.push('"');
    if untrusted && database::csv_requires_formula_escape(value) {
        output.push('\'');
    }
    for ch in value.chars() {
        match ch {
            '"' => output.push_str("\"\""),
            '\0' => output.push('␀'),
            _ => output.push(ch),
        }
    }
    output.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(columns: &[&str], rows: Vec<Vec<Cell>>) -> Preview {
        Preview { columns: columns.iter().map(|name| (*name).to_owned()).collect(), rows, more_rows: true, hidden_columns: 1 }
    }

    fn text(value: &str) -> Cell {
        Cell::Text { value: value.into(), complete: true }
    }

    #[test]
    fn serializes_visible_types_and_csv_punctuation_without_reading_more_rows() {
        let input = preview(
            &["nullable", "blank", "not,e", "preview", "blob", "number"],
            vec![vec![
                Cell::Null,
                text(""),
                text("a,\"b\"\r\nc\0"),
                Cell::Text { value: "partial".into(), complete: false },
                Cell::Blob { prefix: vec![0, 255], length: 3 },
                Cell::Integer(-7),
                text("not displayed"),
            ]],
        );
        assert_eq!(
            preview_csv(&input),
            "\"nullable\",\"blank\",\"not,e\",\"preview\",\"blob\",\"number\"\r\n\"NULL\",\"\",\"a,\"\"b\"\"\r\nc␀\",\"partial…\",\"0x00ff…\",\"-7\""
        );
    }

    #[test]
    fn protects_untrusted_headers_and_string_values_from_formula_interpretation() {
        let input = preview(
            &["=column", "padded", "international", "numeric text", "real"],
            vec![vec![text("\t =1+1"), text("\u{feff}@SUM(1)"), text("＋1"), text("-5"), Cell::Real(-0.5)]],
        );
        assert_eq!(
            preview_csv(&input),
            "\"'=column\",\"padded\",\"international\",\"numeric text\",\"real\"\r\n\"'\t =1+1\",\"'\u{feff}@SUM(1)\",\"'＋1\",\"'-5\",\"-0.5\""
        );
    }
}
