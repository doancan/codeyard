//! Shared SQL completion candidates exposed through the editor's UTF-16 provider API.

use codeyard_extension::prelude::{CompletionItem, CompletionKind, CompletionList, Document, Position, Range};
use ext_ui::{CodeSuggestion, code_completion::CompletionState};

use crate::driver::{Engine, Object, SqlCatalog};
use crate::sql_completion;
use crate::sql_document_format::{Utf16Positions, byte_offset};

const DOCUMENT_LIMIT: usize = 128 * 1024;
const MAX_INSERT_CHARS: usize = 8000;

pub(crate) struct Catalog<'a> {
    pub engine: Engine,
    pub objects: &'a [Object],
    pub selected: Option<&'a Object>,
    pub columns: &'a [String],
    pub metadata: Option<&'a SqlCatalog>,
}

pub(crate) fn complete(document: &Document, position: Position, trigger: Option<&str>, catalog: Option<Catalog<'_>>) -> CompletionList {
    CompletionList { items: items(document, position, trigger, catalog.as_ref()).unwrap_or_default(), incomplete: true }
}

fn items(document: &Document, position: Position, trigger: Option<&str>, catalog: Option<&Catalog<'_>>) -> Option<Vec<CompletionItem>> {
    let text = &document.text;
    if document.language != "sql" || text.len() > DOCUMENT_LIMIT || text.contains('\0') {
        return None;
    }
    let caret = byte_offset(text, position)?;
    let suggestions: Vec<_> = match catalog {
        Some(catalog) => sql_completion::candidates(catalog.engine, catalog.objects, catalog.selected, catalog.columns, catalog.metadata)
            .map(|(label, insert_text)| CodeSuggestion { label, insert_text })
            .collect(),
        None => sql_completion::common_candidates().map(|(label, insert_text)| CodeSuggestion { label, insert_text }).collect(),
    };
    let mut state = CompletionState::for_document();
    state.set_items(&suggestions);
    state.set_document_identifier_quote(catalog.map(|catalog| if catalog.engine == Engine::Mysql { '`' } else { '"' }));
    state.show();
    let completion = if trigger == Some(" ") { state.current_after_relation_space(text, caret) } else { state.current(text, caret) }?;
    let mut positions = Utf16Positions::new(text);
    let range = Range::new(positions.advance_to(completion.token.start)?, positions.advance_to(completion.token.end)?);
    let typed_word = text[..caret].rsplit(|ch: char| !ch.is_alphanumeric() && ch != '_').next().unwrap_or("");
    Some(
        completion
            .items
            .into_iter()
            .enumerate()
            .filter_map(|(rank, suggestion)| {
                let CodeSuggestion { label, insert_text } = suggestion.into_owned();
                if label.trim().is_empty()
                    || !label.chars().chain(insert_text.chars()).all(sql_completion::visible)
                    || insert_text.chars().take(MAX_INSERT_CHARS + 1).count() > MAX_INSERT_CHARS
                {
                    return None;
                }
                let kind = item_kind(&label, &insert_text, catalog, &suggestions);
                let filter = filter_label(&label, typed_word);
                Some(CompletionItem {
                    label,
                    kind,
                    insert_text: Some(insert_text),
                    range: Some(range),
                    filter_text: Some(filter),
                    sort_text: Some(format!("{rank:04}")),
                    ..Default::default()
                })
            })
            .collect(),
    )
}

