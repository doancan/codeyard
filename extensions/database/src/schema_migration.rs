//! Builds a review-only migration from two complete native catalog snapshots.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use codeyard_extension::prelude::{Context, Error, Result};
use sha2::{Digest, Sha256};

use crate::driver::{self, Engine, Grid, MigrationStep, MigrationStepKind, Request, Source};

use super::{CatalogColumn, CatalogSnapshot, CatalogTable, PREVIEW_ROWS, Preview, TableKey, catalog_tables, comparable_foreign_keys, object_name, pairs};

const MAX_PREVIEW_BYTES: usize = 60 * 1024;
const MAX_DEFINITION_READS: usize = 48;

#[derive(Debug)]
pub(crate) struct MigrationPreview {
    pub grid: Grid,
    pub sql: String,
    pub statements: usize,
    pub sqlite_steps: Vec<MigrationStep>,
}

#[derive(Debug)]
struct MigrationItem {
    object: String,
    table: String,
    change: String,
    decision: Decision,
}

#[derive(Debug)]
enum Decision {
    Statement(MigrationStepKind, String),
    Manual(&'static str),
}

#[derive(Default)]
struct Plan {
    items: Vec<MigrationItem>,
    reads: usize,
}

impl Plan {
    fn item(&mut self, object: TableKey<'_>, change: impl Into<String>, decision: Decision) -> Result<()> {
        if self.items.len() == PREVIEW_ROWS {
            return Err(Error::Invalid("The migration exceeds the preview row limit. Compare a smaller schema.".into()));
        }
        self.items.push(MigrationItem { object: object_name(object), table: object.1.to_owned(), change: change.into(), decision });
        Ok(())
    }

    fn manual(&mut self, object: TableKey<'_>, change: impl Into<String>, detail: &'static str) -> Result<()> {
        self.item(object, change, Decision::Manual(detail))
    }

    async fn definition(&mut self, ctx: &Context, source: &Source, table: &CatalogTable) -> std::result::Result<String, &'static str> {
        if self.reads == MAX_DEFINITION_READS {
            return Err("The preview's exact-definition read limit was reached.");
        }
        self.reads += 1;
        let response =
            driver::run(ctx, source, Request::new("definition").object(&table.object)).await.map_err(|_| "The stored table definition could not be read.")?;
        verify_definition(table, response.definition)
    }

    fn finish(self, engine: Engine) -> Result<MigrationPreview> {
        let mut grid = Preview::new(&["Object", "Change", "Preview", "Details"]);
        let mut statements = 0;
        for item in &self.items {
            match &item.decision {
                Decision::Statement(kind, _) => {
                    statements += 1;
                    grid.row(&[
                        &item.object,
                        &item.change,
                        "SQL available",
                        match kind {
                            MigrationStepKind::CreateTable => "Create the missing table",
                            MigrationStepKind::AddColumn => "Add a nullable column",
                        },
                    ]);
                }
                Decision::Manual(detail) => grid.row(&[&item.object, &item.change, "Manual review", detail]),
            }
        }
        let mut sql = String::new();
        let mut sqlite_steps = Vec::new();
        if statements > 0 {
            sql.push_str("-- Schema migration preview\n-- Confirm the destination database and review the listed changes before running.\n");
            if statements < self.items.len() {
                sql.push_str("-- This is a partial migration. Review the manual items separately.\n");
            }
            if engine == Engine::Mysql {
                sql.push_str("-- MySQL DDL can commit implicitly.\n\n");
            } else {
                sql.push_str("\nBEGIN;\n\n");
            }
            for item in self.items {
                if let Decision::Statement(kind, statement) = item.decision {
                    sql.push_str(&statement);
                    sql.push_str("\n\n");
                    if sql.len() > MAX_PREVIEW_BYTES {
                        return Err(Error::Invalid("The generated SQL exceeds the preview size limit. Compare a smaller schema.".into()));
                    }
                    if engine == Engine::Sqlite {
                        sqlite_steps.push(MigrationStep { kind, table: item.table, sql: statement });
                    }
                }
            }
            if engine != Engine::Mysql {
                sql.push_str("COMMIT;\n");
            }
        }
        Ok(MigrationPreview { grid: grid.finish(), sql, statements, sqlite_steps })
    }
}

