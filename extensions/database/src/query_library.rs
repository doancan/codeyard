//! Explicitly saved SQL statements for a saved connection or a scoped SQLite file.

use std::collections::BTreeSet;

use codeyard_extension::prelude::{Context, Error, Result};
use serde::{Deserialize, Serialize};

use crate::profiles;
use crate::query_tabs::{EDITOR_LIMIT, editor_compatible};
use crate::saved_file_scope::FileScope;

const MAX_QUERIES_PER_SOURCE: usize = 64;
const MAX_LIBRARY_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_NAME_CHARS: usize = 80;
const SQLITE_LIBRARY_KEY: &str = "sqlite-saved-queries";
const SQLITE_LIBRARY_VERSION: u8 = 1;
const SQLITE_LIBRARY_ATTEMPTS: usize = 8;

#[derive(Clone, Copy)]
pub(crate) enum QuerySource<'a> {
    Server(u64),
    Sqlite(FileScope<'a>),
}

impl From<u64> for QuerySource<'_> {
    fn from(profile_id: u64) -> Self {
        Self::Server(profile_id)
    }
}

/// A saved SQL statement and the snapshot required to update it safely.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct SavedQuery {
    pub id: u64,
    pub name: String,
    pub sql: String,
    #[serde(flatten)]
    owner: QueryOwner,
    revision: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
