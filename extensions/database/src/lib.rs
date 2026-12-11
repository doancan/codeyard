mod activity;
mod bulk_update;
mod change_review;
mod compat;
mod connection_slots;
mod connection_template;
mod data_controls;
mod driver;
mod group_diagnostics;
mod object_catalog;
mod object_favorites;
mod page_rows;
mod profiles;
mod query_bundle;
mod query_control;
mod query_files;
mod query_history;
mod query_inspector;
mod query_library;
mod query_parameters;
mod query_preview_filters;
mod query_recovery;
mod query_tabs;
mod row_forms;
mod row_inspector;
mod saved_file_scope;
mod schema_tools;
mod select_draft;
mod sql_catalog_cache;
mod sql_completion;
mod sql_document_completion;
mod sql_document_format;
mod sql_format;
mod table_views;
mod transfer;
mod view;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use codeyard_extension::Timer;
use codeyard_extension::prelude::*;
use connection_slots::{ConnectionSlots, Location};
use driver::{Cell, CellKind, Change, Grid, Object, Request, Source, Update};
use query_tabs::{PreviewSort, QueryMode, QueryOrigin};
use serde::{Deserialize, Serialize};

const VIEW: &str = "database";
const FILE_GLOBS: [&str; 3] = ["**/*.db", "**/*.sqlite", "**/*.sqlite3"];
const PAGE_SIZE: usize = 50;
const MAX_DATA_PAGE_INDEX: usize = 1_000_000;
const MAX_INSERT_DRAFTS: usize = 8;
const MAX_PAGE_FIND_CHARS: usize = 256;
const MAX_STAGED_CHANGES: usize = 50;
const CONNECTION_TEMPLATE_SUFFIX: &str = ".codeyard-connection.json";
const SQLITE_INTEGRITY_ISSUE_LIMIT: usize = 100;
const CONNECTION_REPORT_LIMIT: usize = 100;
const INDEX_PREVIEW_LIMIT: usize = 200;
const TRIGGER_PREVIEW_LIMIT: usize = 100;
const CONSTRAINT_PREVIEW_LIMIT: usize = 200;
const SCHEMA_DEFINITION_BYTES: usize = 16 * 1024;
const MAX_QUERY_PREVIEW_SECONDS: u16 = 90;
const DRAFT_RECOVERY_CONFLICT: &str = "Saved drafts changed in another window. Use Query actions to review draft recovery.";
const DRAFT_RECOVERY_UNSUPPORTED: &str = "A query tab exceeds the draft recovery limits. Shorten or close that tab to resume saving.";
const DRAFT_RECOVERY_FAILED: &str = "Codeyard could not save the current SQL drafts. Keep the SQL you need before closing.";

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session::default());
}

#[derive(Debug, Default)]
struct Session {
    connections: ConnectionSlots,
    busy: bool,
    acting: bool,
    cancelling: bool,
    operation: &'static str,
    /// No database request has run yet in the current action, so the first one clears the previous error and status.
    fresh_action: bool,
    #[cfg(test)]
    busy_starts: usize,
    error: Option<String>,
    /// The last action failed. Dismissing the error banner keeps this, so a failed load keeps its Retry.
    failed: bool,
    status: Option<String>,
    /// The status was set by the current action, so its requests keep it.
    status_from_action: bool,
    grid_epoch: u64,
    /// Names the grid table node. It changes only when the rows mean something else (another object, page, filter, sort or result); a re-read of the same rows keeps it so the host keeps scroll, cursor and selection.
    table_key: u64,
    workspace_generation: u64,
    keep_alive: Option<Timer>,
    active_query: Option<(query_control::QueryControl, &'static str)>,
    diagnostics: Option<DiagnosticReport>,
}

#[derive(Debug)]
struct DiagnosticReport {
    source_name: String,
    title: &'static str,
    summary: Option<String>,
    grid: Grid,
    kind: ReportKind,
}

#[derive(Clone, Copy, Debug)]
enum ReportKind {
    Diagnostic,
    GroupDiagnostics,
    Integrity,
    SessionActivity,
    StorageUsage(driver::Engine),
}

impl ReportKind {
    fn refresh_action(self) -> Option<&'static str> {
        match self {
            Self::SessionActivity => Some("refresh-session-activity"),
            Self::StorageUsage(_) => Some("refresh-storage-usage"),
            Self::Diagnostic | Self::GroupDiagnostics | Self::Integrity => None,
        }
    }
}

#[derive(Debug)]
struct Workspace {
    source: Source,
    generation: u64,
    objects: Vec<Object>,
    more_objects: bool,
    selected: Option<Object>,
    object_search: String,
    object_catalog: Option<object_catalog::SearchPage>,
    object_catalog_epoch: u64,
    known_columns: Vec<String>,
    visible_data_columns: BTreeMap<Object, Vec<String>>,
    data_find: Option<String>,
    data_find_epoch: u64,
    completion_catalog: sql_catalog_cache::CatalogCache,
    pane: Pane,
    grid: Option<Grid>,
    definition: String,
    object_definition: Option<ObjectDefinition>,
    page: usize,
    row: Option<usize>,
    selected_data_rows: Vec<usize>,
    selected_query_rows: Vec<usize>,
    /// A selection event arrived while the grid was busy and was ignored; the host may highlight rows the extension never recorded.
    selection_dropped: bool,
    query_inspection_column: Option<usize>,
    row_count: Option<u64>,
    inspection: Option<Inspection>,
    browse: BrowseOptions,
    queries: query_tabs::QueryTabs,
    query_timeout_seconds: Option<u16>,
    query_row_limit: Option<u16>,
    draft_recovery: Option<query_recovery::Recovery>,
    draft_recovery_issue: Option<&'static str>,
    history: Vec<String>,
    edit_enabled: bool,
    insert_drafts: BTreeMap<Object, BTreeMap<String, Cell>>,
    changes: Vec<Change>,
    updates: Vec<Update>,
    change_digest: String,
    apply_unconfirmed: bool,
    pending_import: Option<transfer::PendingImport>,
    diagram: Option<String>,
    diagram_image: Option<schema_tools::SchemaDiagram>,
    related_objects: Vec<schema_tools::RelatedObject>,
    relationships_limited: bool,
    migration: Option<MigrationSql>,
}

#[derive(Debug)]
struct MigrationSql {
    sql: String,
    statements: usize,
    sqlite_steps: Vec<driver::MigrationStep>,
    validated_snapshot: bool,
}

#[derive(Debug)]
struct Inspection {
    details: driver::RowInspection,
    selected: usize,
    row: BTreeMap<String, Cell>,
}

#[derive(Debug)]
struct ObjectDefinition {
    name: String,
    sql: String,
    complete: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct BrowseOptions {
    filters: Vec<data_controls::Filter>,
    sorts: Vec<data_controls::Sort>,
}

impl BrowseOptions {
    fn is_empty(&self) -> bool {
        self.filters.is_empty() && self.sorts.is_empty()
    }
}

impl Workspace {
    fn editable_data_table(&self) -> Option<&Object> {
        let object = self.object()?;
        (self.pane == Pane::Data && self.edit_enabled && !self.apply_unconfirmed && self.source.allows_writes() && object.kind == "table").then_some(object)
    }

    fn can_edit_multiple_rows(&self) -> bool {
        self.editable_data_table().is_some()
            && self.grid.as_ref().is_some_and(|grid| {
                let columns = self.data_column_indices(grid);
                self.filtered_data_rows(grid, columns.as_deref()).as_ref().map_or(grid.rows.len(), Vec::len) > 1
            })
    }

    fn new(source: Source, response: driver::Response, generation: u64) -> Self {
        Self {
            source,
            generation,
            selected: response.objects.first().cloned(),
            object_search: String::new(),
            object_catalog: None,
            object_catalog_epoch: 0,
            known_columns: Vec::new(),
            visible_data_columns: BTreeMap::new(),
            data_find: None,
            data_find_epoch: 0,
            completion_catalog: sql_catalog_cache::CatalogCache::default(),
            objects: response.objects,
            more_objects: response.more_objects,
            pane: Pane::Data,
            grid: None,
            definition: String::new(),
            object_definition: None,
            page: 0,
            row: None,
            selected_data_rows: Vec::new(),
            selected_query_rows: Vec::new(),
            selection_dropped: false,
            query_inspection_column: None,
            row_count: None,
            inspection: None,
            browse: BrowseOptions::default(),
            queries: query_tabs::QueryTabs::default(),
            query_timeout_seconds: None,
            query_row_limit: None,
            draft_recovery: None,
            draft_recovery_issue: None,
            history: Vec::new(),
            edit_enabled: false,
            insert_drafts: BTreeMap::new(),
            changes: Vec::new(),
            updates: Vec::new(),
            change_digest: String::new(),
            apply_unconfirmed: false,
            pending_import: None,
            diagram: None,
            diagram_image: None,
            related_objects: Vec::new(),
            relationships_limited: false,
            migration: None,
        }
    }

    fn object(&self) -> Option<&Object> {
        self.selected.as_ref()
    }

    fn choose_object(&mut self, object: Object) {
        if self.selected.as_ref() != Some(&object) {
            self.clear_data_find();
        }
        self.selected = Some(object);
        self.known_columns.clear();
        self.browse = BrowseOptions::default();
        self.page = 0;
        self.row_count = None;
    }

    fn object_row_key(&self, index: usize) -> String {
        if self.object_catalog.is_some() { format!("catalog-{}-{index}", self.object_catalog_epoch) } else { format!("object-{index}") }
    }

    fn object_for_row(&self, key: &str) -> Option<Object> {
        let (prefix, objects) = if let Some(page) = &self.object_catalog {
            (format!("catalog-{}-", self.object_catalog_epoch), &page.objects)
        } else {
            ("object-".to_owned(), &self.objects)
        };
        let index = key.strip_prefix(&prefix)?.parse::<usize>().ok()?;
        objects.get(index).cloned()
    }

    fn result(&self) -> Option<&Grid> {
        if self.pane == Pane::Query { self.queries.active().result.as_ref().map(|result| &result.grid) } else { self.grid.as_ref() }
    }

    fn selected_query_row(&self) -> Option<(usize, &Grid)> {
        if self.pane != Pane::Query {
            return None;
        }
        let [row] = self.selected_query_rows.as_slice() else { return None };
        let tab = self.queries.active();
        let grid = &tab.result.as_ref()?.grid;
        query_inspector::visible_columns(grid, *row, tab.result_columns()).next()?;
        Some((*row, grid))
    }

    /// The cells of every selected data row and of the cursor row, by index.
    fn selected_cells(&self) -> Vec<(usize, Option<Vec<driver::Cell>>)> {
        let mut indices = self.selected_data_rows.clone();
        indices.extend(self.row);
        indices.sort_unstable();
        indices.dedup();
        indices.into_iter().map(|index| (index, self.grid.as_ref().and_then(|grid| grid.rows.get(index)).cloned())).collect()
    }

    /// True when each of those rows still exists with the same cells and is not hidden by the page find.
    fn selection_is_unchanged(&self, before: &[(usize, Option<Vec<driver::Cell>>)]) -> bool {
        let Some(grid) = &self.grid else { return before.is_empty() };
        let visible = self.filtered_data_rows(grid, self.data_column_indices(grid).as_deref());
        before.iter().all(|(index, cells)| {
            cells.is_some() && grid.rows.get(*index) == cells.as_ref() && visible.as_ref().is_none_or(|rows| rows.binary_search(index).is_ok())
        })
    }

    fn clear_query_selection(&mut self) {
        self.selected_query_rows.clear();
        self.query_inspection_column = None;
    }

    fn query_csv_rows(&self, selected_only: bool) -> Option<Vec<usize>> {
        let displayed = self.queries.active().displayed_rows();
        if !selected_only {
            return displayed;
        }
        let selected = &self.selected_query_rows;
        match displayed {
            Some(mut rows) => {
                rows.retain(|index| selected.binary_search(index).is_ok());
                Some(rows)
            }
            None => Some(selected.clone()),
        }
    }

    fn data_column_indices(&self, grid: &Grid) -> Option<Vec<usize>> {
        let chosen = self.visible_data_columns.get(self.object()?)?;
        let indices: Vec<_> = grid.columns.iter().enumerate().filter_map(|(index, column)| chosen.contains(column).then_some(index)).collect();
        (indices.len() < grid.columns.len()).then_some(indices)
    }

    fn data_find_key(&self) -> String {
        format!("data-find-{}-{}", self.generation, self.data_find_epoch)
    }

    fn clear_data_find(&mut self) {
        self.data_find = None;
        self.data_find_epoch = self.data_find_epoch.wrapping_add(1);
    }

    fn data_find_active(&self) -> bool {
        self.data_find.as_ref().is_some_and(|term| !term.trim().is_empty())
    }

    fn filtered_data_rows(&self, grid: &Grid, columns: Option<&[usize]>) -> Option<Vec<usize>> {
        page_rows::matching_rows(grid, columns, self.data_find.as_deref()?)
    }

    fn columns_for_visible_export(&self) -> Option<Vec<String>> {
        let grid = self.grid.as_ref().filter(|grid| self.pane == Pane::Data && !grid.columns.is_empty())?;
        match self.data_column_indices(grid) {
            Some(indices) if !indices.is_empty() => Some(indices.into_iter().map(|index| grid.columns[index].clone()).collect()),
            None if grid.hidden_columns > 0 => Some(grid.columns.clone()),
            _ => None,
        }
    }

    fn verify_no_changes(&self) -> Result<()> {
        if self.pending_import.is_some() {
            return Err(Error::Invalid("Apply or close the import review before changing tables or connections.".into()));
        }
        if self.changes.is_empty() { Ok(()) } else { Err(Error::Invalid("Apply or discard the staged edits before changing tables or connections.".into())) }
    }

    fn has_unsaved_drafts(&self) -> bool {
        !self.insert_drafts.is_empty() || self.queries.tabs.iter().any(|tab| !tab.draft.trim().is_empty())
    }

    fn clear_changes(&mut self) {
        self.changes.clear();
        self.updates.clear();
        self.change_digest.clear();
        self.apply_unconfirmed = false;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pane {
    #[default]
    Data,
    Inspector,
    Columns,
    Indexes,
    Constraints,
    Triggers,
    Definition,
    Query,
    Compare,
    SchemaDiff,
    Migration,
    MigrationSql,
    Relationships,
    Import,
    Review,
}

struct DatabaseManager;

impl Extension for DatabaseManager {
    fn activate(ctx: Context) -> Result<()> {
        SESSION.with(|session| session.replace(Session::default()));
        ctx.view(VIEW, async |ctx| {
            Ok(SESSION.with(|session| {
                let session = session.borrow();
                let profiles = if session.connections.active().is_none() && session.diagnostics.is_none() {
                    profiles::organized(&ctx).unwrap_or_default()
                } else {
                    Vec::new()
                };
                view::render(&ctx, &session, &profiles)
            }))
        });
        ctx.on_view_event(VIEW, async |ctx, event| {
            let click = event_key(&event, "click");
            if click == Some("cancel-query") || event.get("cancel").is_some() {
                activity::cancel_query(&ctx);
                return Ok(());
            }
            if click == Some("dismiss-error") {
                activity::dismiss_error(&ctx);
                return Ok(());
            }
            let report = SESSION.with(|session| {
                let session = session.borrow();
                session.diagnostics.as_ref().map(|report| (report.kind, session.busy || session.acting))
            });
            if let Some((kind, busy)) = report {
                match (click, kind) {
                    (Some("close-diagnostics"), _) if !busy => {
                        SESSION.with(|session| session.borrow_mut().diagnostics = None);
                        ctx.invalidate(VIEW);
                    }
                    (Some("refresh-session-activity"), ReportKind::SessionActivity) if !busy => {
                        if let Some(_acting) = activity::Acting::start(&ctx) {
                            finish(connection_snapshot(&ctx, "session-activity").await);
                        }
                    }
                    (Some("refresh-storage-usage"), ReportKind::StorageUsage(_)) if !busy => {
                        if let Some(_acting) = activity::Acting::start(&ctx) {
                            finish(connection_snapshot(&ctx, "storage-usage").await);
                        }
                    }
                    _ => {}
                }
                return Ok(());
            }
            let change = event_key(&event, "change");
            if let Some((generation, id, revision)) = change.and_then(query_input_identity) {
                if workspace(|workspace| workspace.generation == generation && workspace.queries.accepts_editor_input(id, revision)) != Some(true) {
                    return Ok(());
                }
                if let Some(sql) = event.pointer("/change/value/text").and_then(Value::as_str)
                    && workspace(|workspace| workspace.queries.edit(id, sql.to_owned())) == Some(true)
                {
                    ctx.invalidate(VIEW);
                }
                persist_query_drafts(&ctx);
                keep_workspace_alive(&ctx);
                return Ok(());
            }
            if change == Some("object-search") {
                if let Some(search) = event.pointer("/change/value/text").and_then(Value::as_str) {
                    workspace(|workspace| workspace.object_search = search.chars().take(256).collect());
                    ctx.invalidate(VIEW);
                }
                return Ok(());
            }
            let (busy, acting) = SESSION.with(|session| {
                let session = session.borrow();
                (session.busy, session.acting)
            });
            // While an action is handled (a picker may be open), every other control waits; only a running request drops grid selections.
            let locked = busy || acting;
            if click == Some("toggle-query-editor") {
                if !locked && workspace(|workspace| workspace.pane == Pane::Query && workspace.queries.active_mut().toggle_editor()) == Some(true) {
                    ctx.invalidate(VIEW);
                }
                return Ok(());
            }
            if click == Some("toggle-query-result-search") {
                if !locked
                    && let Some(filter_cleared) = workspace(|workspace| {
                        (workspace.pane == Pane::Query).then_some(())?;
                        let tab = workspace.queries.active_mut();
                        tab.result.as_ref().filter(|result| !result.grid.columns.is_empty())?;
                        let had_filter = !tab.result_filter.is_empty();
                        tab.toggle_result_find();
                        Some(had_filter && tab.result_filter.is_empty())
                    })
                    .flatten()
                {
                    if filter_cleared {
                        swap_grid(|_| {});
                    }
                    ctx.invalidate(VIEW);
                }
                return Ok(());
            }
            let submitted = event_key(&event, "submit");
            if let Some(key) = change.or(submitted).filter(|key| key.starts_with("data-find-")) {
                let path = if change.is_some() { "/change/value/text" } else { "/submit/text" };
                if !locked
                    && let Some(value) = event.pointer(path).and_then(Value::as_str)
                    && update_data_find(key, value)
                {
                    ctx.invalidate(VIEW);
                }
                return Ok(());
            }
            if let Some(key) = change.or(submitted).filter(|key| key.starts_with("query-result-filter-")) {
                let text_path = if change.is_some() { "/change/value/text" } else { "/submit/text" };
                if !locked
                    && let Some(value) = event.pointer(text_path).and_then(Value::as_str)
                    && update_query_result_filter(key, value)
                {
                    ctx.invalidate(VIEW);
                }
                return Ok(());
            }
            if let Some(grid_key) = event_key(&event, "select") {
                if grid_key == "database-objects" {
                    let object =
                        event.pointer("/select/rows/0").and_then(Value::as_str).and_then(|key| workspace(|workspace| workspace.object_for_row(key)).flatten());
                    if let Some(object) = object
                        && let Some(_acting) = activity::Acting::start(&ctx)
                    {
                        finish(select_object(&ctx, object).await);
                    }
                    return Ok(());
                }
                let changed = SESSION.with(|session| {
                    let mut session = session.borrow_mut();
                    if grid_key != format!("grid-{}", session.table_key) {
                        return false;
                    }
                    let Some(workspace) = session.connections.active_mut() else { return false };
                    if busy && workspace.pane != Pane::Query {
                        workspace.selection_dropped = true;
                        return false;
                    }
                    if workspace.pane == Pane::Query {
                        let tab = workspace.queries.active();
                        let row_count = tab.result.as_ref().filter(|result| !result.grid.columns.is_empty()).map_or(0, |result| result.grid.rows.len());
                        let Some(keys) = event.pointer("/select/rows").and_then(Value::as_array) else { return false };
                        let visible = tab.filtered_rows();
                        let rows: BTreeSet<_> = keys
                            .iter()
                            .filter_map(|key| key.as_str()?.parse::<usize>().ok())
                            .filter(|index| *index < row_count && visible.as_ref().is_none_or(|rows| rows.binary_search(index).is_ok()))
                            .collect();
                        if rows.iter().copied().eq(workspace.selected_query_rows.iter().copied()) {
                            return false;
                        }
                        workspace.selected_query_rows = rows.into_iter().collect();
                        workspace.query_inspection_column = None;
                        true
                    } else if !busy && workspace.pane == Pane::Data {
                        let Some(grid) = &workspace.grid else { return false };
                        let Some(keys) = event.pointer("/select/rows").and_then(Value::as_array) else { return false };
                        let columns = workspace.data_column_indices(grid);
                        let visible = workspace.filtered_data_rows(grid, columns.as_deref());
                        let rows: BTreeSet<_> = keys
                            .iter()
                            .filter_map(|key| {
                                let key = key.as_str()?;
                                let index = key.parse::<usize>().ok()?;
                                (index < grid.rows.len() && key == index.to_string() && visible.as_ref().is_none_or(|rows| rows.binary_search(&index).is_ok()))
                                    .then_some(index)
                            })
                            .collect();
                        if rows.iter().copied().eq(workspace.selected_data_rows.iter().copied()) {
                            return false;
                        }
                        workspace.selected_data_rows = rows.into_iter().collect();
                        workspace.row = match workspace.selected_data_rows.as_slice() {
                            [index] => Some(*index),
                            _ => None,
                        };
                        true
                    } else if !busy {
                        let row = event.pointer("/select/rows/0").and_then(Value::as_str).and_then(|key| key.parse().ok());
                        if workspace.row != row {
                            workspace.object_definition = None;
                        }
                        workspace.row = row;
                        true
                    } else {
                        false
                    }
                });
                if changed {
                    ctx.invalidate(VIEW);
                }
                return Ok(());
            }
            if locked {
                return Ok(());
            }
            if submitted == Some("object-search") {
                if let Some(query) = event.pointer("/submit/text").and_then(Value::as_str)
                    && let Some(_acting) = activity::Acting::start(&ctx)
                {
                    finish(search_objects(&ctx, query).await);
                }
                return Ok(());
            }
            let at_cursor = event_key(&event, "submit-at-cursor").and_then(query_input_identity);
            let submit = at_cursor.or_else(|| submitted.and_then(query_input_identity));
            if click.is_none() && submit.is_none() {
                return Ok(());
            }
            if let Some((generation, id, revision)) = submit
                && workspace(|workspace| {
                    let active = workspace.queries.active();
                    workspace.generation == generation && workspace.pane == Pane::Query && active.id == id && active.accepts_editor_input(revision)
                }) != Some(true)
            {
                return Ok(());
            }
            let Some(_acting) = activity::Acting::start(&ctx) else { return Ok(()) };
            let result = if submit.is_some() {
                let value = if at_cursor.is_some() { "/submit-at-cursor/text" } else { "/submit/text" };
                match event.pointer(value).and_then(Value::as_str) {
                    Some(sql) if query_tabs::editor_compatible(sql) => match submitted_sql(&event, sql, at_cursor.is_some()) {
                        Ok(input) => run_query(&ctx, input, QueryMode::Run, QueryDestination::ActiveTab).await,
                        Err(error) => Err(error),
                    },
                    _ => Ok(()),
                }
            } else {
                handle_click(&ctx, click).await
            };
            finish(result);
            persist_query_drafts(&ctx);
            keep_workspace_alive(&ctx);
            Ok(())
        });
        ctx.command("run-editor-sql", async |ctx, _| run_editor_command(&ctx, QueryDestination::ActiveTab).await);
        ctx.command("run-editor-sql-in-new-tab", async |ctx, _| run_editor_command(&ctx, QueryDestination::NewTab).await);
        ctx.command("format-editor-sql-selection", async |ctx, _| {
            if let Err(error) = format_editor_sql_selection(&ctx).await {
                ctx.notice(error.to_string());
            }
            Ok(())
        });
        ctx.command("refresh-sql-suggestions", async |ctx, _| {
            if workspace(|_| ()).is_none() {
                ctx.notice("Open a connection in Database Manager first.");
            } else if !sql_catalog_cache::schedule(&ctx, true) {
                ctx.notice("SQL suggestions are already refreshing.");
            }
            Ok(())
        });
        ctx.formatter(async |_, document, range, options| {
            let engine = workspace(|workspace| workspace.source.engine());
            Ok(sql_document_format::format(&document, range, options, engine))
        });
        ctx.completion(async |_, document, position, trigger| {
            let active = workspace(|workspace| {
                sql_document_completion::complete(
                    &document,
                    position,
                    trigger.as_deref(),
                    Some(sql_document_completion::Catalog {
                        engine: workspace.source.engine(),
                        objects: &workspace.objects,
                        selected: workspace.object(),
                        columns: &workspace.known_columns,
                        metadata: workspace.completion_catalog.metadata(),
                    }),
                )
            });
            Ok(active.unwrap_or_else(|| sql_document_completion::complete(&document, position, trigger.as_deref(), None)))
        });
        Ok(())
    }
}

codeyard_extension::export!(DatabaseManager);

fn event_key<'a>(event: &'a Value, kind: &str) -> Option<&'a str> {
    let path = event.get(kind)?.get("path")?.as_array()?;
    match path.as_slice() {
        [key] if workspace(|_| ()).is_none() => key.as_str(),
        [connection, key] => {
            let generation = connection.as_str()?.strip_prefix("connection-")?.parse::<u64>().ok()?;
            workspace(|workspace| workspace.generation == generation).filter(|&active| active)?;
            key.as_str()
        }
        _ => None,
    }
}

fn query_input_identity(key: &str) -> Option<(u64, u64, u64)> {
    let (generation, tab) = key.strip_prefix("sql-input-")?.split_once('-')?;
    let (tab, revision) = match tab.split_once('-') {
        Some((tab, revision)) => (tab, revision.parse::<u64>().ok().filter(|revision| *revision != 0)?),
        None => (tab, 0),
    };
    Some((generation.parse().ok()?, tab.parse().ok()?, revision))
}

/// Show the action's error, replacing an earlier action's success. Success leaves an earlier error up: only the next database request, or Dismiss, clears it.
fn finish(result: Result<()>) {
    if let Err(error) = result {
        SESSION.with(|session| {
            let mut session = session.borrow_mut();
            session.error = Some(error.to_string());
            session.failed = true;
            // A success from an earlier action would read as part of this failure; one from this action (applied, then a failed reload) stays.
            if !session.status_from_action {
                session.status = None;
            }
        });
    }
}

fn keep_workspace_alive(ctx: &Context) {
    let start = SESSION.with(|session| {
        let mut session = session.borrow_mut();
        let pending = !session.connections.parked().is_empty()
            || session.connections.active().is_some_and(|workspace| workspace.verify_no_changes().is_err() || workspace.has_unsaved_drafts());
        match (pending, session.keep_alive) {
            (true, None) => true,
            (false, Some(timer)) => {
                session.keep_alive = None;
                timer.clear();
                false
            }
            _ => false,
        }
    });
    if start {
        let timer = ctx.every(60, async |_| {});
        SESSION.with(|session| session.borrow_mut().keep_alive = Some(timer));
    }
}

fn status(message: impl Into<String>) {
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        session.status = Some(message.into());
        session.status_from_action = session.acting;
    });
}

