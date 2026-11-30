use codeyard_extension::prelude::{Context, Error, InputOptions, PickItem, PickOptions, Result};

use crate::driver::Source;
use crate::query_tabs::{EDITOR_LIMIT, editor_compatible};
use crate::saved_file_scope::FileScope;
use crate::{transfer, view};

const SQL_SUFFIX: &str = ".sql";
const MAX_FILE_BYTES: usize = EDITOR_LIMIT * 4;
const MAX_QUERY_NAME_CHARS: usize = 80;

pub(crate) struct Imported {
    pub suggested_name: String,
    pub sql: String,
    file: SelectedFile,
}

impl Imported {
    pub(crate) fn check_current(&self, ctx: &Context) -> Result<()> {
        self.file.check_current(ctx)
    }
}

pub(crate) struct SelectedFile {
    relative_path: String,
    root: String,
    uri: String,
    host_id: Option<String>,
}

impl SelectedFile {
    pub(crate) fn check_current(&self, ctx: &Context) -> Result<()> {
        FileScope { root: &self.root, uri: &self.uri, host_id: self.host_id.as_deref() }.check_current(ctx)
    }
}

pub(crate) struct ReadOptions {
    pub suffix: &'static str,
    pub kind: &'static str,
    pub title: &'static str,
    pub placeholder: &'static str,
    pub max_bytes: usize,
    pub limit_error: fn() -> Error,
}

pub(crate) struct Destination {
    pub root: String,
    pub path: String,
    host_id: Option<String>,
    suffix: &'static str,
}

impl Destination {
    pub(crate) fn check_current(&self, ctx: &Context) -> Result<()> {
        transfer::check_path(&self.path, self.suffix)?;
        if self.path.chars().any(char::is_control) {
            return Err(Error::Invalid("Enter the file path on one line.".into()));
        }
        let uri = format!("{}{}", root_prefix(&self.root), self.path);
        FileScope { root: &self.root, uri: &uri, host_id: self.host_id.as_deref() }.check_current(ctx)
    }
}

pub(crate) fn available(ctx: &Context, source: &Source) -> bool {
    match source {
        Source::File { .. } => FileScope::from_source(ctx, source).is_some(),
        Source::Server(_) => workspace_available(ctx),
    }
}

pub(crate) fn workspace_available(ctx: &Context) -> bool {
    workspace_host(ctx).is_ok() && !ctx.folders().is_empty()
}

pub(crate) async fn import(ctx: &Context, source: &Source) -> Result<Option<Imported>> {
    let imported = read_sql_file(ctx, source, "Choose a SQL file to save as a query").await?;
    if imported.as_ref().is_some_and(|file| file.sql.trim().is_empty()) {
        return Err(Error::Invalid("The SQL file is empty.".into()));
    }
    Ok(imported)
}

pub(crate) async fn open_draft(ctx: &Context, source: &Source) -> Result<Option<Imported>> {
    read_sql_file(ctx, source, "Choose a SQL file to open in a new tab").await
}

async fn read_sql_file(ctx: &Context, source: &Source, title: &'static str) -> Result<Option<Imported>> {
    let options =
        ReadOptions { suffix: SQL_SUFFIX, kind: "SQL file", title, placeholder: "Search SQL files", max_bytes: MAX_FILE_BYTES, limit_error: file_limit };
    let Some((file, bytes)) = read_selected(ctx, Some(source), options).await? else { return Ok(None) };
    let sql = decode(bytes)?;
    let basename = file.relative_path.rsplit('/').next().unwrap_or(&file.relative_path);
    let name = basename.strip_suffix(SQL_SUFFIX).unwrap_or(basename);
    let suggested_name: String = view::label(name).trim().chars().take(MAX_QUERY_NAME_CHARS).collect();
    let suggested_name = if suggested_name.is_empty() { "Imported query".into() } else { suggested_name };
    Ok(Some(Imported { suggested_name, sql, file }))
}

pub(crate) async fn read_selected(ctx: &Context, source: Option<&Source>, options: ReadOptions) -> Result<Option<(SelectedFile, Vec<u8>)>> {
    let Some((root, host_id)) = choose_root(ctx, source).await? else { return Ok(None) };
    let prefix = root_prefix(&root);
    let files = ctx.find_files(&format!("**/*{}", options.suffix), 500).await?;
    check_workspace(ctx, &root, host_id.as_deref())?;
    let mut candidates: Vec<_> = files
        .iter()
        .filter_map(|uri| {
            let relative = uri.strip_prefix(&prefix)?;
            transfer::check_path(relative, options.suffix).ok()?;
            FileScope { root: &root, uri, host_id: host_id.as_deref() }.validate().ok()?;
            Some((relative, uri))
        })
        .collect();
    candidates.sort_unstable_by_key(|(relative, _)| *relative);
    candidates.dedup_by_key(|(relative, _)| *relative);
    if candidates.is_empty() {
        return Err(Error::NotFound(format!("No {}s were found in the selected workspace folder.", options.kind)));
    }
    let items = candidates.iter().map(|(relative, _)| PickItem {
        label: view::label(relative.rsplit('/').next().unwrap_or(relative)),
        detail: Some(view::label(relative)),
        picked: false,
    });
    let picker = PickOptions { title: Some(options.title.into()), placeholder: Some(options.placeholder.into()), ..Default::default() };
    let Some((relative, uri)) = ctx.quick_pick(items, picker).await?.and_then(|index| candidates.get(index).copied()) else { return Ok(None) };
    let selected = FileScope { root: &root, uri, host_id: host_id.as_deref() };
    selected.check_current(ctx)?;
    let stat = ctx.stat(uri).await?;
    selected.check_current(ctx)?;
    if stat.is_dir {
        return Err(Error::Invalid(format!("Select a {}.", options.kind)));
    }
    if stat.size > options.max_bytes as u64 {
        return Err((options.limit_error)());
    }
    let bytes = ctx.read_file(uri).await?;
    selected.check_current(ctx)?;
    if bytes.len() > options.max_bytes {
        return Err((options.limit_error)());
    }
    let file = SelectedFile { relative_path: relative.into(), root, uri: uri.to_owned(), host_id };
    Ok(Some((file, bytes)))
}