enum QueryOwner {
    Server(ServerOwner),
    Sqlite(SqliteOwner),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ServerOwner {
    profile_id: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct SqliteOwner {
    scope: SqliteScope,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct SqliteScope {
    root: String,
    uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_id: Option<String>,
}

impl SqliteScope {
    fn file_scope(&self) -> FileScope<'_> {
        FileScope { root: &self.root, uri: &self.uri, host_id: self.host_id.as_deref() }
    }
}

impl QueryOwner {
    fn new(source: QuerySource<'_>) -> Self {
        match source {
            QuerySource::Server(profile_id) => Self::Server(ServerOwner { profile_id }),
            QuerySource::Sqlite(file) => {
                Self::Sqlite(SqliteOwner { scope: SqliteScope { root: file.root.into(), uri: file.uri.into(), host_id: file.host_id.map(str::to_owned) } })
            }
        }
    }

    fn matches(&self, source: QuerySource<'_>) -> bool {
        match (self, source) {
            (Self::Server(owner), QuerySource::Server(profile_id)) => owner.profile_id == profile_id,
            (Self::Sqlite(owner), QuerySource::Sqlite(file)) => {
                owner.scope.root == file.root && owner.scope.uri == file.uri && owner.scope.host_id.as_deref() == file.host_id
            }
            _ => false,
        }
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct Library(#[serde(deserialize_with = "server_library")] QueryLibrary);

#[derive(Debug, Default, Deserialize, Serialize)]
struct QueryLibrary {
    last_id: u64,
    queries: Vec<SavedQuery>,
}

impl Library {
    pub(crate) fn is_default(&self) -> bool {
        self.0.last_id == 0 && self.0.queries.is_empty()
    }

    pub(crate) fn forget_profile(&mut self, profile_id: u64) {
        self.0.queries.retain(|query| !query.owner.matches(QuerySource::Server(profile_id)));
    }
}

fn server_library<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<QueryLibrary, D::Error> {
    let library = QueryLibrary::deserialize(deserializer)?;
    if library.queries.iter().any(|query| !matches!(query.owner, QueryOwner::Server(_))) {
        return Err(serde::de::Error::custom("A server saved query has an invalid scope"));
    }
    Ok(library)
}

impl QueryLibrary {
    fn read(ctx: &Context, source: QuerySource<'_>) -> Result<Self> {
        match source {
            QuerySource::Server(profile_id) => Ok(profiles::read_queries(ctx, profile_id)?.0),
            QuerySource::Sqlite(scope) => {
                scope.check_current(ctx)?;
                Ok(SqliteCatalog::decode(ctx.storage().get(SQLITE_LIBRARY_KEY).as_deref())?.library)
            }
        }
    }

    fn update<T>(ctx: &Context, source: QuerySource<'_>, mut change: impl FnMut(&mut Self) -> Result<T>) -> Result<T> {
        Self::write(ctx, source, |library| {
            let result = change(library)?;
            if matches!(source, QuerySource::Server(_)) && serde_json::to_vec(library)?.len() > MAX_LIBRARY_BYTES {
                return Err(library_full());
            }
            Ok(result)
        })
    }

    fn write<T>(ctx: &Context, source: QuerySource<'_>, mut change: impl FnMut(&mut Self) -> Result<T>) -> Result<T> {
        match source {
            QuerySource::Server(profile_id) => profiles::update_queries(ctx, profile_id, |library| change(&mut library.0)),
            QuerySource::Sqlite(scope) => SqliteCatalog::update(ctx, scope, change),
        }
    }

    fn current(&self, source: QuerySource<'_>, selected: &SavedQuery) -> Result<usize> {
        if !selected.owner.matches(source) {
            return Err(Error::Invalid("The saved query belongs to another connection.".into()));
        }
        self.queries
            .iter()
            .position(|query| query == selected)
            .ok_or_else(|| Error::Invalid("The saved query changed or was removed. Reopen the query library and try again.".into()))
    }

    fn check_unique_name(&self, source: QuerySource<'_>, id: Option<u64>, name: &str) -> Result<()> {
        let name = name.to_lowercase();
        if self.queries.iter().any(|query| query.owner.matches(source) && Some(query.id) != id && query.name.to_lowercase() == name) {
            return Err(Error::Invalid("A saved query already uses that name on this connection.".into()));
        }
        Ok(())
    }

    fn add(&mut self, source: QuerySource<'_>, name: &str, sql: &str) -> Result<SavedQuery> {
        if self.queries.iter().filter(|query| query.owner.matches(source)).count() >= MAX_QUERIES_PER_SOURCE {
            let target = match source {
                QuerySource::Server(_) => "connection",
                QuerySource::Sqlite(_) => "SQLite file",
            };
            return Err(Error::Invalid(format!("This {target} already has {MAX_QUERIES_PER_SOURCE} saved queries. Delete one before saving another.")));
        }
        self.check_unique_name(source, None, name)?;
        self.last_id = next_id(self.last_id)?;
        let query = SavedQuery { id: self.last_id, name: name.into(), sql: sql.into(), owner: QueryOwner::new(source), revision: 0 };
        self.queries.push(query.clone());
        Ok(query)
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct SqliteCatalog {
    version: u8,
    #[serde(flatten)]
    library: QueryLibrary,
}

impl SqliteCatalog {
    fn decode(bytes: Option<&[u8]>) -> Result<Self> {
        let Some(bytes) = bytes else { return Ok(Self { version: SQLITE_LIBRARY_VERSION, library: QueryLibrary::default() }) };
        if bytes.len() > MAX_LIBRARY_BYTES {
            return Err(library_full());
        }
        let catalog: Self = serde_json::from_slice(bytes)?;
        if catalog.version != SQLITE_LIBRARY_VERSION {
            return Err(Error::Invalid("Saved SQLite queries use an unsupported catalog format.".into()));
        }
        let mut ids = BTreeSet::new();
        for query in &catalog.library.queries {
            let QueryOwner::Sqlite(owner) = &query.owner else {
                return Err(Error::Invalid("A saved SQLite query has an invalid source.".into()));
            };
            owner.scope.file_scope().validate()?;
            validate_name(&query.name)?;
            validate_sql(&query.sql)?;
            if query.id == 0 || query.id > catalog.library.last_id || !ids.insert(query.id) {
                return Err(Error::Invalid("A saved SQLite query has an invalid identifier.".into()));
            }
        }
        Ok(catalog)
    }

    fn update<T>(ctx: &Context, scope: FileScope<'_>, mut change: impl FnMut(&mut QueryLibrary) -> Result<T>) -> Result<T> {
        scope.check_current(ctx)?;
        let storage = ctx.storage();
        for _ in 0..SQLITE_LIBRARY_ATTEMPTS {
            let expected = storage.get(SQLITE_LIBRARY_KEY);
            let mut catalog = Self::decode(expected.as_deref())?;
            let result = change(&mut catalog.library)?;
            let replacement = serde_json::to_vec(&catalog)?;
            if replacement.len() > MAX_LIBRARY_BYTES {
                return Err(library_full());
            }
            scope.check_current(ctx)?;
            if storage.compare_and_set(SQLITE_LIBRARY_KEY, expected.as_deref(), Some(&replacement))? {
                return Ok(result);
            }
        }
        Err(Error::Invalid("Saved SQLite queries changed in another window. Reopen the query library and try again.".into()))
    }
}

/// Return the saved queries for this source, in name order.
pub(crate) fn list<'a>(ctx: &Context, source: impl Into<QuerySource<'a>>) -> Result<Vec<SavedQuery>> {
    let source = source.into();
    let library = QueryLibrary::read(ctx, source)?;
    let mut queries: Vec<_> = library.queries.into_iter().filter(|query| query.owner.matches(source)).collect();
    queries.sort_by_cached_key(|query| (query.name.to_lowercase(), query.id));
    Ok(queries)
}

/// Save a new named statement without altering existing queries.
pub(crate) fn create<'a>(ctx: &Context, source: impl Into<QuerySource<'a>>, name: &str, sql: &str) -> Result<SavedQuery> {
    let name = validate_name(name)?;
    validate_sql(sql)?;
    let source = source.into();
    QueryLibrary::update(ctx, source, |library| library.add(source, name, sql))
}

pub(crate) fn import_bundle(ctx: &Context, source: QuerySource<'_>, bundle: &crate::query_bundle::Bundle) -> Result<usize> {
    bundle.validate()?;
    QueryLibrary::update(ctx, source, |library| {
        for entry in &bundle.queries {
            library.add(source, validate_name(&entry.name)?, &entry.sql)?;
        }
        Ok(bundle.queries.len())
    })
}

/// Copy an unchanged saved query under a new name and identity on the same connection.
pub(crate) fn duplicate<'a>(ctx: &Context, source: impl Into<QuerySource<'a>>, selected: &SavedQuery, name: &str) -> Result<SavedQuery> {
    let name = validate_name(name)?;
    validate_sql(&selected.sql)?;
    let source = source.into();
    QueryLibrary::update(ctx, source, |library| {
        library.current(source, selected)?;
        library.add(source, name, &selected.sql)
    })
}

/// Save new SQL under the selected query's existing name and identity.
pub(crate) fn replace<'a>(ctx: &Context, source: impl Into<QuerySource<'a>>, selected: &SavedQuery, sql: &str) -> Result<SavedQuery> {
    validate_sql(sql)?;
    let source = source.into();
    QueryLibrary::update(ctx, source, |library| {
        let index = library.current(source, selected)?;
        let query = &mut library.queries[index];
        query.revision = next_id(query.revision)?;
        query.sql = sql.into();
        Ok(query.clone())
    })
}

/// Rename a query while preserving its SQL and identity.
pub(crate) fn rename<'a>(ctx: &Context, source: impl Into<QuerySource<'a>>, selected: &SavedQuery, name: &str) -> Result<SavedQuery> {
    let name = validate_name(name)?;
    let source = source.into();
    QueryLibrary::update(ctx, source, |library| {
        let index = library.current(source, selected)?;
        library.check_unique_name(source, Some(selected.id), name)?;
        let query = &mut library.queries[index];
        query.revision = next_id(query.revision)?;
        query.name = name.into();
        Ok(query.clone())
    })
}

/// Remove the selected query if it has not changed since it was listed.
pub(crate) fn delete<'a>(ctx: &Context, source: impl Into<QuerySource<'a>>, selected: &SavedQuery) -> Result<()> {
    let source = source.into();
    // A deletion must remain available if a future upgrade reduces the quota.
    QueryLibrary::write(ctx, source, |library| {
        let index = library.current(source, selected)?;
        library.queries.swap_remove(index);
        Ok(())
    })
}

pub(crate) fn validate_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(Error::Invalid(format!("Enter a query name of 1–{MAX_NAME_CHARS} printable characters.")));
    }
    Ok(name)
}