fn item_kind(label: &str, insert: &str, catalog: Option<&Catalog<'_>>, suggestions: &[CodeSuggestion]) -> CompletionKind {
    if label == insert && suggestions.iter().any(|item| item.label == label && item.insert_text == label) {
        return CompletionKind::Keyword;
    }
    let function = insert.strip_suffix('(').unwrap_or(insert);
    if label.strip_prefix(function).is_some_and(|suffix| suffix.starts_with('(') && suffix.ends_with(')')) {
        return CompletionKind::Function;
    }
    if let Some(catalog) = catalog {
        let quoted = |name: &str| sql_completion::identifier(catalog.engine, name);
        let is_relation = |schema: &str, name: &str| {
            let label_matches =
                if schema.is_empty() { label == name } else { label.strip_prefix(schema).and_then(|suffix| suffix.strip_prefix('.')) == Some(name) };
            if !label_matches {
                return false;
            }
            let table = quoted(name);
            insert == table || (!schema.is_empty() && insert == format!("{}.{table}", quoted(schema)))
        };
        if catalog.objects.iter().chain(catalog.selected).any(|object| is_relation(&object.schema, &object.name))
            || catalog.metadata.is_some_and(|metadata| metadata.tables.iter().any(|table| is_relation(&table.schema, &table.name)))
        {
            return CompletionKind::Class;
        }
        if label.strip_suffix(" (column)").is_some_and(|column| insert == quoted(column)) || catalog.columns.iter().any(|column| column == label) {
            return CompletionKind::Field;
        }
    }
    if label.contains('.') { CompletionKind::Field } else { CompletionKind::Class }
}

