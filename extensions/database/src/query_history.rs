//! Opt-in history of successfully executed statements, scoped to a saved connection or SQLite file.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::num::NonZeroU64;
use std::time::SystemTime;

use codeyard_extension::prelude::{Context, Error, Result};
use serde::{Deserialize, Serialize};

use crate::driver::Source;
use crate::profiles;
use crate::query_library::validate_sql;
use crate::saved_file_scope::FileScope;

const STATEMENT_LIMIT: usize = 50;
const LIBRARY_BYTE_LIMIT: usize = 2 * 1024 * 1024;
const SQLITE_HISTORY_KEY: &str = "sqlite-query-history";
const SQLITE_HISTORY_VERSION: u8 = 1;
const SQLITE_HISTORY_ATTEMPTS: usize = 8;

#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct History {
    pub(crate) enabled: bool,
    pub(crate) statements: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    consent: Option<NonZeroU64>,
}

impl fmt::Debug for History {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("History").field("enabled", &self.enabled).field("statement_count", &self.statements.len()).finish_non_exhaustive()
    }
}

impl History {
    pub(crate) fn consent(&self) -> Option<u64> {
        self.consent.map(NonZeroU64::get)
    }

    pub(crate) fn set_enabled(&mut self, enabled: bool) {
        if enabled == self.enabled {
            return;
        }
        self.enabled = enabled;
        self.clear();
    }

    pub(crate) fn record(&mut self, sql: &str) {
        if !self.enabled || validate_sql(sql).is_err() || self.statements.first().is_some_and(|latest| latest == sql) {
            return;
        }
        self.statements.retain(|statement| statement != sql);
        self.statements.insert(0, sql.into());
        self.statements.truncate(STATEMENT_LIMIT);
    }

    pub(crate) fn clear(&mut self) {
        self.statements.clear();
        // Pending queries may write only under the opt-in that began the run.
        self.consent = self.enabled.then(|| new_consent(self.consent));
    }

    fn validate_stored(&self) -> Result<()> {
        if !self.enabled || self.consent.is_none() || self.statements.len() > STATEMENT_LIMIT {
            return Err(invalid_history());
        }
        let mut seen = HashSet::new();
        for statement in &self.statements {
            if validate_sql(statement).is_err() || !seen.insert(statement.as_str()) {
                return Err(invalid_history());
            }
        }
        Ok(())
    }
}