pub(crate) fn validate_sql(sql: &str) -> Result<()> {
    if sql.trim().is_empty() || !editor_compatible(sql) {
        return Err(Error::Invalid(format!("Enter a SQL statement of 1–{EDITOR_LIMIT} characters using printable text, tabs, or line breaks.")));
    }
    Ok(())
}

fn next_id(current: u64) -> Result<u64> {
    current.checked_add(1).ok_or_else(|| Error::Invalid("The saved query identifier limit was reached.".into()))
}

fn library_full() -> Error {
    Error::Invalid("The query library is full. Delete an unused query before saving another.".into())
}

#[cfg(test)]
mod tests {
    use codeyard_extension::prelude::{Extension, Value, json};
    use codeyard_extension_test::MockHost;

    use super::*;

    const PROFILE_CATALOG: &str = "saved-profiles";
    const EXPECTED_ATTEMPTS: usize = 8;

    struct TestLibrary;

    impl Extension for TestLibrary {
        fn activate(ctx: Context) -> Result<()> {
            ctx.command("seed-query-profiles", async |ctx, _| {
                let profiles: Vec<_> = [2, 21, 73]
                    .into_iter()
                    .map(|id| {
                        json!({
                            "id": id, "name": format!("Profile {id}"), "engine": "postgres", "host": "127.0.0.1",
                            "port": 5432, "database": "test", "user": "reader", "local_plaintext": false,
                        })
                    })
                    .collect();
                ctx.storage().set_json(PROFILE_CATALOG, &profiles)
            });
            ctx.command("query-lifecycle", async |ctx, _| {
                let sql = "  SELECT 'first'\n  ";
                let first = create(&ctx, 21, "  Inventory  ", sql)?;
                assert_eq!(first.name, "Inventory");
                assert_eq!(first.sql, sql);
                let other_profile = create(&ctx, 73, "inventory", "SELECT 2")?;
                let other_query = create(&ctx, 21, "Alphabetical", "SELECT 1")?;
                assert!(create(&ctx, 21, "inventory", "SELECT 2").is_err());
                assert_eq!(list(&ctx, 21)?, vec![other_query.clone(), first.clone()]);
                assert_eq!(list(&ctx, 73)?, vec![other_profile.clone()]);
                assert!(list(&ctx, 2)?.is_empty());
                assert!(list(&ctx, 99).is_err());
                assert!(replace(&ctx, 73, &first, "SELECT 3").is_err());
                assert!(rename(&ctx, 73, &first, "Other").is_err());
                assert!(delete(&ctx, 73, &first).is_err());

                let updated = replace(&ctx, 21, &first, "SELECT 4")?;
                assert!(replace(&ctx, 21, &first, "SELECT 5").is_err());
                let updated = replace(&ctx, 21, &updated, sql)?;
                assert!(delete(&ctx, 21, &first).is_err(), "restoring the text must not restore an old revision");
                assert_eq!(updated.id, first.id);
                let renamed = rename(&ctx, 21, &updated, "Renamed")?;
                assert_eq!(renamed.id, first.id);
                assert_eq!(renamed.sql, sql);
                delete(&ctx, 21, &renamed)?;
                let new = create(&ctx, 21, "Renamed", sql)?;
                assert_ne!(new.id, renamed.id);
                assert!(delete(&ctx, 21, &renamed).is_err());
                Ok(())
            });
            ctx.command("duplicate-saved-query", async |ctx, _| {
                let original = create(&ctx, 21, "Inventory", "  SELECT 'exact'\n  ")?;
                let copy = duplicate(&ctx, 21, &original, "  Inventory copy  ")?;
                assert_eq!(copy.name, "Inventory copy");
                assert_eq!(copy.sql, original.sql);
                assert_ne!(copy.id, original.id);
                assert!(duplicate(&ctx, 21, &original, "inventory").is_err());
                assert!(duplicate(&ctx, 21, &original, " ").is_err());
                assert!(duplicate(&ctx, 73, &original, "Other connection").is_err());

                let updated = replace(&ctx, 21, &original, "SELECT 'edited'")?;
                let before = ctx.storage().get(PROFILE_CATALOG);
                assert!(duplicate(&ctx, 21, &original, "Stale copy").is_err());
                assert_eq!(ctx.storage().get(PROFILE_CATALOG), before);
                assert_eq!(list(&ctx, 21)?, vec![updated, copy]);
                Ok(())
            });
            ctx.command("query-library-limits", async |ctx, _| {
                assert!(create(&ctx, 21, "bad\nname", "SELECT 1").is_err());
                assert!(create(&ctx, 21, "Blank", " \n ").is_err());
                assert!(create(&ctx, 21, "NUL", "SELECT\0 1").is_err());
                assert!(create(&ctx, 21, "Too long", &"é".repeat(EDITOR_LIMIT + 1)).is_err());
                for index in 0..MAX_QUERIES_PER_SOURCE {
                    create(&ctx, 21, &format!("Test {index}"), "SELECT 1")?;
                }
                assert!(create(&ctx, 21, "Excess", "SELECT 1").is_err());
                let original = list(&ctx, 21)?.remove(0);
                assert!(duplicate(&ctx, 21, &original, "Extra copy").is_err());
                create(&ctx, 73, "Other profile", "SELECT 2")?;
                assert_eq!(list(&ctx, 21)?.len(), MAX_QUERIES_PER_SOURCE);
                assert_eq!(list(&ctx, 73)?.len(), 1);
                Ok(())
            });
            ctx.command("query-library-quota", async |ctx, _| {
                let sql = "🙂".repeat(EDITOR_LIMIT);
                let last_id = 127;
                let queries = (1..=last_id)
                    .map(|id| SavedQuery {
                        id,
                        name: format!("Query {id}"),
                        sql: sql.clone(),
                        owner: QueryOwner::new(QuerySource::Server(id % 2)),
                        revision: 0,
                    })
                    .collect();
                let library = Library(QueryLibrary { last_id, queries });
                let bytes = serde_json::to_vec(&library)?;
                assert!(bytes.len() < MAX_LIBRARY_BYTES);
                profiles::update_queries(&ctx, 2, |current| {
                    *current = serde_json::from_slice(&bytes)?;
                    Ok(())
                })?;
                let before = ctx.storage().get(PROFILE_CATALOG);
                let error = create(&ctx, 2, "Exceeds overall quota", &sql).unwrap_err();
                assert!(error.to_string().contains("library is full"));
                assert_eq!(ctx.storage().get(PROFILE_CATALOG), before);
                Ok(())
            });
            ctx.command("query-library-cas", async |ctx, _| {
                let mut attempts = 0;
                QueryLibrary::update(&ctx, QuerySource::Server(21), |library| {
                    attempts += 1;
                    if attempts == 1 {
                        create(&ctx, 73, "Concurrent query", "SELECT 7")?;
                    }
                    library.add(QuerySource::Server(21), "Local query", "SELECT 2")?;
                    Ok(())
                })?;
                let local = list(&ctx, 21)?.remove(0);
                let concurrent = list(&ctx, 73)?.remove(0);
                assert_ne!(local.id, concurrent.id);
                let error = QueryLibrary::update(&ctx, QuerySource::Server(21), |library| {
                    create(&ctx, 73, &format!("Concurrent {}", library.last_id), "SELECT 8")?;
                    library.queries.clear();
                    Ok(())
                })
                .unwrap_err();
                assert!(error.to_string().contains("another window"));
                assert_eq!(list(&ctx, 21)?, vec![local]);
                Ok(json!([attempts, list(&ctx, 73)?.len()]))
            });
            ctx.command("sqlite-query-library", async |ctx, _| {
                let file = FileScope { root: "file:///work", uri: "file:///work/Reports.db", host_id: None };
                let source = QuerySource::Sqlite(file);
                let peer = QuerySource::Sqlite(FileScope { uri: "file:///work/reports.db", ..file });
                let sql = "  SELECT '{{named}}' AS literal\n  ";
                let saved = create(&ctx, source, "Report", sql)?;
                let server = create(&ctx, 21, "Report", "SELECT 'server'")?;
                assert_eq!(list(&ctx, source)?, vec![saved.clone()]);
                assert_eq!(list(&ctx, 21)?, vec![server.clone()]);
                assert!(list(&ctx, peer)?.is_empty());
                assert!(delete(&ctx, 21, &saved).is_err());
                assert!(replace(&ctx, peer, &saved, "SELECT 0").is_err());
                assert!(delete(&ctx, source, &server).is_err());

                let mut attempts = 0;
                let updated = SqliteCatalog::update(&ctx, file, |library| {
                    attempts += 1;
                    if attempts == 1 {
                        create(&ctx, peer, "Report", "SELECT 'concurrent'")?;
                    }
                    let index = library.current(source, &saved)?;
                    let query = &mut library.queries[index];
                    query.name = "Renamed report".into();
                    query.revision = next_id(query.revision)?;
                    Ok(query.clone())
                })?;
                assert_eq!(attempts, 2);
                let copy = duplicate(&ctx, source, &updated, "Copy")?;
                assert_eq!(copy.sql, sql);
                assert!(delete(&ctx, source, &saved).is_err());
                assert_ne!(copy.id, updated.id);
                assert_ne!(updated.id, list(&ctx, peer)?[0].id);
                assert_eq!(list(&ctx, 21)?, vec![server]);
                Ok(())
            });
            Ok(())
        }
    }

