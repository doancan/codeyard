use std::collections::{HashMap, HashSet, VecDeque};

use codeyard_extension::ui::{CODE_SUGGESTION_INSERT_BYTES, CODE_SUGGESTION_LABEL_BYTES, CODE_SUGGESTION_LIMIT, CODE_SUGGESTION_TOTAL_BYTES};
use sql_format::{builtin_function_candidates, common_function_candidates};

use crate::driver::{Engine, Object, SqlCatalog};

const KEYWORDS: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "JOIN",
    "LEFT JOIN",
    "INNER JOIN",
    "CROSS JOIN",
    "ON",
    "USING",
    "GROUP BY",
    "HAVING",
    "ORDER BY",
    "LIMIT",
    "OFFSET",
    "DISTINCT",
    "AS",
    "WITH",
    "UNION ALL",
    "INTERSECT",
    "EXCEPT",
    "INSERT",
    "INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE",
    "AND",
    "OR",
    "NOT",
    "NULL",
    "IS NULL",
    "IS NOT NULL",
    "IN",
    "BETWEEN",
    "LIKE",
    "CASE",
    "WHEN",
    "THEN",
    "ELSE",
    "END",
    "ASC",
    "DESC",
];

fn keywords() -> impl Iterator<Item = (String, String)> {
    KEYWORDS.iter().map(|keyword| (keyword.to_string(), keyword.to_string()))
}

pub(crate) fn common_candidates() -> impl Iterator<Item = (String, String)> {
    keywords().chain(common_function_candidates())
}

pub(crate) fn candidates<'a>(
    engine: Engine,
    objects: &'a [Object],
    selected: Option<&'a Object>,
    columns: &'a [String],
    catalog: Option<&'a SqlCatalog>,
) -> impl Iterator<Item = (String, String)> + 'a {
    #[derive(Clone, Copy)]
    enum Group {
        SelectedColumn,
        Relation,
        ScopedColumn,
    }
    use Group::{Relation, ScopedColumn, SelectedColumn};

    // Each group keeps a share of a full list and gives up its turns when empty.
    const ORDER: [Group; 9] = [SelectedColumn, Relation, ScopedColumn, SelectedColumn, ScopedColumn, Relation, SelectedColumn, ScopedColumn, SelectedColumn];
    let tables = catalog.into_iter().flat_map(|catalog| &catalog.tables);
    let is_selected = move |schema: &str, table: &str| selected.is_some_and(|object| object.schema == schema && object.name == table);
    let selected_columns = tables.clone().find(|table| is_selected(&table.schema, &table.name)).into_iter().flat_map(|table| &table.columns);
    let mut selected_columns = columns.iter().chain(selected_columns).map(move |column| {
        selected
            .and_then(|table| scoped_column(engine, &table.schema, &table.name, column))
            .filter(|(label, _)| label.len() <= CODE_SUGGESTION_LABEL_BYTES && label.chars().all(visible))
            .unwrap_or_else(|| (format!("{column} (column)"), identifier(engine, column)))
    });
    let mut relations = objects
        .iter()
        .map(move |object| relation(engine, &object.schema, &object.name))
        .chain(tables.clone().map(move |table| relation(engine, &table.schema, &table.name)));
    // Rotate the peer tables so a wide early table cannot exhaust the budget.
    let mut peers: VecDeque<_> = tables.filter(|table| !is_selected(&table.schema, &table.name)).map(|table| (table, table.columns.iter())).collect();
    let mut peer_columns = std::iter::from_fn(move || {
        while let Some((table, mut columns)) = peers.pop_front() {
            if let Some(item) = columns.find_map(|column| scoped_column(engine, &table.schema, &table.name, column)) {
                if !columns.as_slice().is_empty() {
                    peers.push_back((table, columns));
                }
                return Some(item);
            }
        }
        None
    });
    let mut order = ORDER.into_iter().cycle();
    let interleaved = std::iter::from_fn(move || {
        order.by_ref().take(ORDER.len()).find_map(|group| match group {
            SelectedColumn => selected_columns.next(),
            Relation => relations.next(),
            ScopedColumn => peer_columns.next(),
        })
    });
    let mut seen = HashSet::new();
    let mut bytes = 0;
    let dialect = match engine {
        Engine::Postgres => sql_format::Engine::Postgres,
        Engine::Sqlite => sql_format::Engine::Sqlite,
        Engine::Mysql => sql_format::Engine::Mysql,
    };
    keywords()
        .chain(preferred_relations(engine, objects, selected, catalog))
        .chain(selected.into_iter().map(move |object| relation(engine, &object.schema, &object.name)))
        .chain(builtin_function_candidates(dialect))
        .chain(interleaved)
        .filter(move |(label, replacement)| {
            let size = label.len() + replacement.len();
            if label.len() > CODE_SUGGESTION_LABEL_BYTES
                || replacement.len() > CODE_SUGGESTION_INSERT_BYTES
                || bytes + size > CODE_SUGGESTION_TOTAL_BYTES
                || label.trim().is_empty()
                || !label.chars().chain(replacement.chars()).all(visible)
                || !seen.insert((label.clone(), replacement.clone()))
            {
                return false;
            }
            bytes += size;
            true
        })
        .take(CODE_SUGGESTION_LIMIT)
}