/// Previews additive changes to the current database using the desired catalog as the reference.
///
/// # Errors
/// Rejects inconsistent snapshots, engine mismatches, and output that cannot fit in the review.
pub(crate) async fn preview(
    ctx: &Context,
    current: &CatalogSnapshot,
    desired: &CatalogSnapshot,
    desired_source: &Source,
    current_source: &Source,
) -> Result<MigrationPreview> {
    let engine = current.engine;
    if desired.engine != engine || current_source.engine() != engine || desired_source.engine() != engine {
        return Err(Error::Invalid("Migration preview requires two complete snapshots of the same database engine.".into()));
    }
    let targets = catalog_tables(current);
    let reference = catalog_tables(desired);
    if targets.len() != current.tables.len() || reference.len() != desired.tables.len() {
        return Err(Error::Invalid("The catalogs contain ambiguous object identities.".into()));
    }

    let mut plan = Plan::default();
    let mut create = BTreeMap::new();
    for (key, before, after) in pairs(&targets, &reference) {
        match (before, after) {
            (Some(before), Some(after)) => preview_existing(ctx, &mut plan, key, before, after, current_source, desired_source).await?,
            (Some(_), None) => plan.manual(key, "Remove object", "Review the data and dependencies before removing this object.")?,
            (None, Some(table)) => {
                if engine == Engine::Sqlite && targets.keys().any(|other| other.0 == key.0 && other.1.eq_ignore_ascii_case(key.1)) {
                    plan.manual(key, "Create object", "An existing SQLite object uses the same name with different casing.")?;
                } else if engine == Engine::Sqlite && table.object.kind == "table" && table.facets.len() == 1 && !table.columns.is_empty() {
                    create.insert(key, *table);
                } else {
                    plan.manual(key, "Create object", "An exact standalone table definition is required. Review the object and its dependencies.")?;
                }
            }
            _ => {}
        }
    }
    preview_creates(ctx, &mut plan, &targets, &reference, create, desired_source).await?;
    plan.finish(engine)
}

async fn preview_existing(
    ctx: &Context,
    plan: &mut Plan,
    key: TableKey<'_>,
    before: &CatalogTable,
    after: &CatalogTable,
    current_source: &Source,
    desired_source: &Source,
) -> Result<()> {
    let engine = current_source.engine();
    if same_table(engine, before, after) {
        return Ok(());
    }
    let change = "Change table";
    if before.object.kind != "table" || after.object.kind != "table" {
        return plan.manual(key, "Change object", "Review replacement of this view or table definition.");
    }
    if before.columns.is_empty() || !after.columns.starts_with(&before.columns) {
        return plan.manual(key, change, "Review removed, reordered, or changed columns and preserve their data.");
    }
    if comparable_foreign_keys(engine, before) != comparable_foreign_keys(engine, after) {
        return plan.manual(key, change, "Foreign-key changes need review before generating a migration.");
    }
    let new_columns = &after.columns[before.columns.len()..];
    if new_columns.is_empty() {
        return plan.manual(key, change, "Review changed indexes, constraints, triggers, or the object definition.");
    }
    if !facets_allow_columns(engine, before, after) {
        return plan.manual(key, change, "Other definitions are changed or unreadable. Review indexes, constraints, and table options together.");
    }
    let Some(statements) = new_columns.iter().map(|column| column_statement(engine, &before.object, column)).collect::<Option<Vec<_>>>() else {
        return plan.manual(key, change, "Review column types, defaults, nullability, or generated values before changing the table.");
    };
    if engine == Engine::Sqlite
        && let Err(reason) = check_sqlite_columns(ctx, plan, before, after, current_source, desired_source).await
    {
        return plan.manual(key, change, reason);
    }
    for (column, statement) in new_columns.iter().zip(statements) {
        plan.item(key, format!("Add column {}", column.name), Decision::Statement(MigrationStepKind::AddColumn, statement))?;
    }
    Ok(())
}

fn same_table(engine: Engine, left: &CatalogTable, right: &CatalogTable) -> bool {
    left.object.kind == right.object.kind
        && left.columns == right.columns
        && left.facets == right.facets
        && !left.facets.is_empty()
        && !left.facets.values().any(String::is_empty)
        && comparable_foreign_keys(engine, left) == comparable_foreign_keys(engine, right)
}