    fn with_profiles() -> MockHost {
        let host = MockHost::new();
        host.activate::<TestLibrary>().unwrap();
        host.command("seed-query-profiles", Value::Null).unwrap();
        host
    }

    #[test]
    fn explicit_query_lifecycle_and_profile_scope() {
        let host = with_profiles();
        let before: Value = serde_json::from_slice(&host.storage()[PROFILE_CATALOG]).unwrap();
        assert!(before.is_array());
        host.command("query-lifecycle", Value::Null).unwrap();
        assert_eq!(host.storage().len(), 1);
        let after: Value = serde_json::from_slice(&host.storage()[PROFILE_CATALOG]).unwrap();
        assert_eq!(after["version"], 2);
        assert!(host.secrets().is_empty());
    }

    #[test]
    fn validates_inputs_and_bounds_per_profile() {
        let host = with_profiles();
        host.command("query-library-limits", Value::Null).unwrap();
    }

    #[test]
    fn duplicates_only_current_queries_on_the_same_profile_with_a_new_identity() {
        let host = with_profiles();
        host.command("duplicate-saved-query", Value::Null).unwrap();
    }

    #[test]
    fn rejects_overall_quota_growth_without_changing_storage() {
        let host = with_profiles();
        host.command("query-library-quota", Value::Null).unwrap();
    }

