use codeyard_extension::prelude::{Context, Platform, Tone, ui};

use crate::driver::{Cell, CellKind, Change, Engine, Grid, Source};
use crate::profiles::OrganizedProfile;
use crate::query_tabs::{QueryMode, QueryOrigin};
use crate::{DiagnosticReport, MAX_DATA_PAGE_INDEX, PAGE_SIZE, Pane, ReportKind, Session, Workspace};

type Column = ui::El<ui::kind::Column>;

pub(crate) fn render(ctx: &Context, session: &Session, profiles: &[OrganizedProfile]) -> ui::Node {
    let root = ui::column().pad(3).gap(2);
    let busy = session.busy;
    let has_parked = !session.connections.parked().is_empty();
    if let Some(report) = &session.diagnostics {
        return diagnostic_report(root, session, report).into();
    }
    let Some(workspace) = session.connections.active() else {
        return connection_landing(ctx, feedback(root, session), profiles, has_parked, busy).into();
    };
    let root = root.key(format!("connection-{}", workspace.generation));

    if let Some(pending) = &workspace.pending_import {
        return import_review(feedback(root, session), workspace, pending, busy, session.table_key).into();
    }

    let has_edits = !workspace.changes.is_empty();
    let engine = workspace.source.engine().label();
    let connection_detail = match &workspace.source {
        Source::Server(profile) => format!("{engine} · {}", profile.environment.label()),
        Source::File { .. } => engine.to_owned(),
    };
    let (access, access_tone) = if workspace.edit_enabled { ("Row edits on", Tone::Warning) } else { ("Read-only", Tone::Muted) };
    let api14 = crate::compat::supports_hints(ctx);
    let lock_hint = (has_edits && api14).then_some(LOCK_HINT);
    let header = ui::row()
        .gap(2)
        .child(ui::heading(label(workspace.source.name()), 2))
        .child(ui::text(connection_detail).tone(Tone::Muted))
        .child(ui::button("connection-access", access).icon("chevron-down").tone(access_tone).disabled(busy))
        .child(hint_button(ui::button("connection-actions", "Connection").icon("chevron-down").disabled(busy || has_edits), lock_hint))
        .children(has_parked.then(|| hint_button(ui::button("switch-connection", "Switch connection…").disabled(busy || has_edits), lock_hint)));
    let root = feedback(root.child(header).child(ui::divider()), session);
    let root = root.children(has_edits.then(|| {
        let count = workspace.changes.len();
        let (noun, them) = if count == 1 { ("change", "it") } else { ("changes", "them") };
        ui::banner(format!("{count} staged {noun}. Apply or discard {them} to browse other tables.")).tone(Tone::Warning)
    }));
    let sql_placeholder = sql_placeholder(ctx.env().platform);
    let contents = work_area(workspace, busy, session.table_key, session.failed.then_some(session.error.is_some()), api14, sql_placeholder);
    root.child(ui::split().child(navigator(ctx, workspace, busy)).child(contents)).into()
}

const LOCK_HINT: &str = "Apply or discard the staged changes first.";

/// The SQL editor's own submit keys (Codeyard's code input): the platform decides the modifier's name.
pub(crate) fn sql_placeholder(platform: Platform) -> &'static str {
    if platform == Platform::Macos {
        "SELECT * FROM … · Cmd+Enter to run, Cmd+Shift+Enter to run the statement at the cursor"
    } else {
        "SELECT * FROM … · Ctrl+Enter to run, Ctrl+Shift+Enter to run the statement at the cursor"
    }
}

fn hint_button(button: ui::El<ui::kind::Button>, hint: Option<&str>) -> ui::El<ui::kind::Button> {
    match hint {
        Some(hint) => button.hint(hint),
        None => button,
    }
}

fn diagnostic_report(root: Column, session: &Session, report: &DiagnosticReport) -> Column {
    let active = session.connections.active();
    let root = if let Some(workspace) = active { root.key(format!("connection-{}", workspace.generation)) } else { root };
    let back = ui::button("close-diagnostics", if active.is_some() { "Back to database" } else { "Back to connections" }).disabled(session.busy);
    let root = feedback(root, session);
    let root = if let Some(refresh) = report.kind.refresh_action() {
        root.child(ui::row().gap(1).child(back).child(ui::button(refresh, "Refresh").disabled(session.busy)))
    } else {
        root.child(back)
    };
    let root = root.child(ui::heading(report.title, 2)).child(ui::text(label(&report.source_name)).tone(Tone::Muted));
    let note = match report.kind {
        ReportKind::SessionActivity => {
            Some(("Snapshot of sessions for this login name and database.", "No sessions found.", "Showing the first 100 sessions."))
        }
        ReportKind::StorageUsage(engine) => {
            let scope = match engine {
                Engine::Postgres => "Partition children are listed separately. Data includes table storage, auxiliary forks and TOAST.",
                Engine::Mysql => "MySQL and MariaDB use catalog estimates. Free space and tablespace overhead are excluded.",
                Engine::Sqlite => "Counts table and index pages in the SQLite snapshot. WAL file size and free pages are excluded.",
            };
            Some((scope, "No tables found.", "Showing the 100 largest tables."))
        }
        ReportKind::Diagnostic | ReportKind::Integrity | ReportKind::GroupDiagnostics => None,
    };
    let root = if let Some((scope, empty, capped)) = note {
        let root = root.child(ui::text(scope).tone(Tone::Muted));
        if report.grid.rows.is_empty() {
            return root.child(ui::banner(empty).tone(Tone::Muted));
        }
        root.children(report.grid.more_rows.then(|| ui::banner(capped).tone(Tone::Warning)))
    } else if matches!(report.kind, ReportKind::GroupDiagnostics) {
        let grid = &report.grid;
        let tone = if session.busy {
            Tone::Muted
        } else if !grid.rows.is_empty()
            && !grid.more_rows
            && grid.columns.get(3).is_some_and(|name| name == "Result")
            && grid.rows.iter().all(|row| row.get(3).is_some_and(|cell| cell.kind == CellKind::Text && cell.text == "Passed"))
        {
            Tone::Success
        } else {
            Tone::Warning
        };
        root.children(report.summary.as_ref().map(|summary| ui::banner(summary).tone(tone)))
    } else {
        let has_issues = !report.grid.rows.is_empty();
        let root = root.children(report.summary.as_ref().map(|summary| ui::banner(summary).tone(if has_issues { Tone::Warning } else { Tone::Success })));
        if report.summary.is_some() && !has_issues {
            return root;
        }
        root
    };
    let storage = matches!(report.kind, ReportKind::StorageUsage(_)).then(|| format_storage_grid(&report.grid));
    grid_view(root, storage.as_ref().unwrap_or(&report.grid), report.title, session.table_key, ui::Selection::None)
}