fn facets_allow_columns(engine: Engine, before: &CatalogTable, after: &CatalogTable) -> bool {
    let table_definition = match engine {
        Engine::Sqlite => format!("table {}", before.object.name),
        Engine::Postgres | Engine::Mysql => "object definition".into(),
    };
    let complete = |table: &CatalogTable| table.facets.contains_key(&table_definition) && table.facets.values().all(|hash| !hash.is_empty());
    if !complete(before) || !complete(after) {
        return false;
    }
    if engine == Engine::Sqlite {
        before.facets.iter().filter(|(name, _)| **name != table_definition).eq(after.facets.iter().filter(|(name, _)| **name != table_definition))
    } else {
        before.facets == after.facets
    }
}

type Tables<'a> = BTreeMap<TableKey<'a>, &'a CatalogTable>;

async fn preview_creates(
    ctx: &Context,
    plan: &mut Plan,
    targets: &Tables<'_>,
    reference: &Tables<'_>,
    mut candidates: Tables<'_>,
    desired_source: &Source,
) -> Result<()> {
    let mut created = BTreeSet::new();
    while !candidates.is_empty() {
        let mut any_resolved = false;
        let missing: Vec<_> = candidates.keys().copied().collect();
        for key in missing {
            let table = candidates[&key];
            let dependency = dependency_status(table, key, targets, reference, &created, &candidates);
            let reason = match dependency {
                Dependencies::Pending => continue,
                Dependencies::Unavailable => Some("A foreign-key dependency is absent, changed, or requires manual review."),
                Dependencies::Ready => match plan.definition(ctx, desired_source, table).await.and_then(|ddl| sqlite_create_statement(&ddl, key.1)) {
                    Ok(statement) => {
                        plan.item(key, "Create table", Decision::Statement(MigrationStepKind::CreateTable, statement))?;
                        created.insert(key);
                        None
                    }
                    Err(reason) => Some(reason),
                },
            };
            if let Some(reason) = reason {
                plan.manual(key, "Create table", reason)?;
            }
            candidates.remove(&key);
            any_resolved = true;
        }
        if !any_resolved {
            for key in candidates.into_keys() {
                plan.manual(key, "Create table", "A circular foreign-key dependency needs a manual creation order.")?;
            }
            break;
        }
    }
    Ok(())
}

enum Dependencies {
    Pending,
    Ready,
    Unavailable,
}

fn dependency_status<'a>(
    table: &'a CatalogTable,
    key: TableKey<'a>,
    targets: &Tables<'a>,
    reference: &Tables<'a>,
    created: &BTreeSet<TableKey<'a>>,
    pending: &Tables<'a>,
) -> Dependencies {
    let mut needs_pending = false;
    for foreign_key in &table.foreign_keys {
        let parent = foreign_key.target();
        if parent == key || created.contains(&parent) {
            continue;
        }
        if let Some(existing) = targets.get(&parent) {
            if reference.get(&parent).is_some_and(|expected| same_table(Engine::Sqlite, existing, expected)) {
                continue;
            }
            return Dependencies::Unavailable;
        }
        if !pending.contains_key(&parent) {
            return Dependencies::Unavailable;
        }
        needs_pending = true;
    }
    if needs_pending { Dependencies::Pending } else { Dependencies::Ready }
}

fn verify_definition(table: &CatalogTable, ddl: String) -> std::result::Result<String, &'static str> {
    let key = format!("table {}", table.object.name);
    if table.facets.get(&key) != Some(&fingerprint(&ddl)) {
        return Err("The stored definition differs from the catalog snapshot. Refresh both schemas.");
    }
    Ok(ddl)
}

fn fingerprint(data: &str) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(data.as_bytes()) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

pub(crate) fn quote_identifier(engine: Engine, identifier: &str) -> Option<String> {
    if identifier.is_empty() || identifier.chars().any(deceptive) {
        return None;
    }
    let quote = if engine == Engine::Mysql { '`' } else { '"' };
    let value = identifier.replace(quote, &quote.to_string().repeat(2));
    Some(format!("{quote}{value}{quote}"))
}

fn deceptive(character: char) -> bool {
    character.is_control()
        || matches!(
            character, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}' | '\u{00AD}'
        )
}