fn workspace<T>(operation: impl FnOnce(&mut Workspace) -> T) -> Option<T> {
    SESSION.with(|session| session.borrow_mut().connections.active_mut().map(operation))
}

fn swap_grid(operation: impl FnOnce(&mut Workspace)) {
    swap_grid_with(true, operation);
}

/// `reset: false` is a re-read of the same rows (a refresh). The table keeps its key only when every selected row (and the cursor row) still holds the same cells and is still shown; otherwise the selection could point at a different row, so it falls back to a full reset.
fn swap_grid_with(reset: bool, operation: impl FnOnce(&mut Workspace)) {
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        session.grid_epoch = session.grid_epoch.wrapping_add(1);
        let mut reset = reset;
        if let Some(workspace) = session.connections.active_mut() {
            let before = (!reset).then(|| workspace.selected_cells());
            workspace.object_definition = None;
            operation(workspace);
            if let Some(before) = before {
                reset = workspace.selection_dropped || !workspace.selection_is_unchanged(&before);
            }
            workspace.selection_dropped = false;
            if reset {
                workspace.row = None;
                workspace.selected_data_rows.clear();
                workspace.clear_query_selection();
            }
            if workspace.pane != Pane::Inspector {
                workspace.inspection = None;
            }
        }
        if reset {
            session.table_key = session.table_key.wrapping_add(1);
        }
    });
}

fn update_query_result_filter(key: &str, value: &str) -> bool {
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        let Some(workspace) = session.connections.active_mut() else { return false };
        if workspace.pane != Pane::Query {
            return false;
        }
        let tab = workspace.queries.active_mut();
        if tab.filter_key(workspace.generation) != key || tab.result.as_ref().is_none_or(|result| result.grid.columns.is_empty()) {
            return false;
        }
        let filter = value.chars().take(query_tabs::MAX_RESULT_FILTER_CHARS).collect::<String>();
        if tab.result_filter == filter {
            return false;
        }
        tab.result_filter = filter;
        workspace.clear_query_selection();
        session.grid_epoch = session.grid_epoch.wrapping_add(1);
        session.table_key = session.table_key.wrapping_add(1);
        true
    })
}

fn update_data_find(key: &str, value: &str) -> bool {
    let changed = workspace(|workspace| {
        if workspace.pane != Pane::Data || workspace.data_find_key() != key {
            return false;
        }
        let Some(term) = workspace.data_find.as_mut() else { return false };
        let new = value.chars().take(MAX_PAGE_FIND_CHARS).collect::<String>();
        if *term == new {
            return false;
        }
        *term = new;
        true
    }) == Some(true);
    if changed {
        swap_grid(|_| {});
    }
    changed
}

fn toggle_data_find() {
    let restore_rows = workspace(|workspace| {
        if workspace.pane != Pane::Data || workspace.grid.as_ref().is_none_or(|grid| grid.columns.is_empty()) {
            return false;
        }
        let active = workspace.data_find_active();
        if workspace.data_find.is_some() {
            workspace.clear_data_find();
        } else {
            workspace.data_find = Some(String::new());
        }
        active
    });
    if restore_rows == Some(true) {
        swap_grid(|_| {});
    }
}

async fn handle_click(ctx: &Context, click: Option<&str>) -> Result<()> {
    if workspace(|workspace| workspace.pending_import.is_some()).unwrap_or(false)
        && !matches!(click, Some("apply-import-csv" | "apply-import-jsonl" | "cancel-import" | "connection-access"))
    {
        return Err(Error::Invalid("Apply or close the import review first.".into()));
    }
    let click = match click {
        Some("new-connection") if workspace(|_| ()).is_none() => {
            pick_action(ctx, "New connection", &[("open-file", "Open SQLite…"), ("add-profile", "Add server…")]).await?
        }
        Some("manage-connections") if workspace(|_| ()).is_none() => manage_connections_action(ctx).await?,
        Some("connection-actions") => connection_action(ctx).await?,
        Some("data-actions") => data_action(ctx).await?,
        Some("schema-actions") => schema_action(ctx).await?,
        Some("query-actions") => query_action(ctx).await?,
        Some("query-result-actions") => query_result_action(ctx).await?,
        Some("query-selection-actions") => query_selection_action(ctx).await?,
        other => other,
    };
    let click = match click {
        Some("compare-actions") => comparison_action(ctx).await?,
        Some("query-tab-actions") => query_tab_action(ctx).await?,
        Some("sql-file-actions") => sql_file_action(ctx).await?,
        other => other,
    };
    if let Some(id) = click.and_then(|key| key.strip_prefix("query-tab-")).and_then(|key| key.parse().ok()) {
        swap_grid(|workspace| workspace.queries.select(id));
        return Ok(());
    }
    if let Some(id) = click.and_then(|key| key.strip_prefix("open-saved-profile-")).and_then(|key| key.parse::<u64>().ok()) {
        if workspace(|_| ()).is_none() {
            let profile = profiles::saved(ctx)?
                .into_iter()
                .find(|profile| profile.id == id)
                .ok_or_else(|| Error::NotFound("This saved connection was removed.".into()))?;
            open(ctx, Source::Server(profile)).await?;
        }
        return Ok(());
    }
    match click {
        Some("object-favorites") => manage_object_favorites(ctx).await?,
        Some("open-file") => {
            workspace(|workspace| workspace.verify_no_changes()).transpose()?;
            if let Some(source) = choose_file(ctx).await? {
                open(ctx, source).await?;
            }
        }
        Some("add-profile") => {
            SESSION.with(|session| session.borrow().connections.check_can_open())?;
            if let Some(profile) = profiles::add(ctx).await? {
                status(format!("Saved connection · {}", profile.name));
                open(ctx, Source::Server(profile)).await?;
            }
        }
        Some("saved-profiles") => choose_profile(ctx).await?,
        Some("browse-profile-groups") => browse_profile_groups(ctx).await?,
        Some("organize-profiles") => organize_profile(ctx).await?,
        Some("manage-profile-groups") => manage_profile_groups(ctx).await?,
        Some("transfer-connection-settings") => transfer_connection_settings(ctx).await?,
        Some("test-saved-connection") if workspace(|_| ()).is_none() => {
            if let Some(profile) = profiles::pick(ctx, "Choose a connection to test").await? {
                connection_diagnostics(ctx, Source::Server(profile)).await?;
            }
        }
        Some("connection-diagnostics") => {
            if let Some(source) = workspace(|workspace| workspace.source.clone()) {
                connection_diagnostics(ctx, source).await?;
            }
        }
        Some("session-activity") => connection_snapshot(ctx, "session-activity").await?,
        Some("storage-usage") => connection_snapshot(ctx, "storage-usage").await?,
        Some("sqlite-integrity") => check_sqlite_integrity(ctx, false).await?,
        Some("sqlite-integrity-file") => check_sqlite_integrity(ctx, true).await?,
        Some("edit-profile") => {
            if let Some(profile) = profiles::edit_scoped(ctx, profile_is_closed).await? {
                status(format!("Updated saved connection · {}", profile.name));
            }
        }
        Some("duplicate-profile") => {
            ensure_all_connections_closed()?;
            if let Some(profile) = profiles::duplicate(ctx).await? {
                status(format!("Duplicated connection · {}", profile.name));
            }
        }
        Some("forget-profile") => {
            ensure_all_connections_closed()?;
            profiles::remove(ctx).await?;
        }
        Some("disconnect") => close_connection(ctx, Location::Active).await?,
        Some("switch-connection") => {
            workspace(|workspace| workspace.verify_no_changes()).transpose()?;
            if let Some(index) = choose_parked(ctx, "Switch to an open connection").await? {
                resume_connection(ctx, index).await?;
            }
        }
        Some("close-parked-connection") => {
            if let Some(index) = choose_parked(ctx, "Choose the open connection to close").await? {
                close_connection(ctx, Location::Parked(index)).await?;
            }
        }
        Some("search-objects") => {
            if let Some(query) = workspace(|workspace| workspace.object_search.clone()) {
                search_objects(ctx, &query).await?;
            }
        }
        Some("search-schema") => object_catalog::navigate(ctx, object_catalog::Navigation::Schema).await?,
        Some("search-previous") => object_catalog::navigate(ctx, object_catalog::Navigation::Previous).await?,
        Some("search-next") => object_catalog::navigate(ctx, object_catalog::Navigation::Next).await?,
        Some("reset-object-search") => {
            workspace(|workspace| {
                workspace.object_catalog = None;
                workspace.object_search.clear();
            });
        }
        Some("data" | "retry-data") => show(ctx, Pane::Data).await?,
        Some("inspect-row") => inspect_row(ctx).await?,
        Some("inspect-field") => inspect_field(ctx).await?,
        Some("copy-inspected-field") => copy_inspected_field(ctx).await?,
        Some("export-inspected-field") => export_inspected_field(ctx).await?,
        Some("back-from-inspection") if workspace(|workspace| workspace.pane == Pane::Inspector) == Some(true) => {
            swap_grid(|workspace| workspace.pane = Pane::Data);
        }
        Some("columns") => show(ctx, Pane::Columns).await?,
        Some("indexes") => show(ctx, Pane::Indexes).await?,
        Some("constraints") => show(ctx, Pane::Constraints).await?,
        Some("triggers") => show(ctx, Pane::Triggers).await?,
        Some("definition") => show(ctx, Pane::Definition).await?,
        Some("query") => show(ctx, Pane::Query).await?,
        Some("query-object") => open_select_draft(ctx).await?,
        Some("open-sql-draft-file") => open_sql_draft_file(ctx).await?,
        Some("save-sql-draft-file") => save_sql_draft_file(ctx).await?,
        Some("review-edits") => show(ctx, Pane::Review).await?,
        Some("new-query-tab") => {
            workspace(|workspace| workspace.queries.new_tab(None, String::new())).transpose()?;
            swap_grid(|workspace| workspace.pane = Pane::Query);
        }
        Some("close-query-tab") => close_query_tab(ctx).await?,
        Some("rename-query-tab") => rename_query_tab(ctx).await?,
        Some("duplicate-query-tab") => {
            let cloned = workspace(|workspace| (workspace.pane == Pane::Query).then(|| workspace.queries.duplicate_active())).flatten().transpose()?;
            if cloned.is_some() {
                swap_grid(|_| {});
            }
        }
        Some("move-query-tab-left" | "move-query-tab-right") => {
            workspace(|workspace| {
                if workspace.pane == Pane::Query {
                    if click == Some("move-query-tab-left") {
                        workspace.queries.move_left();
                    } else {
                        workspace.queries.move_right();
                    }
                }
            });
        }
        Some("reopen-query-tab") => {
            let reopened = workspace(|workspace| (workspace.pane == Pane::Query).then(|| workspace.queries.reopen_closed())).flatten().transpose()?;
            if reopened == Some(true) {
                swap_grid(|_| {});
            }
        }
        Some("run" | "explain") => {
            let sql = workspace(|workspace| {
                let active = workspace.queries.active();
                (!active.editor_collapsed && query_tabs::editor_compatible(&active.draft)).then(|| active.draft.clone())
            })
            .flatten();
            if let Some(sql) = sql {
                let mode = if click == Some("explain") { QueryMode::Explain } else { QueryMode::Run };
                run_sql(ctx, &sql, mode).await?;
            }
        }
        Some("history") => choose_history(ctx).await?,
        Some("configure-query-history") => configure_query_history(ctx).await?,
        Some("configure-query-timeout") => configure_query_timeout(ctx).await?,
        Some("configure-query-row-limit") => configure_query_row_limit(ctx).await?,
        Some("configure-query-recovery") => configure_query_recovery(ctx).await?,
        Some("saved-queries") => manage_saved_queries(ctx).await?,
        Some("add-filter") => change_browse_options(ctx, true).await?,
        Some("add-sort") => change_browse_options(ctx, false).await?,
        Some("compare") => compare_structure(ctx).await?,
        Some("compare-schema") => compare_catalogs(ctx).await?,
        Some("preview-migration") => preview_migration(ctx).await?,
        Some("migration-review") => show_migration_section(Pane::Migration),
        Some("migration-sql") => show_migration_section(Pane::MigrationSql),
        Some("copy-migration-sql") => copy_migration_sql(ctx).await?,
        Some("validate-migration") => validate_migration(ctx).await?,
        Some("relationships") => show_relationships(ctx).await?,
        Some(key) if grid_action(key, "inspect-index-", Pane::Indexes) => inspect_object_definition(ctx, Pane::Indexes).await?,
        Some(key) if grid_action(key, "copy-index-definition-", Pane::Indexes) => copy_object_definition(ctx, Pane::Indexes).await?,
        Some(key) if grid_action(key, "inspect-constraint-", Pane::Constraints) => inspect_constraint(),
        Some(key) if grid_action(key, "copy-constraint-definition-", Pane::Constraints) => copy_object_definition(ctx, Pane::Constraints).await?,
        Some(key) if grid_action(key, "inspect-trigger-", Pane::Triggers) => inspect_object_definition(ctx, Pane::Triggers).await?,
        Some(key) if grid_action(key, "copy-trigger-definition-", Pane::Triggers) => copy_object_definition(ctx, Pane::Triggers).await?,
        Some(key) if grid_action(key, "copy-column-difference-", Pane::Compare) => copy_column_difference(ctx).await?,
        Some(key) if grid_action(key, "open-related-object-", Pane::Relationships) => open_related_object(ctx).await?,
        Some(key) if grid_action(key, "copy-diagram-", Pane::Relationships) => copy_diagram(ctx).await?,
        Some("previous") => turn_page(ctx, false).await?,
        Some("next") => turn_page(ctx, true).await?,
        Some("jump-page") => jump_to_data_page(ctx).await?,
        Some("count-rows") => count_rows(ctx).await?,
        Some("toggle-data-find") => toggle_data_find(),
        Some("choose-columns") => choose_data_columns(ctx).await?,
        Some("reset-columns") => reset_data_columns(),
        Some("refresh") => refresh(ctx).await?,
        Some("csv") => copy_csv(ctx, false).await?,
        Some("copy-selected-data-rows") => copy_selected_data_rows(ctx).await?,
        Some("save-selected-data-rows") => save_selected_data_rows(ctx).await?,
        Some("copy-selected-query-rows") => copy_csv(ctx, true).await?,
        Some("copy-executed-query") => copy_executed_query(ctx).await?,
        Some("format-query-draft" | "restore-query-format") => format_query_draft(click == Some("restore-query-format"))?,
        Some("choose-query-columns") => choose_query_columns(ctx).await?,
        Some("reset-query-columns") => {
            let changed = workspace(|workspace| workspace.pane == Pane::Query && workspace.queries.active_mut().reset_result_columns());
            if changed == Some(true) {
                swap_grid(|_| {});
            }
        }
        Some("sort-query-preview") => sort_query_preview(ctx).await?,
        Some("filter-query-preview") => filter_query_preview(ctx).await?,
        Some("inspect-query-row") => {
            workspace(|workspace| {
                let column = workspace
                    .selected_query_row()
                    .and_then(|(row, grid)| query_inspector::visible_columns(grid, row, workspace.queries.active().result_columns()).next());
                if let Some(column) = column {
                    workspace.query_inspection_column.get_or_insert(column);
                }
            });
        }
        Some("inspect-query-cell-column") => choose_query_inspection_column(ctx).await?,
        Some("copy-query-cell") => copy_query_cell(ctx).await?,
        Some("close-query-inspection") => {
            workspace(|workspace| workspace.query_inspection_column = None);
        }
        Some("export-csv" | "export-matching-csv") => export_object(ctx, click == Some("export-matching-csv"), transfer::ExportFormat::Csv).await?,
        Some("export-jsonl" | "export-matching-jsonl") => {
            export_object(ctx, click == Some("export-matching-jsonl"), transfer::ExportFormat::JsonLines).await?;
        }
        Some("export-visible-csv") => export_visible_object(ctx, transfer::ExportFormat::Csv).await?,
        Some("export-visible-jsonl") => export_visible_object(ctx, transfer::ExportFormat::JsonLines).await?,
        Some("export-query-csv") => export_query_result(ctx, transfer::ExportFormat::Csv).await?,
        Some("export-query-jsonl") => export_query_result(ctx, transfer::ExportFormat::JsonLines).await?,
        Some("export-query-preview-csv") => export_query_preview(ctx, false).await?,
        Some("save-selected-query-rows") => export_query_preview(ctx, true).await?,
        Some("table-views") => manage_table_views(ctx).await?,
        Some("backup-sqlite" | "backup-sqlite-verified") => backup_sqlite(ctx, click == Some("backup-sqlite-verified")).await?,
        Some("preview-import-csv") => preview_import(ctx, transfer::ImportFormat::Csv).await?,
        Some("preview-import-jsonl") => preview_import(ctx, transfer::ImportFormat::JsonLines).await?,
        Some("apply-import-csv") => apply_import(ctx, transfer::ImportFormat::Csv).await?,
        Some("apply-import-jsonl") => apply_import(ctx, transfer::ImportFormat::JsonLines).await?,
        Some("cancel-import") => {
            workspace(|workspace| workspace.pending_import = None);
            show(ctx, Pane::Data).await?;
        }
        Some("connection-access") => connection_access(ctx).await?,
        Some("enable-edits") => enable_edits(ctx).await?,
        Some("edit-row") => edit_row(ctx).await?,
        Some("insert-row") => insert_row(ctx).await?,
        Some("duplicate-row") => duplicate_row(ctx).await?,
        Some("discard-insert-draft") => {
            if !confirmed(ctx, "Discard this row draft?".into(), "Discard Draft").await? {
                return Ok(());
            }
            workspace(|workspace| {
                if workspace.pane == Pane::Data
                    && let Some(object) = workspace.object().cloned()
                {
                    workspace.insert_drafts.remove(&object);
                }
            });
        }
        Some("discard-saved-insert-draft") => discard_saved_insert_draft(ctx).await?,
        Some("delete-row") => delete_row(ctx).await?,
        Some("delete-multiple-rows") => stage_selected_rows(ctx, BatchRowAction::Delete).await?,
        Some("update-multiple-rows") => stage_selected_rows(ctx, BatchRowAction::Update).await?,
        Some("discard") => {
            let count = workspace(|workspace| workspace.changes.len()).unwrap_or(0);
            let noun = if count == 1 { "change" } else { "changes" };
            if !confirmed(ctx, format!("Discard {count} staged {noun}?"), "Discard Changes").await? {
                return Ok(());
            }
            workspace(Workspace::clear_changes);
            show(ctx, Pane::Data).await?;
        }
        Some("apply") => apply(ctx).await?,
        Some("refresh-change-plan") => refresh_change_plan(ctx).await?,
        Some("remove-staged-change") => remove_staged_change(ctx).await?,
        _ => {}
    }
    Ok(())
}

async fn choose_file(ctx: &Context) -> Result<Option<Source>> {
    let remote = ctx.env().remote;
    let host_id = ctx.workspace_host_id();
    let mut files = Vec::new();
    for glob in FILE_GLOBS {
        files.extend(ctx.find_files(glob, 200).await?);
    }
    files.sort_unstable();
    files.dedup();
    if files.is_empty() {
        return Err(Error::NotFound("Open a workspace containing a .db, .sqlite, or .sqlite3 file.".into()));
    }
    let items = files.iter().map(|uri| PickItem {
        label: view::label(driver::path(uri).rsplit('/').next().unwrap_or(uri)),
        detail: Some(driver::path(uri).to_owned()),
        picked: false,
    });
    let options =
        PickOptions { title: Some("Open a live SQLite file".into()), placeholder: Some("Search workspace database files".into()), ..Default::default() };
    let Some(index) = ctx.quick_pick(items, options).await? else { return Ok(None) };
    let Some(uri) = files.get(index) else { return Ok(None) };
    if remote != ctx.env().remote || host_id != ctx.workspace_host_id() {
        return Err(Error::Invalid("The workspace host changed. Choose the SQLite file again.".into()));
    }
    let root = ctx
        .folders()
        .into_iter()
        .filter(|root| driver::path(uri).strip_prefix(driver::path(root).trim_end_matches('/')).is_some_and(|rest| rest.starts_with('/')))
        .max_by_key(String::len)
        .ok_or_else(|| Error::Invalid("The selected file is outside the workspace.".into()))?;
    Ok(Some(Source::File { uri: uri.clone(), root, remote, host_id }))
}

async fn choose_profile(ctx: &Context) -> Result<()> {
    workspace(|workspace| workspace.verify_no_changes()).transpose()?;
    if let Some(profile) = profiles::pick(ctx, "Open a saved database connection").await? {
        open(ctx, Source::Server(profile)).await?;
    }
    Ok(())
}

fn profile_groups(entries: &[profiles::OrganizedProfile]) -> Vec<&str> {
    let groups: BTreeSet<_> = entries.iter().filter_map(|entry| entry.organization.group.as_deref()).map(|group| (group.to_lowercase(), group)).collect();
    groups.into_iter().map(|(_, group)| group).collect()
}

fn profile_group_item(entries: &[profiles::OrganizedProfile], group: &str) -> PickItem {
    let count = entries.iter().filter(|entry| entry.organization.group.as_deref() == Some(group)).count();
    let noun = if count == 1 { "connection" } else { "connections" };
    PickItem { label: view::label(group), detail: Some(format!("{count} {noun}")), picked: false }
}

async fn choose_profile_group<'a>(ctx: &Context, entries: &'a [profiles::OrganizedProfile], title: &str) -> Result<Option<&'a str>> {
    let groups = profile_groups(entries);
    if groups.is_empty() {
        return Ok(None);
    }
    let options = PickOptions { title: Some(title.into()), ..Default::default() };
    let choice = ctx.quick_pick(groups.iter().map(|group| profile_group_item(entries, group)), options).await?;
    Ok(choice.and_then(|index| groups.get(index).copied()))
}

async fn choose_profile_group_destination(ctx: &Context) -> Result<Option<String>> {
    let entries = profiles::organized(ctx)?;
    let groups = profile_groups(&entries);
    let options =
        PickOptions { title: Some("Choose a connection group".into()), placeholder: Some("Search groups or create one".into()), ..Default::default() };
    let create = PickItem { label: "New group…".into(), detail: Some("Enter a group name".into()), picked: false };
    let items = std::iter::once(create).chain(groups.iter().map(|group| profile_group_item(&entries, group)));
    match ctx.quick_pick(items, options).await? {
        Some(0) => ctx.input(InputOptions::prompt("New connection group name")).await,
        Some(index) => Ok(groups.get(index - 1).map(|group| (*group).to_owned())),
        None => Ok(None),
    }
}

