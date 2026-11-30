//! Read-only detail for a bounded native row snapshot.

use codeyard_extension::prelude::{PickItem, Tone, ui};

use crate::driver::{CellKind, InspectedColumn, RowInspection};
use crate::view;

type Column = ui::El<ui::kind::Column>;

const MAX_PREVIEW_BYTES: usize = 4096;
const MAX_EXPORT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_FILENAME_STEM_CHARS: usize = 80;

pub(crate) fn render(root: Column, inspection: &RowInspection, selected: usize, busy: bool) -> Column {
    let mut actions = ui::row().gap(1).child(ui::button("back-from-inspection", "Back to data").disabled(busy));
    if inspection.columns.len() > 1 {
        actions = actions.child(ui::button("inspect-field", "Choose field…").disabled(busy));
    }
    if copyable_text(inspection, selected).is_some() {
        actions = actions.child(ui::button("copy-inspected-field", "Copy value").disabled(busy));
    }
    if let Some(field) = exportable_field(inspection, selected) {
        let label = if field.kind == CellKind::Blob { "Export raw bytes…" } else { "Export UTF-8 text…" };
        actions = actions.child(ui::button("export-inspected-field", label).disabled(busy));
    }
    let root = root.child(actions);
    let Some(field) = inspection.columns.get(selected) else {
        return root.child(ui::empty_state("No field selected", "Choose a field from the inspected row."));
    };

    let mut root = root.child(
        ui::row()
            .gap(1)
            .child(ui::heading(view::label(&field.name), 3))
            .child(ui::badge(kind_label(field.kind)).tone(Tone::Muted))
            .child(ui::text(format!("Field {} of {}", selected + 1, inspection.columns.len())).tone(Tone::Muted)),
    );
    let hidden = inspection.hidden_columns;
    if hidden > 0 {
        root = root.child(ui::text(format!("{hidden} additional {} omitted", if hidden == 1 { "field" } else { "fields" })).tone(Tone::Muted));
    }
    let mut details = Vec::with_capacity(2);
    if !field.data_type.is_empty() {
        details.push(("Data type", view::label(&field.data_type)));
    }
    if field.kind != CellKind::Null {
        let bytes = field.bytes;
        details.push(("Size", format!("{bytes} {}", if bytes == 1 { "byte" } else { "bytes" })));
    }
    if !details.is_empty() {
        root = root.child(ui::key_value(details));
    }

    if field.kind == CellKind::Null {
        return root.child(ui::text("NULL").tone(Tone::Muted));
    }

    let preview = visible_preview(&field.text);
    let truncated = field.truncated || field.kind == CellKind::Truncated || preview.clipped;
    if truncated {
        root = root.child(ui::banner("Preview truncated").tone(Tone::Warning));
    }
    if preview.escaped {
        root = root.child(ui::text("Control or direction characters are escaped in this preview.").tone(Tone::Muted));
    }
    if preview.text.is_empty() {
        let label = match (field.kind, truncated) {
            (_, true) => "No preview bytes available",
            (CellKind::Blob, false) => "Empty binary value",
            _ => "Empty text",
        };
        return root.child(ui::text(label).tone(Tone::Muted));
    }
    root.child(ui::code(preview.text))
}

pub(crate) fn field_choices(inspection: &RowInspection, selected: usize) -> impl Iterator<Item = PickItem> + '_ {
    inspection.columns.iter().enumerate().map(move |(index, field)| PickItem {
        label: view::label(&field.name),
        detail: Some(field_description(field)),
        picked: index == selected,
    })
}

/// Return exact scalar text only when the driver supplied the complete value.
pub(crate) fn copyable_text(inspection: &RowInspection, selected: usize) -> Option<&str> {
    let field = inspection.columns.get(selected)?;
    // The driver reports storage bytes. A complete UTF-16 value can have a shorter or longer UTF-8 representation.
    (field.kind == CellKind::Text && !field.truncated && field.text.len() <= MAX_PREVIEW_BYTES).then_some(field.text.as_str())
}

/// Identify a value the native driver can attempt to export, including truncated previews.
pub(crate) fn exportable_field(inspection: &RowInspection, selected: usize) -> Option<&InspectedColumn> {
    let field = inspection.columns.get(selected)?;
    let limit = match field.kind {
        CellKind::Blob => MAX_EXPORT_BYTES,
        // SQLite UTF-16 can shrink by half on conversion to UTF-8. The driver checks the final file size.
        CellKind::Text => MAX_EXPORT_BYTES * 2,
        CellKind::Null | CellKind::Truncated => return None,
    };
    (field.bytes <= limit).then_some(field)
}