    #[test]
    fn merges_unrelated_updates_and_bounds_retries() {
        let host = with_profiles();
        assert_eq!(host.command("query-library-cas", Value::Null).unwrap(), json!([2, 1 + EXPECTED_ATTEMPTS]));
    }

    #[test]
    fn sqlite_queries_stay_separate_and_retry_an_unrelated_file_write() {
        let host = with_profiles();
        host.command("sqlite-query-library", Value::Null).unwrap();
        let storage = host.storage();
        let server: Value = serde_json::from_slice(&storage[PROFILE_CATALOG]).unwrap();
        assert_eq!(server["version"], 2);
        assert_eq!(server["queries"]["queries"][0], json!({"id":1,"name":"Report","sql":"SELECT 'server'","profile_id":21,"revision":0}));
        let local: Value = serde_json::from_slice(&storage[SQLITE_LIBRARY_KEY]).unwrap();
        assert_eq!(local["version"], SQLITE_LIBRARY_VERSION);
        assert_eq!(local["queries"][0]["scope"], json!({"root":"file:///work","uri":"file:///work/Reports.db"}));
        assert_eq!(local["queries"].as_array().unwrap().len(), 3);
        assert!(serde_json::from_value::<Library>(local.clone()).is_err());

        let mut invalid = local.clone();
        invalid["version"] = json!(2);
        assert!(SqliteCatalog::decode(Some(&serde_json::to_vec(&invalid).unwrap())).is_err());
        invalid = local.clone();
        invalid["queries"][0].as_object_mut().unwrap().remove("scope");
        invalid["queries"][0]["profile_id"] = json!(21);
        assert!(SqliteCatalog::decode(Some(&serde_json::to_vec(&invalid).unwrap())).is_err());
        invalid = local;
        invalid["queries"][0]["scope"]["uri"] = json!("file:///outside/Reports.db");
        assert!(SqliteCatalog::decode(Some(&serde_json::to_vec(&invalid).unwrap())).is_err());
    }