fn column_statement(engine: Engine, table: &driver::Object, column: &CatalogColumn) -> Option<String> {
    if !column.nullable || column.primary_key != 0 {
        return None;
    }
    let decl = column_definition(engine, column)?;
    let table_name = quote_identifier(engine, &table.name)?;
    let qualified = if table.schema.is_empty() {
        if engine != Engine::Sqlite {
            return None;
        }
        format!("main.{table_name}")
    } else {
        format!("{}.{table_name}", quote_identifier(engine, &table.schema)?)
    };
    let only = if engine == Engine::Postgres { "ONLY " } else { "" };
    Some(format!("ALTER TABLE {only}{qualified} ADD COLUMN {decl};"))
}

fn column_definition(engine: Engine, column: &CatalogColumn) -> Option<String> {
    let default = match column.default.as_deref() {
        None => "",
        Some(value) if value.trim().eq_ignore_ascii_case("NULL") => " DEFAULT NULL",
        Some(_) => return None,
    };
    let data_type = validated_type(engine, &column.data_type)?;
    let collation = column_collation(engine, &column.options)?;
    let name = quote_identifier(engine, &column.name)?;
    Some(format!("{name} {data_type}{collation}{default}"))
}

fn column_collation(engine: Engine, options: &str) -> Option<String> {
    if engine == Engine::Sqlite {
        return options.is_empty().then(String::new);
    }
    let options: [Option<String>; 3] = serde_json::from_str(options).ok()?;
    if options[..2].iter().any(|option| option.as_ref().is_some_and(|value| !value.is_empty())) {
        return None;
    }
    match (engine, options[2].as_deref()) {
        (_, None) | (Engine::Postgres, Some("pg_catalog.\"default\"")) => Some(String::new()),
        (Engine::Mysql, Some(collation)) if collation.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') => {
            let collation = quote_identifier(Engine::Mysql, collation)?;
            Some(format!(" COLLATE {collation}"))
        }
        _ => None,
    }
}

fn validated_type(engine: Engine, data_type: &str) -> Option<&str> {
    let data_type = data_type.trim();
    let normalized = data_type.split_ascii_whitespace().collect::<Vec<_>>().join(" ").to_ascii_lowercase();
    let (base, dimensions) = if let Some((head, remainder)) = normalized.split_once('(') {
        let (dimensions, suffix) = remainder.split_once(')')?;
        let parsed: Option<Vec<_>> = dimensions
            .split(',')
            .map(|part| {
                let value = part.trim();
                if value.is_empty() || value.len() > 8 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                value.parse::<u32>().ok()
            })
            .collect();
        let suffix = suffix.trim();
        let base = if suffix.is_empty() { head.trim().to_owned() } else { format!("{} {suffix}", head.trim()) };
        (base, parsed?)
    } else {
        (normalized, Vec::new())
    };
    let base = base.as_str();
    let classic = matches!(base, "text" | "integer" | "int" | "smallint" | "bigint" | "real" | "boolean" | "date");
    let length = matches!(base, "char" | "character" | "varchar" | "character varying" | "nchar" | "nvarchar" | "binary" | "varbinary");
    let decimal = matches!(base, "numeric" | "decimal");
    let time =
        matches!(base, "timestamp" | "time" | "timestamp without time zone" | "timestamp with time zone" | "time with time zone" | "time without time zone");
    let allowed = match engine {
        Engine::Sqlite => classic || length || decimal || time || matches!(base, "blob" | "any" | "float" | "double" | "double precision" | "datetime"),
        Engine::Postgres => {
            classic
                || matches!(
                    base,
                    "character" | "char" | "varchar" | "character varying" | "numeric" | "decimal" | "double precision" | "bytea" | "uuid" | "json" | "jsonb"
                )
                || time
        }
        Engine::Mysql => {
            classic
                || length
                || decimal
                || matches!(
                    base,
                    "time"
                        | "timestamp"
                        | "datetime"
                        | "tinyint"
                        | "mediumint"
                        | "int unsigned"
                        | "bigint unsigned"
                        | "smallint unsigned"
                        | "tinyint unsigned"
                        | "mediumint unsigned"
                        | "float"
                        | "double"
                        | "blob"
                        | "tinyblob"
                        | "mediumblob"
                        | "longblob"
                        | "tinytext"
                        | "mediumtext"
                        | "longtext"
                        | "json"
                )
        }
    };
    let safe = match dimensions.as_slice() {
        [] => true,
        [size] if length => (1..=1_048_576).contains(size),
        [precision] if decimal => (1..=1000).contains(precision),
        [precision, scale] if decimal => (1..=1000).contains(precision) && scale <= precision,
        [precision] if time || base == "datetime" => *precision <= 6,
        [width]
            if engine == Engine::Mysql
                && matches!(
                    base,
                    "tinyint"
                        | "smallint"
                        | "mediumint"
                        | "int"
                        | "integer"
                        | "bigint"
                        | "tinyint unsigned"
                        | "smallint unsigned"
                        | "mediumint unsigned"
                        | "int unsigned"
                        | "bigint unsigned"
                ) =>
        {
            (1..=255).contains(width)
        }
        _ => false,
    };
    (allowed && safe).then_some(data_type)
}

