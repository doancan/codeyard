//! Adapts SQL byte-range layout changes to the editor's UTF-16 positions.

use std::ops::Range as ByteRange;

use codeyard_extension::prelude::{Document, Error, FormatOptions, Position, Range, Result, TextEdit};

use crate::driver::Engine;
use crate::sql_format::{DOCUMENT_LIMIT, FormatEdit, document_edits, selection_edits};

const MAX_TAB_SIZE: u32 = 16;
const MAX_SELECTIONS: usize = 16;
const INVALID_RANGE: &str = "A selection is reversed, outside the SQL document, or splits a character.";
const INVALID_EDIT: &str = "Formatting produced an invalid edit range.";

pub(crate) fn format(document: &Document, requested: Option<Range>, options: FormatOptions, engine: Option<Engine>) -> Vec<TextEdit> {
    if document.language != "sql" {
        return Vec::new();
    }
    let text = &document.text;
    let selection = match requested {
        Some(range) => match selection_offsets(text, range) {
            Some(range) if !range.is_empty() => Some(range),
            _ => return Vec::new(),
        },
        None => None,
    };
    let indentation = if options.insert_spaces { " ".repeat(options.tab_size.clamp(1, MAX_TAB_SIZE) as usize) } else { "\t".into() };
    consistent_edits(engine, |dialect| document_edits(text, dialect, &indentation, selection.clone()))
        .ok()
        .and_then(|edits| to_text_edits(text, edits))
        .unwrap_or_default()
}

pub(crate) fn format_selections(document: &Document, requested: &[Range], engine: Option<Engine>) -> Result<Vec<TextEdit>> {
    if document.language != "sql" {
        return Err(Error::Invalid("Open a SQL document to format selected statements.".into()));
    }
    let text = &document.text;
    if text.len() > DOCUMENT_LIMIT {
        return Err(Error::Invalid("Format SQL documents up to 128 KiB.".into()));
    }
    let mut selections = Vec::new();
    for &range in requested {
        let offsets = selection_offsets(text, range).ok_or_else(|| Error::Invalid(INVALID_RANGE.into()))?;
        if !offsets.is_empty() {
            if selections.len() >= MAX_SELECTIONS {
                return Err(Error::Invalid(format!("Format up to {MAX_SELECTIONS} selections at once.")));
            }
            selections.push(offsets);
        }
    }
    if selections.is_empty() {
        return Err(Error::Invalid("Select SQL statements to format.".into()));
    }
    selections.sort_unstable_by_key(|range| range.start);
    if selections.windows(2).any(|pair| pair[0].end > pair[1].start) {
        return Err(Error::Invalid("SQL selections must not overlap.".into()));
    }
    let edits = consistent_edits(engine, |dialect| selection_edits(text, dialect, "    ", &selections)).map_err(|error| Error::Invalid(error.into()))?;
    to_text_edits(text, edits).ok_or_else(|| Error::Invalid(INVALID_EDIT.into()))
}

fn selection_offsets(text: &str, range: Range) -> Option<ByteRange<usize>> {
    let start = byte_offset(text, range.start)?;
    let end = byte_offset(text, range.end)?;
    (start <= end).then_some(start..end)
}

fn consistent_edits(
    engine: Option<Engine>,
    mut build: impl FnMut(Engine) -> std::result::Result<Vec<FormatEdit>, &'static str>,
) -> std::result::Result<Vec<FormatEdit>, &'static str> {
    let edits = build(engine.unwrap_or(Engine::Sqlite))?;
    if engine.is_none() {
        for dialect in [Engine::Postgres, Engine::Mysql] {
            if edits != build(dialect)? {
                return Err("Formatting differs by SQL dialect. Open a database connection for this document and try again.");
            }
        }
    }
    Ok(edits)
}

fn to_text_edits(text: &str, edits: Vec<FormatEdit>) -> Option<Vec<TextEdit>> {
    let mut positions = Utf16Positions::new(text);
    edits
        .into_iter()
        .map(|edit| {
            let range = Range::new(positions.advance_to(edit.range.start)?, positions.advance_to(edit.range.end)?);
            Some(TextEdit::replace(range, edit.replacement))
        })
        .collect()
}

pub(crate) fn byte_offset(text: &str, position: Position) -> Option<usize> {
    let mut start = 0;
    for (index, line) in text.split('\n').enumerate() {
        if index == position.line as usize {
            let line = if start + line.len() < text.len() { line.strip_suffix('\r').unwrap_or(line) } else { line };
            let mut units = position.character as usize;
            for (offset, ch) in line.char_indices() {
                if units == 0 {
                    return Some(start + offset);
                }
                units = units.checked_sub(ch.len_utf16())?;
            }
            return (units == 0).then_some(start + line.len());
        }
        start += line.len() + 1;
    }
    None
}

pub(crate) struct Utf16Positions<'a> {
    text: &'a str,
    offset: usize,
    position: Position,
}