    #[test]
    fn sqlite_scope_keeps_same_paths_on_other_hosts_independent() {
        let first_host = "a".repeat(64);
        let other_host = "b".repeat(64);
        let local = FileScope { root: "file:///work", uri: "file:///work/reports.db", host_id: None };
        let ssh = FileScope { host_id: Some(&first_host), ..local };
        let peer = FileScope { host_id: Some(&other_host), ..local };
        let mut library = QueryLibrary::default();
        let local = library.add(QuerySource::Sqlite(local), "Report", "SELECT 'local'").unwrap();
        let remote = library.add(QuerySource::Sqlite(ssh), "Report", "SELECT 'remote'").unwrap();
        let peer = library.add(QuerySource::Sqlite(peer), "Report", "SELECT 'peer'").unwrap();
        let serialized = serde_json::to_vec(&SqliteCatalog { version: SQLITE_LIBRARY_VERSION, library }).unwrap();
        let decoded = SqliteCatalog::decode(Some(&serialized)).unwrap().library;
        assert_eq!(decoded.current(QuerySource::Sqlite(ssh), &remote).unwrap(), 1);
        assert!(decoded.current(QuerySource::Sqlite(ssh), &local).is_err());
        assert!(decoded.current(QuerySource::Sqlite(ssh), &peer).is_err());
    }
}