async fn check_sqlite_columns(
    ctx: &Context,
    plan: &mut Plan,
    before: &CatalogTable,
    after: &CatalogTable,
    current_source: &Source,
    desired_source: &Source,
) -> std::result::Result<(), &'static str> {
    let before_ddl = plan.definition(ctx, current_source, before).await?;
    let after_ddl = plan.definition(ctx, desired_source, after).await?;
    let missing = &after.columns[before.columns.len()..];
    compare_sqlite_appends(&before_ddl, &after_ddl, &before.object.name, missing)
}

fn compare_sqlite_appends(before: &str, after: &str, table_name: &str, additions: &[CatalogColumn]) -> std::result::Result<(), &'static str> {
    let before = parse_sqlite_table(before, table_name)?;
    let after = parse_sqlite_table(after, table_name)?;
    let known: BTreeMap<_, _> = additions.iter().map(|column| (column.name.as_str(), column)).collect();
    let mut seen = BTreeSet::new();
    let mut remaining = Vec::new();
    for clause in after.clauses {
        let name = declaration_name(&clause);
        if let Some(name) = name.as_deref()
            && let Some((name, column)) = known.get_key_value(name)
        {
            if !seen.insert(*name) || !simple_sqlite_clause(&clause, column) {
                return Err("Review additional SQLite column constraints, collation, or generated expressions.");
            }
        } else {
            remaining.push(clause);
        }
    }
    if seen.len() != additions.len()
        || before.strict != after.strict
        || before.without_rowid != after.without_rowid
        || before.clauses.len() != remaining.len()
        || !before.clauses.iter().zip(&remaining).all(|(left, right)| equal_tokens(left, right))
    {
        return Err("Other parts of the stored SQLite table definition also changed.");
    }
    Ok(())
}

fn sqlite_create_statement(ddl: &str, table: &str) -> std::result::Result<String, &'static str> {
    let parsed = parse_sqlite_table(ddl, table)?;
    let raw = ddl[..parsed.statement_end].trim().trim_end_matches(';').trim_end();
    Ok(format!("{raw}\n;"))
}

fn simple_sqlite_clause(clause: &[SqlToken<'_>], column: &CatalogColumn) -> bool {
    let Some(sql) = column_definition(Engine::Sqlite, column) else { return false };
    let Ok((expected, _)) = tokenize_sqlite(&sql) else { return false };
    // The column name has already been checked against the catalog, independently of identifier quoting.
    if equal_tokens(&clause[1..], &expected[1..]) {
        return true;
    }
    let position = expected.iter().position(|token| token.keyword("DEFAULT")).unwrap_or(expected.len());
    let mut optional_null = expected;
    optional_null.insert(position, SqlToken::Word("NULL"));
    equal_tokens(&clause[1..], &optional_null[1..])
}

fn declaration_name<'a>(clause: &[SqlToken<'a>]) -> Option<Cow<'a, str>> {
    let first = *clause.first()?;
    const CONSTRAINTS: [&str; 5] = ["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"];
    if CONSTRAINTS.iter().any(|keyword| first.keyword(keyword)) {
        return None;
    }
    first.identifier()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SqlToken<'a> {
    Word(&'a str),
    Quoted { open: char, content: &'a str },
    Symbol(char),
}

impl<'a> SqlToken<'a> {
    fn keyword(self, expected: &str) -> bool {
        matches!(self, Self::Word(word) if word.eq_ignore_ascii_case(expected))
    }

    fn identifier(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Word(word) | Self::Quoted { open: '[', content: word } => Some(Cow::Borrowed(word)),
            Self::Quoted { open, content } => Some(Cow::Owned(content.replace(&open.to_string().repeat(2), &open.to_string()))),
            Self::Symbol(_) => None,
        }
    }
}