fn filter_label(label: &str, typed_word: &str) -> String {
    let leaf = label.rsplit_once('.').map_or(label, |(_, leaf)| leaf);
    if !leaf.is_empty() && leaf.get(..typed_word.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(typed_word)) {
        return leaf.into();
    }
    label.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::SqlCatalogTable;

    fn document(text: &str) -> Document {
        Document { uri: "file:///work/test.sql".into(), language: "sql".into(), version: 1, text: text.into() }
    }

    fn position(text: &str, caret: usize) -> Position {
        Utf16Positions::new(text).advance_to(caret).unwrap()
    }

    #[test]
    fn qualified_member_completion_keeps_its_utf16_range_and_rank() {
        let input = document("-- 🐱\r\nSELECT '🐱', o.\"to_tail\" FROM public.orders AS o;");
        let caret = input.text.find("_tail").unwrap();
        let metadata = SqlCatalog {
            tables: vec![SqlCatalogTable {
                schema: "public".into(),
                name: "orders".into(),
                columns: vec!["total".into(), "today".into()],
                unqualified_visible: false,
            }],
            truncated: false,
        };
        let result = complete(
            &input,
            position(&input.text, caret),
            None,
            Some(Catalog { engine: Engine::Postgres, objects: &[], selected: None, columns: &[], metadata: Some(&metadata) }),
        );
        assert!(result.incomplete);
        assert_eq!(result.items.len(), 2);
        let item = &result.items[0];
        assert_eq!(item.label, "public.orders.total");
        assert_eq!(item.kind, CompletionKind::Field);
        assert_eq!(item.insert_text.as_deref(), Some("\"total\""));
        assert_eq!(item.range, Some(Range::line(1, 15, 24)));
        assert_eq!(item.filter_text.as_deref(), Some("total"));
        assert_eq!(item.sort_text.as_deref(), Some("0000"));
    }

    #[test]
    fn ambiguous_join_columns_keep_qualified_insertions_and_exact_utf16_replacement() {
        let input = document("-- receipt\r\nSELECT '😀', i_tail FROM public.orders AS o JOIN public.customers AS c ON o.id = c.id;");
        let caret = input.text.find("_tail").unwrap();
        let metadata = SqlCatalog {
            tables: [("public", "orders"), ("public", "customers"), ("o", "id")]
                .into_iter()
                .map(|(schema, name)| table(schema, name, &["id"], false))
                .collect(),
            truncated: false,
        };
        let result = complete(
            &input,
            position(&input.text, caret),
            None,
            Some(Catalog { engine: Engine::Postgres, objects: &[], selected: None, columns: &[], metadata: Some(&metadata) }),
        );
        for (label, insertion) in [("o.id", r#"o."id""#), ("c.id", r#"c."id""#)] {
            let item = result.items.iter().find(|item| item.insert_text.as_deref() == Some(insertion)).unwrap_or_else(|| panic!("{label}: {result:?}"));
            assert_eq!(item.label, label);
            assert_eq!(item.kind, CompletionKind::Field);
            assert_eq!(item.filter_text.as_deref(), Some("id"));
            assert_eq!(item.range, Some(Range::line(1, 13, 19)));
        }
        assert!(!result.items.iter().any(|item| item.insert_text.as_deref() == Some(r#""id""#)), "{result:?}");
    }

    #[test]
    fn ambiguity_counts_current_cte_derived_and_search_path_bindings() {
        let metadata = SqlCatalog { tables: vec![table("archive", "orders", &["id"], false), table("public", "orders", &["id"], true)], truncated: false };
        let complete_here = |sql| {
            let input = document(sql);
            let caret = input.text.find("_tail").unwrap();
            complete(
                &input,
                position(&input.text, caret),
                None,
                Some(Catalog { engine: Engine::Postgres, objects: &[], selected: None, columns: &[], metadata: Some(&metadata) }),
            )
        };
        let result = complete_here(r#"WITH recent AS (SELECT 1 AS "ID") SELECT i_tail FROM recent AS "Recent" JOIN (SELECT 2 AS "ID") AS d ON true;"#);
        for (label, insertion) in [("Recent.ID", r#""Recent"."ID""#), ("d.ID", r#"d."ID""#)] {
            assert!(result.items.iter().any(|item| item.label == label && item.insert_text.as_deref() == Some(insertion)), "{result:?}");
        }
        assert!(!result.items.iter().any(|item| item.insert_text.as_deref() == Some(r#""ID""#)), "{result:?}");

        let result = complete_here("SELECT i_tail FROM orders AS o;");
        assert!(result.items.iter().any(|item| item.label == "public.orders.id" && item.insert_text.as_deref() == Some(r#""id""#)), "{result:?}");
        assert!(!result.items.iter().any(|item| item.label == "archive.orders.id" || item.insert_text.as_deref() == Some(r#"o."id""#)), "{result:?}");
    }

    fn table(schema: &str, name: &str, columns: &[&str], unqualified_visible: bool) -> SqlCatalogTable {
        SqlCatalogTable { schema: schema.into(), name: name.into(), columns: columns.iter().map(|column| (*column).to_owned()).collect(), unqualified_visible }
    }

    #[test]
    fn unconnected_document_lists_shared_keywords_and_functions_only() {
        let keyword = complete(&document("SEL"), Position::new(0, 3), None, None);
        assert_eq!(keyword.items[0].insert_text.as_deref(), Some("SELECT"));
        assert_eq!(keyword.items[0].kind, CompletionKind::Keyword);

        let function = complete(&document("SELECT COA"), Position::new(0, 10), None, None);
        assert_eq!(function.items[0].insert_text.as_deref(), Some("COALESCE("));
        assert_eq!(function.items[0].kind, CompletionKind::Function);
        assert!(complete(&document("SELECT JUL"), Position::new(0, 10), None, None).items.is_empty());
    }

    #[test]
    fn standalone_column_completion_still_reports_field_kind() {
        let text = "SELECT bud";
        let columns = ["budget".into()];
        let result = complete(
            &document(text),
            position(text, text.len()),
            None,
            Some(Catalog { engine: Engine::Sqlite, objects: &[], selected: None, columns: &columns, metadata: None }),
        );
        let column = result.items.iter().find(|item| item.label == "budget (column)").expect("standalone column completion");
        assert_eq!(column.kind, CompletionKind::Field);
        assert_eq!(column.insert_text.as_deref(), Some(r#""budget""#));
    }

    #[test]
    fn returns_no_items_for_invalid_positions_literals_or_oversized_documents() {
        let input = document("SELECT '🐱abc' -- FROM");
        for position in [Position::new(0, 9), Position::new(0, 11), Position::new(0, 21), Position::new(1, 0)] {
            assert!(complete(&input, position, None, None).items.is_empty());
        }
        let oversized = document(&" ".repeat(DOCUMENT_LIMIT + 1));
        assert!(complete(&oversized, Position::new(0, 0), None, None).items.is_empty());
    }
}