async fn browse_profile_groups(ctx: &Context) -> Result<()> {
    workspace(|workspace| workspace.verify_no_changes()).transpose()?;
    let entries = profiles::organized(ctx)?;
    let Some(group) = choose_profile_group(ctx, &entries, "Browse saved connection groups").await? else {
        return Ok(());
    };
    let members = profiles::organized(ctx)?.into_iter().filter(|entry| entry.organization.group.as_deref() == Some(group)).collect::<Vec<_>>();
    if members.is_empty() {
        status("No saved connections in this group.");
        return Ok(());
    }
    let Some(profile) = profiles::pick_organized(ctx, &format!("Connections in {}", view::label(group)), members).await? else { return Ok(()) };
    if !profiles::organized(ctx)?.iter().any(|entry| entry.profile == profile && entry.organization.group.as_deref() == Some(group)) {
        return Err(Error::Invalid("This connection changed or moved to another group. Browse groups again.".into()));
    }
    open(ctx, Source::Server(profile)).await
}

async fn organize_profile(ctx: &Context) -> Result<()> {
    let Some(profile) = profiles::pick(ctx, "Choose a connection to organize").await? else { return Ok(()) };
    let entries = profiles::organized(ctx)?;
    let current = entries
        .iter()
        .find(|entry| entry.profile == profile)
        .ok_or_else(|| Error::Invalid("This connection profile changed or was removed. Choose a connection again.".into()))?;
    let pinned = current.organization.pinned;
    let mut actions = vec![("pin", if pinned { "Unpin connection" } else { "Pin connection" }), ("group", "Move to a group…")];
    if current.organization.group.is_some() {
        actions.push(("ungroup", "Remove from group"));
    }
    let title = format!("Organize {}", view::label(&profile.name));
    match pick_action(ctx, &title, &actions).await? {
        Some("pin") => {
            profiles::organize_profile(ctx, &profile, |organization| {
                organization.pinned = !pinned;
                Ok(())
            })?;
            status(if pinned { "Connection unpinned." } else { "Connection pinned." });
        }
        Some("group") => {
            if let Some(group) = choose_profile_group_destination(ctx).await? {
                profiles::move_profiles_to_group(ctx, std::slice::from_ref(current), &group)?;
                status("Connection group updated.");
            }
        }
        Some("ungroup") => {
            profiles::organize_profile(ctx, &profile, |organization| {
                organization.group = None;
                Ok(())
            })?;
            status("Connection removed from group.");
        }
        _ => {}
    }
    Ok(())
}

async fn manage_profile_groups(ctx: &Context) -> Result<()> {
    let entries = profiles::organized(ctx)?;
    if entries.is_empty() {
        return Ok(());
    }
    let mut actions = vec![("move", "Move connections to a group…")];
    if entries.iter().any(|entry| entry.organization.group.is_some()) {
        actions.extend([("rename", "Rename a group…"), ("clear", "Clear group membership…"), ("test", "Test connections in a group…")]);
    }
    match pick_action(ctx, "Manage connection groups", &actions).await? {
        Some("test") => test_profile_group(ctx, &entries).await?,
        Some("move") => {
            let items = entries.iter().map(|entry| PickItem { label: entry.picker_label(), detail: Some(view::label(&entry.profile.detail())), picked: false });
            let options = PickOptions { title: Some("Choose connections to move".into()), ..Default::default() };
            let picked = ctx.quick_pick_many(items, options).await?;
            let selected: Vec<_> = entries.into_iter().enumerate().filter_map(|(index, entry)| picked.contains(&index).then_some(entry)).collect();
            if selected.is_empty() {
                return Ok(());
            }
            if let Some(destination) = choose_profile_group_destination(ctx).await? {
                profiles::move_profiles_to_group(ctx, &selected, &destination)?;
                status("Connection groups updated.");
            }
        }
        Some(action @ ("rename" | "clear")) => {
            let title = if action == "rename" { "Choose a group to rename" } else { "Choose a group to clear" };
            let Some(group) = choose_profile_group(ctx, &entries, title).await?.map(str::to_owned) else { return Ok(()) };
            let members: Vec<_> = entries.into_iter().filter(|entry| entry.organization.group.as_deref() == Some(group.as_str())).collect();
            if action == "rename" {
                let options = InputOptions { value: Some(group.clone()), ..InputOptions::prompt("New connection group name") };
                if let Some(name) = ctx.input(options).await? {
                    profiles::rename_profile_group(ctx, &members, &group, &name)?;
                    status("Connection group name saved.");
                }
            } else {
                let count = members.len();
                let noun = if count == 1 { "connection" } else { "connections" };
                let title = format!("Ungroup {count} {noun} in {}?", view::label(&group));
                if confirmed(ctx, title, "Ungroup connections").await? {
                    profiles::clear_profile_group(ctx, &members, &group)?;
                    status("Connection group cleared.");
                }
            }
        }
        _ => {}
    }
    Ok(())
}

async fn open(ctx: &Context, source: Source) -> Result<()> {
    workspace(|workspace| workspace.verify_no_changes()).transpose()?;
    let location = SESSION.with(|session| session.borrow().connections.locate(&source));
    match location {
        Some(Location::Active) => {
            if let Source::Server(profile) = workspace(|workspace| workspace.source.clone()).expect("located active workspace") {
                profiles::ensure_current(ctx, &profile)?;
            }
            sql_catalog_cache::schedule(ctx, false);
            return Ok(());
        }
        Some(Location::Parked(index)) => return resume_connection(ctx, index).await,
        None => {}
    }
    SESSION.with(|session| session.borrow().connections.check_can_open())?;
    let response = driver::run(ctx, &source, Request::new("objects")).await?;
    let mut opened = Workspace::new(source, response, 0);
    if query_recovery::available(ctx, &opened.source) {
        match query_recovery::read(ctx, &opened.source) {
            Ok(Some(recovery)) => {
                opened.queries = recovery.snapshot.clone().into_tabs();
                opened.draft_recovery = Some(recovery);
            }
            Ok(None) => {}
            Err(_) => opened.draft_recovery_issue = Some("Codeyard could not load saved SQL drafts for this connection."),
        }
    }
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        session.connections.open(opened)?;
        assign_activation(&mut session);
        Ok::<(), Error>(())
    })?;
    sql_catalog_cache::schedule(ctx, false);
    show(ctx, Pane::Data).await
}

fn assign_activation(session: &mut Session) {
    session.workspace_generation = session.workspace_generation.wrapping_add(1);
    session.grid_epoch = session.grid_epoch.wrapping_add(1);
    session.table_key = session.table_key.wrapping_add(1);
    if let Some(workspace) = session.connections.active_mut() {
        workspace.generation = session.workspace_generation;
        workspace.row = None;
        workspace.selected_data_rows.clear();
        workspace.clear_query_selection();
        workspace.edit_enabled = false;
    }
}

fn ensure_all_connections_closed() -> Result<()> {
    SESSION.with(|session| {
        let session = session.borrow();
        if session.connections.active().is_some() || !session.connections.parked().is_empty() {
            return Err(Error::Invalid("Close open workspaces before changing saved profiles.".into()));
        }
        Ok(())
    })
}

fn profile_is_closed(profile: &driver::Profile) -> bool {
    SESSION.with(|session| {
        let session = session.borrow();
        let connections = &session.connections;
        !connections
            .active()
            .into_iter()
            .chain(connections.parked())
            .any(|workspace| matches!(&workspace.source, Source::Server(open) if open.id == profile.id))
    })
}

async fn choose_parked(ctx: &Context, title: &str) -> Result<Option<usize>> {
    let items = SESSION.with(|session| {
        session
            .borrow()
            .connections
            .parked()
            .iter()
            .map(|workspace| PickItem { label: view::label(workspace.source.name()), detail: Some(view::label(&workspace.source.detail())), picked: false })
            .collect::<Vec<_>>()
    });
    if items.is_empty() {
        return Ok(None);
    }
    ctx.quick_pick(items, PickOptions { title: Some(title.into()), ..Default::default() }).await
}

async fn resume_connection(ctx: &Context, index: usize) -> Result<()> {
    workspace(|workspace| workspace.verify_no_changes()).transpose()?;
    let source = SESSION.with(|session| session.borrow().connections.parked().get(index).map(|workspace| workspace.source.clone()));
    let Some(source) = source else { return Ok(()) };
    // Confirm the original profile and endpoint still work before changing the active connection.
    driver::run(ctx, &source, Request::new("objects")).await?;
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        session.connections.activate_parked(index)?;
        assign_activation(&mut session);
        Ok::<(), Error>(())
    })?;
    sql_catalog_cache::schedule(ctx, false);
    Ok(())
}

async fn close_connection(ctx: &Context, location: Location) -> Result<()> {
    let data = SESSION.with(|session| {
        let session = session.borrow();
        match location {
            Location::Active => session.connections.active(),
            Location::Parked(index) => session.connections.parked().get(index),
        }
        .map(|workspace| {
            workspace.verify_no_changes().map(|()| {
                let recoverable = workspace.draft_recovery.as_ref().is_some_and(|recovery| {
                    workspace.draft_recovery_issue.is_none()
                        && workspace.queries.draft_snapshot().is_ok_and(|drafts| drafts == recovery.snapshot)
                        && query_recovery::read(ctx, &workspace.source).is_ok_and(|current| current.as_ref() == Some(recovery))
                });
                (workspace.source.name().to_owned(), workspace.has_unsaved_drafts(), recoverable, !workspace.insert_drafts.is_empty())
            })
        })
        .transpose()
    })?;
    let Some((name, has_draft, recoverable, has_insert_draft)) = data else { return Ok(()) };
    if has_draft && (!recoverable || has_insert_draft) {
        let title =
            if recoverable { format!("Close {name} and discard its unsaved row drafts?") } else { format!("Close {name} and discard its unsaved drafts?") };
        if !confirmed(ctx, title, "Close connection").await? {
            return Ok(());
        }
    }
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        match location {
            Location::Active => {
                session.connections.close_active()?;
            }
            Location::Parked(index) => {
                session.connections.close_parked(index)?;
            }
        }
        Ok(())
    })
}

async fn search_objects(ctx: &Context, query: &str) -> Result<()> {
    let draft: String = query.chars().take(256).collect();
    workspace(|workspace| workspace.object_search.clone_from(&draft));
    object_catalog::navigate(ctx, object_catalog::Navigation::Search(draft)).await
}

async fn select_object(ctx: &Context, object: Object) -> Result<()> {
    if workspace(|workspace| -> Result<()> {
        workspace.verify_no_changes()?;
        workspace.choose_object(object);
        Ok(())
    })
    .transpose()?
    .is_some()
    {
        sql_catalog_cache::schedule(ctx, false);
        show(ctx, Pane::Data).await?;
    }
    Ok(())
}

async fn manage_object_favorites(ctx: &Context) -> Result<()> {
    let Some((source, selected, generation)) = workspace(|workspace| {
        workspace.verify_no_changes()?;
        Ok::<_, Error>((workspace.source.clone(), workspace.object().cloned(), workspace.generation))
    })
    .transpose()?
    else {
        return Ok(());
    };
    let favorites = object_favorites::read(ctx, &source)?;
    let mut actions = Vec::new();
    if !favorites.is_empty() {
        actions.push(("open", "Open a favorite…"));
    }
    if let Some(object) = &selected {
        if favorites.contains(object) {
            actions.push(("remove-current", "Remove current object from favorites"));
        } else {
            actions.push(("add", "Add current object to favorites"));
        }
    }
    if !favorites.is_empty() {
        actions.push(("remove", "Remove a favorite…"));
    }
    if actions.is_empty() {
        status("Select an object to add your first favorite.");
        return Ok(());
    }
    match (pick_action(ctx, "Object favorites", &actions).await?, selected.as_ref()) {
        (Some("add"), Some(object)) => {
            object_favorites::add(ctx, &source, object)?;
            status(format!("Added to favorites · {}", view::label(&object.label())));
        }
        (Some("remove-current"), Some(object)) => {
            object_favorites::remove(ctx, &source, object)?;
            status(format!("Removed from favorites · {}", view::label(&object.label())));
        }
        (Some("open"), _) => {
            if let Some(object) = pick_object_favorite(ctx, &favorites, "Open a favorite").await? {
                open_object_favorite(ctx, &source, generation, object).await?;
            }
        }
        (Some("remove"), _) => {
            if let Some(object) = pick_object_favorite(ctx, &favorites, "Remove a favorite").await? {
                object_favorites::remove(ctx, &source, &object)?;
                status(format!("Removed from favorites · {}", view::label(&object.label())));
            }
        }
        _ => {}
    }
    Ok(())
}

async fn pick_object_favorite(ctx: &Context, favorites: &[Object], title: &str) -> Result<Option<Object>> {
    let items = favorites.iter().map(|object| PickItem {
        label: view::label(&object.label()),
        detail: Some(if object.schema.is_empty() { object.kind.clone() } else { format!("{} · Schema {}", object.kind, view::label(&object.schema)) }),
        picked: false,
    });
    let options = PickOptions { title: Some(title.into()), ..Default::default() };
    Ok(ctx.quick_pick(items, options).await?.and_then(|index| favorites.get(index)).cloned())
}

async fn open_object_favorite(ctx: &Context, source: &Source, generation: u64, object: Object) -> Result<()> {
    if !object_favorites::read(ctx, source)?.contains(&object) {
        return Err(Error::NotFound("This favorite was removed. Open Favorites again.".into()));
    }
    let response = driver::run(ctx, source, Request::new("open-object").object(&object)).await?;
    let grid = response.grid.ok_or_else(|| Error::Invalid("The database returned no data preview for this favorite.".into()))?;
    if workspace(|workspace| workspace.generation) == Some(generation) {
        swap_grid(|workspace| {
            workspace.choose_object(object);
            workspace.pane = Pane::Data;
            workspace.known_columns.clone_from(&grid.columns);
            workspace.grid = Some(grid);
            workspace.definition.clear();
            workspace.migration = None;
        });
        sql_catalog_cache::schedule(ctx, false);
    }
    Ok(())
}

async fn connection_action(ctx: &Context) -> Result<Option<&'static str>> {
    let saved = profiles::organized(ctx)?;
    let mut actions = vec![("open-file", "Open SQLite…"), ("add-profile", "Add server…")];
    if !saved.is_empty() {
        actions.push(("saved-profiles", "Open a saved connection…"));
        if saved.iter().any(|entry| profile_is_closed(&entry.profile)) {
            actions.push(("edit-profile", "Edit saved connection…"));
        }
    }
    if workspace(|workspace| matches!(workspace.source, Source::File { .. })).unwrap_or(false) {
        actions.push(("backup-sqlite", "Back up SQLite database…"));
        actions.push(("backup-sqlite-verified", "Create verified SQLite backup…"));
        actions.push(("sqlite-integrity", "Check SQLite integrity…"));
    }
    actions.push(("refresh", "Refresh connection"));
    actions.push(("disconnect", "Close this connection…"));
    if SESSION.with(|session| !session.borrow().connections.parked().is_empty()) {
        actions.push(("close-parked-connection", "Close another connection…"));
    }
    if workspace(|workspace| !workspace.insert_drafts.is_empty()).unwrap_or(false) {
        actions.push(("discard-saved-insert-draft", "Discard a row draft…"));
    }
    actions.push(("connection-diagnostics", "Connection diagnostics…"));
    if workspace(|workspace| matches!(workspace.source, Source::Server(_))) == Some(true) {
        actions.push(("session-activity", "Session activity…"));
    }
    if workspace(|_| ()).is_some() {
        actions.push(("storage-usage", "Storage usage…"));
    }
    if !saved.is_empty() {
        actions.extend([("organize-profiles", "Organize saved connections…"), ("manage-profile-groups", "Manage connection groups…")]);
    }
    if saved.iter().any(|entry| entry.organization.group.is_some()) {
        actions.push(("browse-profile-groups", "Browse groups…"));
    }
    let title = workspace(|workspace| format!("Connection · {}", workspace.source.detail())).unwrap_or_else(|| "Connection".into());
    pick_action(ctx, &title, &actions).await
}

async fn manage_connections_action(ctx: &Context) -> Result<Option<&'static str>> {
    let saved = profiles::saved(ctx)?;
    let has_profiles = !saved.is_empty();
    let has_parked = SESSION.with(|session| !session.borrow().connections.parked().is_empty());
    let mut actions = Vec::new();
    if has_profiles {
        actions.push(("test-saved-connection", "Test saved connection…"));
    }
    if saved.iter().any(profile_is_closed) {
        actions.push(("edit-profile", "Edit saved connection…"));
    }
    if has_parked {
        actions.push(("close-parked-connection", "Close another connection…"));
    } else {
        if has_profiles {
            actions.extend([("duplicate-profile", "Duplicate saved connection…"), ("forget-profile", "Forget saved connection…")]);
        }
        if query_files::workspace_available(ctx) {
            actions.push(("transfer-connection-settings", "Transfer connection settings…"));
            actions.push(("sqlite-integrity-file", "Check SQLite file integrity…"));
        }
    }
    if has_profiles {
        actions.extend([("organize-profiles", "Organize saved connections…"), ("manage-profile-groups", "Manage connection groups…")]);
    }
    if actions.is_empty() {
        return Ok(None);
    }
    pick_action(ctx, "Manage connections", &actions).await
}

async fn transfer_connection_settings(ctx: &Context) -> Result<()> {
    ensure_all_connections_closed()?;
    if !query_files::workspace_available(ctx) {
        return Err(Error::Invalid("Open a trusted workspace folder to transfer connection settings.".into()));
    }
    let host_id = ctx.workspace_host_id();
    let check_host = || {
        if query_files::workspace_available(ctx) && ctx.workspace_host_id() == host_id {
            Ok(())
        } else {
            Err(Error::Invalid("The workspace host changed. Open connection settings transfer again.".into()))
        }
    };
    let mut actions = vec![("import", "Import connection settings…")];
    if !profiles::saved(ctx)?.is_empty() {
        actions.push(("export", "Export connection settings…"));
    }
    let Some(action) = pick_action(ctx, "Transfer connection settings", &actions).await? else { return Ok(()) };
    check_host()?;
    if action == "import" {
        let options = query_files::ReadOptions {
            suffix: CONNECTION_TEMPLATE_SUFFIX,
            kind: "connection settings file",
            title: "Choose a connection settings file",
            placeholder: "Search connection settings files",
            max_bytes: connection_template::MAX_BYTES,
            limit_error: || Error::Invalid("Choose a connection settings file that is 32 KiB or smaller.".into()),
        };
        let Some((file, bytes)) = query_files::read_selected(ctx, None, options).await? else { return Ok(()) };
        let template = connection_template::Template::decode(&bytes)?;
        let check_scope = || {
            check_host()?;
            file.check_current(ctx)
        };
        if let Some(profile) = profiles::import_template(ctx, &template, check_scope).await? {
            status(format!("Imported connection settings · {}", profile.name));
        }
    } else {
        let Some(profile) = profiles::pick(ctx, "Choose a saved connection to export").await? else { return Ok(()) };
        check_host()?;
        profiles::ensure_current(ctx, &profile)?;
        let template = connection_template::Template::from_profile(&profile)?;
        let destination = query_files::choose_destination(
            ctx,
            None,
            CONNECTION_TEMPLATE_SUFFIX,
            "New workspace-relative connection settings path",
            format!("connection{CONNECTION_TEMPLATE_SUFFIX}"),
        )
        .await?;
        let Some(destination) = destination else { return Ok(()) };
        check_host()?;
        destination.check_current(ctx)?;
        profiles::ensure_current(ctx, &profile)?;
        driver::export_connection_template(ctx, &destination.root, &destination.path, &template).await?;
        status(format!("Exported connection settings to {}.", destination.path));
    }
    Ok(())
}

async fn connection_diagnostics(ctx: &Context, source: Source) -> Result<()> {
    let response = driver::run(ctx, &source, Request::new("connection-diagnostics")).await?;
    let grid = response.grid.ok_or_else(|| Error::Other("The driver did not return a connection diagnostics report.".into()))?;
    let report = DiagnosticReport { source_name: source.name().into(), title: "Connection diagnostics", summary: None, grid, kind: ReportKind::Diagnostic };
    SESSION.with(|session| session.borrow_mut().diagnostics = Some(report));
    Ok(())
}

async fn test_profile_group(ctx: &Context, entries: &[profiles::OrganizedProfile]) -> Result<()> {
    use group_diagnostics::Outcome;

    workspace(|workspace| workspace.verify_no_changes()).transpose()?;
    let Some(group) = choose_profile_group(ctx, entries, "Choose a group to test").await? else { return Ok(()) };
    let members: Vec<_> = entries.iter().filter(|entry| entry.organization.group.as_deref() == Some(group)).map(|entry| entry.profile.clone()).collect();
    let total = members.len();
    let report = DiagnosticReport {
        source_name: group.into(),
        title: "Connection group tests",
        summary: Some(format!("0 of {total} checked")),
        grid: group_diagnostics::grid(&members),
        kind: ReportKind::GroupDiagnostics,
    };
    SESSION.with(|session| session.borrow_mut().diagnostics = Some(report));
    let control = start_cancellable(ctx, "Cancel group test");
    let (mut passed, mut failed, mut unavailable) = (0, 0, 0);
    let mut notice = "";
    for (index, profile) in members.into_iter().enumerate() {
        SESSION.with(|session| {
            if let Some(report) = &mut session.borrow_mut().diagnostics {
                report.summary = Some(format!("{index} of {total} checked"));
                group_diagnostics::set_outcome(&mut report.grid, index, Outcome::Testing, None);
            }
        });
        ctx.invalidate(VIEW);
        let result = control
            .clone()
            .run(async {
                if !profiles::organized(ctx)?.iter().any(|entry| entry.profile == profile && entry.organization.group.as_deref() == Some(group)) {
                    return Err(Error::NotFound("The connection changed or is no longer in this group.".into()));
                }
                driver::run(ctx, &Source::Server(profile), Request::new("connection-diagnostics")).await
            })
            .await;
        let diagnostic = result.as_ref().ok().and_then(|response| response.grid.as_ref());
        let outcome = match &result {
            Err(Error::Cancelled) => {
                notice = " · Cancelled";
                Outcome::Cancelled
            }
            Err(Error::Denied(_)) => {
                notice = " · Stopped after permission was denied";
                unavailable += 1;
                Outcome::Unavailable
            }
            Err(Error::NotFound(_) | Error::Invalid(_)) => {
                unavailable += 1;
                Outcome::Unavailable
            }
            Ok(_) if diagnostic.is_some_and(group_diagnostics::passed) => {
                passed += 1;
                Outcome::Passed
            }
            _ => {
                failed += 1;
                Outcome::Failed
            }
        };
        SESSION.with(|session| {
            if let Some(report) = &mut session.borrow_mut().diagnostics {
                group_diagnostics::set_outcome(&mut report.grid, index, outcome, diagnostic);
                if !notice.is_empty() {
                    for remaining in index + 1..total {
                        group_diagnostics::set_outcome(&mut report.grid, remaining, Outcome::NotTested, None);
                    }
                }
            }
        });
        if !notice.is_empty() {
            break;
        }
    }
    let not_tested = total - passed - failed - unavailable;
    SESSION.with(|session| {
        if let Some(report) = &mut session.borrow_mut().diagnostics {
            report.summary = Some(format!("{passed} passed · {failed} failed · {unavailable} unavailable · {not_tested} not tested{notice}"));
        }
    });
    Ok(())
}

async fn connection_snapshot(ctx: &Context, operation: &'static str) -> Result<()> {
    let Some(source) = workspace(|workspace| -> Result<Option<Source>> {
        if operation == "session-activity" && !matches!(workspace.source, Source::Server(_)) {
            return Ok(None);
        }
        workspace.verify_no_changes()?;
        Ok(Some(workspace.source.clone()))
    })
    .transpose()?
    .flatten() else {
        return Ok(());
    };
    let (kind, title, columns, failure) = if operation == "session-activity" {
        (
            ReportKind::SessionActivity,
            "Session activity",
            &["Session ID", "State", "State age (s)", "Wait / stage"][..],
            "The driver did not return a complete session activity report.",
        )
    } else {
        (
            ReportKind::StorageUsage(source.engine()),
            "Storage usage",
            &["Schema", "Table", "Data (bytes)", "Indexes (bytes)", "Total (bytes)"][..],
            "The driver did not return a complete storage usage report.",
        )
    };
    let read = driver::run(ctx, &source, Request::new(operation));
    let response = if matches!(kind, ReportKind::StorageUsage(_)) {
        match start_cancellable(ctx, "Cancel scan").run(read).await {
            Err(Error::Cancelled) => {
                status("Storage scan cancelled.");
                return Ok(());
            }
            result => result?,
        }
    } else {
        read.await?
    };
    let grid = response
        .grid
        .filter(|grid| {
            grid.columns.iter().map(String::as_str).eq(columns.iter().copied())
                && grid.hidden_columns == 0
                && grid.rows.len() <= CONNECTION_REPORT_LIMIT
                && (!grid.more_rows || grid.rows.len() == CONNECTION_REPORT_LIMIT)
                && grid.rows.iter().all(|row| row.len() == columns.len())
                && (!matches!(kind, ReportKind::StorageUsage(_)) || grid.rows.iter().all(|row| valid_storage_row(row)))
        })
        .ok_or_else(|| Error::Other(failure.into()))?;
    let report = DiagnosticReport { source_name: source.name().into(), title, summary: None, grid, kind };
    SESSION.with(|session| session.borrow_mut().diagnostics = Some(report));
    Ok(())
}