fn equal_tokens(left: &[SqlToken<'_>], right: &[SqlToken<'_>]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| match (left, right) {
            (SqlToken::Word(left), SqlToken::Word(right)) => left.eq_ignore_ascii_case(right),
            _ => left == right,
        })
}

struct SqliteTable<'a> {
    clauses: Vec<Vec<SqlToken<'a>>>,
    strict: bool,
    without_rowid: bool,
    statement_end: usize,
}

const BAD_DDL: &str = "The source needs a single standalone SQLite CREATE TABLE definition.";

fn parse_sqlite_table<'a>(ddl: &'a str, name: &str) -> std::result::Result<SqliteTable<'a>, &'static str> {
    let (tokens, statement_end) = tokenize_sqlite(ddl)?;
    let Some((header, body)) = tokens.split_first_chunk::<4>() else { return Err(BAD_DDL) };
    if !header[0].keyword("CREATE") || !header[1].keyword("TABLE") || header[2].identifier().as_deref() != Some(name) || header[3] != SqlToken::Symbol('(') {
        return Err(BAD_DDL);
    }
    let mut depth = 0usize;
    let mut clauses = Vec::new();
    let mut clause = Vec::new();
    let mut rest = body.iter();
    loop {
        let token = *rest.next().ok_or(BAD_DDL)?;
        match token {
            SqlToken::Symbol(';') => return Err(BAD_DDL),
            SqlToken::Symbol(')') if depth == 0 => {
                if clause.is_empty() {
                    return Err(BAD_DDL);
                }
                clauses.push(clause);
                break;
            }
            SqlToken::Symbol(',') if depth == 0 => {
                if clause.is_empty() {
                    return Err(BAD_DDL);
                }
                clauses.push(std::mem::take(&mut clause));
            }
            SqlToken::Symbol('(') => {
                depth += 1;
                clause.push(token);
            }
            SqlToken::Symbol(')') => {
                depth -= 1;
                clause.push(token);
            }
            _ => clause.push(token),
        }
    }
    let trailing = rest.as_slice();
    let options = trailing.strip_suffix(&[SqlToken::Symbol(';')]).unwrap_or(trailing);
    let mut table = SqliteTable { clauses, strict: false, without_rowid: false, statement_end };
    if !options.is_empty() {
        for part in options.split(|token| *token == SqlToken::Symbol(',')) {
            match part {
                [strict] if strict.keyword("STRICT") && !table.strict => table.strict = true,
                [without, rowid] if without.keyword("WITHOUT") && rowid.keyword("ROWID") && !table.without_rowid => table.without_rowid = true,
                _ => return Err(BAD_DDL),
            }
        }
    }
    Ok(table)
}