fn format_storage_grid(grid: &Grid) -> Grid {
    let mut formatted = grid.clone();
    for (column, name) in grid.columns.iter().enumerate() {
        if !matches!(name.as_str(), "Data (bytes)" | "Indexes (bytes)" | "Total (bytes)") {
            continue;
        }
        for cell in formatted.rows.iter_mut().filter_map(|row| row.get_mut(column)) {
            if cell.kind == CellKind::Text && cell.text.len() > 3 && cell.text.bytes().all(|byte| byte.is_ascii_digit()) {
                let len = cell.text.len();
                let mut grouped = String::with_capacity(len + (len - 1) / 3);
                for (offset, digit) in cell.text.chars().enumerate() {
                    if offset != 0 && (len - offset).is_multiple_of(3) {
                        grouped.push(',');
                    }
                    grouped.push(digit);
                }
                cell.text = grouped;
            }
        }
    }
    formatted
}

fn connection_landing(ctx: &Context, root: Column, profiles: &[OrganizedProfile], has_parked: bool, busy: bool) -> Column {
    const VISIBLE_PROFILES: usize = 6;
    let has_profiles = !profiles.is_empty();
    let has_groups = profiles.iter().any(|entry| entry.organization.group.is_some());
    let has_management = has_profiles || has_parked || crate::query_files::workspace_available(ctx);
    let new_tone = if has_profiles || has_parked { Tone::Neutral } else { Tone::Accent };
    let actions = has_parked
        .then(|| ui::button("switch-connection", "Switch connection…").tone(Tone::Accent).disabled(busy))
        .into_iter()
        .chain([ui::button("new-connection", "New connection…").tone(new_tone).disabled(busy)])
        .chain(has_profiles.then(|| ui::button("saved-profiles", "Browse saved connections…").disabled(busy)))
        .chain(has_groups.then(|| ui::button("browse-profile-groups", "Browse groups…").disabled(busy)))
        .chain(has_management.then(|| ui::button("manage-connections", "Manage connections…").disabled(busy)));
    if !has_profiles {
        let (title, body) = if has_parked {
            ("Choose a connection", "Switch to an open workspace or open another database.")
        } else {
            ("Connect to a database", "Open a SQLite file or connect to a PostgreSQL or MySQL server.")
        };
        return root.child(ui::empty_state(title, body).children(actions));
    }
    root.child(ui::heading("Saved connections", 2))
        .child(ui::row().gap(1).children(actions))
        .children(profiles.iter().take(VISIBLE_PROFILES).map(|entry| {
            let profile = &entry.profile;
            let access = if profile.allows_writes() { "Reviewed writes allowed" } else { "Read-only" };
            let host = if profile.host.contains(':') { format!("[{}]", profile.host) } else { profile.host.clone() };
            let endpoint = format!("{} · {host}:{}/{}", profile.engine.label(), profile.port, profile.database);
            ui::column()
                .gap(1)
                .child(ui::divider())
                .child(
                    ui::row()
                        .gap(1)
                        .child(ui::button(format!("open-saved-profile-{}", profile.id), label(&profile.name)).disabled(busy))
                        .children(entry.organization.pinned.then(|| ui::badge("Pinned").tone(Tone::Muted)))
                        .child(ui::text(format!("{} · {access}", profile.environment.label())).tone(Tone::Muted))
                        .children(entry.organization.group.as_deref().map(|group| ui::text(format!("Group · {}", label(group))).tone(Tone::Muted))),
                )
                .child(ui::text(label(&endpoint)).tone(Tone::Muted))
        }))
        .children((profiles.len() > VISIBLE_PROFILES).then(|| {
            let hidden = profiles.len() - VISIBLE_PROFILES;
            ui::column()
                .gap(1)
                .child(ui::divider())
                .child(ui::button("more-saved-profiles", format!("{hidden} more · Browse saved connections…")).disabled(busy))
        }))
}

fn navigator(ctx: &Context, workspace: &Workspace, busy: bool) -> Column {
    let query = workspace.object_search.trim().to_lowercase();
    let page = workspace.object_catalog.as_ref();
    let results: Vec<_> = page
        .map_or(workspace.objects.as_slice(), |page| page.objects.as_slice())
        .iter()
        .enumerate()
        .filter(|(_, object)| page.is_some() || query.is_empty() || object.label().to_lowercase().contains(&query) || object.kind.contains(&query))
        .collect();
    let blocked = busy || !workspace.changes.is_empty();
    let hint = (!workspace.changes.is_empty() && crate::compat::supports_hints(ctx)).then_some(LOCK_HINT);
    let mut nav = ui::column()
        .gap(1)
        .child({
            let input = ui::text_input("object-search", "Filter objects").value(&clip(&workspace.object_search, 256)).placeholder("Search tables and views");
            let input = if let Some(hint) = hint { input.hint(hint) } else { input };
            input.disabled(blocked)
        })
        .child(
            ui::row()
                .gap(1)
                .child(hint_button(ui::button("search-objects", if query.is_empty() { "Browse all" } else { "Search" }).disabled(blocked), hint))
                .children(
                    matches!(workspace.source, Source::Server(_)).then(|| hint_button(ui::button("search-schema", "Schema filter…").disabled(blocked), hint)),
                )
                .children(
                    crate::object_favorites::available(ctx, &workspace.source)
                        .then(|| hint_button(ui::button("object-favorites", "Favorites…").disabled(blocked), hint)),
                )
                .children(page.is_some().then(|| hint_button(ui::button("reset-object-search", "Reset").disabled(blocked), hint))),
        );
    if let Some(page) = page {
        let applied_query = (!page.query.is_empty() && page.query != workspace.object_search.trim()).then_some(page.query.as_str());
        let summary = match (page.schema.as_deref(), applied_query) {
            (Some(schema), Some(query)) => Some(format!("{schema} · {query}")),
            (Some(schema), None) => Some(schema.to_owned()),
            (None, Some(query)) => Some(query.to_owned()),
            (None, None) => None,
        };
        if let Some(summary) = summary {
            nav = nav.child(ui::text(label(&summary)).tone(Tone::Muted));
        }
    }
    if results.is_empty() {
        let message = if query.is_empty() && page.is_none() { "No visible tables or views" } else { "No matching objects" };
        nav = nav.child(ui::banner(message).tone(Tone::Muted));
    } else {
        let selection = if blocked { ui::Selection::None } else { ui::Selection::One };
        let tree = ui::tree("database-objects", "Database objects").selection(selection).children(results.into_iter().map(|(index, object)| {
            let detail = if workspace.object() == Some(object) { format!("Current · {}", object.kind) } else { object.kind.clone() };
            ui::tree(workspace.object_row_key(index), label(&object.label()))
                .icon(if object.kind == "table" { "list" } else { "list-tree" })
                .description(&detail)
        }));
        nav = nav.child(tree);
    }
    if let Some(page) = page {
        if page.has_previous() || page.more {
            nav = nav.child(
                ui::row()
                    .gap(1)
                    .child(hint_button(ui::button("search-previous", "Previous objects").disabled(blocked || !page.has_previous()), hint))
                    .child(hint_button(ui::button("search-next", "Next objects").disabled(blocked || !page.more), hint)),
            );
        }
    } else if workspace.more_objects {
        nav = nav.child(ui::badge("First 1,000 objects").tone(Tone::Muted));
    }
    nav
}