fn preferred_relations(engine: Engine, objects: &[Object], selected: Option<&Object>, catalog: Option<&SqlCatalog>) -> Vec<(String, String)> {
    const MAX_PREFERRED_RELATIONS: usize = 64;
    let Some(catalog) = catalog.filter(|catalog| engine == Engine::Postgres && catalog.tables.iter().any(|table| table.unqualified_visible)) else {
        return Vec::new();
    };
    let relations = objects
        .iter()
        .map(|object| (object.schema.as_str(), object.name.as_str()))
        .chain(catalog.tables.iter().map(|table| (table.schema.as_str(), table.name.as_str())));
    let mut distinct_schemas = HashMap::new();
    for (schema, name) in relations.filter(|(schema, name)| !schema.is_empty() && !name.is_empty()) {
        let first = distinct_schemas.entry(name.to_ascii_lowercase()).or_insert(Some(schema));
        if first.is_some_and(|first_schema| first_schema != schema) {
            *first = None;
        }
    }
    let eligible = catalog.tables.iter().filter(|table| {
        table.unqualified_visible
            && !table.schema.is_empty()
            && !table.schema.contains('.')
            && !table.name.is_empty()
            && !table.name.contains('.')
            && distinct_schemas.get(&table.name.to_ascii_lowercase()).is_some_and(Option::is_none)
    });
    let first = selected.and_then(|selected| eligible.clone().find(|table| selected.schema == table.schema && selected.name == table.name));
    let mut seen = HashSet::new();
    first
        .into_iter()
        .chain(eligible)
        .filter(|table| seen.insert((table.schema.as_str(), table.name.as_str())))
        .map(|table| (table.name.clone(), relation(Engine::Postgres, &table.schema, &table.name).1))
        .take(MAX_PREFERRED_RELATIONS)
        .collect()
}

fn relation(engine: Engine, schema: &str, table: &str) -> (String, String) {
    let name = identifier(engine, table);
    if schema.is_empty() { (table.into(), name) } else { (format!("{schema}.{table}"), format!("{}.{name}", identifier(engine, schema))) }
}

fn scoped_column(engine: Engine, schema: &str, table: &str, column: &str) -> Option<(String, String)> {
    if [schema, table, column].iter().any(|part| part.contains('.')) || table.is_empty() || column.is_empty() {
        return None;
    }
    let label = if schema.is_empty() { format!("{table}.{column}") } else { format!("{schema}.{table}.{column}") };
    Some((label, identifier(engine, column)))
}

pub(crate) fn identifier(engine: Engine, value: &str) -> String {
    let quote = if engine == Engine::Mysql { '`' } else { '"' };
    let doubled = format!("{quote}{quote}");
    format!("{quote}{}{quote}", value.replace(quote, &doubled))
}