fn tokenize_sqlite(sql: &str) -> std::result::Result<(Vec<SqlToken<'_>>, usize), &'static str> {
    if sql.len() > MAX_PREVIEW_BYTES || sql.chars().any(|c| !matches!(c, '\n' | '\r' | '\t') && deceptive(c)) {
        return Err(BAD_DDL);
    }
    let mut tokens = Vec::new();
    let mut tail = sql;
    let mut statement_end = 0;
    while {
        tail = tail.trim_start();
        !tail.is_empty()
    } {
        let first = tail.chars().next().ok_or(BAD_DDL)?;
        if let Some(comment) = tail.strip_prefix("--") {
            tail = comment.split_once('\n').map_or("", |(_, rest)| rest);
            continue;
        }
        if let Some(comment) = tail.strip_prefix("/*") {
            tail = comment.split_once("*/").ok_or(BAD_DDL)?.1;
            continue;
        }
        let (token, size) = if matches!(first, '"' | '\'' | '`' | '[') {
            let close = if first == '[' { ']' } else { first };
            let mut search = first.len_utf8();
            let end = loop {
                let offset = tail[search..].find(close).ok_or(BAD_DDL)?;
                let end = search + offset;
                search = end + close.len_utf8();
                if first == '[' || !tail[search..].starts_with(close) {
                    break end;
                }
                search += close.len_utf8();
            };
            (SqlToken::Quoted { open: first, content: &tail[first.len_utf8()..end] }, search)
        } else if sqlite_word(first) {
            let size = tail.find(|char| !sqlite_word(char)).unwrap_or(tail.len());
            (SqlToken::Word(&tail[..size]), size)
        } else {
            (SqlToken::Symbol(first), first.len_utf8())
        };
        tokens.push(token);
        tail = &tail[size..];
        statement_end = sql.len() - tail.len();
    }
    Ok((tokens, statement_end))
}

fn sqlite_word(character: char) -> bool {
    character.is_alphanumeric() || matches!(character, '_' | '$') || !character.is_ascii() && !character.is_whitespace()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema_tools::ForeignKey;

    fn column(name: &str, data_type: &str, options: &str) -> CatalogColumn {
        CatalogColumn { name: name.to_owned(), data_type: data_type.to_owned(), nullable: true, default: None, primary_key: 0, options: options.to_owned() }
    }

    fn table(name: &str, ddl: &str) -> CatalogTable {
        let object = driver::Object { schema: String::new(), name: name.into(), kind: "table".into() };
        CatalogTable {
            object,
            columns: vec![column("id", "INTEGER", "")],
            facets: [(format!("table {name}"), fingerprint(ddl))].into_iter().collect(),
            foreign_keys: Vec::new(),
        }
    }

    #[test]
    fn exact_sqlite_definition_needs_the_snapshot_hash_and_one_matching_create_table() {
        let raw = "CREATE TABLE \"tab\"\"le\"(name TEXT DEFAULT 'x; y', id INTEGER, PRIMARY KEY (id, name)) WITHOUT ROWID, STRICT";
        let table = table("tab\"le", raw);
        assert_eq!(verify_definition(&table, raw.into()).unwrap(), raw);
        assert!(verify_definition(&table, "CREATE TABLE x (id INT)".into()).is_err());
        assert_eq!(sqlite_create_statement(raw, "tab\"le").unwrap(), format!("{raw}\n;"));
        for invalid in [
            "CREATE TABLE x (id INTEGER); DROP TABLE other",
            "CREATE TABLE x (id INTEGER) AS SELECT 1",
            "CREATE TABLE IF NOT EXISTS x (id INTEGER)",
            "CREATE VIRTUAL TABLE x USING csv(filename='data.csv')",
            "CREATE TABLE x (id INTEGER);;",
            "CREATE TABLE x (id INTEGER",
            "CREATE TABLE x (id INTEGER), STRICT",
            "CREATE TABLE y (id INTEGER)",
        ] {
            assert!(sqlite_create_statement(invalid, "x").is_err(), "{invalid}");
        }
        let commented = "CREATE TABLE [x] ([id] INT) -- DROP TABLE other";
        assert_eq!(sqlite_create_statement(commented, "x").unwrap(), "CREATE TABLE [x] ([id] INT)\n;");
    }

    #[test]
    fn sqlite_appends_only_the_confirmed_column_declarations() {
        let before = "CREATE TABLE t(id INTEGER, CHECK (id > 0))";
        let extension = column("note", "TEXT", "");
        let safe = "CREATE TABLE t(id  INTEGER, \"note\" text NULL, CHECK (id > 0))";
        assert!(compare_sqlite_appends(before, safe, "t", std::slice::from_ref(&extension)).is_ok());
        for unsafe_change in [
            "CREATE TABLE t(id INTEGER, note TEXT UNIQUE, CHECK (id > 0))",
            "CREATE TABLE t(id INTEGER, note TEXT COLLATE NOCASE, CHECK (id > 0))",
            "CREATE TABLE t(id INTEGER, note TEXT, CHECK (id >= 0))",
            "CREATE TABLE t(id INTEGER, note TEXT)",
            "CREATE TABLE t(id BIGINT, note TEXT, CHECK (id > 0))",
            "CREATE TABLE t(id INTEGER, note TEXT, CHECK (id > 0)) STRICT",
        ] {
            assert!(compare_sqlite_appends(before, unsafe_change, "t", std::slice::from_ref(&extension)).is_err(), "{unsafe_change}");
        }
    }

    #[test]
    fn generates_dialect_specific_qualified_additions_and_rejects_unsupported_options() {
        let pg = driver::Object { schema: "sales".into(), name: "A\"B".into(), kind: "table".into() };
        let pg_column = column("tax", "numeric(10, 2)", r#"["", "", null]"#);
        assert_eq!(
            column_statement(Engine::Postgres, &pg, &pg_column).as_deref(),
            Some("ALTER TABLE ONLY \"sales\".\"A\"\"B\" ADD COLUMN \"tax\" numeric(10, 2);")
        );

        let mysql = driver::Object { schema: "destination".into(), name: "my`table".into(), kind: "table".into() };
        let mysql_column = column("note", "varchar(80)", r#"["", null, "utf8mb4_0900_ai_ci"]"#);
        assert_eq!(
            column_statement(Engine::Mysql, &mysql, &mysql_column).as_deref(),
            Some("ALTER TABLE `destination`.`my``table` ADD COLUMN `note` varchar(80) COLLATE `utf8mb4_0900_ai_ci`;")
        );
        assert!(column_statement(Engine::Mysql, &mysql, &column("note", "text", r#"["STORED GENERATED", null, null]"#)).is_none());
        assert!(column_statement(Engine::Postgres, &pg, &column("note", "text; DROP TABLE t", r#"["", "", null]"#)).is_none());
        assert!(column_statement(Engine::Postgres, &pg, &column("note", "text", "unreadable")).is_none());
        let mut required = column("note", "text", r#"["", "", null]"#);
        required.nullable = false;
        assert!(column_statement(Engine::Postgres, &pg, &required).is_none());
    }

    #[test]
    fn dependency_gate_honors_existing_compatible_parents_and_refuses_missing_or_changed_ones() {
        let parent = table("y", "CREATE TABLE y (id INTEGER PRIMARY KEY)");
        let incompatible_parent = table("y", "CREATE TABLE y (id TEXT PRIMARY KEY)");
        let mut child = table("a", "CREATE TABLE a (id INTEGER REFERENCES y(id))");
        child.foreign_keys.push(ForeignKey {
            name: "fk_parent".into(),
            target_schema: String::new(),
            target_name: "y".into(),
            columns: Vec::new(),
            on_update: "NO ACTION".into(),
            on_delete: "NO ACTION".into(),
            match_type: String::new(),
        });
        let key = ("", "a");
        let reference = BTreeMap::from([(("", "y"), &parent), (key, &child)]);
        let empty = BTreeMap::new();
        let created = BTreeSet::new();
        assert!(matches!(dependency_status(&child, key, &empty, &reference, &created, &reference), Dependencies::Pending));
        assert!(matches!(dependency_status(&child, key, &empty, &reference, &created, &empty), Dependencies::Unavailable));
        assert!(matches!(dependency_status(&child, key, &empty, &reference, &BTreeSet::from([("", "y")]), &empty), Dependencies::Ready));
        let existing = BTreeMap::from([(("", "y"), &incompatible_parent)]);
        assert!(matches!(dependency_status(&child, key, &existing, &reference, &created, &empty), Dependencies::Unavailable));
        let existing = BTreeMap::from([(("", "y"), &parent)]);
        assert!(matches!(dependency_status(&child, key, &existing, &reference, &created, &empty), Dependencies::Ready));
    }

    #[test]
    fn manual_changes_are_reported_and_never_leak_into_generated_sql() {
        let mut plan = Plan::default();
        plan.manual(("public", "old"), "Remove object", "Requires manual review.").unwrap();
        let preview = plan.finish(Engine::Postgres).unwrap();
        assert_eq!(preview.statements, 0);
        assert!(preview.sql.is_empty());
        assert_eq!(preview.grid.rows[0][2].text, "Manual review");

        let mut plan = Plan::default();
        let create = MigrationStepKind::CreateTable;
        plan.item(("", "parent"), "Create table", Decision::Statement(create, "CREATE TABLE parent (id INTEGER PRIMARY KEY);".into())).unwrap();
        plan.item(("", "dependent"), "Create table", Decision::Statement(create, "CREATE TABLE dependent (id INTEGER REFERENCES parent(id));".into())).unwrap();
        plan.manual(("", "old"), "Remove object", "Requires manual review.").unwrap();
        let preview = plan.finish(Engine::Sqlite).unwrap();
        assert_eq!(preview.statements, 2);
        assert_eq!(preview.sqlite_steps.iter().map(|step| step.table.as_str()).collect::<Vec<_>>(), ["parent", "dependent"]);
        assert!(preview.sqlite_steps.iter().all(|step| preview.sql.contains(&step.sql)));
        assert!(preview.sql.contains("BEGIN;"));
        assert!(preview.sql.ends_with("COMMIT;\n"));
        assert!(preview.sql.find("CREATE TABLE parent").unwrap() < preview.sql.find("CREATE TABLE dependent").unwrap());
        assert!(!preview.sql.contains("DROP"));
    }
}