/// `failed` is `Some(error_shown)` after a failed action.
fn work_area(workspace: &Workspace, busy: bool, epoch: u64, failed: Option<bool>, api14: bool, sql_placeholder: &str) -> Column {
    let object = workspace.object();
    let object_title = || object.map_or_else(|| "Database".into(), |object| label(&object.label()));
    let title = match workspace.pane {
        Pane::Columns => format!("{} · Columns", object_title()),
        Pane::Definition => format!("{} · Definition", object_title()),
        Pane::Indexes => format!("{} · Indexes", object_title()),
        Pane::Constraints => format!("{} · Constraints", object_title()),
        Pane::Triggers => format!("{} · Triggers", object_title()),
        Pane::Query => "SQL editor".into(),
        Pane::SchemaDiff => "Schema comparison".into(),
        Pane::Migration | Pane::MigrationSql => "Schema migration preview".into(),
        Pane::Review => "Review changes".into(),
        Pane::Inspector => "Row inspector".into(),
        _ => object_title(),
    };
    let mut root = ui::column().gap(2).child(ui::heading(title, 2));
    let active_tone = |active| if active { Tone::Accent } else { Tone::Neutral };
    let schema_active = matches!(
        workspace.pane,
        Pane::Columns
            | Pane::Indexes
            | Pane::Constraints
            | Pane::Triggers
            | Pane::Definition
            | Pane::Relationships
            | Pane::Compare
            | Pane::SchemaDiff
            | Pane::Migration
            | Pane::MigrationSql
    );
    let mut actions = ui::row()
        .gap(1)
        .child(ui::button("data", "Data").tone(active_tone(matches!(workspace.pane, Pane::Data | Pane::Inspector))).disabled(busy || object.is_none()))
        .child(ui::button("query", "SQL").tone(active_tone(workspace.pane == Pane::Query)).disabled(busy))
        .child(ui::button("schema-actions", "Schema").icon("chevron-down").tone(active_tone(schema_active)).disabled(busy));
    if !workspace.changes.is_empty() {
        actions = actions.child(ui::button("review-edits", format!("Review ({})", workspace.changes.len())).tone(Tone::Warning).disabled(busy));
    }
    root = root.child(actions).child(ui::divider());
    match workspace.pane {
        Pane::Query => query_view(root, workspace, busy, epoch, api14, sql_placeholder),
        Pane::Review => review(root, workspace, busy),
        Pane::Inspector if let Some(inspection) = &workspace.inspection => crate::row_inspector::render(root, &inspection.details, inspection.selected, busy),
        Pane::Migration | Pane::MigrationSql => migration_view(root, workspace, busy, epoch),
        Pane::Compare if let Some(grid) = &workspace.grid => {
            let mut root = root.children((!workspace.definition.is_empty()).then(|| ui::text(&workspace.definition).tone(Tone::Muted)));
            if grid.rows.is_empty() {
                if let [_, _, current, comparison] = grid.columns.as_slice() {
                    root = root.child(ui::text(format!("{} ↔ {}", label(current), label(comparison))).tone(Tone::Muted));
                }
                return root.child(ui::text("No differences in the reported column metadata.").tone(Tone::Muted));
            }
            let title = format!("Column differences ({})", grid.rows.len());
            root = root.child(
                ui::row()
                    .gap(1)
                    .child(ui::heading(title, 3))
                    .child(ui::button(format!("copy-column-difference-{epoch}"), "Copy selected difference").disabled(busy || workspace.row.is_none())),
            );
            grid_view(root, grid, "Column differences", epoch, ui::Selection::One)
        }
        Pane::SchemaDiff if let Some(grid) = &workspace.grid => {
            let root = root.child(ui::text(&workspace.definition).tone(Tone::Muted));
            let root =
                if grid.more_rows { root.child(ui::text(format!("Showing the first {} differences.", grid.rows.len())).tone(Tone::Warning)) } else { root };
            grid_view(root, grid, "Schema differences", epoch, ui::Selection::None)
        }
        Pane::Relationships if let Some(grid) = &workspace.grid => {
            let controls = ui::row()
                .gap(1)
                .child(ui::heading("Foreign keys", 3))
                .children(
                    (!workspace.related_objects.is_empty())
                        .then(|| ui::button(format!("open-related-object-{epoch}"), "Open related object…").disabled(busy || !workspace.changes.is_empty())),
                )
                .child(ui::button(format!("copy-diagram-{epoch}"), "Copy diagram as Mermaid").disabled(busy || workspace.diagram.is_none()));
            let mut root = root.child(controls);
            if grid.rows.is_empty() {
                return if workspace.relationships_limited {
                    root.child(ui::banner("No foreign keys are visible. Some foreign-key details are hidden from the current account.").tone(Tone::Warning))
                } else {
                    root.child(ui::text("No visible foreign keys found for this object.").tone(Tone::Muted))
                };
            }
            if workspace.relationships_limited {
                root = root.child(ui::banner("Some foreign-key details are hidden from the current account.").tone(Tone::Warning));
            }
            if let Some(image) = &workspace.diagram_image {
                root = root.child(ui::image_bytes(image.svg.as_bytes(), &image.alt));
            }
            if grid.more_rows {
                root = root.child(ui::text(format!("Showing the first {} foreign keys.", grid.rows.len())).tone(Tone::Warning));
            }
            grid_view(root, grid, "Foreign keys", epoch, ui::Selection::None)
        }
        Pane::Data if object.is_none() && workspace.objects.is_empty() && workspace.object_catalog.is_none() => {
            root.child(ui::empty_state("No tables or views", "Run SQL to create one, or open another database."))
        }
        Pane::Data
            if object.is_some()
                && workspace.grid.is_none()
                && let Some(error_shown) = failed =>
        {
            root.child(
                ui::empty_state(
                    "Couldn't load data",
                    if error_shown { "The error is shown above. Check the connection, then try again." } else { "Check the connection, then try again." },
                )
                .child(ui::button("retry-data", "Retry").tone(Tone::Accent).disabled(busy)),
            )
        }
        Pane::Data if object.is_some() => data_view(root, workspace, busy, epoch, api14),
        Pane::Indexes | Pane::Constraints | Pane::Triggers if let Some(grid) = &workspace.grid => object_definitions_view(root, workspace, grid, busy, epoch),
        Pane::Definition if !workspace.definition.is_empty() => root.child(ui::code(clip(&workspace.definition, 16000)).language("sql")),
        Pane::Columns if let Some(grid) = &workspace.grid => grid_view(root, grid, "Columns", epoch, ui::Selection::None),
        _ if object.is_none() => root.child(ui::empty_state("No database object selected", "Choose an object or use SQL.")),
        _ => root,
    }
}