pub(crate) fn visible(ch: char) -> bool {
    !ch.is_control()
        && !matches!(ch, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}' | '\u{00AD}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::SqlCatalogTable;

    #[test]
    fn offers_write_statement_and_join_clause_keywords_without_a_connection() {
        let suggestions = common_candidates().collect::<Vec<_>>();
        for keyword in ["INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "USING"] {
            assert!(suggestions.iter().any(|(label, insert)| label == keyword && insert == keyword), "{keyword}");
        }
    }

    #[test]
    fn suggests_builtin_signatures_and_inserts_only_the_function_name() {
        for (engine, present, absent) in [
            (Engine::Postgres, ("DATE_TRUNC(precision, timestamp)", "DATE_TRUNC"), ["JULIANDAY", "DATE_FORMAT"]),
            (Engine::Sqlite, ("JULIANDAY(time_value)", "JULIANDAY"), ["DATE_TRUNC", "JSON_EXTRACT"]),
            (Engine::Mysql, ("DATE_FORMAT(date, format)", "DATE_FORMAT"), ["JSONB_BUILD_OBJECT", "STRFTIME"]),
        ] {
            let suggestions: Vec<_> = candidates(engine, &[], None, &[], None).collect();
            let has = |(label, insert): (&str, &str)| suggestions.iter().any(|(candidate, replacement)| candidate == label && replacement == insert);
            assert!(has(present));
            assert!(has(("COALESCE(value, fallback)", "COALESCE")));
            assert!(has(("CAST(value AS type)", "CAST")));
            assert!(has(("COUNT(expression)", "COUNT")));
            assert!(!has(("COUNT", "COUNT")));
            assert!(!suggestions.iter().any(|(_, replacement)| absent.contains(&replacement.as_str())));
        }

        let postgres: Vec<_> = candidates(Engine::Postgres, &[], None, &[], None).collect();
        assert!(postgres.contains(&("NOW()".into(), "NOW".into())));
        let mysql: Vec<_> = candidates(Engine::Mysql, &[], None, &[], None).collect();
        assert!(mysql.contains(&("JSON_EXTRACT(value, path)".into(), "JSON_EXTRACT".into())));
    }

    #[test]
    fn completion_uses_exact_engine_quoting_and_skips_deceptive_names() {
        let objects = [
            Object { schema: "sales".into(), name: "Order Items".into(), kind: "table".into() },
            Object { schema: "sales".into(), name: "unsafe\u{202e}".into(), kind: "table".into() },
            Object { schema: "".into(), name: "ti`ck\"s".into(), kind: "view".into() },
        ];
        let columns = vec!["select".into(), "select".into()];
        let postgres: Vec<_> = candidates(Engine::Postgres, &objects, None, &columns, None).collect();
        assert!(postgres.contains(&("sales.Order Items".into(), "\"sales\".\"Order Items\"".into())));
        assert!(postgres.contains(&("ti`ck\"s".into(), "\"ti`ck\"\"s\"".into())));
        assert_eq!(postgres.iter().filter(|(label, _)| label == "select (column)").count(), 1);
        assert!(!postgres.iter().any(|(label, _)| label.contains("unsafe")));
        let mysql: Vec<_> = candidates(Engine::Mysql, &objects, None, &columns, None).collect();
        assert!(mysql.contains(&("ti`ck\"s".into(), "`ti``ck\"s`".into())));
    }

    #[test]
    fn scopes_catalog_columns_and_keeps_the_insertion_to_one_identifier() {
        let catalog = SqlCatalog {
            tables: vec![SqlCatalogTable {
                schema: "sales".into(),
                name: "orders".into(),
                columns: vec!["price`cents".into(), "contains.dot".into()],
                unqualified_visible: false,
            }],
            truncated: false,
        };
        let candidates: Vec<_> = candidates(Engine::Mysql, &[], None, &[], Some(&catalog)).collect();
        assert!(candidates.contains(&("sales.orders.price`cents".into(), "`price``cents`".into())));
        assert!(!candidates.iter().any(|(label, _)| label.ends_with("contains.dot")));
    }

    #[test]
    fn postgres_preferred_relations_keep_exact_names_and_require_a_schema_collision() {
        let table = |schema, name, unqualified_visible| SqlCatalogTable {
            schema: String::from(schema),
            name: String::from(name),
            columns: Vec::new(),
            unqualified_visible,
        };
        let catalog = SqlCatalog {
            tables: vec![
                table("working", "orders", true),
                table("archive", "orders", false),
                table("working", "Dashboard", true),
                table("public", "Orders", true),
                table("public", "isolated", true),
                table("dotted.schema", "logs", true),
                table("archive", "logs", false),
                table("working", "a.b", true),
                table("archive", "a.b", false),
            ],
            truncated: false,
        };
        let object = |schema, name| Object { schema: String::from(schema), name: String::from(name), kind: "table".into() };
        let objects = [object("archive", "dashboard"), object("public", "isolated"), object("public", "Orders")];
        let suggestions: Vec<_> = candidates(Engine::Postgres, &objects, objects.last(), &[], Some(&catalog)).collect();
        let hints = &suggestions[KEYWORDS.len()..KEYWORDS.len() + 3];
        assert_eq!(
            hints,
            &[
                ("Orders".into(), r#""public"."Orders""#.into()),
                ("orders".into(), r#""working"."orders""#.into()),
                ("Dashboard".into(), r#""working"."Dashboard""#.into()),
            ],
        );
        assert!(suggestions.contains(&("working.orders".into(), r#""working"."orders""#.into())));
        assert!(suggestions.contains(&("archive.orders".into(), r#""archive"."orders""#.into())));
        assert!(!suggestions.iter().any(|(label, _)| matches!(label.as_str(), "isolated" | "logs" | "a.b")));
        assert!(!candidates(Engine::Mysql, &objects, None, &[], Some(&catalog)).any(|(label, _)| matches!(label.as_str(), "orders" | "Orders" | "Dashboard")));
        let legacy: SqlCatalogTable = serde_json::from_str(r#"{"schema":"public","name":"old","columns":[]}"#).unwrap();
        assert!(!legacy.unqualified_visible);
    }

    #[test]
    fn preferred_relation_budget_caps_distinct_hints_before_regular_entries() {
        let tables = (0..80)
            .flat_map(|index| {
                ["active", "active", "archive"].map(|schema| SqlCatalogTable {
                    schema: schema.into(),
                    name: format!("table_{index}"),
                    columns: Vec::new(),
                    unqualified_visible: schema == "active",
                })
            })
            .collect();
        let catalog = SqlCatalog { tables, truncated: false };
        let suggestions: Vec<_> = candidates(Engine::Postgres, &[], None, &[], Some(&catalog)).collect();
        let hints: Vec<_> = suggestions.iter().filter(|(label, _)| label.starts_with("table_")).collect();
        assert_eq!(hints.len(), 64);
        assert_eq!(hints.first().unwrap().0, "table_0");
        assert_eq!(hints.last().unwrap().0, "table_63");
        assert!(suggestions.iter().any(|(label, _)| label == "active.table_79"));
        assert!(suggestions.iter().any(|(label, _)| label == "archive.table_79"));
    }

    #[test]
    fn large_relation_lists_leave_room_for_selected_columns_and_multiple_peer_scopes() {
        let objects: Vec<_> =
            (0..CODE_SUGGESTION_LIMIT).map(|index| Object { schema: "public".into(), name: format!("table_{index:04}"), kind: "table".into() }).collect();
        let selected = &objects[0];
        let known: Vec<_> = (0..300).map(|index| format!("selected_{index}")).collect();
        let mut tables = vec![
            SqlCatalogTable {
                schema: selected.schema.clone(),
                name: selected.name.clone(),
                columns: vec!["selected_0".into(), "catalog_only".into()],
                unqualified_visible: false,
            },
            SqlCatalogTable {
                schema: "public".into(),
                name: "wide_peer".into(),
                columns: (0..1500).map(|index| format!("column_{index:04}")).collect(),
                unqualified_visible: false,
            },
        ];
        tables.extend(objects[1..].iter().map(|object| SqlCatalogTable {
            schema: object.schema.clone(),
            name: object.name.clone(),
            columns: vec!["id".into()],
            unqualified_visible: false,
        }));
        let catalog = SqlCatalog { tables, truncated: false };
        let suggestions: Vec<_> = candidates(Engine::Postgres, &objects, Some(selected), &known, Some(&catalog)).collect();
        let labels: HashSet<_> = suggestions.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(suggestions.len(), CODE_SUGGESTION_LIMIT);
        assert!(labels.contains("SELECT") && labels.contains("public.table_0000"));
        assert!(labels.contains("COALESCE(value, fallback)") && labels.contains("DATE_TRUNC(precision, timestamp)"));
        assert!(labels.contains("public.table_0000.selected_299") && labels.contains("public.table_0000.catalog_only"));
        assert!(!labels.contains("selected_0"));
        assert!(labels.contains("public.table_0100") && labels.contains("public.table_0200.id"));
        assert!(labels.contains("public.wide_peer.column_0000") && !labels.contains("public.wide_peer.column_0001"));
        assert_eq!(suggestions.iter().filter(|(label, _)| label == "public.table_0000.selected_0").count(), 1);
    }

    #[test]
    fn suggestion_byte_limits_skip_large_entries_without_spending_peer_capacity() {
        let objects: Vec<_> = (0..CODE_SUGGESTION_LIMIT)
            .map(|index| Object { schema: "".into(), name: format!("{}_{index:04}", "t".repeat(246)), kind: "table".into() })
            .collect();
        let mut columns = vec!["unavailable".repeat(40)];
        columns.extend((0..400).map(|index| format!("field_{index:04}")));
        let catalog = SqlCatalog {
            tables: vec![SqlCatalogTable { schema: "".into(), name: "peer".into(), columns: vec!["ready".into()], unqualified_visible: false }],
            truncated: false,
        };
        let suggestions: Vec<_> = candidates(Engine::Sqlite, &objects, None, &columns, Some(&catalog)).collect();
        let total: usize = suggestions.iter().map(|(label, insert)| label.len() + insert.len()).sum();
        assert!(suggestions.len() < CODE_SUGGESTION_LIMIT && total <= CODE_SUGGESTION_TOTAL_BYTES);
        assert!(suggestions.iter().all(|(label, insert)| label.len() <= CODE_SUGGESTION_LABEL_BYTES && insert.len() <= CODE_SUGGESTION_INSERT_BYTES));
        assert!(suggestions.iter().any(|(label, insert)| label == "STRFTIME(format, time_value)" && insert == "STRFTIME"));
        assert!(suggestions.iter().any(|(label, _)| label == "peer.ready"));
        assert!(suggestions.iter().any(|(label, _)| label == "field_0399 (column)"));
    }
}
