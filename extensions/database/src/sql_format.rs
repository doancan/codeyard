//! SQL formatting with the active database driver's dialect.

use std::ops::Range;

use crate::driver::Engine;

pub(crate) use sql_format::{DOCUMENT_LIMIT, FormatEdit};

fn dialect(engine: Engine) -> sql_format::Engine {
    match engine {
        Engine::Sqlite => sql_format::Engine::Sqlite,
        Engine::Postgres => sql_format::Engine::Postgres,
        Engine::Mysql => sql_format::Engine::Mysql,
    }
}

pub(crate) fn format(sql: &str, engine: Engine) -> Result<Option<String>, &'static str> {
    sql_format::format(sql, dialect(engine))
}

pub(crate) fn document_edits(sql: &str, engine: Engine, indentation: &str, selection: Option<Range<usize>>) -> Result<Vec<FormatEdit>, &'static str> {
    sql_format::document_edits(sql, dialect(engine), indentation, selection)
}

pub(crate) fn selection_edits(sql: &str, engine: Engine, indentation: &str, selections: &[Range<usize>]) -> Result<Vec<FormatEdit>, &'static str> {
    sql_format::selection_edits(sql, dialect(engine), indentation, selections)
}