fn new_consent(previous: Option<NonZeroU64>) -> NonZeroU64 {
    let random = RandomState::new();
    let now = SystemTime::now();
    let mut counter = 0u64;
    loop {
        if let Some(token) = NonZeroU64::new(random.hash_one((now, counter)))
            && Some(token) != previous
        {
            return token;
        }
        counter = counter.wrapping_add(1);
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct ServerLibrary(BTreeMap<String, History>);

impl ServerLibrary {
    pub(crate) fn get(&self, profile_id: u64) -> Option<&History> {
        self.0.get(&profile_id.to_string())
    }

    pub(crate) fn set(&mut self, profile_id: u64, history: History) {
        if history.enabled {
            self.0.insert(profile_id.to_string(), history);
        } else {
            self.forget_profile(profile_id);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn forget_profile(&mut self, profile_id: u64) {
        self.0.remove(&profile_id.to_string());
    }

    pub(crate) fn validate(&self) -> Result<()> {
        for (profile_id, history) in &self.0 {
            // The shared profile catalog supports untagged legacy input, so use
            // JSON object keys directly and validate their canonical numeric form.
            if !profile_id.parse::<NonZeroU64>().is_ok_and(|id| id.to_string() == *profile_id) {
                return Err(invalid_history());
            }
            history.validate_stored()?;
        }
        serialize_bounded(self).map(|_| ())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SqliteCatalog {
    version: u8,
    files: Vec<SqliteHistory>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SqliteHistory {
    root: String,
    uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_id: Option<String>,
    history: History,
}

impl SqliteHistory {
    fn scope(&self) -> FileScope<'_> {
        FileScope { root: &self.root, uri: &self.uri, host_id: self.host_id.as_deref() }
    }
}

impl SqliteCatalog {
    fn decode(bytes: Option<&[u8]>) -> Result<Self> {
        let Some(bytes) = bytes else { return Ok(Self { version: SQLITE_HISTORY_VERSION, files: Vec::new() }) };
        if bytes.len() > LIBRARY_BYTE_LIMIT {
            return Err(history_full());
        }
        let catalog: Self = serde_json::from_slice(bytes).map_err(|_| invalid_history())?;
        if catalog.version != SQLITE_HISTORY_VERSION {
            return Err(Error::Invalid("SQLite query history uses an unsupported catalog format.".into()));
        }
        let mut scopes = HashSet::new();
        for entry in &catalog.files {
            let scope = entry.scope();
            scope.validate()?;
            entry.history.validate_stored()?;
            if !scopes.insert((scope.root, scope.uri, scope.host_id)) {
                return Err(invalid_history());
            }
        }
        Ok(catalog)
    }

    fn update<T>(ctx: &Context, scope: FileScope<'_>, mut change: impl FnMut(&mut History) -> Result<T>) -> Result<T> {
        scope.check_current(ctx)?;
        let storage = ctx.storage();
        for _ in 0..SQLITE_HISTORY_ATTEMPTS {
            let expected = storage.get(SQLITE_HISTORY_KEY);
            let mut catalog = Self::decode(expected.as_deref())?;
            let index = catalog.files.iter().position(|entry| entry.scope() == scope);
            let current = index.map(|index| &catalog.files[index].history);
            let mut history = current.cloned().unwrap_or_default();
            let result = change(&mut history)?;
            if current.map_or(!history.enabled && history.statements.is_empty(), |old| *old == history) {
                return Ok(result);
            }
            if history.enabled {
                history.validate_stored()?;
                if let Some(index) = index {
                    catalog.files[index].history = history;
                } else {
                    catalog.files.push(SqliteHistory { root: scope.root.into(), uri: scope.uri.into(), host_id: scope.host_id.map(str::to_owned), history });
                }
            } else if let Some(index) = index {
                catalog.files.remove(index);
            }
            let replacement = if catalog.files.is_empty() { None } else { Some(serialize_bounded(&catalog)?) };
            scope.check_current(ctx)?;
            if storage.compare_and_set(SQLITE_HISTORY_KEY, expected.as_deref(), replacement.as_deref())? {
                return Ok(result);
            }
        }
        Err(Error::Invalid("SQLite query history changed in another window. Try again.".into()))
    }
}

pub(crate) fn available(ctx: &Context, source: &Source) -> bool {
    match source {
        Source::Server(_) => true,
        Source::File { .. } => FileScope::from_source(ctx, source).is_some(),
    }
}

pub(crate) fn read(ctx: &Context, source: &Source) -> Result<History> {
    match source {
        Source::Server(profile) => profiles::read_query_history(ctx, profile),
        Source::File { .. } => {
            let scope = current_file_scope(ctx, source)?;
            let catalog = SqliteCatalog::decode(ctx.storage().get(SQLITE_HISTORY_KEY).as_deref())?;
            Ok(catalog.files.into_iter().find(|entry| entry.scope() == scope).map(|entry| entry.history).unwrap_or_default())
        }
    }
}

pub(crate) fn update<T>(ctx: &Context, source: &Source, change: impl FnMut(&mut History) -> Result<T>) -> Result<T> {
    match source {
        Source::Server(profile) => profiles::update_query_history(ctx, profile, change),
        Source::File { .. } => SqliteCatalog::update(ctx, current_file_scope(ctx, source)?, change),
    }
}

fn current_file_scope<'a>(ctx: &Context, source: &'a Source) -> Result<FileScope<'a>> {
    FileScope::from_source(ctx, source).ok_or_else(|| Error::Invalid("Query history requires the original SQLite workspace folder and host.".into()))
}

fn serialize_bounded(value: &impl Serialize) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.len() > LIBRARY_BYTE_LIMIT {
        return Err(history_full());
    }
    Ok(bytes)
}

fn invalid_history() -> Error {
    Error::Invalid("The stored query history is invalid.".into())
}

fn history_full() -> Error {
    Error::Invalid("The query history storage limit was reached. Clear history for an unused connection or file.".into())
}

#[cfg(test)]
mod tests {
    use codeyard_extension::prelude::{Extension, Value, json};
    use codeyard_extension_test::MockHost;

    use super::*;

    #[test]
    fn history_is_opt_in_exact_recent_and_bounded() {
        let mut history = History::default();
        let exact = " \tSELECT '{{literal}}'\r\n ";
        history.record(exact);
        assert!(history.statements.is_empty());
        assert_eq!(history.consent(), None);

        history.set_enabled(true);
        let initial_consent = history.consent();
        assert!(initial_consent.is_some());
        history.set_enabled(true);
        history.record("SELECT\0 1");
        for id in 0..STATEMENT_LIMIT + 1 {
            history.record(&format!("SELECT {id}"));
        }
        history.record(exact);
        history.record("SELECT 49");
        history.record(exact);
        assert_eq!(history.consent(), initial_consent);
        assert_eq!(&history.statements[..2], [exact, "SELECT 49"]);
        assert_eq!(history.statements.len(), STATEMENT_LIMIT);
        assert!(history.validate_stored().is_ok());
        assert!(!format!("{history:?}").contains("{{literal}}"));

        history.clear();
        let cleared = history.consent();
        assert!(history.enabled && history.statements.is_empty());
        assert_ne!(cleared, initial_consent);
        history.set_enabled(false);
        assert_eq!(history, History::default());
        history.set_enabled(true);
        assert_ne!(history.consent(), cleared);
    }

    struct HistoryTest;

    impl Extension for HistoryTest {
        fn activate(ctx: Context) -> Result<()> {
            ctx.command("sqlite-history-retry", async |ctx, _| {
                let primary = file("file:///work", "file:///work/report.db", None);
                let other = file("file:///work", "file:///work/Report.db", None);
                update(&ctx, &primary, |history| {
                    history.record("SELECT 'ignored'");
                    Ok(())
                })?;
                assert!(ctx.storage().get(SQLITE_HISTORY_KEY).is_none());
                let mut attempts = 0;
                let consent = update(&ctx, &primary, |history| {
                    attempts += 1;
                    if attempts == 1 {
                        update(&ctx, &other, |history| {
                            history.set_enabled(true);
                            history.record("SELECT 'other file'");
                            Ok(())
                        })?;
                    }
                    history.set_enabled(true);
                    history.record("SELECT 'primary file'");
                    Ok(history.consent())
                })?;
                assert_eq!(attempts, 2);
                assert_eq!(read(&ctx, &primary)?.statements, ["SELECT 'primary file'"]);
                assert_eq!(read(&ctx, &other)?.statements, ["SELECT 'other file'"]);

                let mut attempts = 0;
                let status = update(&ctx, &primary, |history| {
                    attempts += 1;
                    if attempts == 1 {
                        update(&ctx, &primary, |concurrent| {
                            concurrent.clear();
                            Ok(())
                        })?;
                    }
                    if history.consent() != consent {
                        return Ok(false);
                    }
                    history.record("SELECT 'prepared before clear'");
                    Ok(true)
                })?;
                let primary_history = read(&ctx, &primary)?;
                assert!(!status && attempts == 2 && primary_history.statements.is_empty());
                assert!(primary_history.enabled);
                for source in [&primary, &other] {
                    update(&ctx, source, |history| {
                        history.set_enabled(false);
                        Ok(())
                    })?;
                }
                assert!(ctx.storage().get(SQLITE_HISTORY_KEY).is_none());
                Ok(())
            });
            ctx.command("sqlite-history-scope", async |ctx, payload| {
                let root = payload["root"].as_str().unwrap();
                let source = file(root, "file:///work/shared/report.db", payload["host_id"].as_str());
                if let Some(statement) = payload["record"].as_str() {
                    update(&ctx, &source, |history| {
                        history.set_enabled(true);
                        history.record(statement);
                        Ok(())
                    })?;
                }
                assert!(available(&ctx, &source));
                Ok(json!(read(&ctx, &source)?.statements))
            });
            Ok(())
        }
    }

    fn file(root: &str, uri: &str, host_id: Option<&str>) -> Source {
        Source::File { root: root.into(), uri: uri.into(), remote: host_id.is_some(), host_id: host_id.map(str::to_owned) }
    }

    #[test]
    fn sqlite_cas_retains_peer_history_and_refuses_stale_consent() {
        let host = MockHost::new();
        host.workspace_folders(&["file:///work"]);
        host.activate::<HistoryTest>().unwrap();
        host.command("sqlite-history-retry", Value::Null).unwrap();
        assert!(host.storage().is_empty());
    }

    #[test]
    fn sqlite_scopes_the_same_uri_to_its_root_and_host() {
        let host = MockHost::new();
        host.workspace_folders(&["file:///work", "file:///work/shared"]);
        host.activate::<HistoryTest>().unwrap();
        let command = |payload| host.command("sqlite-history-scope", payload);
        command(json!({"root":"file:///work","record":"SELECT 'local parent'"})).unwrap();
        let host_id = "a".repeat(64);
        host.remote_workspace(Some(&host_id));
        command(json!({"root":"file:///work","host_id":host_id,"record":"SELECT 'remote parent'"})).unwrap();
        command(json!({"root":"file:///work/shared","host_id":host_id,"record":"SELECT 'remote child'"})).unwrap();
        assert_eq!(command(json!({"root":"file:///work","host_id":host_id})).unwrap(), json!(["SELECT 'remote parent'"]));
        assert!(command(json!({"root":"file:///work","record":"SELECT 'wrong host'"})).is_err());
        host.local_workspace();
        assert_eq!(command(json!({"root":"file:///work"})).unwrap(), json!(["SELECT 'local parent'"]));
        assert_eq!(command(json!({"root":"file:///work/shared"})).unwrap(), json!([]));
    }
}
