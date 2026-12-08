//! Saved filters, sorts, and column layouts for servers and scoped SQLite files.

use std::collections::BTreeSet;

use codeyard_extension::prelude::{Context, Error, Result};
use serde::{Deserialize, Serialize};

use crate::BrowseOptions;
use crate::driver::{Object, Profile};
use crate::profiles;
use crate::saved_file_scope::FileScope;

const MAX_VIEWS_PER_TABLE: usize = 16;
const MAX_VIEWS_PER_SOURCE: usize = 64;
const MAX_LIBRARY_BYTES: usize = 2 * 1024 * 1024;
const MAX_BROWSE_BYTES: usize = 16 * 1024;
const MAX_SETTINGS_BYTES: usize = 32 * 1024;
const MAX_LAYOUT_COLUMNS: usize = 32;
const MAX_NAME_CHARS: usize = 80;
const SQLITE_LIBRARY_KEY: &str = "sqlite-table-views";
const SQLITE_LIBRARY_VERSION: u8 = 1;
const SQLITE_HOST_LIBRARY_VERSION: u8 = 2;
const SQLITE_LIBRARY_ATTEMPTS: usize = 8;

#[derive(Clone, Copy)]
pub(crate) enum ViewSource<'a> {
    Server(&'a Profile),
    Sqlite { root: &'a str, uri: &'a str, host_id: Option<&'a str> },
}

impl<'a> From<&'a Profile> for ViewSource<'a> {
    fn from(profile: &'a Profile) -> Self {
        Self::Server(profile)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct TableViewSettings {
    pub browse: BrowseOptions,
    /// Legacy views omit the layout. An empty list explicitly shows all columns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct SavedTableView {
    pub id: u64,
    pub name: String,
    #[serde(flatten)]
    pub settings: TableViewSettings,
    scope: Scope,
    revision: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
enum Scope {
    Server(ServerScope),
    Sqlite(SqliteScope),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ServerScope {
    profile_id: u64,
    schema: String,
    name: String,
    kind: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct SqliteScope {
    root: String,
    uri: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_id: Option<String>,
    schema: String,
    name: String,
    kind: String,
}

impl Scope {
    fn new(source: ViewSource<'_>, object: &Object) -> Result<Self> {
        match source {
            ViewSource::Server(profile) => {
                Ok(Self::Server(ServerScope { profile_id: profile.id, schema: object.schema.clone(), name: object.name.clone(), kind: object.kind.clone() }))
            }
            ViewSource::Sqlite { root, uri, host_id } => {
                let scope = SqliteScope {
                    root: root.into(),
                    uri: uri.into(),
                    host_id: host_id.map(str::to_owned),
                    schema: object.schema.clone(),
                    name: object.name.clone(),
                    kind: object.kind.clone(),
                };
                scope.validate()?;
                Ok(Self::Sqlite(scope))
            }
        }
    }

    fn on_profile(&self, id: u64) -> bool {
        matches!(self, Self::Server(scope) if scope.profile_id == id)
    }

    fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Server(left), Self::Server(right)) => left.profile_id == right.profile_id,
            (Self::Sqlite(left), Self::Sqlite(right)) => left.file() == right.file(),
            _ => false,
        }
    }
}

impl SqliteScope {
    fn file(&self) -> FileScope<'_> {
        FileScope { root: &self.root, uri: &self.uri, host_id: self.host_id.as_deref() }
    }

    fn validate(&self) -> Result<()> {
        self.file().validate()?;
        if !matches!(self.kind.as_str(), "table" | "view") || self.schema.contains('\0') || self.name.contains('\0') {
            return Err(Error::Invalid("The saved SQLite view has an invalid file or object scope.".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct Library(#[serde(deserialize_with = "server_library")] ViewLibrary);

#[derive(Debug, Default, Deserialize, Serialize)]
struct ViewLibrary {
    last_id: u64,
    views: Vec<SavedTableView>,
}

impl Library {
    pub(crate) fn is_default(&self) -> bool {
        self.0.last_id == 0 && self.0.views.is_empty()
    }

    pub(crate) fn forget_profile(&mut self, profile_id: u64) {
        self.0.views.retain(|view| !view.scope.on_profile(profile_id));
    }

    pub(crate) fn has_column_layouts(&self) -> bool {
        self.0.views.iter().any(|view| view.settings.columns.is_some())
    }

    pub(crate) fn validate_column_layouts(&self) -> Result<()> {
        self.0.views.iter().filter(|view| view.settings.columns.is_some()).try_for_each(|view| validate_settings(&view.settings))
    }

    /// Capture only the identities and revisions covered by endpoint-change confirmation.
    pub(crate) fn revisions(&self, profile_id: u64) -> Vec<(u64, u64)> {
        let mut revisions: Vec<_> = self.0.views.iter().filter(|view| view.scope.on_profile(profile_id)).map(|view| (view.id, view.revision)).collect();
        revisions.sort_unstable();
        revisions
    }
}

fn server_library<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<ViewLibrary, D::Error> {
    let library = ViewLibrary::deserialize(deserializer)?;
    if library.views.iter().any(|view| !matches!(&view.scope, Scope::Server(_))) {
        return Err(serde::de::Error::custom("A server table view has an invalid scope"));
    }
    Ok(library)
}

impl ViewLibrary {
    fn read(ctx: &Context, source: ViewSource<'_>) -> Result<Self> {
        match source {
            ViewSource::Server(profile) => Ok(profiles::read_table_views(ctx, profile)?.0),
            ViewSource::Sqlite { root, uri, host_id } => {
                FileScope { root, uri, host_id }.check_current(ctx)?;
                Ok(SqliteCatalog::decode(ctx.storage().get(SQLITE_LIBRARY_KEY).as_deref())?.library)
            }
        }
    }

    fn update<T>(ctx: &Context, source: ViewSource<'_>, mut change: impl FnMut(&mut Self) -> Result<T>) -> Result<T> {
        Self::write(ctx, source, |library| {
            let result = change(library)?;
            if matches!(source, ViewSource::Server(_)) && serde_json::to_vec(library)?.len() > MAX_LIBRARY_BYTES {
                return Err(library_full());
            }
            Ok(result)
        })
    }

    fn write<T>(ctx: &Context, source: ViewSource<'_>, mut change: impl FnMut(&mut Self) -> Result<T>) -> Result<T> {
        match source {
            ViewSource::Server(profile) => profiles::update_table_views(ctx, profile, |library| change(&mut library.0)),
            ViewSource::Sqlite { root, uri, host_id } => SqliteCatalog::update(ctx, FileScope { root, uri, host_id }, change),
        }
    }

    fn current(&self, scope: &Scope, selected: &SavedTableView) -> Result<usize> {
        if &selected.scope != scope {
            return Err(Error::Invalid("The saved view belongs to another table or connection.".into()));
        }
        self.views
            .iter()
            .position(|view| view == selected)
            .ok_or_else(|| Error::Invalid("The saved view changed or was removed. Reopen table views and try again.".into()))
    }

    fn check_unique_name(&self, scope: &Scope, ignored_id: Option<u64>, name: &str) -> Result<()> {
        let name = name.to_lowercase();
        if self.views.iter().any(|view| &view.scope == scope && Some(view.id) != ignored_id && view.name.to_lowercase() == name) {
            return Err(Error::Invalid("A saved view already uses that name on this table.".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct SqliteCatalog {
    version: u8,
    #[serde(flatten)]
    library: ViewLibrary,
}

impl SqliteCatalog {
    fn decode(bytes: Option<&[u8]>) -> Result<Self> {
        let Some(bytes) = bytes else { return Ok(Self { version: SQLITE_LIBRARY_VERSION, library: ViewLibrary::default() }) };
        if bytes.len() > MAX_LIBRARY_BYTES {
            return Err(library_full());
        }
        let catalog: Self = serde_json::from_slice(bytes)?;
        if !matches!(catalog.version, SQLITE_LIBRARY_VERSION | SQLITE_HOST_LIBRARY_VERSION) {
            return Err(Error::Invalid("Saved SQLite views use an unsupported catalog format.".into()));
        }
        let mut ids = BTreeSet::new();
        for view in &catalog.library.views {
            let Scope::Sqlite(scope) = &view.scope else {
                return Err(Error::Invalid("A saved SQLite view has an invalid source.".into()));
            };
            scope.validate()?;
            if catalog.version == SQLITE_LIBRARY_VERSION && scope.host_id.is_some() {
                return Err(Error::Invalid("Saved SQLite views use an unsupported catalog format.".into()));
            }
            validate_name(&view.name)?;
            validate_settings(&view.settings)?;
            if view.id == 0 || view.id > catalog.library.last_id || !ids.insert(view.id) {
                return Err(Error::Invalid("A saved SQLite view has an invalid identifier.".into()));
            }
        }
        Ok(catalog)
    }

    fn update<T>(ctx: &Context, file: FileScope<'_>, mut change: impl FnMut(&mut ViewLibrary) -> Result<T>) -> Result<T> {
        let storage = ctx.storage();
        for _ in 0..SQLITE_LIBRARY_ATTEMPTS {
            file.check_current(ctx)?;
            let expected = storage.get(SQLITE_LIBRARY_KEY);
            let mut catalog = Self::decode(expected.as_deref())?;
            let result = change(&mut catalog.library)?;
            if catalog.library.views.iter().any(|view| matches!(&view.scope, Scope::Sqlite(scope) if scope.host_id.is_some())) {
                catalog.version = SQLITE_HOST_LIBRARY_VERSION;
            }
            let replacement = serde_json::to_vec(&catalog)?;
            if replacement.len() > MAX_LIBRARY_BYTES {
                return Err(library_full());
            }
            file.check_current(ctx)?;
            if storage.compare_and_set(SQLITE_LIBRARY_KEY, expected.as_deref(), Some(&replacement))? {
                return Ok(result);
            }
        }
        Err(Error::Invalid("Saved SQLite views changed in another window. Reopen table views and try again.".into()))
    }
}

fn library_full() -> Error {
    Error::Invalid("The table view library is full. Delete an unused view and try again.".into())
}

/// Return the saved views for this exact connection and table, in name order.
pub(crate) fn list<'a>(ctx: &Context, source: impl Into<ViewSource<'a>>, object: &Object) -> Result<Vec<SavedTableView>> {
    let source = source.into();
    let scope = Scope::new(source, object)?;
    let library = ViewLibrary::read(ctx, source)?;
    let mut views: Vec<_> = library.views.into_iter().filter(|view| view.scope == scope).collect();
    views.sort_by_cached_key(|view| (view.name.to_lowercase(), view.id));
    Ok(views)
}

/// Save a copy of the current table configuration under a new name.
pub(crate) fn create<'a>(
    ctx: &Context,
    source: impl Into<ViewSource<'a>>,
    object: &Object,
    name: &str,
    settings: &TableViewSettings,
) -> Result<SavedTableView> {
    let name = validate_name(name)?;
    validate_settings(settings)?;
    let source = source.into();
    let scope = Scope::new(source, object)?;
    ViewLibrary::update(ctx, source, |library| {
        if library.views.iter().filter(|view| view.scope == scope).count() >= MAX_VIEWS_PER_TABLE {
            return Err(Error::Invalid(format!("This table already has {MAX_VIEWS_PER_TABLE} saved views. Delete one before saving another.")));
        }
        if library.views.iter().filter(|view| view.scope.same_source(&scope)).count() >= MAX_VIEWS_PER_SOURCE {
            let kind = match source {
                ViewSource::Server(_) => "connection",
                ViewSource::Sqlite { .. } => "SQLite file",
            };
            return Err(Error::Invalid(format!("This {kind} already has {MAX_VIEWS_PER_SOURCE} saved views. Delete one before saving another.")));
        }
        library.check_unique_name(&scope, None, name)?;
        library.last_id = increment(library.last_id)?;
        let view = SavedTableView { id: library.last_id, name: name.into(), settings: settings.clone(), scope: scope.clone(), revision: 0 };
        library.views.push(view.clone());
        Ok(view)
    })
}

/// Replace the configuration only if the selected view is still current.
pub(crate) fn replace<'a>(
    ctx: &Context,
    source: impl Into<ViewSource<'a>>,
    object: &Object,
    selected: &SavedTableView,
    settings: &TableViewSettings,
) -> Result<SavedTableView> {
    validate_settings(settings)?;
    let source = source.into();
    let scope = Scope::new(source, object)?;
    ViewLibrary::update(ctx, source, |library| {
        let index = library.current(&scope, selected)?;
        let view = &mut library.views[index];
        view.revision = increment(view.revision)?;
        view.settings = settings.clone();
        Ok(view.clone())
    })
}

/// Rename the saved view without changing its configuration or identity.
pub(crate) fn rename<'a>(ctx: &Context, source: impl Into<ViewSource<'a>>, object: &Object, selected: &SavedTableView, name: &str) -> Result<SavedTableView> {
    let name = validate_name(name)?;
    let source = source.into();
    let scope = Scope::new(source, object)?;
    ViewLibrary::update(ctx, source, |library| {
        let index = library.current(&scope, selected)?;
        library.check_unique_name(&scope, Some(selected.id), name)?;
        let view = &mut library.views[index];
        view.revision = increment(view.revision)?;
        view.name = name.into();
        Ok(view.clone())
    })
}

/// Remove the selected revision, even if the library is at its size limit.
pub(crate) fn delete<'a>(ctx: &Context, source: impl Into<ViewSource<'a>>, object: &Object, selected: &SavedTableView) -> Result<()> {
    let source = source.into();
    let scope = Scope::new(source, object)?;
    ViewLibrary::write(ctx, source, |library| {
        let index = library.current(&scope, selected)?;
        library.views.swap_remove(index);
        Ok(())
    })
}

fn validate_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(Error::Invalid(format!("Enter a table view name of 1–{MAX_NAME_CHARS} printable characters.")));
    }
    Ok(name)
}

fn validate_settings(settings: &TableViewSettings) -> Result<()> {
    if serde_json::to_vec(&settings.browse)?.len() > MAX_BROWSE_BYTES {
        return Err(Error::Invalid("These filters and sorts are too large to save in a table view.".into()));
    }
    let Some(columns) = &settings.columns else { return Ok(()) };
    if columns.len() > MAX_LAYOUT_COLUMNS {
        return Err(Error::Invalid(format!("Save up to {MAX_LAYOUT_COLUMNS} columns in a table view.")));
    }
    let mut seen = BTreeSet::new();
    if columns.iter().any(|name| name.contains('\0') || !seen.insert(name)) {
        return Err(Error::Invalid("Saved table view columns need distinct names without NUL characters.".into()));
    }
    if serde_json::to_vec(settings)?.len() > MAX_SETTINGS_BYTES {
        return Err(Error::Invalid("These table view settings are too large to save.".into()));
    }
    Ok(())
}

fn increment(value: u64) -> Result<u64> {
    value.checked_add(1).ok_or_else(|| Error::Invalid("The table view identifier limit was reached.".into()))
}

#[cfg(test)]
mod tests {
    use codeyard_extension::prelude::{Extension, Value, json};
    use codeyard_extension_test::MockHost;

    use super::*;

    struct TableViewTest;

    impl Extension for TableViewTest {
        fn activate(ctx: Context) -> Result<()> {
            ctx.command("table-view-operations", async |ctx, _| {
                let (profile, peer) = fixture(&ctx)?;
                let table = Object { schema: "public".into(), name: "Orders".into(), kind: "table".into() };
                let similar_table = Object { name: "orders".into(), ..table.clone() };
                let other_schema = Object { schema: "archive".into(), ..table.clone() };
                let view_object = Object { kind: "view".into(), ..table.clone() };
                let browse: BrowseOptions = serde_json::from_value(json!({
                    "filters": [
                        {"column":"state","operator":"equals","term":""},
                        {"column":"placed_at","operator":"is_not_null"}
                    ],
                    "sorts": [
                        {"column":"placed_at","direction":"desc"},
                        {"column":"id","direction":"asc"}
                    ]
                }))?;
                let settings = TableViewSettings { browse, columns: Some(vec!["placed_at".into(), "state".into()]) };
                let saved = create(&ctx, &profile, &table, "  Recent orders  ", &settings)?;
                assert_eq!(saved.name, "Recent orders");
                assert!(create(&ctx, &profile, &table, "recent orders", &settings).is_err());
                for other_object in [&similar_table, &other_schema, &view_object] {
                    assert!(list(&ctx, &profile, other_object)?.is_empty());
                    assert!(replace(&ctx, &profile, other_object, &saved, &settings).is_err());
                }
                assert!(delete(&ctx, &peer, &table, &saved).is_err());
                assert!(list(&ctx, &peer, &table)?.is_empty());
                let restored = list(&ctx, &profile, &table)?.remove(0);
                assert_eq!(restored.settings, settings);
                let all_columns = TableViewSettings { columns: Some(Vec::new()), ..Default::default() };
                let replaced = replace(&ctx, &profile, &table, &restored, &all_columns)?;
                assert!(rename(&ctx, &profile, &table, &restored, "Stale rename").is_err());
                let renamed = rename(&ctx, &profile, &table, &replaced, "All orders")?;
                assert_eq!(renamed.id, saved.id);
                assert_eq!(renamed.settings, all_columns);
                delete(&ctx, &profile, &table, &renamed)?;
                assert!(list(&ctx, &profile, &table)?.is_empty());
                Ok(())
            });
            ctx.command("table-view-limits", async |ctx, _| {
                let (profile, peer) = fixture(&ctx)?;
                let table = Object { schema: "public".into(), name: "orders".into(), kind: "table".into() };
                let settings = TableViewSettings::default();
                for index in 0..MAX_VIEWS_PER_SOURCE {
                    let object = Object { name: format!("table-{}", index / MAX_VIEWS_PER_TABLE), ..table.clone() };
                    create(&ctx, &profile, &object, &format!("View {index}"), &settings)?;
                    if index == MAX_VIEWS_PER_TABLE - 1 {
                        let error = create(&ctx, &profile, &object, "Extra", &settings).unwrap_err();
                        assert!(error.to_string().contains("This table already has"));
                    }
                }
                let error = create(&ctx, &profile, &table, "Extra", &settings).unwrap_err();
                assert!(error.to_string().contains("This connection already has"));
                create(&ctx, &peer, &table, "Independent limit", &settings)?;
                Ok(())
            });
            ctx.command("sqlite-table-view-storage", async |ctx, _| {
                let (profile, _) = fixture(&ctx)?;
                let file = ViewSource::Sqlite { host_id: None, root: "file:///work", uri: "file:///work/shared/Sales.db" };
                let table = Object { schema: String::new(), name: "Sales".into(), kind: "table".into() };
                let settings = TableViewSettings { columns: Some(vec!["id".into()]), ..Default::default() };
                let server = create(&ctx, &profile, &table, "Same label", &settings)?;
                let saved = create(&ctx, file, &table, "Same label", &settings)?;
                assert_eq!(list(&ctx, &profile, &table)?, vec![server.clone()]);
                assert_eq!(list(&ctx, file, &table)?, vec![saved.clone()]);
                let other_file = ViewSource::Sqlite { host_id: None, root: "file:///work", uri: "file:///work/shared/sales.db" };
                let other_root = ViewSource::Sqlite { host_id: None, root: "file:///work/shared", uri: "file:///work/shared/Sales.db" };
                for other in [other_file, other_root] {
                    assert!(list(&ctx, other, &table)?.is_empty());
                    assert!(delete(&ctx, other, &table, &saved).is_err());
                }
                let wrong_directory = ViewSource::Sqlite { host_id: None, root: "file:///work/shared", uri: "file:///work/shared-other/Sales.db" };
                assert!(list(&ctx, wrong_directory, &table).is_err());
                for other in [
                    Object { name: "sales".into(), ..table.clone() },
                    Object { schema: "alternate".into(), ..table.clone() },
                    Object { kind: "view".into(), ..table.clone() },
                ] {
                    assert!(list(&ctx, file, &other)?.is_empty());
                    assert!(delete(&ctx, file, &other, &saved).is_err());
                }
                assert!(delete(&ctx, file, &table, &server).is_err());
                assert!(delete(&ctx, &profile, &table, &saved).is_err());

                let mut attempts = 0;
                let scope = FileScope { host_id: None, root: "file:///work", uri: "file:///work/shared/Sales.db" };
                SqliteCatalog::update(&ctx, scope, |library| {
                    attempts += 1;
                    if attempts == 1 {
                        create(&ctx, other_file, &table, "Concurrent file view", &settings)?;
                    }
                    let index = library.current(&saved.scope, &saved)?;
                    library.views[index].name = "Renamed view".into();
                    Ok(())
                })?;
                assert_eq!(attempts, 2);
                assert_eq!(list(&ctx, file, &table)?[0].name, "Renamed view");
                assert_eq!(list(&ctx, other_file, &table)?[0].name, "Concurrent file view");
                assert_eq!(list(&ctx, &profile, &table)?, vec![server]);
                Ok(())
            });
            ctx.command("sqlite-host-view", async |ctx, args| {
                let table = Object { schema: String::new(), name: "Sales".into(), kind: "table".into() };
                let host_id = args.get("host_id").and_then(Value::as_str);
                let source = ViewSource::Sqlite { root: "file:///work", uri: "file:///work/shared/Sales.db", host_id };
                if let Some(name) = args.get("create").and_then(Value::as_str) {
                    create(&ctx, source, &table, name, &TableViewSettings::default())?;
                }
                if args.get("delete").and_then(Value::as_bool) == Some(true) {
                    let view = list(&ctx, source, &table)?.remove(0);
                    delete(&ctx, source, &table, &view)?;
                }
                list(&ctx, source, &table)
            });
            Ok(())
        }
    }

    fn fixture(ctx: &Context) -> Result<(Profile, Profile)> {
        let profile: Profile = serde_json::from_value(json!({
            "id": 41, "name": "Analytics", "engine": "postgres", "host": "127.0.0.1", "port": 5544,
            "database": "analytics", "user": "alice", "local_plaintext": false
        }))?;
        let peer = Profile { id: 42, ..profile.clone() };
        ctx.storage().set_json("saved-profiles", &[&profile, &peer])?;
        Ok((profile, peer))
    }

    #[test]
    fn stores_ordered_controls_and_rejects_unrelated_scope_or_stale_mutation() {
        let host = MockHost::new();
        host.activate::<TableViewTest>().unwrap();
        host.command("table-view-operations", Value::Null).unwrap();
    }

    #[test]
    fn caps_saved_views_per_table_and_profile() {
        let host = MockHost::new();
        host.activate::<TableViewTest>().unwrap();
        host.command("table-view-limits", Value::Null).unwrap();
    }

    #[test]
    fn legacy_and_explicit_all_have_distinct_flattened_wire_shapes() {
        let legacy = json!({
            "id":17, "revision":2, "name":"Historic", "browse":{"filters":[],"sorts":[]},
            "scope":{"profile_id":41,"schema":"public","name":"Orders","kind":"table"},
        });
        let mut view: SavedTableView = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(view.settings.columns, None);
        assert_eq!(serde_json::to_value(&view).unwrap(), legacy);
        view.settings.columns = Some(Vec::new());
        let wire = serde_json::to_value(&view).unwrap();
        assert_eq!(wire["columns"], json!([]));
        assert_eq!(wire["browse"], legacy["browse"]);
        assert!(wire.get("settings").is_none());
        assert_eq!(serde_json::from_value::<SavedTableView>(wire).unwrap(), view);
    }

    #[test]
    fn bounds_layout_size_and_keeps_exact_raw_names() {
        let settings = |columns| TableViewSettings { columns: Some(columns), ..Default::default() };
        let edge = (0..MAX_LAYOUT_COLUMNS).map(|i| format!(" column {i} ")).collect();
        assert!(validate_settings(&settings(edge)).is_ok());
        assert!(validate_settings(&settings(vec!["x".into(), "X".into(), "multiline\ncolumn".into()])).is_ok());
        for invalid in [
            (0..=MAX_LAYOUT_COLUMNS).map(|i| i.to_string()).collect(),
            vec!["duplicated".into(), "duplicated".into()],
            vec!["invalid\0column".into()],
            vec!["x".repeat(MAX_SETTINGS_BYTES)],
        ] {
            assert!(validate_settings(&settings(invalid)).is_err());
        }
    }

    #[test]
    fn sqlite_storage_is_exactly_scoped_and_retries_a_concurrent_write() {
        let host = MockHost::new();
        host.workspace_folders(&["file:///work", "file:///work/shared"]);
        host.activate::<TableViewTest>().unwrap();
        host.command("sqlite-table-view-storage", Value::Null).unwrap();
        let storage = host.storage();
        let stored: Value = serde_json::from_slice(&storage[SQLITE_LIBRARY_KEY]).unwrap();
        assert_eq!(stored["version"], SQLITE_LIBRARY_VERSION);
        assert_eq!(stored["views"].as_array().unwrap().len(), 2);
        let mut mixed = stored.clone();
        mixed["views"][0]["scope"] = json!({"profile_id":41, "schema":"","name":"Sales","kind":"table"});
        assert!(SqliteCatalog::decode(Some(&serde_json::to_vec(&mixed).unwrap())).is_err());
        let mut malformed = stored;
        malformed["views"][0]["columns"] = json!(["id", "id"]);
        assert!(SqliteCatalog::decode(Some(&serde_json::to_vec(&malformed).unwrap())).is_err());
        assert!(serde_json::from_value::<Library>(malformed).is_err());
    }

    #[test]
    fn sqlite_host_views_keep_legacy_records_and_isolate_equal_remote_paths() {
        let host = MockHost::new();
        host.activate::<TableViewTest>().unwrap();
        let remote_a = "a".repeat(64);
        let remote_b = "b".repeat(64);
        let stored = || serde_json::from_slice::<Value>(&host.storage()[SQLITE_LIBRARY_KEY]).unwrap();

        let (local, a, b) =
            (json!({"create":"Shared label"}), json!({"create":"Shared label","host_id":remote_a}), json!({"create":"Shared label","host_id":remote_b}));
        assert_eq!(host.command("sqlite-host-view", local).unwrap()[0]["name"], "Shared label");
        let legacy = stored();
        assert_eq!(legacy["version"], SQLITE_LIBRARY_VERSION);
        assert!(legacy["views"][0]["scope"].get("host_id").is_none());
        assert!(host.command("sqlite-host-view", a.clone()).is_err());

        host.remote_workspace(None);
        assert!(host.command("sqlite-host-view", json!({})).is_err());
        assert!(host.command("sqlite-host-view", a.clone()).is_err());
        assert_eq!(stored(), legacy);

        host.remote_workspace(Some(&remote_a));
        assert_eq!(host.command("sqlite-host-view", json!({"host_id":remote_a})).unwrap(), json!([]));
        assert_eq!(host.command("sqlite-host-view", a.clone()).unwrap().as_array().unwrap().len(), 1);
        let first = stored();
        assert_eq!(first["version"], SQLITE_HOST_LIBRARY_VERSION);
        assert_eq!(first["views"][0], legacy["views"][0]);
        assert_eq!(first["views"][1]["scope"]["host_id"], remote_a);
        let mut under_version = first.clone();
        under_version["version"] = SQLITE_LIBRARY_VERSION.into();
        assert!(SqliteCatalog::decode(Some(&serde_json::to_vec(&under_version).unwrap())).is_err());
        let mut invalid = first.clone();
        invalid["views"][1]["scope"]["host_id"] = "g".repeat(64).into();
        assert!(SqliteCatalog::decode(Some(&serde_json::to_vec(&invalid).unwrap())).is_err());

        host.remote_workspace(Some(&remote_b));
        assert!(host.command("sqlite-host-view", a).is_err());
        assert_eq!(stored(), first);
        assert_eq!(host.command("sqlite-host-view", b).unwrap().as_array().unwrap().len(), 1);
        assert_eq!(host.command("sqlite-host-view", json!({"host_id":remote_b,"delete":true})).unwrap(), json!([]));
        host.remote_workspace(Some(&remote_a));
        assert_eq!(host.command("sqlite-host-view", json!({"host_id":remote_a,"delete":true})).unwrap(), json!([]));

        host.local_workspace();
        assert_eq!(host.command("sqlite-host-view", json!({})).unwrap()[0]["name"], "Shared label");
        let final_catalog = stored();
        assert_eq!(final_catalog["version"], SQLITE_HOST_LIBRARY_VERSION);
        assert_eq!(final_catalog["views"], legacy["views"]);

        host.workspace_folders(&["file:///work/shared"]);
        assert!(host.command("sqlite-host-view", json!({})).is_err());
        assert!(host.command("sqlite-host-view", json!({"create":"Detached root"})).is_err());
        assert_eq!(stored(), final_catalog);
    }

    #[test]
    fn untrusted_remote_workspace_cannot_persist_sqlite_table_views() {
        let host = MockHost::new();
        let remote = "c".repeat(64);
        host.remote_workspace(Some(&remote)).untrusted();
        host.activate::<TableViewTest>().unwrap();
        assert!(host.command("sqlite-host-view", json!({"host_id":remote,"create":"Unavailable"})).is_err());
        assert!(!host.storage().contains_key(SQLITE_LIBRARY_KEY));
    }
}