fn valid_storage_row(row: &[Cell]) -> bool {
    let [schema, table, data, indexes, total] = row else { return false };
    if schema.kind != CellKind::Text || table.kind != CellKind::Text || table.text.is_empty() {
        return false;
    }
    let bytes = |cell: &Cell| match cell.kind {
        CellKind::Text => cell.text.parse::<u64>().ok().map(Some),
        CellKind::Null => Some(None),
        _ => None,
    };
    match (bytes(data), bytes(indexes), bytes(total)) {
        (Some(Some(data)), Some(Some(indexes)), Some(Some(total))) => data.checked_add(indexes) == Some(total),
        (Some(None), Some(_), Some(None)) | (Some(_), Some(None), Some(None)) => true,
        _ => false,
    }
}

async fn check_sqlite_integrity(ctx: &Context, from_file_picker: bool) -> Result<()> {
    let (source, generation) = if from_file_picker {
        let disconnected = SESSION.with(|session| {
            let session = session.borrow();
            session.connections.active().is_none() && session.connections.parked().is_empty()
        });
        if !disconnected || !query_files::workspace_available(ctx) {
            return Ok(());
        }
        let Some(source) = choose_file(ctx).await? else { return Ok(()) };
        (source, None)
    } else {
        let Some((source, generation)) =
            workspace(|workspace| matches!(workspace.source, Source::File { .. }).then(|| (workspace.source.clone(), workspace.generation))).flatten()
        else {
            return Ok(());
        };
        (source, Some(generation))
    };
    let choices = [
        ("Quick check", "Checks SQLite file structure", "sqlite-quick-check", &["Issue"][..]),
        ("Full integrity check", "Also verifies indexes and UNIQUE constraints", "sqlite-full-check", &["Issue"][..]),
        ("Foreign key check", "Reports broken references between tables", "sqlite-foreign-key-check", &["Table", "Row ID", "Parent table", "Constraint"][..]),
    ];
    let items = choices.iter().map(|(label, detail, _, _)| PickItem { label: (*label).into(), detail: Some((*detail).into()), picked: false });
    let options = PickOptions { title: Some("SQLite integrity checks".into()), ..Default::default() };
    let Some((label, _, operation, columns)) = ctx.quick_pick(items, options).await?.and_then(|index| choices.get(index).copied()) else { return Ok(()) };
    let response = match start_cancellable(ctx, "Cancel check").run(driver::run(ctx, &source, Request::new(operation))).await {
        Err(Error::Cancelled) => {
            status("SQLite integrity check cancelled.");
            return Ok(());
        }
        result => result?,
    };
    let grid = response
        .grid
        .filter(|grid| {
            grid.columns.iter().map(String::as_str).eq(columns.iter().copied())
                && grid.hidden_columns == 0
                && grid.rows.len() <= SQLITE_INTEGRITY_ISSUE_LIMIT
                && (!grid.more_rows || grid.rows.len() == SQLITE_INTEGRITY_ISSUE_LIMIT)
                && grid.rows.iter().all(|row| row.len() == columns.len())
        })
        .ok_or_else(|| Error::Other("The driver did not return a complete SQLite integrity report.".into()))?;
    let summary = match (grid.rows.len(), grid.more_rows) {
        (0, _) => format!("{label} · No issues found"),
        (1, false) => format!("{label} · 1 issue found"),
        (n, false) => format!("{label} · {n} issues found"),
        (n, true) => format!("{label} · Showing the first {n} issues"),
    };
    let report =
        DiagnosticReport { source_name: source.name().into(), title: "SQLite integrity report", summary: Some(summary), grid, kind: ReportKind::Integrity };
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        if session.connections.active().map(|workspace| workspace.generation) == generation {
            session.diagnostics = Some(report);
        }
    });
    Ok(())
}

async fn data_action(ctx: &Context) -> Result<Option<&'static str>> {
    let Some(actions) = workspace(|workspace| {
        let mut actions = vec![("csv", "Copy displayed page as CSV"), ("export-csv", "Export entire object to CSV…")];
        if !workspace.browse.filters.is_empty() {
            actions.push(("export-matching-csv", "Export all matching rows to CSV…"));
        } else if !workspace.browse.sorts.is_empty() {
            actions.push(("export-matching-csv", "Export in current sort order to CSV…"));
        }
        if workspace.source.allows_writes() && workspace.object().is_some_and(|object| object.kind == "table") {
            if workspace.edit_enabled && workspace.changes.is_empty() {
                actions.push(("preview-import-csv", "Review CSV import…"));
            } else if !workspace.edit_enabled {
                actions.push(("enable-edits", "Enable row edits…"));
            }
        }
        if workspace.object().is_some() && table_view_source(ctx, &workspace.source).is_some() {
            actions.push(("table-views", "Saved table views…"));
        }
        actions.push(("export-jsonl", "Export entire object to JSON Lines…"));
        if !workspace.browse.filters.is_empty() {
            actions.push(("export-matching-jsonl", "Export all matching rows to JSON Lines…"));
        } else if !workspace.browse.sorts.is_empty() {
            actions.push(("export-matching-jsonl", "Export in current sort order to JSON Lines…"));
        }
        if workspace.edit_enabled
            && workspace.changes.is_empty()
            && workspace.source.allows_writes()
            && workspace.object().is_some_and(|object| object.kind == "table")
        {
            actions.push(("preview-import-jsonl", "Review JSON Lines import…"));
        }
        if workspace.columns_for_visible_export().is_some() {
            actions.push(("export-visible-csv", "Export visible columns to CSV…"));
            actions.push(("export-visible-jsonl", "Export visible columns to JSON Lines…"));
        }
        if workspace.can_edit_multiple_rows() {
            actions.push(("delete-multiple-rows", "Delete multiple rows…"));
            actions.push(("update-multiple-rows", "Update multiple rows…"));
        }
        if workspace.pane == Pane::Data
            && !workspace.selected_data_rows.is_empty()
            && workspace
                .grid
                .as_ref()
                .is_some_and(|grid| !grid.columns.is_empty() && workspace.data_column_indices(grid).is_none_or(|columns| !columns.is_empty()))
        {
            actions.push(("copy-selected-data-rows", "Copy selected rows as CSV"));
            if query_files::available(ctx, &workspace.source) {
                actions.push(("save-selected-data-rows", "Save selected rows as CSV…"));
            }
        }
        if workspace.pane == Pane::Data
            && let Some(grid) = &workspace.grid
        {
            let projection = workspace.data_column_indices(grid);
            let shown = workspace.filtered_data_rows(grid, projection.as_deref()).as_ref().map_or(grid.rows.len(), Vec::len);
            let single_row_available = shown > 0 && workspace.selected_data_rows.len() <= 1;
            if grid.columns.len() > 1 || projection.is_some() && !grid.columns.is_empty() {
                actions.push(("choose-columns", "Choose columns…"));
            }
            if projection.is_some() {
                actions.push(("reset-columns", "Show all columns"));
            }
            if let Some(object) = workspace.object() {
                if object.kind == "table" && single_row_available {
                    actions.push(("inspect-row", "Inspect row…"));
                }
                actions.push(("count-rows", "Count rows"));
                let has_draft = workspace.insert_drafts.contains_key(object);
                if object.kind == "table" && workspace.edit_enabled && workspace.source.allows_writes() && !workspace.apply_unconfirmed {
                    if single_row_available {
                        actions.push(("edit-row", "Edit row…"));
                    }
                    actions.push(("insert-row", if has_draft { "Resume row draft…" } else { "Add row…" }));
                    if single_row_available {
                        if !grid.columns.is_empty() && projection.as_ref().is_none_or(|columns| !columns.is_empty()) && !has_draft {
                            actions.push(("duplicate-row", "Duplicate row…"));
                        }
                        actions.push(("delete-row", "Delete row…"));
                    }
                }
                if has_draft {
                    actions.push(("discard-insert-draft", "Discard row draft"));
                }
            }
        }
        actions
    }) else {
        return Ok(None);
    };
    pick_action(ctx, "Data actions", &actions).await
}

async fn schema_action(ctx: &Context) -> Result<Option<&'static str>> {
    let Some((generation, object, actions)) = workspace(|workspace| {
        let object = workspace.object();
        let mut actions = Vec::new();
        if let Some(object) = object {
            actions.extend([("columns", "Columns"), ("definition", "Definition")]);
            if workspace.verify_no_changes().is_ok() {
                for (key, label, pane) in
                    [("indexes", "Indexes", Pane::Indexes), ("constraints", "Constraints", Pane::Constraints), ("triggers", "Triggers", Pane::Triggers)]
                {
                    if object_metadata_available(pane, workspace.source.engine(), object) {
                        actions.push((key, label));
                    }
                }
            }
            actions.push(("relationships", "Relationships"));
        }
        actions.push(("compare-actions", "Compare…"));
        (workspace.generation, object.cloned(), actions)
    }) else {
        return Ok(None);
    };
    let action = pick_action(ctx, "Schema", &actions).await?;
    Ok(action.filter(|_| workspace(|workspace| workspace.generation == generation && workspace.object() == object.as_ref()) == Some(true)))
}

async fn comparison_action(ctx: &Context) -> Result<Option<&'static str>> {
    let mut actions = vec![("compare-schema", "Compare database schemas…")];
    if workspace(|workspace| workspace.object().is_some()).unwrap_or(false) {
        actions.push(("compare", "Compare columns…"));
    }
    actions.push(("preview-migration", "Preview schema migration…"));
    pick_action(ctx, "Compare", &actions).await
}

async fn query_action(ctx: &Context) -> Result<Option<&'static str>> {
    let Some((generation, tab_id, actions)) = workspace(|workspace| {
        (workspace.pane == Pane::Query).then_some(())?;
        let mut actions = Vec::new();
        let history_available = query_history::available(ctx, &workspace.source);
        let tab = workspace.queries.active();
        if !workspace.history.is_empty() || history_available && query_history::read(ctx, &workspace.source).is_ok_and(|history| !history.statements.is_empty())
        {
            actions.push(("history", "Recent queries…"));
        }
        actions.push(("close-query-tab", "Close query tab…"));
        if history_available {
            actions.push(("configure-query-history", "Configure query history…"));
        }
        if query_recovery::available(ctx, &workspace.source) {
            actions.push(("configure-query-recovery", "Configure draft recovery…"));
        }
        actions.push(("configure-query-timeout", "Set preview time limit…"));
        if !tab.editor_collapsed && can_save_sql_draft(&tab.draft) {
            actions.push(("format-query-draft", "Format SQL draft"));
        }
        if !tab.editor_collapsed && tab.can_restore_format() {
            actions.push(("restore-query-format", "Restore SQL before formatting"));
        }
        actions.push(("configure-query-row-limit", "Set preview row limit…"));
        if !tab.editor_collapsed {
            if query_tabs::editor_compatible(&tab.draft) {
                actions.push(("explain", "Explain plan"));
            }
            if saved_query_source(ctx, &workspace.source).is_some() {
                actions.push(("saved-queries", "Saved queries…"));
            }
            if sql_files_available(ctx, workspace) && workspace.verify_no_changes().is_ok() {
                actions.push(("sql-file-actions", "SQL files…"));
            }
            actions.push(("query-tab-actions", "Tab actions…"));
        }
        Some((workspace.generation, tab.id, actions))
    })
    .flatten() else {
        return Ok(None);
    };
    let action = pick_action(ctx, "Query actions", &actions).await?;
    Ok(action.filter(|_| current_query_tab_is(generation, tab_id)))
}

async fn query_result_action(ctx: &Context) -> Result<Option<&'static str>> {
    choose_query_result_action(ctx, "Results", |workspace, tab, result| {
        let mut actions = Vec::new();
        let grid = &result.grid;
        let files = query_files::available(ctx, &workspace.source);
        if !grid.columns.is_empty() {
            if result.mode == QueryMode::Run && !grid.rows.is_empty() {
                actions.push(("filter-query-preview", "Filter columns…"));
                if grid.rows.len() > 1 {
                    actions.push(("sort-query-preview", "Sort preview…"));
                }
            }
            if grid.columns.len() > 1 {
                actions.push(("choose-query-columns", "Choose columns…"));
            }
            if tab.result_columns().is_some() {
                actions.push(("reset-query-columns", "Show all columns"));
            }
            actions.push(("csv", "Copy output as CSV"));
            if files {
                actions.push(("export-query-preview-csv", "Save displayed output as CSV…"));
            }
        }
        if result.mode == QueryMode::Run && files {
            actions.extend([("export-query-csv", "Export query results to CSV…"), ("export-query-jsonl", "Export query results to JSON Lines…")]);
        }
        let label = if result.mode == QueryMode::Run { "Copy executed SQL" } else { "Copy explained SQL" };
        actions.push(("copy-executed-query", label));
        actions
    })
    .await
}

async fn query_selection_action(ctx: &Context) -> Result<Option<&'static str>> {
    choose_query_result_action(ctx, "Selected rows", |workspace, _, result| {
        if workspace.selected_query_rows.is_empty() || result.grid.columns.is_empty() {
            return Vec::new();
        }
        let mut actions = Vec::new();
        if workspace.selected_query_row().is_some() {
            actions.push(("inspect-query-row", "Inspect cell"));
        }
        actions.push(("copy-selected-query-rows", "Copy selected rows"));
        if query_files::available(ctx, &workspace.source) {
            actions.push(("save-selected-query-rows", "Save selected rows…"));
        }
        actions
    })
    .await
}

async fn choose_query_result_action(
    ctx: &Context,
    title: &str,
    available: impl FnOnce(&Workspace, &query_tabs::QueryTab, &query_tabs::QueryResult) -> Vec<(&'static str, &'static str)>,
) -> Result<Option<&'static str>> {
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let Some((generation, id, rows, actions)) = workspace(|workspace| {
        (workspace.pane == Pane::Query).then_some(())?;
        let tab = workspace.queries.active();
        let actions = available(workspace, tab, tab.result.as_ref()?);
        (!actions.is_empty()).then(|| (workspace.generation, tab.id, workspace.selected_query_rows.clone(), actions))
    })
    .flatten() else {
        return Ok(None);
    };
    let action = pick_action(ctx, title, &actions).await?;
    Ok(action.filter(|_| {
        SESSION.with(|session| session.borrow().grid_epoch == epoch)
            && current_query_tab_is(generation, id)
            && workspace(|workspace| workspace.selected_query_rows == rows) == Some(true)
    }))
}

fn format_query_draft(restore: bool) -> Result<()> {
    let message = workspace(|workspace| -> Result<_> {
        if workspace.pane != Pane::Query {
            return Ok(None);
        }
        let tab = workspace.queries.active_mut();
        if tab.editor_collapsed {
            return Ok(None);
        }
        if restore {
            return Ok(tab.restore_format().then_some("Restored SQL before formatting."));
        }
        if !can_save_sql_draft(&tab.draft) {
            return Ok(None);
        }
        let formatted = sql_format::format(&tab.draft, workspace.source.engine()).map_err(|error| Error::Invalid(error.into()))?;
        let Some(formatted) = formatted else { return Ok(Some("SQL draft is already formatted.")) };
        tab.apply_format(formatted);
        Ok(Some("SQL draft formatted."))
    })
    .transpose()?
    .flatten();
    if let Some(message) = message {
        status(message);
    }
    Ok(())
}

async fn query_tab_action(ctx: &Context) -> Result<Option<&'static str>> {
    let Some((generation, id, actions)) = workspace(|workspace| {
        if workspace.pane != Pane::Query {
            return None;
        }
        let mut actions = vec![("rename-query-tab", "Rename query tab…")];
        if workspace.queries.check_can_open().is_ok() && query_tabs::editor_compatible(&workspace.queries.active().draft) {
            actions.push(("duplicate-query-tab", "Duplicate query tab"));
        }
        actions.push(("close-query-tab", "Close query tab…"));
        if workspace.queries.can_move_left() {
            actions.push(("move-query-tab-left", "Move tab left"));
        }
        if workspace.queries.can_move_right() {
            actions.push(("move-query-tab-right", "Move tab right"));
        }
        if workspace.queries.can_reopen_closed() {
            actions.push(("reopen-query-tab", "Reopen last closed tab"));
        }
        Some((workspace.generation, workspace.queries.active().id, actions))
    })
    .flatten() else {
        return Ok(None);
    };
    let action = pick_action(ctx, "SQL tab actions", &actions).await?;
    Ok(action.filter(|_| current_query_tab_is(generation, id)))
}

fn current_query_tab_is(generation: u64, id: u64) -> bool {
    workspace(|workspace| workspace.generation == generation && workspace.pane == Pane::Query && workspace.queries.active().id == id) == Some(true)
}

fn sql_files_available(ctx: &Context, workspace: &Workspace) -> bool {
    workspace.pane == Pane::Query && query_files::available(ctx, &workspace.source)
}

fn can_save_sql_draft(draft: &str) -> bool {
    !draft.trim().is_empty() && query_tabs::editor_compatible(draft)
}

async fn sql_file_action(ctx: &Context) -> Result<Option<&'static str>> {
    let Some(can_save) = workspace(|workspace| {
        (sql_files_available(ctx, workspace) && workspace.verify_no_changes().is_ok()).then(|| can_save_sql_draft(&workspace.queries.active().draft))
    })
    .flatten() else {
        return Ok(None);
    };
    let mut actions = vec![("open-sql-draft-file", "Open SQL file in a new tab…")];
    if can_save {
        actions.push(("save-sql-draft-file", "Save draft as new SQL file…"));
    }
    pick_action(ctx, "SQL files", &actions).await
}

fn query_object_available(workspace: &Workspace) -> bool {
    workspace.pane == Pane::Data && workspace.object().is_some_and(select_draft::supports)
}

async fn open_select_draft(ctx: &Context) -> Result<()> {
    let Some((generation, source, object, visible, browse)) = workspace(|workspace| -> Result<_> {
        let Some(object) = workspace.object().filter(|_| query_object_available(workspace)) else { return Ok(None) };
        workspace.verify_no_changes()?;
        workspace.queries.check_can_open()?;
        Ok(Some((workspace.generation, workspace.source.clone(), object.clone(), workspace.columns_for_visible_export(), workspace.browse.clone())))
    })
    .transpose()?
    .flatten() else {
        return Ok(());
    };
    let action = if visible.is_some() || !browse.is_empty() {
        let mut actions = vec![("all", "SELECT all columns")];
        if visible.is_some() {
            actions.push(("visible", "SELECT visible columns"));
        }
        if !browse.is_empty() {
            actions.push(("preview-all", "SELECT all columns with preview filters and sort"));
            if visible.is_some() {
                actions.push(("preview-visible", "SELECT visible columns with preview filters and sort"));
            }
        }
        let Some(action) = pick_action(ctx, "Start a SELECT draft", &actions).await? else { return Ok(()) };
        action
    } else {
        "all"
    };
    let projection = visible.as_deref().filter(|_| matches!(action, "visible" | "preview-visible"));
    let draft = if matches!(action, "preview-all" | "preview-visible") {
        let request = Request::new("build-select-draft").object(&object).select_columns(projection).browse(&browse);
        driver::run(ctx, &source, request)
            .await?
            .select_draft
            .filter(|sql| {
                query_tabs::editor_compatible(sql) && sql.strip_prefix("SELECT").is_some_and(|rest| rest.starts_with(char::is_whitespace)) && sql.ends_with(';')
            })
            .ok_or_else(|| Error::Other("The driver did not return a complete SELECT draft.".into()))?
    } else {
        select_draft::build(source.engine(), &object, projection)?
    };
    let title: String = format!("SELECT {}", view::label(&object.label())).chars().take(query_library::MAX_NAME_CHARS).collect();
    let title = title.trim_end().to_owned();
    let opened = workspace(|workspace| -> Result<bool> {
        if workspace.generation != generation
            || !query_object_available(workspace)
            || workspace.object() != Some(&object)
            || workspace.browse != browse
            || workspace.columns_for_visible_export() != visible
        {
            return Ok(false);
        }
        workspace.verify_no_changes()?;
        workspace.queries.new_tab(Some(title), draft)?;
        Ok(true)
    });
    if opened.transpose()? == Some(true) {
        show(ctx, Pane::Query).await?;
    }
    Ok(())
}

async fn open_sql_draft_file(ctx: &Context) -> Result<()> {
    let Some((source, generation)) = workspace(|workspace| -> Result<Option<(Source, u64)>> {
        if !sql_files_available(ctx, workspace) {
            return Ok(None);
        }
        workspace.verify_no_changes()?;
        workspace.queries.check_can_open()?;
        Ok(Some((workspace.source.clone(), workspace.generation)))
    })
    .transpose()?
    .flatten() else {
        return Ok(());
    };
    let Some(file) = query_files::open_draft(ctx, &source).await? else { return Ok(()) };
    file.check_current(ctx)?;
    let opened = workspace(|workspace| -> Result<bool> {
        if workspace.generation != generation || !sql_files_available(ctx, workspace) {
            return Ok(false);
        }
        workspace.verify_no_changes()?;
        workspace.queries.new_tab(Some(file.suggested_name), file.sql)?;
        Ok(true)
    });
    if opened.transpose()? == Some(true) {
        swap_grid(|_| {});
    }
    Ok(())
}

async fn save_sql_draft_file(ctx: &Context) -> Result<()> {
    let Some((source, generation, tab_id, title, draft)) = workspace(|workspace| -> Result<_> {
        if !sql_files_available(ctx, workspace) {
            return Ok(None);
        }
        workspace.verify_no_changes()?;
        let tab = workspace.queries.active();
        Ok(can_save_sql_draft(&tab.draft).then(|| (workspace.source.clone(), workspace.generation, tab.id, tab.title.clone(), tab.draft.clone())))
    })
    .transpose()?
    .flatten() else {
        return Ok(());
    };
    let Some(destination) = query_files::export_destination(ctx, &source, &format!("{title}-copy")).await? else { return Ok(()) };
    let current = workspace(|workspace| {
        let tab = workspace.queries.active();
        workspace.generation == generation
            && sql_files_available(ctx, workspace)
            && workspace.verify_no_changes().is_ok()
            && tab.id == tab_id
            && tab.draft == draft
    });
    if current != Some(true) {
        return Err(Error::Invalid("The SQL draft or workspace changed. Open SQL files again to save the current draft.".into()));
    }
    destination.check_current(ctx)?;
    driver::export_sql_file(ctx, &destination.root, &destination.path, &draft).await?;
    status(format!("Saved SQL draft to {}.", destination.path));
    Ok(())
}

async fn pick_action(ctx: &Context, title: &str, actions: &[(&'static str, &'static str)]) -> Result<Option<&'static str>> {
    let options = PickOptions { title: Some(title.into()), ..Default::default() };
    let choice = ctx.quick_pick(actions.iter().map(|(_, label)| *label), options).await?;
    Ok(choice.and_then(|index| actions.get(index)).map(|(action, _)| *action))
}

async fn choose_query_columns(ctx: &Context) -> Result<()> {
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let Some((generation, id, items)) = workspace(|workspace| {
        if workspace.pane != Pane::Query {
            return None;
        }
        let tab = workspace.queries.active();
        let columns = &tab.result.as_ref()?.grid.columns;
        if columns.len() < 2 {
            return None;
        }
        let items: Vec<_> = columns
            .iter()
            .enumerate()
            .map(|(index, name)| PickItem {
                label: view::label(name),
                detail: Some(format!("Column {}", index + 1)),
                picked: tab.result_columns().is_none_or(|columns| columns.contains(&index)),
            })
            .collect();
        Some((workspace.generation, tab.id, items))
    })
    .flatten() else {
        return Ok(());
    };
    let options = PickOptions { title: Some("Choose query preview columns".into()), placeholder: Some("Select at least one column".into()), many: true };
    let chosen = ctx.quick_pick_many(items, options).await?;
    if SESSION.with(|session| session.borrow().grid_epoch == epoch)
        && current_query_tab_is(generation, id)
        && workspace(|workspace| workspace.queries.active_mut().set_result_columns(chosen)) == Some(true)
    {
        swap_grid(|_| {});
    }
    Ok(())
}