fn object_definitions_view(root: Column, workspace: &Workspace, grid: &Grid, busy: bool, epoch: u64) -> Column {
    let (kind, title, count_unit, inspect, empty, selected) = match workspace.pane {
        Pane::Indexes => ("index", "Indexes", "index key parts", "Index definition…", "indexes", crate::selected_index_name(workspace)),
        Pane::Constraints => ("constraint", "Constraints", "constraints", "Inspect constraint…", "constraints", crate::selected_constraint_name(workspace)),
        Pane::Triggers => ("trigger", "Triggers", "triggers", "Trigger definition…", "triggers", crate::selected_trigger_name(workspace)),
        _ => return root,
    };
    if grid.rows.is_empty() {
        return root.child(ui::text(format!("No visible {empty} found for this object.")).tone(Tone::Muted));
    }
    let blocked = busy || !workspace.changes.is_empty();
    let supports_definition = workspace.pane != Pane::Indexes || workspace.source.engine() != Engine::Mysql;
    let root = if supports_definition {
        root.child(ui::button(format!("inspect-{kind}-{epoch}"), inspect).disabled(blocked || selected.is_none()))
    } else {
        root.child(ui::text("Open Definition for the full table DDL.").tone(Tone::Muted))
    };
    let root = root.children(grid.more_rows.then(|| ui::text(format!("Showing the first {} {count_unit}.", grid.rows.len())).tone(Tone::Warning)));
    let selection = if supports_definition && !blocked { ui::Selection::One } else { ui::Selection::None };
    let root = grid_view(root, grid, title, epoch, selection);
    if let Some(definition) = &workspace.object_definition {
        let name = ui::heading(label(&definition.name), 3);
        if definition.sql.is_empty() {
            return root.child(name).child(ui::text(format!("No stored SQL definition for this {kind}.")).tone(Tone::Muted));
        }
        let copy_label = if workspace.pane == Pane::Constraints { "Copy definition" } else { "Copy SQL" };
        return root
            .child(
                ui::row()
                    .gap(1)
                    .child(name)
                    .children(definition.complete.then(|| ui::button(format!("copy-{kind}-definition-{epoch}"), copy_label).disabled(blocked))),
            )
            .children((!definition.complete).then(|| ui::text("Definition preview is incomplete.").tone(Tone::Warning)))
            .child(ui::code(clip(&definition.sql, 16_384)).language("sql"));
    }
    root
}

fn migration_view(root: Column, workspace: &Workspace, busy: bool, epoch: u64) -> Column {
    let (Some(migration), Some(grid)) = (&workspace.migration, &workspace.grid) else { return root };
    let viewing_sql = workspace.pane == Pane::MigrationSql;
    let count = match migration.statements {
        0 => "No statements generated".into(),
        1 => "1 statement for review".into(),
        count => format!("{count} statements for review"),
    };
    let mut root = root.child(ui::text(clip(&workspace.definition, 2000)).tone(Tone::Muted)).child(ui::text(count).tone(Tone::Muted));
    if migration.statements > 0 {
        root = root.child(
            ui::row()
                .gap(1)
                .child(
                    ui::button(if viewing_sql { "migration-review" } else { "migration-sql" }, if viewing_sql { "Review changes" } else { "View SQL" })
                        .disabled(busy),
                )
                .child(ui::button("copy-migration-sql", "Copy SQL").disabled(busy))
                .children((!migration.sqlite_steps.is_empty()).then(|| ui::button("validate-migration", "Test on SQLite snapshot").disabled(busy))),
        );
    }
    if migration.validated_snapshot {
        root = root.child(ui::text("Generated statements passed on a SQLite snapshot.").tone(Tone::Success));
    }
    if viewing_sql {
        const MAX_PREVIEW_CHARS: usize = 16_000;
        if migration.sql.chars().count() > MAX_PREVIEW_CHARS {
            root = root.child(ui::banner("SQL preview abbreviated. Copy SQL includes the full script.").tone(Tone::Warning));
        }
        root.child(ui::code(clip(&migration.sql, MAX_PREVIEW_CHARS)).language("sql"))
    } else if grid.rows.is_empty() {
        root.child(ui::empty_state("No schema differences", "The compared catalog objects match."))
    } else {
        if grid.more_rows {
            root = root.child(ui::banner(format!("Showing the first {} changes.", grid.rows.len())).tone(Tone::Warning));
        }
        grid_view(root, grid, "Schema migration changes", epoch, ui::Selection::None)
    }
}