pub(crate) async fn export_destination(ctx: &Context, source: &Source, saved_name: &str) -> Result<Option<Destination>> {
    choose_destination(ctx, Some(source), SQL_SUFFIX, "New workspace-relative SQL file path", suggested_filename(saved_name)).await
}

pub(crate) async fn choose_destination(
    ctx: &Context,
    source: Option<&Source>,
    suffix: &'static str,
    prompt: &str,
    suggested: String,
) -> Result<Option<Destination>> {
    let Some((root, host_id)) = choose_root(ctx, source).await? else { return Ok(None) };
    let options = InputOptions { prompt: Some(prompt.into()), value: Some(suggested), ..Default::default() };
    let Some(path) = ctx.input(options).await? else { return Ok(None) };
    let result = Destination { root, path, host_id, suffix };
    result.check_current(ctx)?;
    Ok(Some(result))
}

async fn choose_root(ctx: &Context, source: Option<&Source>) -> Result<Option<(String, Option<String>)>> {
    let host_id = workspace_host(ctx)?;
    if let Some(source @ Source::File { .. }) = source
        && FileScope::from_source(ctx, source).is_none()
    {
        return Err(Error::Invalid("The SQLite workspace file is no longer available in this workspace.".into()));
    }
    let root = match source {
        Some(source) => transfer::choose_root(ctx, source).await?,
        None => transfer::choose_workspace_root(ctx).await?,
    };
    let Some(root) = root else { return Ok(None) };
    check_workspace(ctx, &root, host_id.as_deref())?;
    Ok(Some((root, host_id)))
}

fn workspace_host(ctx: &Context) -> Result<Option<String>> {
    let env = ctx.env();
    let host_id = ctx.workspace_host_id();
    if !env.workspace_trusted || env.remote != host_id.is_some() {
        return Err(Error::Invalid("File transfers require a trusted workspace with an available host identity.".into()));
    }
    Ok(host_id)
}

fn check_workspace(ctx: &Context, root: &str, host_id: Option<&str>) -> Result<()> {
    if workspace_host(ctx)?.as_deref() != host_id {
        return Err(Error::Invalid("The workspace host changed. Open the file transfer again.".into()));
    }
    if !ctx.folders().iter().any(|folder| folder == root) {
        return Err(Error::Invalid("The selected workspace folder is no longer open.".into()));
    }
    Ok(())
}

fn root_prefix(root: &str) -> String {
    if root.ends_with('/') { root.into() } else { format!("{root}/") }
}

fn suggested_filename(name: &str) -> String {
    let stem: String = name.chars().take(80).map(|ch| if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') { ch } else { '_' }).collect();
    let stem = stem.trim_matches(|ch| matches!(ch, '_' | '-'));
    let stem = if stem.is_empty() { "query" } else { stem };
    format!("{stem}{SQL_SUFFIX}")
}

fn decode(bytes: Vec<u8>) -> Result<String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(file_limit());
    }
    let sql = String::from_utf8(bytes).map_err(|_| Error::Invalid("SQL files must be valid UTF-8.".into()))?;
    if !editor_compatible(&sql) {
        return Err(file_limit());
    }
    Ok(sql)
}

fn file_limit() -> Error {
    Error::Invalid(format!("Open a SQL file with at most {EDITOR_LIMIT} editor-compatible characters."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_file_decode_preserves_bytes_and_checks_text_bounds() {
        let exact = "\t-- İstanbul 🦀\r\nSELECT 'x';\r\n \t";
        assert_eq!(decode(exact.as_bytes().to_vec()).unwrap(), exact);
        assert_eq!(decode("🦀".repeat(EDITOR_LIMIT).into_bytes()).unwrap().chars().count(), EDITOR_LIMIT);
        assert!(decode(vec![0xff]).is_err());
        assert!(decode(b"SELECT\0'data'".to_vec()).is_err());
        assert_eq!(decode(Vec::new()).unwrap(), "");
        assert_eq!(decode(b" \r\n\t".to_vec()).unwrap(), " \r\n\t");
        assert!(decode(vec![b'x'; EDITOR_LIMIT + 1]).is_err());
        assert!(decode(vec![b'x'; MAX_FILE_BYTES + 1]).is_err());
    }

    #[test]
    fn default_export_name_is_a_workspace_relative_sql_filename() {
        for (name, expected) in [("Weekly report", "Weekly_report.sql"), ("../unsafe", "unsafe.sql"), ("🦀", "query.sql")] {
            let filename = suggested_filename(name);
            assert_eq!(filename, expected);
            assert!(transfer::check_path(&filename, SQL_SUFFIX).is_ok());
        }
        assert_eq!(root_prefix("file:///"), "file:///");
        assert_eq!(root_prefix("file:///work"), "file:///work/");
    }
}