impl<'a> Utf16Positions<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self { text, offset: 0, position: Position::new(0, 0) }
    }

    pub(crate) fn advance_to(&mut self, offset: usize) -> Option<Position> {
        let segment = self.text.get(self.offset..offset)?;
        if segment.ends_with('\r') && self.text.as_bytes().get(offset) == Some(&b'\n') {
            return None;
        }
        for ch in segment.chars() {
            if ch == '\n' {
                self.position.line = self.position.line.checked_add(1)?;
                self.position.character = 0;
            } else {
                self.position.character = self.position.character.checked_add(ch.len_utf16() as u32)?;
            }
        }
        self.offset = offset;
        Some(self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(text: &str) -> Document {
        Document { uri: "file:///work/test.sql".into(), language: "sql".into(), version: 1, text: text.into() }
    }

    #[test]
    fn positions_roundtrip_as_utf16_across_crlf_and_eof() {
        let text = "😀a\r\nβ\tc\n";
        let mut converter = Utf16Positions::new(text);
        for (offset, line, units) in [(0, 0, 0), (4, 0, 2), (5, 0, 3), (7, 1, 0), (9, 1, 1), (12, 2, 0)] {
            let position = Position::new(line, units);
            assert_eq!(byte_offset(text, position), Some(offset));
            assert_eq!(converter.advance_to(offset), Some(position));
        }
        assert_eq!(byte_offset("", Position::new(0, 0)), Some(0));
        assert_eq!(byte_offset("abc", Position::new(0, 3)), Some(3));
        assert_eq!(byte_offset("abc", Position::new(1, 0)), None);
        assert_eq!(byte_offset(text, Position::new(0, 1)), None);
        assert_eq!(byte_offset(text, Position::new(0, 4)), None);
        assert_eq!(byte_offset(text, Position::new(3, 0)), None);
        assert_eq!(Utf16Positions::new(text).advance_to(6), None);
        assert_eq!(converter.advance_to(0), None);
    }

    #[test]
    fn formats_existing_utf16_selection_and_ignores_invalid_ranges() {
        let input = document("SELECT '🐱', x FROM t;\r\n");
        let options = FormatOptions { tab_size: 4, insert_spaces: false };
        let selection = Range::line(0, 0, 21);
        assert_eq!(
            format(&input, Some(selection), options, Some(Engine::Sqlite)),
            vec![TextEdit::replace(Range::line(0, 12, 13), "\r\n\t"), TextEdit::replace(Range::line(0, 14, 15), "\r\n")]
        );
        for selection in [Range::line(0, 9, 21), Range::line(0, 15, 12), Range::line(1, 0, 0), Range::line(2, 0, 0)] {
            assert!(format(&input, Some(selection), options, Some(Engine::Sqlite)).is_empty());
        }
    }

    #[test]
    fn unknown_dialect_requires_identical_layout_and_indentation_is_bounded() {
        let options = FormatOptions { tab_size: 100, insert_spaces: true };
        let portable = document("SELECT a,b FROM t;");
        let edits = format(&portable, None, options, None);
        assert_eq!(edits[0].new_text, "\n                ");
        assert!(!format(&document("SELECT 2--1,7 FROM t;"), None, options, Some(Engine::Mysql)).is_empty());
        assert!(format(&document("SELECT 2--1,7 FROM t;"), None, options, None).is_empty());
        let plain = Document { language: "plaintext".into(), ..portable };
        assert!(format(&plain, None, options, Some(Engine::Sqlite)).is_empty());
    }

    #[test]
    fn command_formats_disjoint_selections_in_order_and_leaves_other_lines_alone() {
        let last = "SELECT c,d FROM t;";
        let input = document(&format!("SELECT '🐱', x FROM t;\r\nSELECT a,b FROM untouched;\r\n{last}"));
        let selected = [Range::line(2, 0, last.len() as u32), Range::line(1, 0, 0), Range::line(0, 0, 21)];
        let edits = format_selections(&input, &selected, None).unwrap();
        assert_eq!(
            edits,
            vec![
                TextEdit::replace(Range::line(0, 12, 12), "\r\n   "),
                TextEdit::replace(Range::line(0, 14, 15), "\r\n"),
                TextEdit::replace(Range::line(2, 9, 9), "\r\n    "),
                TextEdit::replace(Range::line(2, 10, 11), "\r\n"),
            ]
        );
    }

    #[test]
    fn command_rejects_invalid_or_overlapping_ranges_and_allows_unchanged_sql() {
        let input = document("SELECT '🐱';");
        let full = Range::line(0, 0, 12);
        assert!(format_selections(&input, &[full], None).unwrap().is_empty());
        for selections in [
            vec![],
            vec![Range::line(0, 0, 0)],
            vec![Range::line(0, 9, 12)],
            vec![Range::line(0, 11, 3)],
            vec![Range::line(1, 0, 1)],
            vec![full, full],
            vec![full; MAX_SELECTIONS + 1],
        ] {
            assert!(matches!(format_selections(&input, &selections, None), Err(Error::Invalid(_))));
        }
    }
}
