//! Build a bounded SELECT draft for a catalog object without querying it.

use codeyard_extension::prelude::{Error, Result};

use crate::PAGE_SIZE;
use crate::driver::{Engine, Object};
use crate::query_tabs::{EDITOR_LIMIT, editor_compatible};
use crate::schema_tools::migration::quote_identifier;

pub(crate) fn supports(object: &Object) -> bool {
    matches!(object.kind.as_str(), "table" | "view" | "materialized view" | "foreign table")
}

pub(crate) fn build(engine: Engine, object: &Object, columns: Option<&[String]>) -> Result<String> {
    if !supports(object) {
        return Err(Error::Invalid("Choose a table or view to create a SELECT draft.".into()));
    }
    let schema = match (engine, object.schema.as_str()) {
        (Engine::Sqlite, "" | "main") => "main",
        (Engine::Sqlite, _) | (_, "") => return Err(Error::Invalid("The selected object's schema is unavailable.".into())),
        (_, schema) => schema,
    };
    let schema = quote(engine, schema)?;
    let relation = quote(engine, &object.name)?;
    let select = match columns {
        None => "SELECT *".into(),
        Some([]) => return Err(Error::Invalid("Choose at least one available column to create a SELECT draft.".into())),
        Some(columns) => {
            let projection = columns.iter().map(|column| quote(engine, column)).collect::<Result<Vec<_>>>()?;
            format!("SELECT\n    {}", projection.join(",\n    "))
        }
    };
    let sql = format!("{select}\nFROM {schema}.{relation}\nLIMIT {PAGE_SIZE};");
    if !editor_compatible(&sql) {
        return Err(Error::Invalid(format!("The SELECT draft exceeds the SQL editor limit of {EDITOR_LIMIT} characters.")));
    }
    Ok(sql)
}

fn quote(engine: Engine, name: &str) -> Result<String> {
    if engine == Engine::Sqlite && name.is_empty() {
        // SQLite permits empty quoted identifiers in the main database.
        return Ok("\"\"".into());
    }
    if !name.chars().any(|ch| matches!(ch, '\u{2028}' | '\u{2029}'))
        && let Some(quoted) = quote_identifier(engine, name)
    {
        return Ok(quoted);
    }
    Err(Error::Invalid("An object or column name contains characters that cannot be used in a SELECT draft.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(schema: &str, name: &str, kind: &str) -> Object {
        Object { schema: schema.into(), name: name.into(), kind: kind.into() }
    }

    #[test]
    fn produces_qualified_selects_with_dialect_specific_escaping_and_exact_projection() {
        assert_eq!(build(Engine::Sqlite, &object("", "Order Items", "table"), None).unwrap(), "SELECT *\nFROM \"main\".\"Order Items\"\nLIMIT 50;");
        assert_eq!(
            build(Engine::Postgres, &object("sales.east", "Order\"Items", "foreign table"), Some(&["café".into(), "case\"s".into()])).unwrap(),
            "SELECT\n    \"café\",\n    \"case\"\"s\"\nFROM \"sales.east\".\"Order\"\"Items\"\nLIMIT 50;"
        );
        assert_eq!(
            build(Engine::Mysql, &object("sample", "order`view", "view"), Some(&["other`name".into(), "id".into()])).unwrap(),
            "SELECT\n    `other``name`,\n    `id`\nFROM `sample`.`order``view`\nLIMIT 50;"
        );
        assert_eq!(build(Engine::Sqlite, &object("main", "", "table"), Some(&[String::new()])).unwrap(), "SELECT\n    \"\"\nFROM \"main\".\"\"\nLIMIT 50;");
        assert!(supports(&object("sales", "balances", "materialized view")));
    }

    #[test]
    fn rejects_stale_projections_unsupported_scopes_unsafe_names_and_oversized_sql() {
        let table = object("public", "orders", "table");
        assert!(build(Engine::Postgres, &table, Some(&[])).is_err());
        for unsafe_name in ["x\u{202e}y", "x\u{2029}y", "x\ny", "x\0y"] {
            assert!(build(Engine::Postgres, &table, Some(&[unsafe_name.into()])).is_err());
        }
        assert!(build(Engine::Postgres, &object("", "orders", "table"), None).is_err());
        assert!(build(Engine::Sqlite, &object("temp", "orders", "table"), None).is_err());
        assert!(build(Engine::Postgres, &object("public", "orders", "index"), None).is_err());
        let overhead = build(Engine::Postgres, &object("public", "x", "table"), None).unwrap().chars().count() - 1;
        let exact = "🦀".repeat(EDITOR_LIMIT - overhead);
        assert_eq!(build(Engine::Postgres, &object("public", &exact, "table"), None).unwrap().chars().count(), EDITOR_LIMIT);
        assert!(build(Engine::Postgres, &object("public", &(exact + "🦀"), "table"), None).is_err());
    }
}