fn feedback(mut root: Column, session: &Session) -> Column {
    if session.busy {
        let progress = ui::row().gap(1).child(ui::progress(crate::activity::progress_label(session.operation)));
        let cancel = session
            .active_query
            .as_ref()
            .map(|(_, label)| if session.cancelling { ui::button("cancel-query", "Cancelling…").disabled(true) } else { ui::button("cancel-query", *label) });
        root = root.child(progress.children(cancel));
    }
    if let Some(error) = &session.error {
        root = root.child(ui::row().gap(1).child(ui::banner(clip(error, 3500)).tone(Tone::Danger)).child(ui::button("dismiss-error", "Dismiss")));
    }
    if let Some(status) = &session.status {
        root = root.child(ui::row().gap(1).child(ui::icon("circle-check").tone(Tone::Success)).child(ui::text(clip(status, 3500)).tone(Tone::Success)));
    }
    root
}

fn query_view(root: Column, workspace: &Workspace, busy: bool, epoch: u64, api14: bool, sql_placeholder: &str) -> Column {
    let workspace_tabs = &workspace.queries;
    let tab = workspace_tabs.active();
    let collapsed = tab.editor_collapsed && tab.result.is_some();
    let editable = crate::query_tabs::editor_compatible(&tab.draft);
    let preview_limits = match (collapsed, workspace.query_row_limit, workspace.query_timeout_seconds) {
        (false, Some(rows), Some(seconds)) => Some(format!("Preview limits · {rows} rows · {seconds} s")),
        (false, Some(rows), None) => Some(format!("Preview row limit · {rows}")),
        (false, None, Some(seconds)) => Some(format!("Preview time limit · {seconds} s")),
        _ => None,
    };
    let mut root = root.child(
        ui::row()
            .gap(1)
            .children(workspace_tabs.tabs.iter().map(|item| crate::query_tab_bar::tab(item, item.id == tab.id, busy, api14)))
            .child(crate::query_tab_bar::new_tab_button(workspace_tabs, busy, api14))
            .child(crate::query_tab_bar::close_tab_button(workspace_tabs, busy, api14))
            .child(ui::button("query-actions", "Query").icon("chevron-down").disabled(busy))
            .children((!collapsed).then(|| ui::button("run", "Run SQL").icon("play").tone(Tone::Accent).disabled(busy || !editable)))
            .children(preview_limits.map(|limits| ui::text(limits).tone(Tone::Muted))),
    );
    let mut editor = ui::column().gap(2);
    if !collapsed {
        if let Some(issue) = workspace.draft_recovery_issue {
            editor = editor.child(ui::banner(issue).tone(Tone::Warning));
        }
        if editable {
            editor = editor
                .child(
                    ui::code_input(tab.editor_key(workspace.generation), "SQL statement")
                        .value(&tab.draft)
                        .placeholder(sql_placeholder)
                        .suggestions(sql_suggestions(workspace)),
                )
                .children(workspace.completion_catalog.is_loading().then(|| ui::text("Loading schema suggestions…").tone(Tone::Muted)));
        } else {
            editor = editor
                .child(
                    ui::banner(
                        "This statement is too long for the workspace editor or contains unsupported characters. Use the original SQL document to edit it.",
                    )
                    .tone(Tone::Muted),
                )
                .child(ui::code(clip(&tab.draft, crate::query_tabs::EDITOR_LIMIT)).language("sql"));
        }
    }
    root = root.child(editor);
    let Some(result) = &tab.result else { return root };
    let grid = &result.grid;
    let projection = tab.result_columns();
    let can_filter = !grid.columns.is_empty();
    let can_filter_columns = can_filter && result.mode == QueryMode::Run && !grid.rows.is_empty();
    let conditions: Vec<_> = tab
        .result_filters
        .iter()
        .filter(|condition| can_filter_columns && projection.is_none_or(|visible| visible.contains(&condition.column)))
        .filter_map(|condition| {
            let column = grid.columns.get(condition.column)?;
            let duplicate = grid.columns.iter().filter(|other| *other == column).nth(1).is_some();
            Some(crate::query_preview_filters::summary(condition, column, duplicate))
        })
        .collect();
    let displayed = if can_filter { tab.displayed_rows() } else { None };
    let shown = displayed.as_ref().map_or(grid.rows.len(), Vec::len);
    let mut summary = if can_filter && (!tab.result_filter.trim().is_empty() || !conditions.is_empty()) {
        let first = if grid.more_rows { "the first " } else { "" };
        format!("Matched {shown} of {first}{} preview rows", grid.rows.len())
    } else {
        match (result.mode, grid.more_rows, grid.rows.len()) {
            (crate::query_tabs::QueryMode::Explain, false, 1) => "1 plan step".into(),
            (crate::query_tabs::QueryMode::Explain, false, count) => format!("{count} plan steps"),
            (_, true, count) => format!("First {count} rows"),
            (_, false, 1) => "1 row returned".into(),
            (_, false, count) => format!("{count} rows returned"),
        }
    };
    match conditions.len() {
        0 => {}
        1 => summary.push_str(" · 1 condition"),
        count => summary.push_str(&format!(" · {count} conditions")),
    }
    if result.mode == QueryMode::Run && grid.more_rows {
        summary.push_str(" · Preview limit reached");
    }
    if let Some(elapsed_ms) = result.elapsed_ms {
        let label = match result.mode {
            crate::query_tabs::QueryMode::Run => "Preview",
            crate::query_tabs::QueryMode::Explain => "Plan",
        };
        let duration = match elapsed_ms {
            0 => "<1 ms".into(),
            1..=999 => format!("{elapsed_ms} ms"),
            _ => format!("{:.2} s", std::time::Duration::from_millis(elapsed_ms).as_secs_f64()),
        };
        summary = format!("{summary} · {label} in {duration}");
    }
    let heading = match (result.mode, &result.origin, result.matches_draft(&tab.draft)) {
        (QueryMode::Run, QueryOrigin::Statement, true) => "Query results",
        (QueryMode::Run, QueryOrigin::Statement, false) => "Results from previous statement",
        (QueryMode::Run, QueryOrigin::Selection(_), true) => "Selection results",
        (QueryMode::Run, QueryOrigin::Selection(_), false) => "Results from previous selection",
        (QueryMode::Run, QueryOrigin::Cursor(_), true) => "Statement at cursor",
        (QueryMode::Run, QueryOrigin::Cursor(_), false) => "Results from previous cursor statement",
        (QueryMode::Explain, _, true) => "Estimated query plan",
        (QueryMode::Explain, _, false) => "Plan from previous statement",
    };
    let selected = workspace.selected_query_rows.len();
    let summary = if selected > 0 { format!("{summary} · {selected} selected") } else { summary };
    let ordering = tab
        .result_sort
        .iter()
        .filter(|sort| projection.is_none_or(|visible| visible.contains(&sort.column)))
        .filter_map(|sort| {
            let column = grid.columns.get(sort.column)?;
            let name = label(column);
            let name =
                if grid.columns.iter().filter(|other| *other == column).nth(1).is_some() { format!("{name} (column {})", sort.column + 1) } else { name };
            let direction = if sort.descending { "Descending" } else { "Ascending" };
            Some(format!("{name} · {direction}"))
        })
        .collect::<Vec<_>>();
    let mut root = root
        .child(ui::divider())
        .child(
            ui::row()
                .gap(1)
                .child(ui::heading(heading, 3))
                .child(ui::text(summary).tone(Tone::Muted))
                .children(
                    can_filter.then(|| {
                        ui::button("toggle-query-result-search", if tab.has_result_find() { "Close find" } else { "Find" }).icon("search").disabled(busy)
                    }),
                )
                .child(ui::button("query-result-actions", "Results").icon("chevron-down").disabled(busy))
                .child(ui::button("toggle-query-editor", if collapsed { "Show SQL editor" } else { "Focus results" }).disabled(busy))
                .children((selected > 0).then(|| ui::button("query-selection-actions", "Selected Rows").icon("chevron-down").disabled(busy))),
        )
        .child(ui::column().children((can_filter && tab.has_result_find()).then(|| {
            ui::text_input(tab.filter_key(workspace.generation), "Find rows").value(&tab.result_filter).placeholder("Search visible columns").disabled(busy)
        })))
        .children((!ordering.is_empty()).then(|| ui::text(format!("Sorted by {}", ordering.join(", "))).tone(Tone::Muted)))
        .children((!conditions.is_empty()).then(|| ui::row().gap(1).children(conditions.into_iter().map(|condition| ui::badge(condition).tone(Tone::Muted)))));
    let inspected_row = workspace.selected_query_row();
    if let Some(((row, grid), column)) = inspected_row.zip(workspace.query_inspection_column)
        && let Some(inspector) = query_cell_inspector(grid, row, column, projection, busy)
    {
        root = root.child(inspector);
    }
    let selection = if shown == 0 { ui::Selection::None } else { ui::Selection::Many };
    projected_grid_view(root, grid, heading, epoch, selection, projection, displayed.as_deref(), true, Vec::new())
}