/// Suggest a plain filename for the field without including workspace or database paths.
pub(crate) fn suggested_field_filename(field: &InspectedColumn) -> String {
    let stem: String =
        field.name.chars().take(MAX_FILENAME_STEM_CHARS).map(|ch| if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') { ch } else { '_' }).collect();
    let stem = stem.trim_matches(['-', '_']);
    let stem = if stem.is_empty() { "field" } else { stem };
    let extension = if field.kind == CellKind::Blob { "bin" } else { "txt" };
    format!("{stem}.{extension}")
}

fn field_description(field: &InspectedColumn) -> String {
    let kind = kind_label(field.kind);
    if field.data_type.is_empty() { kind.to_owned() } else { format!("{kind} · {}", view::label(&field.data_type)) }
}

fn kind_label(kind: CellKind) -> &'static str {
    match kind {
        CellKind::Null => "SQL NULL",
        CellKind::Blob => "BLOB",
        CellKind::Text | CellKind::Truncated => "Text",
    }
}

pub(crate) struct Preview {
    pub text: String,
    pub clipped: bool,
    pub escaped: bool,
}

pub(crate) fn visible_preview(text: &str) -> Preview {
    let limit = text.floor_char_boundary(MAX_PREVIEW_BYTES.min(text.len()));
    let mut preview = Preview { text: String::with_capacity(limit), clipped: limit < text.len(), escaped: false };
    for ch in text[..limit].chars() {
        let directional = matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if directional || (ch.is_control() && !matches!(ch, '\n' | '\t')) {
            preview.escaped = true;
            preview.text.extend(ch.escape_default());
        } else {
            preview.text.push(ch);
        }
    }
    preview
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_transcoded_text_can_be_copied() {
        let mut inspection = RowInspection {
            columns: vec![InspectedColumn {
                name: "value".into(),
                data_type: "TEXT".into(),
                kind: CellKind::Text,
                text: "ab😀".into(),
                bytes: 8,
                truncated: false,
                identity: false,
                duplicate_lossy: false,
            }],
            hidden_columns: 0,
        };
        assert_eq!(copyable_text(&inspection, 0), Some("ab😀"));
        inspection.columns[0].truncated = true;
        assert_eq!(copyable_text(&inspection, 0), None);
    }

    #[test]
    fn export_bound_accounts_for_transcoding_and_ignores_preview_truncation() {
        let mut inspection = RowInspection {
            columns: vec![InspectedColumn {
                name: "value".into(),
                data_type: "TEXT".into(),
                kind: CellKind::Text,
                text: String::new(),
                bytes: MAX_EXPORT_BYTES * 2,
                truncated: true,
                identity: false,
                duplicate_lossy: false,
            }],
            hidden_columns: 0,
        };
        assert!(exportable_field(&inspection, 0).is_some());
        inspection.columns[0].bytes += 1;
        assert!(exportable_field(&inspection, 0).is_none());
        inspection.columns[0].kind = CellKind::Blob;
        inspection.columns[0].bytes = MAX_EXPORT_BYTES;
        assert!(exportable_field(&inspection, 0).is_some());
        inspection.columns[0].bytes += 1;
        assert!(exportable_field(&inspection, 0).is_none());
        inspection.columns[0].kind = CellKind::Null;
        inspection.columns[0].bytes = 0;
        assert!(exportable_field(&inspection, 0).is_none());
    }

    #[test]
    fn suggested_export_paths_use_a_bounded_plain_name() {
        let mut field = InspectedColumn {
            name: "../../../tmp/account:note".into(),
            data_type: "TEXT".into(),
            kind: CellKind::Text,
            text: String::new(),
            bytes: 0,
            truncated: false,
            identity: false,
            duplicate_lossy: false,
        };
        assert_eq!(suggested_field_filename(&field), "tmp_account_note.txt");
        field.kind = CellKind::Blob;
        field.name = "銀".into();
        assert_eq!(suggested_field_filename(&field), "field.bin");
        field.name = "a".repeat(100);
        assert_eq!(suggested_field_filename(&field), format!("{}.bin", "a".repeat(MAX_FILENAME_STEM_CHARS)));
    }
}