async fn sort_query_preview(ctx: &Context) -> Result<()> {
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let Some((generation, tab_id, columns, mut sorts)) = workspace(|workspace| {
        if workspace.pane != Pane::Query {
            return None;
        }
        let tab = workspace.queries.active();
        let result = tab.result.as_ref().filter(|result| result.mode == QueryMode::Run && result.grid.rows.len() > 1 && !result.grid.columns.is_empty())?;
        let columns: Vec<_> = result
            .grid
            .columns
            .iter()
            .enumerate()
            .filter(|(index, _)| tab.result_columns().is_none_or(|columns| columns.contains(index)))
            .map(|(index, name)| (index, name.clone()))
            .collect();
        Some((workspace.generation, tab.id, columns, tab.result_sort.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    #[derive(Clone, Copy)]
    enum Action {
        Reset,
        Replace(PreviewSort),
        Add,
        Manage,
    }
    let mut choices = vec![(Action::Reset, PickItem::from("Original result order"))];
    choices.extend(preview_sort_choices(&columns).map(|(sort, mut item)| {
        if sorts.len() > 1 {
            item.detail = Some(format!("Column {} · Use as the only sort key", sort.column + 1));
        }
        (Action::Replace(sort), item)
    }));
    if !sorts.is_empty() {
        if sorts.len() < query_tabs::MAX_PREVIEW_SORT_KEYS && sorts.len() < columns.len() {
            choices.push((Action::Add, PickItem::from("Add sort key…")));
        }
        choices.push((Action::Manage, PickItem::from("Manage sort keys…")));
    }
    let current = || SESSION.with(|session| session.borrow().grid_epoch == epoch) && current_query_tab_is(generation, tab_id);
    let Some(action) = pick_preview_sort(ctx, "Sort preview rows", &choices).await?.filter(|_| current()) else { return Ok(()) };
    match action {
        Action::Reset => sorts.clear(),
        Action::Replace(sort) => sorts = vec![sort],
        Action::Add => {
            let choices = preview_sort_choices(&columns).filter(|(sort, _)| sorts.iter().all(|key| key.column != sort.column)).collect::<Vec<_>>();
            let Some(sort) = pick_preview_sort(ctx, "Add preview sort key", &choices).await? else { return Ok(()) };
            sorts.push(sort);
        }
        Action::Manage => manage_preview_sort_keys(ctx, &columns, &mut sorts).await?,
    }
    if current() {
        workspace(|workspace| workspace.queries.active_mut().result_sort = sorts);
    }
    Ok(())
}

async fn filter_query_preview(ctx: &Context) -> Result<()> {
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let Some((generation, tab_id, columns, filters)) = workspace(|workspace| {
        if workspace.pane != Pane::Query {
            return None;
        }
        let tab = workspace.queries.active();
        let result = tab.result.as_ref().filter(|result| result.mode == QueryMode::Run && !result.grid.rows.is_empty())?;
        let columns = result
            .grid
            .columns
            .iter()
            .enumerate()
            .filter(|(index, _)| tab.result_columns().is_none_or(|visible| visible.contains(index)))
            .map(|(index, name)| (index, name.clone()))
            .collect::<Vec<_>>();
        (!columns.is_empty()).then(|| (workspace.generation, tab.id, columns, tab.result_filters.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    if let Some(chosen) = query_preview_filters::choose(ctx, &columns, &filters).await?
        && chosen != filters
        && SESSION.with(|session| session.borrow().grid_epoch == epoch)
        && current_query_tab_is(generation, tab_id)
    {
        swap_grid(|workspace| workspace.queries.active_mut().result_filters = chosen);
    }
    Ok(())
}

fn preview_sort_choices(columns: &[(usize, String)]) -> impl Iterator<Item = (PreviewSort, PickItem)> {
    columns.iter().flat_map(|(column, name)| {
        [false, true].into_iter().map(move |descending| {
            let sort = PreviewSort { column: *column, descending };
            let direction = if descending { "Descending" } else { "Ascending" };
            let item =
                PickItem { label: format!("{} · {direction}", view::label(name)), detail: Some(format!("Column {}", column + 1)), ..Default::default() };
            (sort, item)
        })
    })
}

async fn pick_preview_sort<T: Copy>(ctx: &Context, title: &str, choices: &[(T, PickItem)]) -> Result<Option<T>> {
    let options = PickOptions { title: Some(title.into()), ..Default::default() };
    let choice = ctx.quick_pick(choices.iter().map(|(_, item)| item.clone()), options).await?;
    Ok(choice.and_then(|index| choices.get(index)).map(|(value, _)| *value))
}

async fn manage_preview_sort_keys(ctx: &Context, columns: &[(usize, String)], sorts: &mut Vec<PreviewSort>) -> Result<()> {
    let keys = sorts
        .iter()
        .enumerate()
        .filter_map(|(index, sort)| {
            let (_, name) = columns.iter().find(|(column, _)| *column == sort.column)?;
            let direction = if sort.descending { "Descending" } else { "Ascending" };
            let item = PickItem {
                label: format!("{} · {direction}", view::label(name)),
                detail: Some(format!("Key {} · Column {}", index + 1, sort.column + 1)),
                ..Default::default()
            };
            Some((index, item))
        })
        .collect::<Vec<_>>();
    let Some(index) = pick_preview_sort(ctx, "Manage preview sort keys", &keys).await? else { return Ok(()) };
    let mut actions = vec![("change", "Change column or direction…")];
    if index > 0 {
        actions.push(("earlier", "Move earlier"));
    }
    if index + 1 < sorts.len() {
        actions.push(("later", "Move later"));
    }
    actions.push(("remove", "Remove sort key"));
    match pick_action(ctx, "Edit preview sort key", &actions).await? {
        Some("change") => {
            let choices = preview_sort_choices(columns)
                .filter(|(sort, _)| sorts.iter().enumerate().all(|(other, key)| other == index || key.column != sort.column))
                .collect::<Vec<_>>();
            if let Some(replacement) = pick_preview_sort(ctx, "Change preview sort key", &choices).await? {
                sorts[index] = replacement;
            }
        }
        Some("earlier") => sorts.swap(index, index - 1),
        Some("later") => sorts.swap(index, index + 1),
        Some("remove") => {
            sorts.remove(index);
        }
        _ => {}
    }
    Ok(())
}

async fn show(ctx: &Context, pane: Pane) -> Result<()> {
    show_pane(ctx, pane, false).await
}

/// `same_rows` re-reads what is already shown: the old rows stay on screen until the new ones arrive, and the table keeps its key.
async fn show_pane(ctx: &Context, pane: Pane, same_rows: bool) -> Result<()> {
    if matches!(pane, Pane::Indexes | Pane::Constraints | Pane::Triggers) {
        return show_object_metadata(ctx, pane).await;
    }
    if !same_rows {
        swap_grid(|workspace| {
            workspace.pane = pane;
            workspace.grid = None;
            workspace.definition.clear();
            workspace.migration = None;
        });
    }
    if pane == Pane::Query {
        sql_catalog_cache::schedule(ctx, false);
        return Ok(());
    }
    let Some((source, object, page, browse)) =
        workspace(|workspace| workspace.object().map(|object| (workspace.source.clone(), object.clone(), workspace.page, workspace.browse.clone()))).flatten()
    else {
        return Ok(());
    };
    let request = match pane {
        Pane::Data => Request::new("data").page(page).browse(&browse),
        Pane::Columns => Request::new("columns"),
        Pane::Definition => Request::new("definition"),
        Pane::Indexes
        | Pane::Constraints
        | Pane::Triggers
        | Pane::Inspector
        | Pane::Query
        | Pane::Compare
        | Pane::SchemaDiff
        | Pane::Migration
        | Pane::MigrationSql
        | Pane::Relationships
        | Pane::Import
        | Pane::Review => {
            return Ok(());
        }
    };
    let response = driver::run(ctx, &source, request.object(&object)).await?;
    swap_grid_with(!same_rows, |workspace| {
        if let Some(grid) = &response.grid {
            match pane {
                Pane::Data => workspace.known_columns.clone_from(&grid.columns),
                Pane::Columns => {
                    workspace.known_columns =
                        grid.rows.iter().filter_map(|row| row.first().filter(|cell| cell.kind == CellKind::Text).map(|cell| cell.text.clone())).collect();
                }
                _ => {}
            }
        }
        workspace.grid = response.grid;
        workspace.definition = response.definition;
    });
    Ok(())
}

fn indexes_available(object: &Object) -> bool {
    matches!(object.kind.as_str(), "table" | "materialized view")
}

fn triggers_available(engine: driver::Engine, object: &Object) -> bool {
    object.kind == "table"
        || (object.kind == "view" && engine != driver::Engine::Mysql)
        || (object.kind == "foreign table" && engine == driver::Engine::Postgres)
}

fn object_metadata_available(pane: Pane, engine: driver::Engine, object: &Object) -> bool {
    match pane {
        Pane::Indexes => indexes_available(object),
        Pane::Triggers => triggers_available(engine, object),
        Pane::Constraints => constraints_available(engine, object),
        _ => false,
    }
}

fn constraints_available(engine: driver::Engine, object: &Object) -> bool {
    object.kind == "table" || (engine == driver::Engine::Postgres && object.kind == "foreign table")
}

async fn show_object_metadata(ctx: &Context, pane: Pane) -> Result<()> {
    let (operation, noun, columns, limit): (_, _, &[_], _) = match pane {
        Pane::Indexes => ("indexes", "index", &["Index", "Type", "Method", "Position", "Key part", "Details"], INDEX_PREVIEW_LIMIT),
        Pane::Triggers => ("triggers", "trigger", &["Trigger", "Timing", "Events", "Status"], TRIGGER_PREVIEW_LIMIT),
        Pane::Constraints => ("constraints", "constraint", &["Constraint", "Type", "Definition"], CONSTRAINT_PREVIEW_LIMIT),
        _ => return Ok(()),
    };
    let Some((source, object, generation)) = workspace(|workspace| -> Result<Option<(Source, Object, u64)>> {
        workspace.verify_no_changes()?;
        Ok(workspace
            .object()
            .filter(|object| object_metadata_available(pane, workspace.source.engine(), object))
            .map(|object| (workspace.source.clone(), object.clone(), workspace.generation)))
    })
    .transpose()?
    .flatten() else {
        return Ok(());
    };
    let grid = driver::run(ctx, &source, Request::new(operation).object(&object))
        .await?
        .grid
        .filter(|grid| {
            grid.columns.iter().map(String::as_str).eq(columns.iter().copied())
                && grid.hidden_columns == 0
                && grid.rows.len() <= limit
                && (!grid.more_rows || grid.rows.len() == limit)
                && grid.rows.iter().all(|row| row.len() == columns.len())
        })
        .ok_or_else(|| Error::Other(format!("The driver did not return a complete {noun} preview.")))?;
    if workspace(|workspace| workspace.generation == generation && workspace.object() == Some(&object)) == Some(true) {
        swap_grid(|workspace| {
            workspace.pane = pane;
            workspace.grid = Some(grid);
            workspace.definition.clear();
            workspace.migration = None;
        });
    }
    Ok(())
}

fn selected_index_name(workspace: &Workspace) -> Option<&str> {
    selected_schema_item_name(workspace, Pane::Indexes)
}

fn selected_trigger_name(workspace: &Workspace) -> Option<&str> {
    selected_schema_item_name(workspace, Pane::Triggers)
}

fn selected_constraint_name(workspace: &Workspace) -> Option<&str> {
    selected_schema_item_name(workspace, Pane::Constraints)
}

fn selected_schema_item_name(workspace: &Workspace, pane: Pane) -> Option<&str> {
    let engine = workspace.source.engine();
    if workspace.pane != pane || (pane == Pane::Indexes && engine == driver::Engine::Mysql) || !workspace.changes.is_empty() {
        return None;
    }
    workspace.object().filter(|object| object_metadata_available(pane, engine, object))?;
    let row = workspace.grid.as_ref()?.rows.get(workspace.row?)?;
    let cell = row.first()?;
    if pane == Pane::Constraints {
        let detail = row.get(2)?;
        if !matches!(detail.kind, CellKind::Text | CellKind::Truncated) || detail.text.trim().is_empty() || detail.text.contains('\0') {
            return None;
        }
    }
    let has_name = cell.kind == CellKind::Text || (pane == Pane::Constraints && cell.kind == CellKind::Truncated);
    (has_name && !cell.text.contains('\0')).then_some(cell.text.as_str())
}

fn inspect_constraint() {
    workspace(|workspace| {
        let Some(name) = selected_constraint_name(workspace).map(str::to_owned) else { return };
        let Some(detail) = workspace.grid.as_ref().and_then(|grid| workspace.row.and_then(|index| grid.rows.get(index))).and_then(|row| row.get(2)) else {
            return;
        };
        workspace.object_definition = Some(ObjectDefinition { name, sql: detail.text.clone(), complete: detail.kind == CellKind::Text });
    });
}

async fn inspect_object_definition(ctx: &Context, pane: Pane) -> Result<()> {
    let Some((source, object, name, generation)) = workspace(|workspace| {
        Some((workspace.source.clone(), workspace.object()?.clone(), selected_schema_item_name(workspace, pane)?.to_owned(), workspace.generation))
    })
    .flatten() else {
        return Ok(());
    };
    let (request, noun) = match pane {
        Pane::Indexes => (Request::new("index-definition").index_name(&name), "index"),
        Pane::Triggers => (Request::new("trigger-definition").trigger_name(&name), "trigger"),
        _ => return Ok(()),
    };
    let response = driver::run(ctx, &source, request.object(&object)).await?;
    let sql = response.definition;
    if sql.len() > SCHEMA_DEFINITION_BYTES || sql.contains('\0') || (pane == Pane::Triggers && sql.trim().is_empty()) {
        return Err(Error::Invalid(format!("The database returned an invalid {noun} definition.")));
    }
    workspace(|workspace| {
        if workspace.generation == generation && selected_schema_item_name(workspace, pane) == Some(name.as_str()) && workspace.object() == Some(&object) {
            workspace.object_definition = Some(ObjectDefinition { name, sql, complete: true });
        }
    });
    Ok(())
}

async fn copy_object_definition(ctx: &Context, pane: Pane) -> Result<()> {
    let sql = workspace(|workspace| {
        let definition = workspace.object_definition.as_ref()?;
        (selected_schema_item_name(workspace, pane) == Some(definition.name.as_str()) && definition.complete && !definition.sql.is_empty())
            .then(|| definition.sql.clone())
    })
    .flatten();
    if let Some(sql) = sql {
        ctx.write_clipboard(&sql).await?;
        status(match pane {
            Pane::Triggers => "Copied trigger definition.",
            Pane::Constraints => "Copied constraint definition.",
            _ => "Copied index definition.",
        });
    }
    Ok(())
}

async fn refresh(ctx: &Context) -> Result<()> {
    workspace(|workspace| workspace.verify_no_changes()).transpose()?;
    let Some((source, selected, pane, has_catalog)) =
        workspace(|workspace| (workspace.source.clone(), workspace.object().cloned(), workspace.pane, workspace.object_catalog.is_some()))
    else {
        return Ok(());
    };
    let response = driver::run(ctx, &source, Request::new("objects")).await?;
    if has_catalog {
        object_catalog::navigate(ctx, object_catalog::Navigation::Refresh).await?;
    }
    let object_changed = workspace(|workspace| {
        workspace.objects = response.objects;
        workspace.more_objects = response.more_objects;
        workspace.known_columns.clear();
        workspace.completion_catalog.invalidate();
        workspace.row_count = None;
        workspace.selected = selected
            .as_ref()
            .filter(|selected| workspace.more_objects || workspace.objects.contains(selected))
            .cloned()
            .or_else(|| workspace.objects.first().cloned());
        let changed = workspace.selected != selected;
        if changed {
            workspace.page = 0;
            workspace.browse = BrowseOptions::default();
            workspace.clear_data_find();
        }
        changed
    })
    .unwrap_or(false);
    sql_catalog_cache::schedule(ctx, false);
    let target = if matches!(pane, Pane::Inspector | Pane::Compare | Pane::SchemaDiff | Pane::Migration | Pane::MigrationSql | Pane::Relationships)
        || (matches!(pane, Pane::Indexes | Pane::Triggers | Pane::Constraints) && object_changed)
    {
        Pane::Data
    } else {
        pane
    };
    show_pane(ctx, target, !object_changed && target == pane && matches!(pane, Pane::Data | Pane::Columns | Pane::Definition | Pane::Query)).await
}

async fn turn_page(ctx: &Context, next: bool) -> Result<()> {
    let Some((page, browse)) = workspace(|workspace| {
        if workspace.pane != Pane::Data {
            return None;
        }
        let page = if next {
            workspace.grid.as_ref().filter(|grid| grid.more_rows)?;
            workspace.page.checked_add(1).filter(|&page| page <= MAX_DATA_PAGE_INDEX)?
        } else {
            workspace.page.checked_sub(1)?
        };
        Some((page, workspace.browse.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    load_data_page(ctx, page, browse).await
}

async fn jump_to_data_page(ctx: &Context) -> Result<()> {
    let Some((current, browse)) =
        workspace(|workspace| (workspace.pane == Pane::Data && workspace.grid.is_some()).then(|| (workspace.page, workspace.browse.clone()))).flatten()
    else {
        return Ok(());
    };
    let last = MAX_DATA_PAGE_INDEX + 1;
    let options = InputOptions { prompt: Some(format!("Go to page (1–{last})")), value: Some((current + 1).to_string()), ..Default::default() };
    let Some(input) = ctx.input(options).await? else { return Ok(()) };
    let input = input.trim();
    let page = input
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| input.parse::<usize>().ok())
        .flatten()
        .and_then(|page| page.checked_sub(1))
        .filter(|&page| page <= MAX_DATA_PAGE_INDEX)
        .ok_or_else(|| Error::Invalid(format!("Enter a page number from 1 to {last}.")))?;
    if current == page {
        return Ok(());
    }
    match start_query(ctx).run(load_data_page(ctx, page, browse)).await {
        Err(Error::Cancelled) => {
            status("Page change cancelled.");
            Ok(())
        }
        result => result,
    }
}

fn start_query(ctx: &Context) -> query_control::QueryControl {
    start_cancellable(ctx, "Cancel query")
}

fn start_cancellable(ctx: &Context, cancel_label: &'static str) -> query_control::QueryControl {
    let control = query_control::QueryControl::default();
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        session.active_query = Some((control.clone(), cancel_label));
        session.cancelling = false;
    });
    ctx.invalidate(VIEW);
    control
}

async fn count_rows(ctx: &Context) -> Result<()> {
    let Some((source, object, generation, filters)) = workspace(|workspace| {
        if workspace.pane != Pane::Data || workspace.grid.is_none() {
            return None;
        }
        Some((workspace.source.clone(), workspace.object()?.clone(), workspace.generation, workspace.browse.filters.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    let request = Request::new("count-rows").object(&object).filters(&filters);
    let count = match start_query(ctx).run(driver::run(ctx, &source, request)).await {
        Err(Error::Cancelled) => {
            status("Row count cancelled.");
            return Ok(());
        }
        result => result?.row_count.ok_or_else(|| Error::Other("The driver did not return a row count.".into()))?,
    };
    workspace(|workspace| {
        if workspace.generation == generation && workspace.pane == Pane::Data && workspace.object() == Some(&object) && workspace.browse.filters == filters {
            workspace.row_count = Some(count);
        }
    });
    Ok(())
}

async fn run_sql(ctx: &Context, sql: &str, mode: QueryMode) -> Result<()> {
    run_query(ctx, QueryInput::Statement(sql), mode, QueryDestination::ActiveTab).await
}

enum QueryInput<'a> {
    Statement(&'a str),
    EditorCursor { text: &'a str, cursor: usize },
    DraftSelection { draft: &'a str, statement: &'a str },
    DraftCursor { draft: &'a str, cursor: usize },
}

fn submitted_sql<'a>(event: &Value, draft: &'a str, at_cursor: bool) -> Result<QueryInput<'a>> {
    if at_cursor {
        let cursor = event
            .pointer("/submit-at-cursor/cursor")
            .and_then(Value::as_u64)
            .and_then(|offset| usize::try_from(offset).ok())
            .filter(|&offset| draft.is_char_boundary(offset))
            .ok_or_else(|| Error::Invalid("The SQL cursor is no longer valid.".into()))?;
        return Ok(QueryInput::DraftCursor { draft, cursor });
    }
    let Some(selection) = event.pointer("/submit/selection").filter(|value| !value.is_null()) else { return Ok(QueryInput::Statement(draft)) };
    let offset = |key| selection.get(key).and_then(Value::as_u64).and_then(|offset| usize::try_from(offset).ok());
    let statement = offset("start")
        .zip(offset("end"))
        .and_then(|(start, end)| draft.get(start..end))
        .filter(|sql| !sql.trim().is_empty())
        .ok_or_else(|| Error::Invalid("Select valid SQL text to run.".into()))?;
    if statement.len() == draft.len() { Ok(QueryInput::Statement(draft)) } else { Ok(QueryInput::DraftSelection { draft, statement }) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueryDestination {
    ActiveTab,
    NewTab,
}

async fn run_query(ctx: &Context, input: QueryInput<'_>, mode: QueryMode, destination: QueryDestination) -> Result<()> {
    let (sql, cursor, draft_to_set, origin) = match input {
        QueryInput::Statement(sql) => (sql, None, Some(sql), QueryOrigin::Statement),
        QueryInput::EditorCursor { text, cursor } => (text, Some(cursor), None, QueryOrigin::Statement),
        QueryInput::DraftSelection { draft, statement } => (statement, None, Some(draft), QueryOrigin::Selection(draft.to_owned())),
        QueryInput::DraftCursor { draft, cursor } => (draft, Some(cursor), Some(draft), QueryOrigin::Cursor(draft.to_owned())),
    };
    let Some((source, timeout, row_limit)) = workspace(|workspace| -> Result<_> {
        if destination == QueryDestination::NewTab {
            workspace.queries.check_can_open()?;
        }
        let row_limit = if mode == QueryMode::Run { workspace.query_row_limit } else { None };
        Ok((workspace.source.clone(), workspace.query_timeout_seconds, row_limit))
    })
    .transpose()?
    else {
        return Ok(());
    };
    let history_consent = if mode == QueryMode::Run && query_history::available(ctx, &source) {
        query_history::read(ctx, &source).ok().and_then(|history| history.consent())
    } else {
        None
    };
    if destination == QueryDestination::ActiveTab {
        swap_grid(|workspace| {
            workspace.pane = Pane::Query;
            if let Some(draft) = draft_to_set {
                workspace.queries.active_mut().set_draft(draft.to_owned());
            }
        });
    }
    let response = start_query(ctx)
        .run(async {
            let request = || Request::new(mode.operation()).sql(sql).query_timeout(timeout).query_row_limit(row_limit);
            let mut response = driver::run(ctx, &source, request().sql_cursor(cursor, None)).await?;
            let span = response.sql_span;
            let statement = match cursor {
                None => sql,
                Some(cursor) => span
                    .filter(|span| span.start <= cursor && cursor <= span.end)
                    .and_then(|span| sql.get(span.start..span.end))
                    .filter(|sql| !sql.trim().is_empty())
                    .ok_or_else(|| Error::Other("The driver did not identify the SQL statement at the cursor.".into()))?,
            };
            let parameter_names = std::mem::take(&mut response.required_parameters);
            if !parameter_names.is_empty() {
                let values = query_parameters::prompt(ctx, &parameter_names).await?.ok_or(Error::Cancelled)?;
                response = driver::run(ctx, &source, request().sql_cursor(cursor, span.filter(|_| cursor.is_some())).parameters(Some(&values))).await?;
                if cursor.is_some() && response.sql_span != span {
                    return Err(Error::Other("The SQL statement at the cursor changed during parameter binding.".into()));
                }
                if !response.required_parameters.is_empty() {
                    return Err(Error::Other("Database parameter requirements changed. Run the statement again.".into()));
                }
            }
            let grid = response.grid.ok_or_else(|| Error::Other("The database driver did not return query results.".into()))?;
            Ok(query_tabs::QueryResult { mode, statement: statement.to_owned(), origin, parameter_names, elapsed_ms: response.query_elapsed_ms, grid })
        })
        .await;
    SESSION.with(|session| session.borrow_mut().active_query = None);
    let result = match response {
        Err(Error::Cancelled) => {
            status("Query cancelled.");
            return Ok(());
        }
        other => other?,
    };
    let statement = result.statement.clone();
    if destination == QueryDestination::NewTab {
        let draft = if query_tabs::editor_compatible(&statement) { statement.clone() } else { String::new() };
        workspace(|workspace| workspace.queries.new_tab(None, draft)).transpose()?;
    }
    swap_grid(|workspace| {
        workspace.pane = Pane::Query;
        let tab = workspace.queries.active_mut();
        if destination == QueryDestination::ActiveTab && draft_to_set.is_none() && query_tabs::editor_compatible(&statement) {
            tab.set_draft(statement.clone());
        }
        tab.result = Some(result);
        tab.result_sort.clear();
        tab.result_filters.clear();
        tab.reset_result_columns();
        if mode == QueryMode::Run {
            workspace.history.retain(|entry| entry != &statement);
            workspace.history.insert(0, statement.clone());
            workspace.history.truncate(20);
        }
    });
    if let Some(consent) = history_consent
        && query_library::validate_sql(&statement).is_ok()
        && query_history::update(ctx, &source, |history| {
            if history.consent() == Some(consent) {
                history.record(&statement);
            }
            Ok(())
        })
        .is_err()
    {
        ctx.notice("Query complete. Codeyard could not update the saved history for this connection.");
    }
    Ok(())
}

async fn run_editor_command(ctx: &Context, destination: QueryDestination) -> Result<()> {
    if workspace(|_| ()).is_none() {
        ctx.notice("Open a connection in Database Manager first.");
        return Ok(());
    }
    if workspace(|workspace| workspace.pending_import.is_some()).unwrap_or(false) {
        ctx.notice("Apply or close the import review first.");
        return Ok(());
    }
    let Some(_acting) = activity::Acting::start(ctx) else {
        ctx.notice("A database operation is already running.");
        return Ok(());
    };
    SESSION.with(|session| session.borrow_mut().diagnostics = None);
    let result = run_editor_sql(ctx, destination).await;
    match &result {
        Ok(()) => {
            let message = SESSION.with(|session| {
                let session = session.borrow();
                session.status.clone().filter(|_| session.status_from_action)
            });
            ctx.notice(message.as_deref().unwrap_or("Query complete. Results are in Database Manager."));
        }
        Err(error) => ctx.notice(error.to_string()),
    }
    finish(result);
    persist_query_drafts(ctx);
    keep_workspace_alive(ctx);
    Ok(())
}

async fn run_editor_sql(ctx: &Context, destination: QueryDestination) -> Result<()> {
    let document = ctx
        .active_document()
        .await?
        .filter(|document| document.language == "sql" || document.uri.ends_with(".sql"))
        .ok_or_else(|| Error::Invalid("Open a SQL document and put the cursor in a statement or select SQL to run.".into()))?;
    let selections = ctx.selections().await?;
    if ctx.active_document().await?.as_ref() != Some(&document) {
        return Err(Error::Invalid("The active SQL document changed. Run the command again.".into()));
    }
    let text = selections
        .iter()
        .filter(|range| range.start != range.end)
        .map(|range| selection(&document.text, *range))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| Error::Invalid("The SQL selection is no longer valid.".into()))?;
    let input = match (text.as_slice(), selections.as_slice()) {
        ([selection], _) => QueryInput::Statement(selection),
        ([], [caret]) => {
            let cursor = sql_position_offset(&document.text, caret.start).ok_or_else(|| Error::Invalid("The SQL cursor is no longer valid.".into()))?;
            QueryInput::EditorCursor { text: &document.text, cursor }
        }
        ([], []) => QueryInput::Statement(&document.text),
        _ => return Err(Error::Invalid("Use one SQL cursor or select one SQL statement at a time.".into())),
    };
    run_query(ctx, input, QueryMode::Run, destination).await
}

async fn format_editor_sql_selection(ctx: &Context) -> Result<()> {
    let document = ctx
        .active_document()
        .await?
        .filter(|document| document.language == "sql")
        .ok_or_else(|| Error::Invalid("Open a SQL document and select the SQL to format.".into()))?;
    let selections = ctx.selections().await?;
    let engine = workspace(|workspace| workspace.source.engine());
    let edits = sql_document_format::format_selections(&document, &selections, engine)?;
    if edits.is_empty() {
        ctx.notice("The selected SQL already uses the format layout.");
        return Ok(());
    }
    if ctx.selections().await? != selections
        || ctx.active_document().await?.as_ref() != Some(&document)
        || workspace(|workspace| workspace.source.engine()) != engine
    {
        return Err(Error::Invalid("The selected SQL or connection changed. Run Format SQL Selection again.".into()));
    }
    ctx.apply_edits(&document.uri, document.version, &edits).await?;
    ctx.notice("Formatted the selected SQL.");
    Ok(())
}

fn selection(text: &str, range: Range) -> Option<&str> {
    text.get(sql_position_offset(text, range.start)?..sql_position_offset(text, range.end)?)
}

fn sql_position_offset(text: &str, position: Position) -> Option<usize> {
    let mut bytes = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        if index == position.line as usize {
            let line = line.strip_suffix('\n').unwrap_or(line);
            let line = line.strip_suffix('\r').unwrap_or(line);
            let mut units = position.character as usize;
            for (index, character) in line.char_indices() {
                if units == 0 {
                    return Some(bytes + index);
                }
                units = units.checked_sub(character.len_utf16())?;
            }
            return (units == 0).then_some(bytes + line.len());
        }
        bytes += line.len();
    }
    (position.character == 0 && bytes == text.len() && position.line as usize == text.bytes().filter(|&byte| byte == b'\n').count()).then_some(bytes)
}

async fn rename_query_tab(ctx: &Context) -> Result<()> {
    let Some((generation, id, title)) = workspace(|workspace| {
        let tab = workspace.queries.active();
        (workspace.pane == Pane::Query).then(|| (workspace.generation, tab.id, tab.title.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    let options = InputOptions { title: Some("Rename SQL tab".into()), prompt: Some("Tab name".into()), value: Some(title), ..Default::default() };
    if let Some(name) = ctx.input(options).await? {
        workspace(|workspace| {
            (workspace.generation == generation && workspace.pane == Pane::Query && workspace.queries.active().id == id)
                .then(|| workspace.queries.rename_active(&name))
        })
        .flatten()
        .transpose()?;
    }
    Ok(())
}

async fn close_query_tab(ctx: &Context) -> Result<()> {
    let Some((generation, id, title, has_text)) = workspace(|workspace| {
        let tab = workspace.queries.active();
        (workspace.pane == Pane::Query).then(|| (workspace.generation, tab.id, tab.title.clone(), !tab.draft.trim().is_empty()))
    })
    .flatten() else {
        return Ok(());
    };
    if (!has_text || confirmed(ctx, format!("Close {title}?"), "Close query tab").await?) && current_query_tab_is(generation, id) {
        workspace(|workspace| workspace.queries.close_active()).transpose()?;
        swap_grid(|workspace| workspace.pane = Pane::Query);
    }
    Ok(())
}

async fn manage_saved_queries(ctx: &Context) -> Result<()> {
    let Some((source, draft)) =
        workspace(|workspace| (workspace.pane == Pane::Query).then(|| (workspace.source.clone(), workspace.queries.active().draft.clone()))).flatten()
    else {
        return Ok(());
    };
    let Some(scope) = saved_query_source(ctx, &source) else { return Ok(()) };
    let check_scope = || match &source {
        Source::Server(profile) => profiles::ensure_current(ctx, profile),
        Source::File { .. } if saved_query_source(ctx, &source).is_some() => Ok(()),
        Source::File { .. } => Err(Error::Invalid("The workspace changed. Reopen the saved query library.".into())),
    };
    check_scope()?;
    let queries = query_library::list(ctx, scope)?;
    let mut actions = vec![("save", "Save this draft as a new query…")];
    if !queries.is_empty() {
        actions.extend([
            ("open", "Open a saved query…"),
            ("replace", "Replace a saved query with this draft…"),
            ("rename", "Rename a saved query…"),
            ("delete", "Delete a saved query…"),
            ("duplicate", "Duplicate a saved query…"),
        ]);
    }
    if query_files::available(ctx, &source) {
        actions.push(("import", "Import a SQL file…"));
        if !queries.is_empty() {
            actions.push(("export", "Export a saved query to SQL…"));
        }
        actions.push(("import-bundle", "Import a saved query bundle…"));
        if !queries.is_empty() {
            actions.push(("export-bundle", "Export a saved query bundle…"));
        }
    }
    let Some(action) = pick_action(ctx, "Saved queries", &actions).await? else { return Ok(()) };
    check_scope()?;
    if action == "import-bundle" {
        let Some(imported) = query_bundle::import(ctx, &source).await? else { return Ok(()) };
        check_scope()?;
        let count = imported.bundle.queries.len();
        let target = view::label(source.name());
        if confirmed(ctx, format!("Import {count} saved queries into {target}?"), "Import saved queries").await? {
            check_scope()?;
            imported.check_current(ctx)?;
            let count = query_library::import_bundle(ctx, scope, &imported.bundle)?;
            status(format!("Imported {count} saved queries."));
        }
        return Ok(());
    }
    if action == "export-bundle" {
        let items = queries.iter().map(|query| PickItem { picked: true, ..saved_query_item(query) });
        let options = PickOptions { title: Some("Choose saved queries to export".into()), ..Default::default() };
        let picked = ctx.quick_pick_many(items, options).await?;
        check_scope()?;
        let selected: Vec<_> = queries.into_iter().enumerate().filter_map(|(index, query)| picked.contains(&index).then_some(query)).collect();
        if selected.is_empty() {
            return Ok(());
        }
        let bundle = query_bundle::Bundle::from_saved(&selected)?;
        let Some(destination) = query_bundle::export_destination(ctx, &source).await? else { return Ok(()) };
        check_scope()?;
        let current = query_library::list(ctx, scope)?;
        if selected.iter().any(|query| !current.contains(query)) {
            return Err(Error::Invalid("A selected query changed or was removed. Reopen the query library.".into()));
        }
        destination.check_current(ctx)?;
        driver::export_query_bundle(ctx, &destination.root, &destination.path, &bundle).await?;
        status(format!("Exported {} saved queries to {}.", selected.len(), destination.path));
        return Ok(());
    }
    if action == "import" {
        let Some(imported) = query_files::import(ctx, &source).await? else { return Ok(()) };
        check_scope()?;
        let options = InputOptions { value: Some(imported.suggested_name.clone()), ..InputOptions::prompt("Name for the imported saved query") };
        let Some(name) = ctx.input(options).await? else { return Ok(()) };
        check_scope()?;
        imported.check_current(ctx)?;
        let query = query_library::create(ctx, scope, &name, &imported.sql)?;
        status(format!("Imported saved query · {}", query.name));
        return Ok(());
    }
    if matches!(action, "save" | "replace") && (draft.trim().is_empty() || !query_tabs::editor_compatible(&draft)) {
        return Err(Error::Invalid(format!("Enter a supported SQL statement of 1–{} characters to save it.", query_tabs::EDITOR_LIMIT)));
    }
    if action == "save" {
        let Some(name) = ctx.input(InputOptions::prompt("Name for the query, stored locally with its SQL")).await? else { return Ok(()) };
        check_scope()?;
        let query = query_library::create(ctx, scope, &name, &draft)?;
        status(format!("Saved query · {}", query.name));
        return Ok(());
    }

    let options = PickOptions { title: Some("Choose a saved query".into()), ..Default::default() };
    let items = queries.iter().map(saved_query_item);
    let Some(index) = ctx.quick_pick(items, options).await? else { return Ok(()) };
    check_scope()?;
    let Some(query) = queries.get(index) else { return Ok(()) };
    match action {
        "open" => {
            if !query_library::list(ctx, scope)?.contains(query) {
                return Err(Error::Invalid("The saved query changed or was removed. Reopen the query library.".into()));
            }
            workspace(|workspace| workspace.queries.new_tab(Some(query.name.clone()), query.sql.clone())).transpose()?;
            swap_grid(|workspace| workspace.pane = Pane::Query);
        }
        "replace" if confirmed(ctx, format!("Replace the saved SQL for {}?", query.name), "Replace saved query").await? => {
            check_scope()?;
            query_library::replace(ctx, scope, query, &draft)?;
            status(format!("Updated saved query · {}", query.name));
        }
        "rename" => {
            let Some(name) = ctx.input(InputOptions::prompt(format!("Rename {}", query.name))).await? else { return Ok(()) };
            check_scope()?;
            let query = query_library::rename(ctx, scope, query, &name)?;
            status(format!("Renamed saved query · {}", query.name));
        }
        "delete" if confirmed(ctx, format!("Delete the saved query {}?", query.name), "Delete saved query").await? => {
            check_scope()?;
            query_library::delete(ctx, scope, query)?;
            status(format!("Deleted saved query · {}", query.name));
        }
        "duplicate" => {
            let Some(name) = ctx.input(InputOptions::prompt("Name for the query copy")).await? else { return Ok(()) };
            check_scope()?;
            let copied = query_library::duplicate(ctx, scope, query, &name)?;
            status(format!("Saved query copy · {}", copied.name));
        }
        "export" => {
            let Some(destination) = query_files::export_destination(ctx, &source, &query.name).await? else { return Ok(()) };
            check_scope()?;
            if !query_library::list(ctx, scope)?.contains(query) {
                return Err(Error::Invalid("The saved query changed or was removed. Reopen the query library.".into()));
            }
            destination.check_current(ctx)?;
            driver::export_sql_file(ctx, &destination.root, &destination.path, &query.sql).await?;
            status(format!("Exported saved query to {}.", destination.path));
        }
        _ => {}
    }
    Ok(())
}

fn saved_query_item(query: &query_library::SavedQuery) -> PickItem {
    PickItem { label: view::label(&query.name), detail: Some(view::label(query.sql.trim_start())), picked: false }
}

fn saved_query_source<'a>(ctx: &Context, source: &'a Source) -> Option<query_library::QuerySource<'a>> {
    match source {
        Source::Server(profile) => Some(query_library::QuerySource::Server(profile.id)),
        Source::File { .. } => saved_file_scope::FileScope::from_source(ctx, source).map(query_library::QuerySource::Sqlite),
    }
}

async fn choose_history(ctx: &Context) -> Result<()> {
    let Some((source, generation, tab_id, mut history)) = workspace(|workspace| {
        (workspace.pane == Pane::Query).then(|| (workspace.source.clone(), workspace.generation, workspace.queries.active().id, workspace.history.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    let session_count = history.len();
    let mut consent = None;
    if query_history::available(ctx, &source) {
        match query_history::read(ctx, &source) {
            Ok(saved) => {
                consent = saved.consent();
                for sql in saved.statements {
                    if !history.contains(&sql) {
                        history.push(sql);
                    }
                }
            }
            Err(_) => ctx.notice("Codeyard could not open the saved query history for this connection."),
        }
    }
    if history.is_empty() {
        return Ok(());
    }
    let items = history.iter().map(|sql| view::label(sql));
    let options = PickOptions { title: Some("Recent queries".into()), ..Default::default() };
    if let Some(index) = ctx.quick_pick(items, options).await?
        && let Some(sql) = history.get(index)
        && current_query_tab_is(generation, tab_id)
    {
        if index >= session_count {
            let saved = query_history::read(ctx, &source)?;
            if saved.consent() != consent || !saved.statements.contains(sql) {
                return Err(Error::Invalid("The saved history changed. Reopen Recent queries.".into()));
            }
        }
        workspace(|workspace| {
            let tab = workspace.queries.active_mut();
            tab.set_draft(sql.clone());
            tab.editor_collapsed = false;
        });
    }
    Ok(())
}

async fn configure_query_history(ctx: &Context) -> Result<()> {
    let Some(source) =
        workspace(|workspace| (workspace.pane == Pane::Query && query_history::available(ctx, &workspace.source)).then(|| workspace.source.clone())).flatten()
    else {
        return Ok(());
    };
    let consent = query_history::read(ctx, &source)?.consent();
    let actions = if consent.is_some() {
        &[("clear", "Clear saved history…"), ("disable", "Turn off and clear saved history…")][..]
    } else {
        &[("enable", "Keep recent queries on this device…")][..]
    };
    let Some(action) = pick_action(ctx, "Query history for this connection", actions).await? else { return Ok(()) };
    let (prompt, confirm, message) = match action {
        "enable" => (
            "Keep future successful queries on this device? SQL text can contain values typed directly into the statement.",
            "Keep query history",
            "Query history is enabled for this connection.",
        ),
        "clear" => ("Clear the recent and saved query history for this connection?", "Clear query history", "Query history cleared."),
        _ => (
            "Turn off persisted query history and clear the recent and saved history for this connection?",
            "Turn off and clear query history",
            "Query history turned off and cleared.",
        ),
    };
    if !confirmed(ctx, prompt.into(), confirm).await? {
        return Ok(());
    }
    query_history::update(ctx, &source, |history| {
        if history.consent() != consent {
            return Err(Error::Invalid("Query history settings changed in another window. Reopen query history settings.".into()));
        }
        match action {
            "enable" => history.set_enabled(true),
            "clear" => history.clear(),
            _ => history.set_enabled(false),
        }
        Ok(())
    })?;
    if action != "enable" {
        workspace(|workspace| workspace.history.clear());
    }
    status(message);
    Ok(())
}

fn persist_query_drafts(ctx: &Context) {
    let pending = workspace(|workspace| {
        let saved = workspace.draft_recovery.as_ref()?;
        if workspace.draft_recovery_issue == Some(DRAFT_RECOVERY_CONFLICT) {
            return None;
        }
        match workspace.queries.draft_snapshot() {
            Ok(snapshot) if snapshot != saved.snapshot => Some((workspace.generation, workspace.source.clone(), saved.clone(), snapshot)),
            Ok(_) => {
                if workspace.draft_recovery_issue.take().is_some() {
                    ctx.invalidate(VIEW);
                }
                None
            }
            Err(_) => {
                if workspace.draft_recovery_issue != Some(DRAFT_RECOVERY_UNSUPPORTED) {
                    workspace.draft_recovery_issue = Some(DRAFT_RECOVERY_UNSUPPORTED);
                    ctx.invalidate(VIEW);
                }
                None
            }
        }
    })
    .flatten();
    let Some((generation, source, saved, snapshot)) = pending else { return };
    let next = query_recovery::Recovery::new(snapshot, Some(&saved));
    let outcome = query_recovery::replace(ctx, &source, Some(&saved), Some(&next));
    workspace(|workspace| {
        if workspace.generation != generation {
            return;
        }
        let issue = match outcome {
            Ok(true) => {
                workspace.draft_recovery = Some(next);
                None
            }
            Ok(false) => Some(DRAFT_RECOVERY_CONFLICT),
            Err(_) => Some(DRAFT_RECOVERY_FAILED),
        };
        if workspace.draft_recovery_issue != issue {
            workspace.draft_recovery_issue = issue;
            ctx.invalidate(VIEW);
        }
    });
}

async fn configure_query_recovery(ctx: &Context) -> Result<()> {
    use query_recovery::Recovery;

    let Some((generation, source, previous)) = workspace(|workspace| {
        (workspace.pane == Pane::Query && query_recovery::available(ctx, &workspace.source))
            .then(|| (workspace.generation, workspace.source.clone(), workspace.draft_recovery.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    let saved = query_recovery::read(ctx, &source)?;
    let (title, actions): (&str, &[&str]) = match &saved {
        None => ("Keep SQL tab names and drafts on this device? SQL text can contain sensitive literals.", &["Cancel", "Keep draft tabs on this device"]),
        Some(_) if saved != previous => (
            "Saved drafts changed in another window. Changing recovery will replace or delete the saved SQL.",
            &["Cancel", "Replace saved drafts with these tabs", "Turn off and clear saved drafts"],
        ),
        Some(_) => (
            "Turn off draft recovery and delete the saved SQL from this device? Open tabs stay available in this session.",
            &["Cancel", "Turn off and clear saved drafts"],
        ),
    };
    let options = PickOptions { title: Some(title.into()), ..Default::default() };
    let Some(choice) = ctx.quick_pick(actions.iter().copied(), options).await?.and_then(|index| actions.get(index)) else { return Ok(()) };
    let replacement = match *choice {
        "Keep draft tabs on this device" | "Replace saved drafts with these tabs" => {
            let Some(snapshot) =
                workspace(|workspace| (workspace.generation == generation && workspace.pane == Pane::Query).then(|| workspace.queries.draft_snapshot()))
                    .flatten()
                    .transpose()?
            else {
                return Ok(());
            };
            Some(Recovery::new(snapshot, saved.as_ref()))
        }
        "Turn off and clear saved drafts" => None,
        _ => return Ok(()),
    };
    if !query_recovery::replace(ctx, &source, saved.as_ref(), replacement.as_ref())? {
        return Err(Error::Invalid(DRAFT_RECOVERY_CONFLICT.into()));
    }
    let enabled = replacement.is_some();
    workspace(|workspace| {
        if workspace.generation == generation {
            workspace.draft_recovery = replacement;
            workspace.draft_recovery_issue = None;
        }
    });
    status(if enabled { "SQL draft recovery is on for this connection." } else { "SQL draft recovery is off and saved drafts were cleared." });
    Ok(())
}

async fn configure_query_timeout(ctx: &Context) -> Result<()> {
    let Some((generation, timeout)) =
        workspace(|workspace| (workspace.pane == Pane::Query).then_some((workspace.generation, workspace.query_timeout_seconds))).flatten()
    else {
        return Ok(());
    };
    let message = format!("Enter a whole number from 1 to {MAX_QUERY_PREVIEW_SECONDS}, or leave blank for the default.");
    let options = InputOptions {
        title: Some("SQL preview time limit".into()),
        prompt: Some(message.clone()),
        placeholder: Some("Default (12 seconds)".into()),
        value: Some(timeout.map_or_else(String::new, |seconds| seconds.to_string())),
        ..Default::default()
    };
    let Some(value) = ctx.input(options).await? else { return Ok(()) };
    let value = value.trim();
    let seconds = if value.is_empty() {
        None
    } else {
        Some(
            value
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| value.parse::<u16>().ok())
                .flatten()
                .filter(|seconds| (1..=MAX_QUERY_PREVIEW_SECONDS).contains(seconds))
                .ok_or(Error::Invalid(message))?,
        )
    };
    let applied = workspace(|workspace| {
        if workspace.generation != generation || workspace.pane != Pane::Query {
            return false;
        }
        workspace.query_timeout_seconds = seconds;
        true
    })
    .unwrap_or(false);
    if applied {
        status(
            seconds.map_or_else(|| "Using the default SQL preview time limit.".into(), |seconds| format!("SQL preview time limit set to {seconds} seconds.")),
        );
    }
    Ok(())
}

async fn configure_query_row_limit(ctx: &Context) -> Result<()> {
    let Some((generation, row_limit)) =
        workspace(|workspace| (workspace.pane == Pane::Query).then_some((workspace.generation, workspace.query_row_limit))).flatten()
    else {
        return Ok(());
    };
    const CHOICES: [(Option<u16>, &str); 4] =
        [(Some(50), "50 rows"), (None, "200 rows (default)"), (Some(500), "500 rows"), (Some(driver::MAX_QUERY_PREVIEW_ROWS), "1,000 rows")];
    let items =
        CHOICES.iter().map(|&(rows, label)| PickItem { label: label.into(), detail: (rows == row_limit).then(|| "Current limit".into()), picked: false });
    let options = PickOptions { title: Some("SQL preview row limit".into()), ..Default::default() };
    let Some(&(rows, label)) = ctx.quick_pick(items, options).await?.and_then(|index| CHOICES.get(index)) else {
        return Ok(());
    };
    let applied = workspace(|workspace| {
        if workspace.generation != generation || workspace.pane != Pane::Query {
            return false;
        }
        workspace.query_row_limit = rows;
        true
    });
    if applied == Some(true) {
        status(format!("SQL preview row limit set to {label}."));
    }
    Ok(())
}

async fn copy_executed_query(ctx: &Context) -> Result<()> {
    let query = workspace(|workspace| {
        if workspace.pane != Pane::Query {
            return None;
        }
        workspace.queries.active().result.as_ref().map(|result| result.statement.clone())
    })
    .flatten();
    if let Some(query) = query {
        ctx.write_clipboard(&query).await?;
        status("Copied the SQL for this result.");
    }
    Ok(())
}

async fn choose_query_inspection_column(ctx: &Context) -> Result<()> {
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let Some((generation, tab, row, columns, items)) = workspace(|workspace| {
        workspace.query_inspection_column?;
        let (row, grid) = workspace.selected_query_row()?;
        let tab = workspace.queries.active();
        let (columns, items) = query_inspector::field_choices(grid, row, tab.result_columns());
        (items.len() > 1).then_some((workspace.generation, tab.id, row, columns, items))
    })
    .flatten() else {
        return Ok(());
    };
    let options = PickOptions { title: Some("Choose a result column".into()), ..Default::default() };
    if let Some(column) = ctx.quick_pick(items, options).await?.and_then(|index| columns.get(index).copied())
        && SESSION.with(|session| session.borrow().grid_epoch == epoch)
    {
        workspace(|workspace| {
            if workspace.generation == generation
                && workspace.queries.active().id == tab
                && workspace.query_inspection_column.is_some()
                && let Some((selected, grid)) = workspace.selected_query_row()
                && selected == row
                && query_inspector::cell(grid, row, column).is_some()
            {
                workspace.query_inspection_column = Some(column);
            }
        });
    }
    Ok(())
}

async fn copy_query_cell(ctx: &Context) -> Result<()> {
    let value = workspace(|workspace| {
        let (row, grid) = workspace.selected_query_row()?;
        let column = workspace.query_inspection_column?;
        if workspace.queries.active().result_columns().is_some_and(|columns| !columns.contains(&column)) {
            return None;
        }
        let (_, cell) = query_inspector::cell(grid, row, column)?;
        let text = query_inspector::copyable_text(cell)?;
        Some((text.to_owned(), cell.kind == CellKind::Text))
    })
    .flatten();
    if let Some((text, complete)) = value {
        ctx.write_clipboard(&text).await?;
        status(if complete { "Cell value copied." } else { "Cell preview copied." });
    }
    Ok(())
}

async fn copy_csv(ctx: &Context, selected_only: bool) -> Result<()> {
    let csv = workspace(|workspace| {
        if selected_only && (workspace.pane != Pane::Query || workspace.selected_query_rows.is_empty()) {
            return Ok(None);
        }
        let Some(grid) = workspace.result() else { return Ok(None) };
        let data_indices = (workspace.pane == Pane::Data).then(|| workspace.data_column_indices(grid)).flatten();
        if data_indices.as_ref().is_some_and(Vec::is_empty) {
            return Err(Error::Invalid("Choose visible columns before copying this page.".into()));
        }
        let (indices, rows) = match workspace.pane {
            Pane::Query => (workspace.queries.active().result_columns(), workspace.query_csv_rows(selected_only)),
            Pane::Data => (data_indices.as_deref(), workspace.filtered_data_rows(grid, data_indices.as_deref())),
            _ => (None, None),
        };
        Ok(Some(csv(grid, indices, rows.as_deref())))
    })
    .transpose()?
    .flatten();
    if let Some(csv) = csv {
        ctx.write_clipboard(&csv).await?;
        status(if selected_only { "Selected rows copied as CSV." } else { "Visible result copied as CSV." });
    }
    Ok(())
}

fn csv(grid: &Grid, indices: Option<&[usize]>, rows: Option<&[usize]>) -> String {
    fn field(value: &str) -> String {
        // A spreadsheet can interpret these prefixes as formulas on paste.
        let value = if value.trim_start().starts_with(['=', '+', '-', '@']) && value.parse::<f64>().is_err() { format!("'{value}") } else { value.to_owned() };
        format!("\"{}\"", value.replace('"', "\"\""))
    }
    let columns = || (0..grid.columns.len()).filter(|index| indices.is_none_or(|indices| indices.contains(index)));
    let mut lines = vec![columns().map(|index| field(&grid.columns[index])).collect::<Vec<_>>().join(",")];
    let count = rows.map_or(grid.rows.len(), <[usize]>::len);
    let ordered = (0..count).filter_map(|index| grid.rows.get(rows.map_or(index, |rows| rows[index])));
    lines.extend(ordered.map(|row| columns().map(|index| field(row.get(index).map_or("", |cell| &cell.text))).collect::<Vec<_>>().join(",")));
    lines.join("\r\n")
}

async fn choose_data_columns(ctx: &Context) -> Result<()> {
    let Some((object, columns, shown)) = workspace(|workspace| {
        let grid = workspace.grid.as_ref().filter(|grid| workspace.pane == Pane::Data && !grid.columns.is_empty())?;
        let object = workspace.object()?;
        let shown = workspace.data_column_indices(grid);
        (grid.columns.len() > 1 || shown.is_some()).then(|| (object.clone(), grid.columns.clone(), shown))
    })
    .flatten() else {
        return Ok(());
    };
    let items = columns.iter().enumerate().map(|(index, name)| PickItem {
        label: view::label(name),
        picked: shown.as_ref().is_none_or(|shown| shown.contains(&index)),
        ..Default::default()
    });
    let options = PickOptions { title: Some("Choose visible columns".into()), placeholder: Some("Select at least one column".into()), many: true };
    let chosen = ctx.quick_pick_many(items, options).await?;
    let visible: Vec<_> = columns.iter().enumerate().filter_map(|(index, name)| chosen.contains(&index).then_some(name.clone())).collect();
    if !visible.is_empty() {
        let changed = workspace(|workspace| {
            if workspace.pane == Pane::Data && workspace.object() == Some(&object) {
                if visible.len() == columns.len() {
                    workspace.visible_data_columns.remove(&object);
                } else {
                    workspace.visible_data_columns.insert(object, visible);
                }
                return workspace.data_find_active() && workspace.grid.as_ref().and_then(|grid| workspace.data_column_indices(grid)) != shown;
            }
            false
        });
        if changed == Some(true) {
            swap_grid(|_| {});
        }
    }
    Ok(())
}

fn reset_data_columns() {
    let changed = workspace(|workspace| {
        if workspace.pane == Pane::Data
            && let Some(object) = &workspace.selected
        {
            return workspace.visible_data_columns.remove(object).is_some() && workspace.data_find_active();
        }
        false
    });
    if changed == Some(true) {
        swap_grid(|_| {});
    }
}

fn row_edit_disable_blocker(workspace: &Workspace) -> Option<&'static str> {
    if workspace.pending_import.is_some() {
        Some("Apply or close the import review before turning off row edits.")
    } else if workspace.apply_unconfirmed {
        Some("Check whether the previous changes committed and resolve the review before turning off row edits.")
    } else if !workspace.changes.is_empty() {
        Some("Apply or discard staged changes before turning off row edits.")
    } else if !workspace.insert_drafts.is_empty() {
        Some("Finish or discard row drafts before turning off row edits.")
    } else {
        None
    }
}

async fn connection_access(ctx: &Context) -> Result<()> {
    enum AccessAction {
        Enable,
        Disable,
    }
    let Some((generation, detail, action)) = workspace(|workspace| {
        let (detail, action) = if !workspace.source.allows_writes() {
            let explanation = match &workspace.source {
                Source::Server(profile) if profile.environment == profiles::Environment::Production => "Production profiles are always read-only.",
                Source::Server(profile) if profile.environment == profiles::Environment::Unclassified => {
                    "Unclassified profiles are read-only. Close this connection and edit its saved profile to classify it."
                }
                _ => "The saved profile is read-only. Close this connection, then choose Edit saved connection from the Connection or Manage connections menu.",
            };
            (explanation, None)
        } else if let Some(blocker) = row_edit_disable_blocker(workspace) {
            (blocker, None)
        } else if workspace.edit_enabled {
            ("Row edits are enabled for this connection.", Some(AccessAction::Disable))
        } else {
            ("This connection is read-only until you enable row edits.", Some(AccessAction::Enable))
        };
        (workspace.generation, detail, action)
    }) else {
        return Ok(());
    };
    let mut items = vec![PickItem { label: if action.is_some() { "Cancel" } else { "Close" }.into(), detail: Some(detail.into()), picked: false }];
    match &action {
        Some(AccessAction::Enable) => {
            items.push(PickItem {
                label: "Enable row edits…".into(), detail: Some("Stage row changes for review before applying them.".into()), picked: false
            })
        }
        Some(AccessAction::Disable) => {
            items.push(PickItem { label: "Turn off row edits".into(), detail: Some("Return this connection to read-only access.".into()), picked: false })
        }
        None => {}
    }
    let options = PickOptions { title: Some("Connection access".into()), ..Default::default() };
    if ctx.quick_pick(items, options).await? != Some(1) || workspace(|workspace| workspace.generation == generation) != Some(true) {
        return Ok(());
    }
    match action {
        Some(AccessAction::Enable) => enable_edits(ctx).await?,
        Some(AccessAction::Disable) => {
            let disabled = workspace(|workspace| {
                if !workspace.edit_enabled || !workspace.source.allows_writes() || row_edit_disable_blocker(workspace).is_some() {
                    return false;
                }
                workspace.edit_enabled = false;
                true
            });
            if disabled == Some(true) {
                status("Row edits are off for this connection.");
            }
        }
        None => {}
    }
    Ok(())
}

async fn enable_edits(ctx: &Context) -> Result<()> {
    let Some((generation, name, allows_writes)) =
        workspace(|workspace| (workspace.generation, workspace.source.name().to_owned(), workspace.source.allows_writes()))
    else {
        return Ok(());
    };
    if !allows_writes {
        return Err(Error::Invalid("This connection is configured for read-only access.".into()));
    }
    if confirmed(ctx, format!("Enable staged row edits on {name}?"), "Enable row editing").await? {
        workspace(|workspace| -> Result<()> {
            if workspace.generation == generation && workspace.source.allows_writes() && workspace.pending_import.is_none() {
                if let Source::Server(profile) = &workspace.source {
                    profiles::ensure_current(ctx, profile)?;
                }
                workspace.edit_enabled = true;
            }
            Ok(())
        })
        .transpose()?;
    }
    Ok(())
}

async fn confirmed(ctx: &Context, title: String, action: &str) -> Result<bool> {
    let options = PickOptions { title: Some(title), ..Default::default() };
    Ok(ctx.quick_pick(["Cancel", action], options).await? == Some(1))
}

fn editable_table() -> Option<(Source, Object)> {
    workspace(|workspace| workspace.editable_data_table().map(|object| (workspace.source.clone(), object.clone()))).flatten()
}

async fn choose_data_row(ctx: &Context) -> Result<Option<usize>> {
    if workspace(|workspace| workspace.pane == Pane::Data && workspace.selected_data_rows.len() > 1) == Some(true) {
        return Err(Error::Invalid("Select one row to continue.".into()));
    }
    match workspace(|workspace| workspace.row).flatten() {
        Some(index) => Ok(Some(index)),
        None => {
            let Some((indices, items)) = workspace(|workspace| {
                let grid = workspace.grid.as_ref()?;
                let columns = workspace.data_column_indices(grid);
                let indices = workspace.filtered_data_rows(grid, columns.as_deref()).unwrap_or_else(|| (0..grid.rows.len()).collect());
                let items: Vec<_> = indices
                    .iter()
                    .map(|&index| {
                        let row = &grid.rows[index];
                        PickItem {
                            label: format!("Row {}", workspace.page * PAGE_SIZE + index + 1),
                            detail: Some(
                                grid.columns
                                    .iter()
                                    .zip(row)
                                    .take(3)
                                    .map(|(name, cell)| format!("{} = {}", view::label(name), view::label(&cell.text)))
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            ),
                            picked: false,
                        }
                    })
                    .collect();
                (!items.is_empty()).then_some((indices, items))
            })
            .flatten() else {
                return Ok(None);
            };
            let options = PickOptions { title: Some("Choose a row from this page".into()), ..Default::default() };
            Ok(ctx.quick_pick(items, options).await?.and_then(|index| indices.get(index).copied()))
        }
    }
}

fn data_row(index: usize, require_complete: bool) -> Result<Option<BTreeMap<String, Cell>>> {
    workspace(|workspace| {
        let grid = workspace.grid.as_ref()?;
        let row = grid.rows.get(index)?;
        if require_complete {
            return Some(page_rows::complete_row(grid, index));
        }
        Some(Ok(grid.columns.iter().cloned().zip(row.iter().cloned()).collect()))
    })
    .flatten()
    .transpose()
}

async fn inspect_row(ctx: &Context) -> Result<()> {
    let Some((source, object)) = workspace(|workspace| {
        let object = workspace.object()?;
        (workspace.pane == Pane::Data && object.kind == "table").then(|| (workspace.source.clone(), object.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    let Some(index) = choose_data_row(ctx).await? else { return Ok(()) };
    let Some(row) = data_row(index, false)? else { return Ok(()) };
    let result = driver::run(ctx, &source, Request::new("inspect-row").object(&object).row(&row)).await?;
    let details = result
        .row_inspection
        .filter(|inspection| !inspection.columns.is_empty())
        .ok_or_else(|| Error::Other("The driver did not return any inspected fields.".into()))?;
    swap_grid(|workspace| {
        workspace.inspection = Some(Inspection { details, selected: 0, row });
        workspace.pane = Pane::Inspector;
    });
    Ok(())
}

async fn inspect_field(ctx: &Context) -> Result<()> {
    let Some(items) = workspace(|workspace| {
        (workspace.pane == Pane::Inspector).then_some(())?;
        let inspection = workspace.inspection.as_ref()?;
        Some(row_inspector::field_choices(&inspection.details, inspection.selected).collect::<Vec<_>>())
    })
    .flatten() else {
        return Ok(());
    };
    let options = PickOptions { title: Some("Choose a row field".into()), ..Default::default() };
    if let Some(index) = ctx.quick_pick(items, options).await? {
        workspace(|workspace| {
            if workspace.pane == Pane::Inspector
                && let Some(inspection) = workspace.inspection.as_mut()
                && index < inspection.details.columns.len()
            {
                inspection.selected = index;
            }
        });
    }
    Ok(())
}

async fn copy_inspected_field(ctx: &Context) -> Result<()> {
    let text = workspace(|workspace| {
        (workspace.pane == Pane::Inspector).then_some(())?;
        let inspection = workspace.inspection.as_ref()?;
        row_inspector::copyable_text(&inspection.details, inspection.selected).map(str::to_owned)
    })
    .flatten();
    if let Some(text) = text {
        ctx.write_clipboard(&text).await?;
        status("Field value copied.");
    }
    Ok(())
}

async fn export_inspected_field(ctx: &Context) -> Result<()> {
    let Some((source, object, row, field)) = workspace(|workspace| {
        (workspace.pane == Pane::Inspector).then_some(())?;
        let inspection = workspace.inspection.as_ref()?;
        let field = row_inspector::exportable_field(&inspection.details, inspection.selected)?;
        Some((workspace.source.clone(), workspace.object()?.clone(), inspection.row.clone(), field.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    if let Some((path, bytes)) = transfer::export_field(ctx, &source, &object, &row, &field).await? {
        status(format!("Saved {bytes} bytes to {path}."));
    }
    Ok(())
}

async fn edit_row(ctx: &Context) -> Result<()> {
    let Some((source, object)) = editable_table() else { return Ok(()) };
    let Some(index) = choose_data_row(ctx).await? else { return Ok(()) };
    let Some(original) = data_row(index, false)? else { return Ok(()) };
    let fields = original.iter().filter(|(_, value)| matches!(value.kind, CellKind::Text | CellKind::Null)).collect::<Vec<_>>();
    let items = fields.iter().map(|(field, cell)| PickItem { label: view::label(field), detail: Some(view::label(&cell.text)), picked: false });
    let options = PickOptions { title: Some("Choose a column to edit".into()), ..Default::default() };
    let Some(index) = ctx.quick_pick(items, options).await? else { return Ok(()) };
    let Some((column, old)) = fields.get(index) else { return Ok(()) };
    let options = PickOptions { title: Some(format!("New value for {}", view::label(column))), ..Default::default() };
    let replacement = match ctx.quick_pick(["Enter value", "Set NULL"], options).await? {
        Some(0) => {
            let options = InputOptions { prompt: Some("Replacement value".into()), value: Some(old.text.clone()), ..Default::default() };
            let Some(text) = ctx.input(options).await? else { return Ok(()) };
            Cell { kind: CellKind::Text, text }
        }
        Some(1) => Cell { kind: CellKind::Null, text: String::new() },
        _ => return Ok(()),
    };
    let change = Change::Update { column: (*column).clone(), original, replacement };
    stage_change(ctx, &source, &object, change).await
}

async fn insert_row(ctx: &Context) -> Result<()> {
    let Some((source, object)) = editable_table() else { return Ok(()) };
    let Some((previous, draft_count)) = workspace(|workspace| (workspace.insert_drafts.get(&object).cloned(), workspace.insert_drafts.len())) else {
        return Ok(());
    };
    if previous.is_none() && draft_count >= MAX_INSERT_DRAFTS {
        return Err(Error::Invalid(format!("Resume or discard an existing row draft before starting more than {MAX_INSERT_DRAFTS}.")));
    }
    let had_draft = previous.is_some();
    let metadata = insert_columns(ctx, &source, &object).await?;
    review_insert_draft(ctx, &source, &object, &metadata, previous.unwrap_or_default(), had_draft).await
}

async fn duplicate_row(ctx: &Context) -> Result<()> {
    let Some((source, object)) = editable_table() else { return Ok(()) };
    let Some((generation, count, saved, displayed)) = workspace(|workspace| {
        let displayed = workspace.grid.as_ref().is_some_and(|grid| {
            let columns = workspace.data_column_indices(grid);
            !grid.rows.is_empty()
                && !grid.columns.is_empty()
                && columns.as_ref().is_none_or(|columns| !columns.is_empty())
                && workspace.filtered_data_rows(grid, columns.as_deref()).is_none_or(|rows| !rows.is_empty())
        });
        (workspace.generation, workspace.insert_drafts.len(), workspace.insert_drafts.contains_key(&object), displayed)
    }) else {
        return Ok(());
    };
    if !displayed {
        return Ok(());
    }
    if saved {
        return Err(Error::Invalid("Resume or discard the existing row draft before duplicating another row.".into()));
    }
    if count >= MAX_INSERT_DRAFTS {
        return Err(Error::Invalid(format!("Resume or discard an existing row draft before starting more than {MAX_INSERT_DRAFTS}.")));
    }
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let Some(index) = choose_data_row(ctx).await? else { return Ok(()) };
    let Some(row) = data_row(index, false)? else { return Ok(()) };
    let inspection = driver::run(ctx, &source, Request::new("inspect-row").object(&object).row(&row))
        .await?
        .row_inspection
        .filter(|inspection| !inspection.columns.is_empty())
        .ok_or_else(|| Error::Other("The driver did not return any inspected fields.".into()))?;
    let metadata = insert_columns(ctx, &source, &object).await?;
    if SESSION.with(|session| session.borrow().grid_epoch != epoch)
        || workspace(|workspace| {
            workspace.generation == generation && workspace.editable_data_table() == Some(&object) && !workspace.insert_drafts.contains_key(&object)
        }) != Some(true)
    {
        return Err(Error::Invalid("The table page or insert draft changed. Choose the row again.".into()));
    }
    let duplicate = row_forms::duplicate_values(&metadata, &inspection)?;
    if duplicate.unavailable > 0 {
        ctx.notice(format!("Copied {} values. Review {} unavailable fields before inserting the row.", duplicate.values.len(), duplicate.unavailable));
    }
    review_insert_draft(ctx, &source, &object, &metadata, duplicate.values, true).await
}

async fn insert_columns(ctx: &Context, source: &Source, object: &Object) -> Result<Grid> {
    driver::run(ctx, source, Request::new("columns").object(object))
        .await?
        .grid
        .ok_or_else(|| Error::Other("The driver did not return column metadata.".into()))
}

async fn review_insert_draft(ctx: &Context, source: &Source, object: &Object, metadata: &Grid, mut values: BTreeMap<String, Cell>, retain: bool) -> Result<()> {
    let review = row_forms::choose_insert(ctx, metadata, &mut values).await;
    if retain || !values.is_empty() || matches!(review, Ok(true)) {
        workspace(|workspace| workspace.insert_drafts.insert(object.clone(), values.clone()));
    }
    if review? {
        stage_change(ctx, source, object, Change::Insert { values }).await?;
        workspace(|workspace| workspace.insert_drafts.remove(object));
    }
    Ok(())
}

async fn discard_saved_insert_draft(ctx: &Context) -> Result<()> {
    let Some(drafts) = workspace(|workspace| workspace.insert_drafts.keys().cloned().collect::<Vec<_>>()) else { return Ok(()) };
    if drafts.is_empty() {
        return Ok(());
    }
    let options = PickOptions { title: Some("Choose the row draft to discard".into()), ..Default::default() };
    if let Some(index) = ctx.quick_pick(drafts.iter().map(|object| view::label(&object.label())), options).await?
        && let Some(object) = drafts.get(index)
    {
        workspace(|workspace| workspace.insert_drafts.remove(object));
    }
    Ok(())
}

async fn delete_row(ctx: &Context) -> Result<()> {
    let Some((source, object)) = editable_table() else { return Ok(()) };
    let Some(index) = choose_data_row(ctx).await? else { return Ok(()) };
    let Some(original) = data_row(index, true)? else { return Ok(()) };
    stage_change(ctx, &source, &object, Change::Delete { original }).await
}

#[derive(Clone, Copy)]
enum BatchRowAction {
    Delete,
    Update,
}

async fn stage_selected_rows(ctx: &Context, action: BatchRowAction) -> Result<()> {
    let snapshot = SESSION.with(|session| {
        let session = session.borrow();
        let workspace = session.connections.active()?;
        if !workspace.can_edit_multiple_rows() {
            return None;
        }
        let grid = workspace.grid.as_ref()?;
        let columns = workspace.data_column_indices(grid);
        let rows = workspace.filtered_data_rows(grid, columns.as_deref());
        Some((
            workspace.source.clone(),
            workspace.editable_data_table()?.clone(),
            grid.clone(),
            workspace.page * PAGE_SIZE,
            workspace.selected_data_rows.clone(),
            rows,
            columns,
            session.grid_epoch,
        ))
    });
    let Some((source, object, grid, page_offset, selected, rows, columns, epoch)) = snapshot else { return Ok(()) };
    let (title, operation) = match action {
        BatchRowAction::Delete => ("Choose rows to stage for deletion", "deletion"),
        BatchRowAction::Update => ("Choose rows to stage for editing", "update"),
    };
    let Some(indices) = page_rows::select(ctx, &grid, page_offset, &selected, rows.as_deref(), columns.as_deref(), title).await? else { return Ok(()) };
    let check_page = || {
        if SESSION.with(|session| session.borrow().grid_epoch == epoch) {
            Ok(())
        } else {
            Err(Error::Invalid("The table page changed. Choose the rows again.".into()))
        }
    };
    check_page()?;
    let (edits, key_columns) = match action {
        BatchRowAction::Delete => (
            indices.into_iter().map(|index| page_rows::complete_row(&grid, index).map(|original| Change::Delete { original })).collect::<Result<Vec<_>>>()?,
            Vec::new(),
        ),
        BatchRowAction::Update => {
            let metadata = driver::run(ctx, &source, Request::new("columns").object(&object))
                .await?
                .grid
                .ok_or_else(|| Error::Other("The driver did not return column metadata.".into()))?;
            check_page()?;
            let Some(update) = bulk_update::choose(ctx, &metadata, &grid, &indices, columns.as_deref()).await? else { return Ok(()) };
            (update.changes, update.key_columns)
        }
    };
    check_page()?;
    let Some(mut changes) = workspace(|workspace| workspace.can_edit_multiple_rows().then(|| workspace.changes.clone())).flatten() else { return Ok(()) };
    if !key_columns.is_empty() {
        changes.retain(|previous| !edits.iter().any(|edit| same_updated_cell(previous, edit, &key_columns)));
    }
    if changes.len() + edits.len() > MAX_STAGED_CHANGES {
        return Err(Error::Invalid(format!("Stage at most {MAX_STAGED_CHANGES} changes in one transaction.")));
    }
    let count = edits.len();
    changes.extend(edits);
    plan_changes(ctx, &source, &object, changes).await?;
    swap_grid(|workspace| workspace.pane = Pane::Review);
    let noun = if count == 1 { "row" } else { "rows" };
    status(format!("Staged {count} {noun} for {operation}."));
    Ok(())
}

fn same_updated_cell(previous: &Change, current: &Change, key_columns: &[String]) -> bool {
    match (previous, current) {
        (Change::Update { column, original, .. }, Change::Update { column: new_column, original: new_original, .. }) => {
            column == new_column && key_columns.iter().all(|key| original.get(key) == new_original.get(key))
        }
        _ => false,
    }
}

async fn stage_change(ctx: &Context, source: &Source, object: &Object, change: Change) -> Result<()> {
    let Some(mut changes) = workspace(|workspace| workspace.changes.clone()) else { return Ok(()) };
    if let Change::Update { column, original, .. } = &change {
        changes.retain(|previous| {
            !matches!(previous, Change::Update { column: old_column, original: old, .. }
            if column == old_column && old.iter().all(|(name, value)| original.get(name) == Some(value)))
        });
    }
    changes.push(change);
    plan_changes(ctx, source, object, changes).await
}

async fn refresh_change_plan(ctx: &Context) -> Result<()> {
    let Some((source, object, changes)) = workspace(|workspace| {
        if workspace.pane != Pane::Review || workspace.apply_unconfirmed || workspace.changes.is_empty() {
            return None;
        }
        Some((workspace.source.clone(), workspace.object()?.clone(), workspace.changes.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    plan_changes(ctx, &source, &object, changes).await?;
    status("Change plan refreshed.");
    Ok(())
}

async fn remove_staged_change(ctx: &Context) -> Result<()> {
    let Some((source, object, mut changes, items)) = workspace(|workspace| {
        if workspace.pane != Pane::Review || workspace.apply_unconfirmed || workspace.changes.is_empty() {
            return None;
        }
        let items: Vec<_> = workspace
            .changes
            .iter()
            .enumerate()
            .map(|(index, change)| {
                let operation = match change {
                    Change::Insert { .. } => "Insert row".into(),
                    Change::Delete { .. } => "Delete row".into(),
                    Change::Update { column, .. } => format!("Update {}", view::label(column)),
                };
                let detail = workspace.updates.get(index).map(|update| {
                    let args = serde_json::to_string(&update.args).unwrap_or_default();
                    view::label(&format!("{} · {args}", update.sql))
                });
                PickItem { label: view::label(&format!("{}. {operation}", index + 1)), detail, picked: false }
            })
            .collect();
        Some((workspace.source.clone(), workspace.object()?.clone(), workspace.changes.clone(), items))
    })
    .flatten() else {
        return Ok(());
    };
    let options = PickOptions { title: Some("Remove a staged change".into()), ..Default::default() };
    let Some(index) = ctx.quick_pick(items, options).await?.filter(|&index| index < changes.len()) else { return Ok(()) };
    changes.remove(index);
    if changes.is_empty() {
        workspace(Workspace::clear_changes);
        show(ctx, Pane::Data).await?;
    } else {
        plan_changes(ctx, &source, &object, changes).await?;
    }
    status("Staged change removed.");
    Ok(())
}

async fn plan_changes(ctx: &Context, source: &Source, object: &Object, changes: Vec<Change>) -> Result<()> {
    let result = driver::run(ctx, source, Request::new("plan").object(object).changes(&changes)).await?;
    let missing_guard = changes.iter().zip(&result.updates).any(|(change, update)| match change {
        Change::Delete { original } => update.guard.as_ref().is_none_or(|guard| &guard.original != original),
        Change::Update { column, original, .. } => update
            .guard
            .as_ref()
            .is_none_or(|guard| !guard.original.contains_key(column) || guard.original.iter().any(|(name, value)| original.get(name) != Some(value))),
        Change::Insert { .. } => false,
    });
    if result.updates.len() != changes.len() || missing_guard || result.change_digest.is_empty() {
        return Err(Error::Other("The driver did not return a complete change plan.".into()));
    }
    if view::review_sql(&result.updates).len() > 24_000 {
        return Err(Error::Invalid("Apply or discard the current batch before staging more edits.".into()));
    }
    workspace(|workspace| {
        workspace.changes = changes;
        workspace.updates = result.updates;
        workspace.change_digest = result.change_digest;
    });
    Ok(())
}

async fn apply(ctx: &Context) -> Result<()> {
    let Some((source, object, changes, digest)) = workspace(|workspace| {
        if workspace.pane != Pane::Review
            || !workspace.edit_enabled
            || workspace.apply_unconfirmed
            || !workspace.source.allows_writes()
            || workspace.changes.is_empty()
        {
            return None;
        }
        Some((workspace.source.clone(), workspace.object()?.clone(), workspace.changes.clone(), workspace.change_digest.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    let count = changes.len();
    let deleting = changes.iter().any(|change| matches!(change, Change::Delete { .. }));
    let action = if deleting { "Apply transaction including deletions" } else { "Apply transaction" };
    if !confirmed(ctx, format!("Apply {count} staged edits to {}?", object.label()), action).await? {
        return Ok(());
    }
    let request = Request::new("apply").object(&object).changes(&changes).reviewed_changes(&digest);
    match driver::run_with_outcome(ctx, &source, request).await {
        Ok(_) => {}
        Err(driver::RequestFailure::Rejected(error)) => return Err(error),
        Err(driver::RequestFailure::OutcomeUnknown(error)) => {
            workspace(|workspace| {
                workspace.apply_unconfirmed = true;
                workspace.row_count = None;
            });
            return Err(Error::Other(format!("The database did not confirm whether the transaction committed. {error}")));
        }
    }
    workspace(|workspace| {
        workspace.clear_changes();
        workspace.row_count = None;
    });
    status(format!("Applied {count} staged edits."));
    show(ctx, Pane::Data).await
}

#[cfg(test)]
mod tests;

async fn change_browse_options(ctx: &Context, edit_filters: bool) -> Result<()> {
    let Some((columns, mut browse)) = workspace(|workspace| {
        (workspace.pane == Pane::Data).then_some(())?;
        Some((workspace.grid.as_ref()?.columns.clone(), workspace.browse.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    if edit_filters {
        let Some(filters) = data_controls::choose_filters(ctx, &columns, &browse.filters).await? else { return Ok(()) };
        browse.filters = filters;
    } else {
        let Some(sorts) = data_controls::choose_sorts(ctx, &columns, &browse.sorts).await? else { return Ok(()) };
        browse.sorts = sorts;
    }
    load_data_page(ctx, 0, browse).await
}

async fn load_data_page(ctx: &Context, page: usize, browse: BrowseOptions) -> Result<()> {
    if let Some((object, grid)) = fetch_data_page(ctx, page, &browse).await? {
        replace_data_page(object, page, grid, browse, None);
    }
    Ok(())
}

async fn fetch_data_page(ctx: &Context, page: usize, browse: &BrowseOptions) -> Result<Option<(Object, Grid)>> {
    let Some((source, object)) = workspace(|workspace| Some((workspace.source.clone(), workspace.object()?.clone()))).flatten() else { return Ok(None) };
    let response = driver::run(ctx, &source, Request::new("data").object(&object).page(page).browse(browse)).await?;
    let grid = response.grid.ok_or_else(|| Error::Other("The driver did not return table data.".into()))?;
    if page > 0 && grid.rows.is_empty() {
        return Err(Error::Invalid(format!("Page {} has no rows. Choose an earlier page or refresh the connection.", page + 1)));
    }
    Ok(Some((object, grid)))
}

fn replace_data_page(object: Object, page: usize, grid: Grid, browse: BrowseOptions, columns: Option<Vec<String>>) {
    swap_grid(|workspace| {
        workspace.known_columns.clone_from(&grid.columns);
        workspace.grid = Some(grid);
        if workspace.browse.filters != browse.filters {
            workspace.row_count = None;
        }
        workspace.browse = browse;
        workspace.page = page;
        if let Some(columns) = columns {
            if columns.is_empty() {
                workspace.visible_data_columns.remove(&object);
            } else {
                workspace.visible_data_columns.insert(object, columns);
            }
        }
    });
}

async fn compare_structure(ctx: &Context) -> Result<()> {
    let Some((source, object)) = workspace(|workspace| Some((workspace.source.clone(), workspace.object()?.clone()))).flatten() else { return Ok(()) };
    let Some(other) = comparison_source(ctx, "Comparison database").await? else { return Ok(()) };
    let Some(peer) = object_catalog::pick_for_comparison(ctx, &other, &object).await? else { return Ok(()) };
    let result = schema_tools::compare_columns(ctx, (&source, &object), (&other, &peer)).await?;
    let note = if source.engine() == other.engine() {
        String::new()
    } else {
        format!("Comparing column metadata as reported by {} and {}.", source.engine().label(), other.engine().label())
    };
    swap_grid(|workspace| {
        workspace.pane = Pane::Compare;
        workspace.grid = Some(result);
        workspace.definition = note;
    });
    Ok(())
}

async fn copy_column_difference(ctx: &Context) -> Result<()> {
    let Some(text) = workspace(|workspace| {
        let grid = workspace.grid.as_ref().filter(|_| workspace.pane == Pane::Compare)?;
        let [column, difference, current, comparison] = grid.rows.get(workspace.row?)?.as_slice() else { return None };
        let [_, _, current_label, comparison_label] = grid.columns.as_slice() else { return None };
        Some(format!("{} · {}\n\n{current_label}\n{}\n\n{comparison_label}\n{}", column.text, difference.text, current.text, comparison.text))
    })
    .flatten() else {
        return Ok(());
    };
    ctx.write_clipboard(&text).await?;
    status("Selected column difference copied.");
    Ok(())
}

async fn comparison_source(ctx: &Context, title: &str) -> Result<Option<Source>> {
    let options = PickOptions { title: Some(title.into()), ..Default::default() };
    Ok(match ctx.quick_pick(["SQLite workspace file…", "Saved server…"], options).await? {
        Some(0) => choose_file(ctx).await?,
        Some(1) => profiles::pick(ctx, title).await?.map(Source::Server),
        _ => None,
    })
}

async fn compare_catalogs(ctx: &Context) -> Result<()> {
    let Some(source) = workspace(|workspace| workspace.source.clone()) else { return Ok(()) };
    let Some(other) = comparison_source(ctx, "Comparison database").await? else { return Ok(()) };
    let current = schema_tools::load(ctx, &source).await?;
    let target = schema_tools::load(ctx, &other).await?;
    let grid = schema_tools::compare(&current, &target)?;
    swap_grid(|workspace| {
        workspace.pane = Pane::SchemaDiff;
        workspace.grid = Some(grid);
        workspace.definition = format!("{} → {}", source.name(), other.name());
    });
    Ok(())
}

async fn preview_migration(ctx: &Context) -> Result<()> {
    workspace(|workspace| workspace.verify_no_changes()).transpose()?;
    let Some(destination) = workspace(|workspace| workspace.source.clone()) else { return Ok(()) };
    let Some(desired) = comparison_source(ctx, "Database with the desired schema").await? else { return Ok(()) };
    if destination.engine() != desired.engine() {
        return Err(Error::Invalid("Choose a desired schema from the same database engine.".into()));
    }
    let current = schema_tools::load(ctx, &destination).await?;
    let target = schema_tools::load(ctx, &desired).await?;
    let preview = schema_tools::migration::preview(ctx, &current, &target, &desired, &destination).await?;
    swap_grid(|workspace| {
        workspace.pane = Pane::Migration;
        workspace.grid = Some(preview.grid);
        workspace.definition = format!("Destination: {}\nDesired schema: {}", destination.detail(), desired.detail());
        workspace.migration =
            Some(MigrationSql { sql: preview.sql, statements: preview.statements, sqlite_steps: preview.sqlite_steps, validated_snapshot: false });
    });
    Ok(())
}

async fn validate_migration(ctx: &Context) -> Result<()> {
    let Some((source, steps)) = workspace(|workspace| {
        if !matches!(workspace.pane, Pane::Migration | Pane::MigrationSql) || !matches!(workspace.source, Source::File { .. }) {
            return None;
        }
        let migration = workspace.migration.as_mut()?;
        if migration.sqlite_steps.is_empty() {
            return None;
        }
        migration.validated_snapshot = false;
        Some((workspace.source.clone(), migration.sqlite_steps.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    ctx.invalidate(VIEW);
    let response = driver::run(ctx, &source, Request::new("validate-sqlite-migration").migration(&steps)).await?;
    if response.migration_validated != Some(steps.len()) {
        return Err(Error::Other("The driver did not confirm every migration statement.".into()));
    }
    workspace(|workspace| {
        if let Some(migration) = workspace.migration.as_mut() {
            migration.validated_snapshot = true;
        }
    });
    Ok(())
}

async fn copy_migration_sql(ctx: &Context) -> Result<()> {
    let sql = workspace(|workspace| {
        if matches!(workspace.pane, Pane::Migration | Pane::MigrationSql) {
            workspace.migration.as_ref().filter(|migration| migration.statements > 0).map(|migration| migration.sql.clone())
        } else {
            None
        }
    })
    .flatten();
    if let Some(sql) = sql {
        ctx.write_clipboard(&sql).await?;
        status("Migration SQL copied.");
    }
    Ok(())
}

fn show_migration_section(pane: Pane) {
    swap_grid(|workspace| {
        if matches!(workspace.pane, Pane::Migration | Pane::MigrationSql) && workspace.migration.as_ref().is_some_and(|migration| migration.statements > 0) {
            workspace.pane = pane;
        }
    });
}

async fn show_relationships(ctx: &Context) -> Result<()> {
    let Some((source, object)) = workspace(|workspace| Some((workspace.source.clone(), workspace.object()?.clone()))).flatten() else { return Ok(()) };
    let snapshot = schema_tools::load_relationships(ctx, &source, &object).await?;
    let grid = schema_tools::relationships(&snapshot, Some(&object));
    let diagram = schema_tools::mermaid(&snapshot, Some(&object)).ok();
    let diagram_image = schema_tools::diagram_svg(&snapshot, &object);
    let related_objects = schema_tools::related_objects(&snapshot, &object);
    swap_grid(|workspace| {
        workspace.pane = Pane::Relationships;
        workspace.grid = Some(grid);
        workspace.diagram = diagram;
        workspace.diagram_image = diagram_image;
        workspace.related_objects = related_objects;
        workspace.relationships_limited = snapshot.relationships_limited;
    });
    Ok(())
}

fn grid_action(key: &str, prefix: &str, pane: Pane) -> bool {
    let Some(epoch) = key.strip_prefix(prefix).and_then(|epoch| epoch.parse::<u64>().ok()) else { return false };
    SESSION.with(|session| {
        let session = session.borrow();
        epoch == session.table_key && session.connections.active().is_some_and(|workspace| workspace.pane == pane)
    })
}

async fn open_related_object(ctx: &Context) -> Result<()> {
    let Some((source, generation, focus, related)) = workspace(|workspace| -> Result<_> {
        workspace.verify_no_changes()?;
        let focus = workspace.object().filter(|_| workspace.pane == Pane::Relationships);
        Ok(focus.map(|focus| (workspace.source.clone(), workspace.generation, focus.clone(), workspace.related_objects.clone())))
    })
    .transpose()?
    .flatten() else {
        return Ok(());
    };
    if related.is_empty() {
        return Ok(());
    }
    let title = format!("Related objects · {}", view::label(&focus.label()));
    let items = related.iter().map(|peer| PickItem { label: view::label(&peer.object.label()), detail: Some(peer.detail().into()), picked: false });
    let options = PickOptions { title: Some(title), placeholder: Some("Search related objects by name".into()), ..Default::default() };
    let Some(peer) = ctx.quick_pick(items, options).await?.and_then(|index| related.into_iter().nth(index)) else { return Ok(()) };
    let response = driver::run(ctx, &source, Request::new("data").object(&peer.object).page(0)).await?;
    let grid = response.grid.ok_or_else(|| Error::Other("The driver did not return data for this related object.".into()))?;
    swap_grid(|workspace| {
        if workspace.generation == generation && workspace.pane == Pane::Relationships && workspace.object() == Some(&focus) {
            workspace.choose_object(peer.object);
            workspace.known_columns.clone_from(&grid.columns);
            workspace.pane = Pane::Data;
            workspace.grid = Some(grid);
            workspace.definition.clear();
            workspace.migration = None;
        }
    });
    sql_catalog_cache::schedule(ctx, false);
    Ok(())
}

async fn copy_diagram(ctx: &Context) -> Result<()> {
    if let Some(diagram) = workspace(|workspace| workspace.diagram.clone()).flatten() {
        ctx.write_clipboard(&diagram).await?;
        status("Mermaid ER diagram copied.");
    }
    Ok(())
}

async fn export_object(ctx: &Context, matching: bool, format: transfer::ExportFormat) -> Result<()> {
    let Some((source, object, browse)) = workspace(|workspace| {
        if matching && (workspace.pane != Pane::Data || workspace.browse.is_empty()) {
            return None;
        }
        Some((workspace.source.clone(), workspace.object()?.clone(), matching.then(|| workspace.browse.clone())))
    })
    .flatten() else {
        return Ok(());
    };
    if let Some((path, rows)) = transfer::export(ctx, &source, &object, browse.as_ref(), None, format).await? {
        status(format!("Exported {rows} rows to {path}."));
    }
    Ok(())
}

async fn export_visible_object(ctx: &Context, format: transfer::ExportFormat) -> Result<()> {
    let Some((source, object, browse, columns)) =
        workspace(|workspace| Some((workspace.source.clone(), workspace.object()?.clone(), workspace.browse.clone(), workspace.columns_for_visible_export()?)))
            .flatten()
    else {
        return Ok(());
    };
    if let Some((path, rows)) = transfer::export(ctx, &source, &object, Some(&browse), Some(&columns), format).await? {
        status(format!("Exported {rows} rows with {} visible columns to {path}.", columns.len()));
    }
    Ok(())
}

async fn export_query_result(ctx: &Context, format: transfer::ExportFormat) -> Result<()> {
    let Some((source, statement, parameter_names)) = workspace(|workspace| {
        if workspace.pane != Pane::Query {
            return None;
        }
        let result = workspace.queries.active().result.as_ref().filter(|result| result.mode == QueryMode::Run)?;
        Some((workspace.source.clone(), result.statement.clone(), result.parameter_names.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    let title = format!("Re-run for {} export · {}", format.label(), view::label(&statement));
    if !confirmed(ctx, title, "Export query results").await? {
        return Ok(());
    }
    let values = if parameter_names.is_empty() {
        None
    } else {
        let Some(values) = query_parameters::prompt(ctx, &parameter_names).await? else { return Ok(()) };
        Some(values)
    };
    if let Some((path, rows)) = transfer::export_query(ctx, &source, &statement, values.as_ref(), format).await? {
        status(format!("Exported {rows} rows to {path}."));
    }
    Ok(())
}

async fn export_query_preview(ctx: &Context, selected_only: bool) -> Result<()> {
    let Some((source, text, rows)) = workspace(|workspace| {
        if workspace.pane != Pane::Query || !query_files::available(ctx, &workspace.source) {
            return None;
        }
        let tab = workspace.queries.active();
        let grid = &tab.result.as_ref()?.grid;
        if grid.columns.is_empty() || (selected_only && workspace.selected_query_rows.is_empty()) {
            return None;
        }
        let rows = workspace.query_csv_rows(selected_only);
        let row_count = rows.as_ref().map_or(grid.rows.len(), Vec::len);
        Some((workspace.source.clone(), csv(grid, tab.result_columns(), rows.as_deref()), row_count))
    })
    .flatten() else {
        return Ok(());
    };
    let filename = if selected_only { "query-selection.csv" } else { "query-preview.csv" };
    if let Some((path, rows)) = transfer::export_preview_csv(ctx, &source, &text, rows, filename).await? {
        let kind = if selected_only { "selected" } else { "displayed" };
        status(format!("Saved {rows} {kind} rows to {path}."));
    }
    Ok(())
}

fn selected_data_csv(workspace: &Workspace) -> Option<(String, usize)> {
    let grid = workspace.grid.as_ref().filter(|grid| workspace.pane == Pane::Data && !grid.columns.is_empty())?;
    let rows = &workspace.selected_data_rows;
    let columns = workspace.data_column_indices(grid);
    if rows.is_empty() || columns.as_ref().is_some_and(Vec::is_empty) {
        return None;
    }
    Some((csv(grid, columns.as_deref(), Some(rows)), rows.len()))
}

async fn copy_selected_data_rows(ctx: &Context) -> Result<()> {
    if let Some((text, _)) = workspace(|workspace| selected_data_csv(workspace)).flatten() {
        ctx.write_clipboard(&text).await?;
        status("Selected rows copied as CSV.");
    }
    Ok(())
}

async fn save_selected_data_rows(ctx: &Context) -> Result<()> {
    let Some((source, text, count)) = workspace(|workspace| {
        if !query_files::available(ctx, &workspace.source) {
            return None;
        }
        let (text, count) = selected_data_csv(workspace)?;
        Some((workspace.source.clone(), text, count))
    })
    .flatten() else {
        return Ok(());
    };
    if let Some((path, rows)) = transfer::export_preview_csv(ctx, &source, &text, count, "table-selection.csv").await? {
        status(format!("Saved {rows} selected rows to {path}."));
    }
    Ok(())
}

async fn manage_table_views(ctx: &Context) -> Result<()> {
    let Some((source, object, settings)) = workspace(|workspace| {
        let grid = workspace.grid.as_ref().filter(|_| workspace.pane == Pane::Data)?;
        let object = workspace.object()?;
        let columns = workspace.visible_data_columns.get(object).cloned().unwrap_or_default();
        let settings = columns
            .iter()
            .all(|column| grid.columns.contains(column))
            .then(|| table_views::TableViewSettings { browse: workspace.browse.clone(), columns: Some(columns) });
        Some((workspace.source.clone(), object.clone(), settings))
    })
    .flatten() else {
        return Ok(());
    };
    let Some(source) = table_view_source(ctx, &source) else { return Ok(()) };
    let views = table_views::list(ctx, source, &object)?;
    let mut actions = Vec::new();
    if settings.as_ref().is_some_and(|settings| !settings.browse.is_empty() || settings.columns.as_ref().is_some_and(|columns| !columns.is_empty())) {
        actions.push(("save-view", "Save current table view…"));
    }
    if !views.is_empty() {
        actions.push(("load-view", "Load a saved view…"));
        if settings.is_some() {
            actions.push(("replace-view", "Replace a saved view with current settings…"));
        }
        actions.extend([("rename-view", "Rename a saved view…"), ("delete-view", "Delete a saved view…")]);
    }
    if actions.is_empty() {
        status(if settings.is_some() {
            "Choose columns, add a filter or sort before saving a table view."
        } else {
            "Choose available columns before saving a table view."
        });
        return Ok(());
    }
    let Some(action) = pick_action(ctx, "Saved table views", &actions).await? else { return Ok(()) };
    if action == "save-view"
        && let Some(settings) = &settings
    {
        let options = InputOptions::prompt("View name · columns, filter values and sort order are stored locally");
        if let Some(name) = ctx.input(options).await? {
            let saved = table_views::create(ctx, source, &object, &name, settings)?;
            status(format!("Saved table view · {}", saved.name));
        }
        return Ok(());
    }
    let options = PickOptions { title: Some("Choose a saved table view".into()), ..Default::default() };
    let Some(index) = ctx.quick_pick(views.iter().map(|view| view::label(&view.name)), options).await? else { return Ok(()) };
    let Some(saved) = views.get(index) else { return Ok(()) };
    match action {
        "load-view" => {
            if !table_views::list(ctx, source, &object)?.contains(saved) {
                return Err(Error::Invalid("The saved table view changed or was removed. Reopen the view picker.".into()));
            }
            let Some((active_object, grid)) = fetch_data_page(ctx, 0, &saved.settings.browse).await? else { return Ok(()) };
            if active_object != object || !table_views::list(ctx, source, &object)?.contains(saved) {
                return Err(Error::Invalid("The saved table view changed or was removed. Reopen the view picker.".into()));
            }
            if saved.settings.columns.as_ref().is_some_and(|columns| columns.iter().any(|column| !grid.columns.contains(column))) {
                return Err(Error::Invalid("A saved column is no longer available in the table preview. Update the saved view settings.".into()));
            }
            replace_data_page(object, 0, grid, saved.settings.browse.clone(), saved.settings.columns.clone());
            status(format!("Loaded table view · {}", saved.name));
        }
        "replace-view" => {
            if let Some(settings) = &settings
                && confirmed(ctx, format!("Replace the settings for {}?", saved.name), "Replace view").await?
            {
                table_views::replace(ctx, source, &object, saved, settings)?;
                status(format!("Updated table view · {}", saved.name));
            }
        }
        "rename-view" => {
            let options = InputOptions { prompt: Some("New view name".into()), value: Some(saved.name.clone()), ..Default::default() };
            if let Some(name) = ctx.input(options).await? {
                let renamed = table_views::rename(ctx, source, &object, saved, &name)?;
                status(format!("Renamed table view · {}", renamed.name));
            }
        }
        "delete-view" if confirmed(ctx, format!("Delete the saved view {}?", saved.name), "Delete view").await? => {
            table_views::delete(ctx, source, &object, saved)?;
            status(format!("Deleted table view · {}", saved.name));
        }
        _ => {}
    }
    Ok(())
}

fn table_view_source<'a>(ctx: &Context, source: &'a Source) -> Option<table_views::ViewSource<'a>> {
    match source {
        Source::Server(profile) => Some(table_views::ViewSource::Server(profile)),
        Source::File { .. } => saved_file_scope::FileScope::from_source(ctx, source).map(|file| table_views::ViewSource::Sqlite {
            root: file.root,
            uri: file.uri,
            host_id: file.host_id,
        }),
    }
}

async fn backup_sqlite(ctx: &Context, verified: bool) -> Result<()> {
    let Some(source @ Source::File { .. }) = workspace(|workspace| workspace.source.clone()) else { return Ok(()) };
    let Some(path) = transfer::backup_destination(ctx, &source, verified).await? else { return Ok(()) };
    let size = transfer::backup(ctx, &source, &path, verified).await?;
    let label = if verified { "Verified SQLite backup" } else { "SQLite snapshot" };
    status(format!("{label} saved to {path} · {size} bytes."));
    Ok(())
}

async fn preview_import(ctx: &Context, format: transfer::ImportFormat) -> Result<()> {
    workspace(|workspace| workspace.verify_no_changes()).transpose()?;
    let Some((source, object)) = workspace(|workspace| {
        if !workspace.edit_enabled || !workspace.source.allows_writes() {
            return None;
        }
        Some((workspace.source.clone(), workspace.object()?.clone()))
    })
    .flatten() else {
        return Err(Error::Invalid("Enable edits on a writable table before importing.".into()));
    };
    if let Some(pending) = transfer::preview(ctx, &source, &object, format).await? {
        swap_grid(|workspace| {
            workspace.pane = Pane::Import;
            workspace.pending_import = Some(pending);
        });
    }
    Ok(())
}

async fn apply_import(ctx: &Context, format: transfer::ImportFormat) -> Result<()> {
    let Some((source, object, pending)) = workspace(|workspace| {
        if !workspace.edit_enabled || !workspace.source.allows_writes() {
            return None;
        }
        let pending = workspace.pending_import.as_ref().filter(|pending| pending.format == format && !pending.outcome_unconfirmed)?;
        Some((workspace.source.clone(), workspace.object()?.clone(), pending.clone()))
    })
    .flatten() else {
        return Ok(());
    };
    let summary = format!("Import {} rows from {} into {}?", pending.result.rows, pending.path, object.label());
    if confirmed(ctx, summary, "Import and commit").await? {
        let rows = match transfer::apply(ctx, &source, &object, &pending).await {
            Ok(rows) => rows,
            Err(driver::RequestFailure::Rejected(error)) => return Err(error),
            Err(driver::RequestFailure::OutcomeUnknown(error)) => {
                workspace(|workspace| {
                    workspace.row_count = None;
                    if let Some(pending) = &mut workspace.pending_import {
                        pending.outcome_unconfirmed = true;
                    }
                });
                return Err(error);
            }
        };
        workspace(|workspace| {
            workspace.pending_import = None;
            workspace.row_count = None;
        });
        status(format!("Imported {rows} {} into {}.", if rows == 1 { "row" } else { "rows" }, object.label()));
        show(ctx, Pane::Data).await?;
    }
    Ok(())
}