fn query_cell_inspector(grid: &Grid, row: usize, column: usize, projection: Option<&[usize]>, busy: bool) -> Option<Column> {
    use crate::query_inspector::{cell, cell_kind_label, copyable_text, visible_columns};

    const VISIBLE_LINES: usize = 8;
    if projection.is_some_and(|indices| !indices.contains(&column)) {
        return None;
    }
    let (name, value) = cell(grid, row, column)?;
    let fields = grid.rows[row].len().min(grid.columns.len());
    let visible_fields = visible_columns(grid, row, projection).count();
    let kind = if value.kind == CellKind::Text && value.text.is_empty() { "Empty text" } else { cell_kind_label(value.kind) };
    let copy_label = match value.kind {
        CellKind::Null | CellKind::Text => "Copy value",
        CellKind::Truncated | CellKind::Blob => "Copy preview",
    };
    let mut inspector = ui::column()
        .gap(1)
        .child(ui::divider())
        .child(
            ui::row()
                .gap(1)
                .child(ui::heading("Result cell", 3))
                .child(ui::text(label(name)))
                .child(ui::badge(kind).tone(Tone::Muted))
                .children((fields > 1).then(|| ui::text(format!("Column {} of {fields}", column + 1)).tone(Tone::Muted))),
        )
        .child(
            ui::row()
                .gap(1)
                .child(ui::button("inspect-query-cell-column", "Choose column…").disabled(busy || visible_fields <= 1))
                .child(ui::button("copy-query-cell", copy_label).disabled(busy || copyable_text(value).is_none()))
                .child(ui::button("close-query-inspection", "Close inspector").disabled(busy)),
        );
    if value.text.is_empty() || value.kind == CellKind::Null {
        return Some(inspector);
    }
    let preview = crate::row_inspector::visible_preview(&value.text);
    let end = preview.text.match_indices('\n').nth(VISIBLE_LINES - 1).map_or(preview.text.len(), |(index, _)| index + 1);
    if end < preview.text.len() {
        inspector = inspector.child(ui::text("Showing the first 8 lines. Copy keeps the full cached text.").tone(Tone::Muted));
    } else if preview.clipped {
        inspector = inspector.child(ui::text("Display shortened. Copy keeps the full cached text.").tone(Tone::Muted));
    }
    if preview.escaped {
        inspector = inspector.child(ui::text("Control or direction characters are escaped in this preview.").tone(Tone::Muted));
    }
    Some(inspector.child(ui::code(&preview.text[..end])))
}

fn sql_suggestions(workspace: &Workspace) -> impl Iterator<Item = ui::CodeSuggestion> + '_ {
    crate::sql_completion::candidates(
        workspace.source.engine(),
        &workspace.objects,
        workspace.object(),
        &workspace.known_columns,
        workspace.completion_catalog.metadata(),
    )
    .map(|(label, replacement)| ui::CodeSuggestion::new(label, replacement))
}

