use std::collections::BTreeMap;

use codeyard_extension::prelude::*;
use serde::{Deserialize, Serialize};

use crate::BrowseOptions;
use crate::driver::{self, Cell, CellKind, Grid, InspectedColumn, Object, Request, Source};

const MAX_PREVIEW_CSV_BYTES: usize = 4 * 1024 * 1024;
const MAX_PREVIEW_CSV_ROWS: usize = driver::MAX_QUERY_PREVIEW_ROWS as usize;
const MAX_PREVIEW_CSV_ENCODED_BYTES: usize = 8 * 1024 * 1024 - 64 * 1024;

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct TransferResult {
    pub rows: usize,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default)]
    pub digest: String,
    pub preview: Option<Grid>,
}

#[derive(Serialize)]
pub(crate) struct Transfer<'a> {
    path: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    reviewed_digest: &'a str,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    columns: &'a [String],
}

impl<'a> Transfer<'a> {
    pub(crate) fn file(path: &'a str) -> Self {
        Self { path, reviewed_digest: "", columns: &[] }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PendingImport {
    pub path: String,
    root: String,
    pub format: ImportFormat,
    pub outcome_unconfirmed: bool,
    pub result: TransferResult,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ImportFormat {
    Csv,
    JsonLines,
}

impl ImportFormat {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::JsonLines => "JSON Lines",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Csv => ".csv",
            Self::JsonLines => ".jsonl",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ExportFormat {
    Csv,
    JsonLines,
}

impl ExportFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::JsonLines => "JSON Lines",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Csv => ".csv",
            Self::JsonLines => ".jsonl",
        }
    }
}

pub(crate) async fn export(
    ctx: &Context,
    source: &Source,
    object: &Object,
    browse: Option<&BrowseOptions>,
    columns: Option<&[String]>,
    format: ExportFormat,
) -> Result<Option<(String, usize)>> {
    let suggested: String = object.name.chars().take(80).map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' }).collect();
    let (operation, suffix) = match (format, columns.is_some(), browse.is_some()) {
        (ExportFormat::Csv, true, _) => ("export-visible-csv", "-columns"),
        (ExportFormat::JsonLines, true, _) => ("export-visible-jsonl", "-columns"),
        (ExportFormat::Csv, false, false) => ("export-csv", ""),
        (ExportFormat::JsonLines, false, false) => ("export-jsonl", ""),
        (ExportFormat::Csv, false, true) => ("export-matching-csv", "-view"),
        (ExportFormat::JsonLines, false, true) => ("export-matching-jsonl", "-view"),
    };
    let request = Request::new(operation).object(object);
    let request = if let Some(browse) = browse { request.browse(browse) } else { request };
    export_request(ctx, source, request, format!("{suggested}{suffix}{}", format.suffix()), format, columns.unwrap_or_default()).await
}

pub(crate) async fn export_query(
    ctx: &Context,
    source: &Source,
    statement: &str,
    values: Option<&crate::query_parameters::Bindings>,
    format: ExportFormat,
) -> Result<Option<(String, usize)>> {
    let operation = match format {
        ExportFormat::Csv => "export-query-csv",
        ExportFormat::JsonLines => "export-query-jsonl",
    };
    export_request(ctx, source, Request::new(operation).sql(statement).parameters(values), format!("query-results{}", format.suffix()), format, &[]).await
}

pub(crate) async fn export_preview_csv(ctx: &Context, source: &Source, csv: &str, rows: usize, filename: &str) -> Result<Option<(String, usize)>> {
    if csv.is_empty() {
        return Err(Error::Invalid("The preview has no columns to export.".into()));
    }
    if csv.len() > MAX_PREVIEW_CSV_BYTES || rows > MAX_PREVIEW_CSV_ROWS {
        return Err(Error::Invalid(format!("CSV preview exports are limited to {MAX_PREVIEW_CSV_ROWS} rows and 4 MiB.")));
    }
    if serde_json::to_vec(csv)?.len() > MAX_PREVIEW_CSV_ENCODED_BYTES {
        return Err(Error::Invalid("The CSV preview is too large for the workspace export request.".into()));
    }
    let destination = crate::query_files::choose_destination(ctx, Some(source), ".csv", "New workspace-relative CSV preview path", filename.into()).await?;
    let Some(destination) = destination else { return Ok(None) };
    destination.check_current(ctx)?;
    driver::export_query_preview_csv(ctx, &destination.root, &destination.path, csv, rows).await?;
    Ok(Some((destination.path, rows)))
}

async fn export_request(
    ctx: &Context,
    source: &Source,
    request: Request<'_>,
    suggested: String,
    format: ExportFormat,
    columns: &[String],
) -> Result<Option<(String, usize)>> {
    let Some((root, path)) = export_destination(ctx, source, suggested, &format!("New {} path", format.label()), format.suffix()).await? else {
        return Ok(None);
    };
    let request = request.transfer(Transfer { path: &path, reviewed_digest: "", columns }, &root);
    let result = driver::run(ctx, source, request).await?.transfer.ok_or_else(|| Error::Other("The driver did not confirm the export.".into()))?;
    Ok(Some((path, result.rows)))
}

pub(crate) async fn export_field(
    ctx: &Context,
    source: &Source,
    object: &Object,
    row: &BTreeMap<String, Cell>,
    field: &InspectedColumn,
) -> Result<Option<(String, u64)>> {
    let (description, suffix) = match field.kind {
        CellKind::Text => ("Path for current UTF-8 value", ".txt"),
        CellKind::Blob => ("Path for current raw binary value", ".bin"),
        _ => return Ok(None),
    };
    let suggested = crate::row_inspector::suggested_field_filename(field);
    let Some((root, path)) = export_destination(ctx, source, suggested, description, suffix).await? else { return Ok(None) };
    let request = Request::new("export-field")
        .object(object)
        .row(row)
        .field(&field.name, field.kind)
        .transfer(Transfer { path: &path, reviewed_digest: "", columns: &[] }, &root);
    let result = driver::run(ctx, source, request).await?.field_export.ok_or_else(|| Error::Other("The driver did not confirm the field export.".into()))?;
    Ok(Some((path, result.bytes)))
}

async fn export_destination(ctx: &Context, source: &Source, suggested: String, description: &str, suffix: &str) -> Result<Option<(Uri, String)>> {
    let Some(root) = choose_root(ctx, source).await? else { return Ok(None) };
    let options = InputOptions { prompt: Some(format!("{description} relative to {}", root_label(&root))), value: Some(suggested), ..Default::default() };
    let Some(path) = ctx.input(options).await? else { return Ok(None) };
    check_path(&path, suffix)?;
    Ok(Some((root, path)))
}

pub(crate) async fn preview(ctx: &Context, source: &Source, object: &Object, format: ImportFormat) -> Result<Option<PendingImport>> {
    let Some(root) = choose_root(ctx, source).await? else { return Ok(None) };
    let prefix = format!("{}/", root.trim_end_matches('/'));
    let suffix = format.suffix();
    let glob = format!("**/*{suffix}");
    let mut files: Vec<_> = ctx
        .find_files(&glob, 500)
        .await?
        .into_iter()
        .filter_map(|uri| {
            let path = uri.strip_prefix(&prefix)?.to_owned();
            check_path(&path, suffix).ok()?;
            Some((path, uri))
        })
        .collect();
    files.sort_unstable();
    if files.is_empty() {
        return Err(Error::NotFound(format!("Add a {} file to the selected workspace folder.", format.label())));
    }
    let items = files.iter().map(|(path, _)| PickItem { label: crate::view::label(path), ..Default::default() });
    let options = PickOptions { title: Some(format!("Choose a {} file in {}", format.label(), root_label(&root))), ..Default::default() };
    let Some(index) = ctx.quick_pick(items, options).await? else { return Ok(None) };
    let Some((path, uri)) = files.into_iter().nth(index) else { return Ok(None) };
    ctx.stat(&uri).await?;
    let operation = match format {
        ImportFormat::Csv => "preview-import-csv",
        ImportFormat::JsonLines => "preview-import-jsonl",
    };
    let request = Request::new(operation).object(object).transfer(Transfer { path: &path, reviewed_digest: "", columns: &[] }, &root);
    let result = driver::run(ctx, source, request).await?.transfer.ok_or_else(|| missing_result(format))?;
    Ok(Some(PendingImport { path, root, format, outcome_unconfirmed: false, result }))
}

pub(crate) async fn apply(ctx: &Context, source: &Source, object: &Object, pending: &PendingImport) -> std::result::Result<usize, driver::RequestFailure> {
    ctx.stat(&format!("{}/{}", pending.root.trim_end_matches('/'), pending.path)).await?;
    let spec = Transfer { path: &pending.path, reviewed_digest: &pending.result.digest, columns: &[] };
    let operation = match pending.format {
        ImportFormat::Csv => "import-csv",
        ImportFormat::JsonLines => "import-jsonl",
    };
    let request = Request::new(operation).object(object).transfer(spec, &pending.root);
    let response = driver::run_with_outcome(ctx, source, request).await?;
    let result = response.transfer.ok_or_else(|| driver::RequestFailure::OutcomeUnknown(missing_result(pending.format)))?;
    if result.rows != pending.result.rows {
        return Err(driver::RequestFailure::OutcomeUnknown(Error::Other("The committed row count does not match the import review.".into())));
    }
    Ok(result.rows)
}

pub(crate) async fn choose_root(ctx: &Context, source: &Source) -> Result<Option<Uri>> {
    if let Source::File { root, .. } = source {
        return Ok(Some(root.clone()));
    }
    choose_workspace_root(ctx).await
}

pub(crate) async fn choose_workspace_root(ctx: &Context) -> Result<Option<Uri>> {
    let roots = ctx.folders();
    match roots.as_slice() {
        [] => Err(Error::NotFound("Open a workspace folder to transfer files.".into())),
        [root] => Ok(Some(root.clone())),
        _ => {
            let items = roots.iter().map(|root| PickItem { label: root_label(root), detail: Some(driver::path(root).into()), picked: false });
            let options = PickOptions { title: Some("Choose a workspace folder for the transfer".into()), ..Default::default() };
            Ok(ctx.quick_pick(items, options).await?.and_then(|index| roots.into_iter().nth(index)))
        }
    }
}

pub(crate) fn check_path(path: &str, suffix: &str) -> Result<()> {
    if path.len() > 512 || !path.ends_with(suffix) || path.contains(['\\', ':', '\0']) || path.split('/').any(|part| part.is_empty() || part.starts_with('.')) {
        return Err(Error::Invalid(format!("Enter a workspace-relative path ending in {suffix}.")));
    }
    Ok(())
}

fn root_label(uri: &str) -> String {
    crate::view::label(driver::path(uri).trim_end_matches('/').rsplit('/').next().unwrap_or(uri))
}

fn missing_result(format: ImportFormat) -> Error {
    Error::Other(format!("The driver did not return a {} transfer result.", format.label()))
}

#[derive(Debug, Deserialize)]
pub(crate) struct FileWriteResult {
    bytes: u64,
    #[serde(default)]
    pub verified: bool,
}

pub(crate) async fn backup_destination(ctx: &Context, source: &Source, verified: bool) -> Result<Option<String>> {
    let root = backup_root(ctx, source)?;
    let stem = source.name().rsplit_once('.').map_or(source.name(), |(stem, _)| stem);
    let suggested: String = stem.chars().take(80).map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' }).collect();
    let kind = if verified { "verified backup" } else { "backup" };
    let options = InputOptions {
        prompt: Some(format!("New {kind} path relative to {}", root_label(root))),
        value: Some(format!("{suggested}-{}.sqlite3", kind.replace(' ', "-"))),
        ..Default::default()
    };
    let Some(path) = ctx.input(options).await? else { return Ok(None) };
    backup_root(ctx, source)?;
    check_backup_path(&path)?;
    Ok(Some(path))
}

pub(crate) async fn backup(ctx: &Context, source: &Source, path: &str, verified: bool) -> Result<u64> {
    let root = backup_root(ctx, source)?;
    check_backup_path(path)?;
    let operation = if verified { "backup-sqlite-verified" } else { "backup-sqlite" };
    let request = Request::new(operation).transfer(Transfer::file(path), root);
    let result = driver::run(ctx, source, request).await?.backup.ok_or_else(|| Error::Other("The driver did not return a SQLite backup result.".into()))?;
    if verified && !result.verified {
        return Err(Error::Other("The driver did not confirm the SQLite backup integrity check.".into()));
    }
    Ok(result.bytes)
}

fn backup_root<'a>(ctx: &Context, source: &'a Source) -> Result<&'a str> {
    let Source::File { root, remote, host_id, .. } = source else {
        return Err(Error::Invalid("Open a SQLite file to create an online backup.".into()));
    };
    if *remote != ctx.env().remote || *host_id != ctx.workspace_host_id() {
        return Err(Error::Invalid("Open this SQLite file again on the current workspace host.".into()));
    }
    if !ctx.folders().iter().any(|folder| folder == root) {
        return Err(Error::Invalid("The SQLite file's workspace folder is no longer open.".into()));
    }
    Ok(root)
}

fn check_backup_path(path: &str) -> Result<()> {
    if path.len() > 512
        || ![".db", ".sqlite", ".sqlite3"].iter().any(|extension| path.ends_with(extension))
        || path.contains(['\\', ':', '\0'])
        || path.split('/').any(|part| part.is_empty() || part.starts_with('.'))
    {
        return Err(Error::Invalid("Enter a workspace-relative backup path ending in .db, .sqlite or .sqlite3.".into()));
    }
    Ok(())
}