fn data_view(root: Column, workspace: &Workspace, busy: bool, epoch: u64, api14: bool) -> Column {
    let Some(grid) = &workspace.grid else { return root };
    let projection = workspace.data_column_indices(grid);
    let displayed = workspace.filtered_data_rows(grid, projection.as_deref());
    let shown = displayed.as_ref().map_or(grid.rows.len(), Vec::len);
    let selected = workspace.selected_data_rows.len();
    let range = if grid.rows.is_empty() {
        if workspace.browse.filters.is_empty() { "0 rows".to_string() } else { "0 matching rows".to_string() }
    } else {
        format!("Rows {}–{}", workspace.page * PAGE_SIZE + 1, workspace.page * PAGE_SIZE + grid.rows.len())
    };
    let controls = ui::row()
        .gap(1)
        .child(ui::button("add-filter", "Filter…").icon("list-filter").disabled(busy))
        .child(ui::button("add-sort", "Sort…").disabled(busy))
        .child(ui::button("toggle-data-find", if workspace.data_find.is_some() { "Close find" } else { "Find on page" }).disabled(busy))
        .children(crate::query_object_available(workspace).then(|| {
            let choose_options = !workspace.browse.is_empty() || workspace.columns_for_visible_export().is_some();
            let title = if choose_options { "SELECT draft…" } else { "SELECT draft" };
            ui::button("query-object", title).disabled(busy || !workspace.changes.is_empty() || workspace.queries.check_can_open().is_err())
        }))
        .child(ui::button("data-actions", "Data Actions").icon("chevron-down").disabled(busy));
    let has_draft = workspace.object().is_some_and(|object| workspace.insert_drafts.contains_key(object));
    let controls = controls.children(has_draft.then(|| ui::badge("Unsaved row draft").tone(Tone::Muted)));
    let mut root = root.child(controls).children(crate::row_actions::toolbar(workspace, busy, api14)).children(
        workspace
            .data_find
            .as_deref()
            .map(|term| ui::text_input(workspace.data_find_key(), "Find on page").value(term).placeholder("Find text in visible columns").disabled(busy)),
    );
    if !workspace.browse.is_empty() {
        let filter_badges = workspace.browse.filters.iter().map(|filter| ui::badge(label(&filter.summary())).tone(Tone::Muted));
        let sort_badges = workspace.browse.sorts.iter().enumerate().map(|(index, sort)| {
            let summary =
                if workspace.browse.sorts.len() == 1 { format!("Sort by {}", sort.summary()) } else { format!("Sort {} · {}", index + 1, sort.summary()) };
            ui::badge(label(&summary)).tone(Tone::Muted)
        });
        root = root.child(ui::row().gap(1).children(filter_badges.chain(sort_badges)));
    }
    let page_number = workspace.page + 1;
    let mut page_summary = format!("Page {page_number} · {range}");
    if displayed.is_some() {
        page_summary.push_str(&format!(" · {shown} of {} rows match", grid.rows.len()));
    }
    if selected > 0 {
        page_summary.push_str(&format!(" · {selected} selected"));
    }
    let can_jump = workspace.page > 0 || grid.more_rows || workspace.row_count.is_some_and(|count| count > PAGE_SIZE as u64);
    let footer = ui::row()
        .gap(1)
        .child(ui::text(page_summary).tone(Tone::Muted))
        .child(ui::button("previous", "Previous").disabled(workspace.page == 0 || busy))
        .child(ui::button("next", "Next").disabled(!grid.more_rows || workspace.page >= MAX_DATA_PAGE_INDEX || busy))
        .child(ui::button("jump-page", "Go to page…").disabled(!can_jump || busy))
        .children(workspace.row_count.map(|count| {
            let matching = if workspace.browse.filters.is_empty() { "" } else { " matching" };
            let noun = if count == 1 { "row" } else { "rows" };
            ui::text(format!("Last count · {count}{matching} {noun}")).tone(Tone::Muted)
        }));
    let selection = if shown == 0 { ui::Selection::None } else { ui::Selection::Many };
    let actions = if api14 { crate::row_actions::declared(workspace) } else { Vec::new() };
    let root = projected_grid_view(root, grid, "Table data", epoch, selection, projection.as_deref(), displayed.as_deref(), true, actions);
    root.children(projection.as_ref().is_some_and(Vec::is_empty).then(|| ui::button("reset-columns", "Show all columns").disabled(busy))).child(footer)
}

fn import_review(root: Column, workspace: &Workspace, pending: &crate::transfer::PendingImport, busy: bool, epoch: u64) -> Column {
    let destination = workspace.object().map_or_else(String::new, |object| format!("{} · {}", workspace.source.name(), object.label()));
    let kind = pending.format.label();
    let apply = match pending.format {
        crate::transfer::ImportFormat::Csv => "apply-import-csv",
        crate::transfer::ImportFormat::JsonLines => "apply-import-jsonl",
    };
    let mut root = root
        .child(ui::banner("Finish or cancel the import to continue.").tone(Tone::Warning))
        .child(ui::heading(format!("Review {kind} import"), 2))
        .child(ui::text(format!("{} → {}", clip(&pending.path, 240), clip(&destination, 240))))
        .child(ui::text(count_label(pending.result.rows, pending.result.fields.len())).tone(Tone::Muted))
        .child(
            ui::row()
                .gap(1)
                .child(ui::button(apply, "Import and commit…").tone(Tone::Accent).disabled(busy || pending.outcome_unconfirmed))
                .child(ui::button("cancel-import", if pending.outcome_unconfirmed { "Close review" } else { "Cancel import" }).disabled(busy)),
        );
    if pending.outcome_unconfirmed {
        root = root.child(ui::banner("Commit outcome is unknown. Close the review and inspect the table before importing again.").tone(Tone::Warning));
    }
    if pending.result.rows > 20 {
        root = root.child(ui::text("Preview shows the first 20 rows. Import applies the entire file.").tone(Tone::Muted));
    }
    if let Some(grid) = &pending.result.preview {
        root = grid_view(root, grid, &format!("{kind} import preview"), epoch, ui::Selection::None);
    }
    root
}

fn count_label(rows: usize, columns: usize) -> String {
    format!("{rows} {} · {columns} {}", if rows == 1 { "row" } else { "rows" }, if columns == 1 { "column" } else { "columns" })
}

pub(crate) fn review_sql(updates: &[crate::driver::Update]) -> String {
    use std::fmt::Write as _;
    let mut source = String::new();
    for update in updates {
        if let Some(guard) = &update.guard {
            let args = serde_json::to_string(&guard.args).unwrap_or_default();
            let original = serde_json::to_string(&guard.original).unwrap_or_default();
            let _ = writeln!(source, "-- Verify stored values before applying\n{};\n-- Bound values: {args}\n-- Expected values: {original}", guard.sql);
        }
        let args = serde_json::to_string(&update.args).unwrap_or_default();
        let _ = writeln!(source, "{};\n-- Bound values: {args}\n", update.sql);
    }
    source
}

const REVIEW_ROWS: usize = 200;

fn review(root: Column, workspace: &Workspace, busy: bool) -> Column {
    let source = review_sql(&workspace.updates);
    let mut root = root.child(ui::heading(format!("Staged changes ({})", workspace.changes.len()), 3));
    if workspace.changes.iter().any(|change| matches!(change, Change::Insert { .. } | Change::Delete { .. })) {
        root = root.child(ui::text("Database defaults, triggers and foreign-key actions run when the batch is applied.").tone(Tone::Muted));
    }
    if workspace.apply_unconfirmed {
        root = root.child(ui::banner("Commit outcome unknown. Check the table before discarding this batch or staging new changes.").tone(Tone::Warning));
    }
    let readable = crate::change_review::rows(&workspace.changes);
    let shown = readable.len().min(REVIEW_ROWS);
    root = root.child(ui::table("review-rows", "Staged changes", ["Change", "Row", "Column", "Was", "Now"]).selection(ui::Selection::None).children(
        readable.iter().take(shown).enumerate().map(|(index, row)| {
            ui::row().key(index.to_string()).children([row.op, &row.key, &row.column, &row.old, &row.new].map(|text| ui::text(clip(text, 120))))
        }),
    ));
    if readable.len() > shown {
        root = root.child(ui::text(format!("Showing the first {shown} of {} changed values. The SQL below lists them all.", readable.len())).tone(Tone::Muted));
    }
    root.child(ui::heading("SQL", 3)).child(ui::code(clip(&source, 24_000)).language("sql")).child(
        ui::row()
            .gap(1)
            .child(ui::button("apply", "Review and apply…").tone(Tone::Accent).disabled(busy || workspace.apply_unconfirmed))
            .child(ui::button("refresh-change-plan", "Refresh plan").disabled(busy || workspace.apply_unconfirmed))
            .child(ui::button("remove-staged-change", "Remove staged change…").disabled(busy || workspace.apply_unconfirmed))
            .child(ui::button("discard", "Discard staged changes").tone(Tone::Danger).disabled(busy)),
    )
}

fn grid_view(root: Column, grid: &Grid, title: &str, epoch: u64, selection: ui::Selection) -> Column {
    projected_grid_view(root, grid, title, epoch, selection, None, None, false, Vec::new())
}

/// `values` marks a grid of stored values (table data, query results), where an empty string is shown as `‹empty›`; in metadata grids an empty cell means "none".
#[allow(clippy::too_many_arguments)]
fn projected_grid_view(
    mut root: Column,
    grid: &Grid,
    title: &str,
    epoch: u64,
    selection: ui::Selection,
    projection: Option<&[usize]>,
    row_order: Option<&[usize]>,
    values: bool,
    row_actions: Vec<ui::Choice>,
) -> Column {
    if grid.columns.is_empty() {
        return root.child(ui::text("No columns returned.").tone(Tone::Muted));
    }
    if projection.is_some_and(<[usize]>::is_empty) {
        return root.child(ui::text("Choose columns to display this page.").tone(Tone::Muted));
    }
    let visible = |index| projection.is_none_or(|indices| indices.contains(&index));
    let columns = grid.columns.iter().enumerate().filter(|(index, _)| visible(*index));
    let preview_count = grid.columns.len();
    let visible_count = columns.clone().count();
    if visible_count < preview_count || grid.hidden_columns > 0 {
        let mut message = match (visible_count < preview_count, grid.hidden_columns > 0) {
            (true, true) => format!("Showing {visible_count} of {preview_count} preview columns."),
            (true, false) => format!("Showing {visible_count} of {preview_count} columns."),
            (false, _) => format!("Showing {preview_count} columns."),
        };
        if grid.hidden_columns > 0 {
            message.push_str(&format!(" {} more available through SQL.", grid.hidden_columns));
        }
        root = root.child(ui::text(message).tone(Tone::Muted));
    }
    let original_order = row_order.is_none().then_some(0..grid.rows.len()).into_iter().flatten();
    let indices = row_order.into_iter().flatten().copied().chain(original_order);
    let table = ui::table(format!("grid-{epoch}"), title, columns.clone().map(|(_, name)| label(name))).selection(selection);
    let table = if row_actions.is_empty() { table } else { table.row_actions(row_actions) };
    let table = table.children(indices.filter_map(|index| grid.rows.get(index).map(|cells| (index, cells))).map(|(index, cells)| {
        ui::row().key(index.to_string()).children(columns.clone().map(|(column, _)| -> ui::Node {
            let Some(cell) = cells.get(column) else { return ui::text("—").tone(Tone::Muted).into() };
            match cell.kind {
                CellKind::Text if values && cell.text.is_empty() => ui::text("‹empty›").tone(Tone::Muted).into(),
                CellKind::Text | CellKind::Truncated => ui::text(grid_cell_text(cell)).into(),
                CellKind::Null => {
                    ui::row().gap(1).child(ui::icon("circle-slash-2").tone(Tone::Muted).label("SQL NULL")).child(ui::text("NULL").tone(Tone::Muted)).into()
                }
                CellKind::Blob => ui::text(grid_cell_text(cell)).tone(Tone::Muted).into(),
            }
        }))
    }));
    root = root.child(table);
    if row_order.is_some_and(<[usize]>::is_empty) {
        root = root.child(ui::text("No preview rows match this filter.").tone(Tone::Muted));
    } else if grid.rows.is_empty() {
        root = root.child(ui::text("No rows to display.").tone(Tone::Muted));
    }
    root
}

pub(crate) fn grid_cell_text(cell: &Cell) -> String {
    match cell.kind {
        CellKind::Text | CellKind::Truncated => clip(&cell.text, 240),
        CellKind::Null => "NULL".into(),
        CellKind::Blob => format!("BLOB · {}", clip(&cell.text, 128)),
    }
}

fn clip(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let mut visible: String = chars.by_ref().take(max).map(|c| if c.is_control() && !matches!(c, '\t' | '\r' | '\n') { '�' } else { c }).collect();
    if chars.next().is_some() {
        visible.pop();
        visible.push('…');
    }
    visible
}

pub(crate) fn label(text: &str) -> String {
    let visible = clip(text, 180).replace(
        |c: char| c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{061C}' | '\u{FEFF}' | '\u{00AD}'),
        "�",
    );
    if visible.trim().is_empty() { "(unnamed)".into() } else { visible }
}
