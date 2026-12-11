use std::collections::BTreeMap;

use codeyard_extension::prelude::{Command, Context, Error, Result, Value};
use serde::{Deserialize, Serialize};

const PROGRAM: &str = "./bin/database-driver";
pub(crate) const MAX_CREDENTIAL_PARTS: u8 = 64;
pub(crate) const DEFAULT_QUERY_PREVIEW_ROWS: u16 = 200;
pub(crate) const MAX_QUERY_PREVIEW_ROWS: u16 = 1_000;
// Codeyard limits each keychain item to 2,048 bytes.
const KEYCHAIN_VALUE_BYTES: usize = 2048;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Engine {
    Sqlite,
    Postgres,
    Mysql,
}

impl Engine {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sqlite => "SQLite",
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Profile {
    pub id: u64,
    pub name: String,
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub local_plaintext: bool,
    #[serde(default)]
    pub environment: crate::profiles::Environment,
    #[serde(default)]
    pub access: crate::profiles::Access,
    #[serde(default)]
    pub credential_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_certificate_pem: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub client_certificate: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub credential_chunks: u8,
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

impl Profile {
    pub fn detail(&self) -> String {
        format!("{} · {}:{}/{}", self.engine.label(), self.host, self.port, self.database)
    }

    pub fn secret_key(&self) -> String {
        if self.credential_revision == 0 {
            format!("database-profile-{}", self.id)
        } else {
            format!("database-profile-{}-{}", self.id, self.credential_revision)
        }
    }

    pub fn credential_keys(&self) -> Vec<String> {
        let base = self.secret_key();
        if self.credential_chunks == 0 {
            return vec![base];
        }
        (1..=self.credential_chunks).map(|part| format!("{base}-part-{part}")).collect()
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClientIdentity {
    pub certificate_pem: String,
    pub private_key_pem: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Credential {
    pub password: String,
    pub client_identity: Option<ClientIdentity>,
}

impl From<String> for Credential {
    fn from(password: String) -> Self {
        Self { password, client_identity: None }
    }
}

impl Credential {
    fn validate(&self, profile: &Profile) -> Result<()> {
        if self.client_identity.is_some() != profile.client_certificate {
            return Err(Error::Invalid("The client certificate is missing or no longer matches the saved connection.".into()));
        }
        if let Some(identity) = &self.client_identity {
            if profile.local_plaintext {
                return Err(Error::Invalid("A client certificate requires TLS.".into()));
            }
            if identity.certificate_pem.is_empty()
                || identity.certificate_pem.len() > 32 * 1024
                || identity.private_key_pem.is_empty()
                || identity.private_key_pem.len() > 16 * 1024
            {
                return Err(Error::Invalid("Use a client certificate chain up to 32 KiB and a private key up to 16 KiB.".into()));
            }
        }
        Ok(())
    }

    fn keychain_value(&self, profile: &Profile) -> Result<String> {
        self.validate(profile)?;
        if profile.client_certificate { serde_json::to_string(self).map_err(Error::from) } else { Ok(self.password.clone()) }
    }

    pub fn keychain_parts(&self, profile: &Profile) -> Result<Vec<String>> {
        let value = self.keychain_value(profile)?;
        if !profile.client_certificate {
            if value.len() > KEYCHAIN_VALUE_BYTES {
                return Err(Error::Invalid("A saved password can contain up to 2,048 UTF-8 bytes.".into()));
            }
            return Ok(vec![value]);
        }
        let mut remaining = value.as_str();
        let mut parts = Vec::new();
        while !remaining.is_empty() {
            if parts.len() == usize::from(MAX_CREDENTIAL_PARTS) {
                return Err(Error::Invalid("The client credential exceeds the keychain storage limit.".into()));
            }
            let mut end = remaining.len().min(KEYCHAIN_VALUE_BYTES);
            while !remaining.is_char_boundary(end) {
                end -= 1;
            }
            let (part, tail) = remaining.split_at(end);
            parts.push(part.into());
            remaining = tail;
        }
        Ok(parts)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Source {
    File { uri: String, root: String, remote: bool, host_id: Option<String> },
    Server(Profile),
}

impl Source {
    pub fn allows_writes(&self) -> bool {
        match self {
            Self::File { .. } => true,
            Self::Server(profile) => profile.allows_writes(),
        }
    }

    pub fn engine(&self) -> Engine {
        match self {
            Self::File { .. } => Engine::Sqlite,
            Self::Server(profile) => profile.engine,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::File { uri, .. } => path(uri).rsplit('/').next().unwrap_or(uri),
            Self::Server(profile) => &profile.name,
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Self::File { uri, .. } => path(uri).to_owned(),
            Self::Server(profile) => profile.detail(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) struct Object {
    pub schema: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct SqlCatalog {
    pub tables: Vec<SqlCatalogTable>,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SqlCatalogTable {
    pub schema: String,
    pub name: String,
    pub columns: Vec<String>,
    #[serde(default)]
    pub unqualified_visible: bool,
}

impl Object {
    pub fn label(&self) -> String {
        if self.schema.is_empty() { self.name.clone() } else { format!("{}.{}", self.schema, self.name) }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Grid {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    pub more_rows: bool,
    pub hidden_columns: usize,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RowInspection {
    pub columns: Vec<InspectedColumn>,
    pub hidden_columns: usize,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct InspectedColumn {
    pub name: String,
    #[serde(rename = "type")]
    pub data_type: String,
    pub kind: CellKind,
    pub text: String,
    pub bytes: u64,
    pub truncated: bool,
    #[serde(default)]
    pub identity: bool,
    #[serde(default)]
    pub duplicate_lossy: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(crate) struct Cell {
    pub kind: CellKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CellKind {
    Text,
    Null,
    Blob,
    Truncated,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(crate) enum Change {
    Update { column: String, original: BTreeMap<String, Cell>, replacement: Cell },
    Insert { values: BTreeMap<String, Cell> },
    Delete { original: BTreeMap<String, Cell> },
}

#[derive(Debug, Deserialize)]
pub(crate) struct Update {
    pub sql: String,
    pub args: Vec<Value>,
    pub guard: Option<ChangeGuard>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ChangeGuard {
    pub sql: String,
    pub args: Vec<Value>,
    pub original: BTreeMap<String, Cell>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Response {
    pub objects: Vec<Object>,
    pub more_objects: bool,
    pub sql_catalog: Option<SqlCatalog>,
    pub select_draft: Option<String>,
    pub profile_verified: bool,
    pub required_parameters: Vec<String>,
    pub query_elapsed_ms: Option<u64>,
    pub sql_span: Option<SqlSpan>,
    pub grid: Option<Grid>,
    pub row_count: Option<u64>,
    pub row_inspection: Option<RowInspection>,
    pub definition: String,
    pub updates: Vec<Update>,
    pub change_digest: String,
    pub change_outcome_unknown: bool,
    pub snapshot: Option<crate::schema_tools::CatalogSnapshot>,
    pub transfer: Option<crate::transfer::TransferResult>,
    pub backup: Option<crate::transfer::FileWriteResult>,
    pub field_export: Option<crate::transfer::FileWriteResult>,
    pub migration_validated: Option<usize>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct SqlSpan {
    pub start: usize,
    pub end: usize,
}

#[derive(Serialize)]
struct Connection<'a> {
    engine: Engine,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<&'a str>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    server: Option<Server<'a>>,
}

#[derive(Serialize)]
struct Server<'a> {
    host: &'a str,
    port: u16,
    database: &'a str,
    user: &'a str,
    password: &'a str,
    local_plaintext: bool,
    read_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    ca_certificate_pem: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_certificate_pem: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_private_key_pem: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum MigrationStepKind {
    CreateTable,
    AddColumn,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct MigrationStep {
    pub kind: MigrationStepKind,
    pub table: String,
    pub sql: String,
}

#[derive(Serialize)]
struct PreviewCsv<'a> {
    text: &'a str,
    rows: usize,
}

#[derive(Serialize)]
pub(crate) struct Request<'a> {
    operation: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    object: Option<&'a Object>,
    #[serde(skip_serializing_if = "Option::is_none")]
    select_columns: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    trigger_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    object_search: Option<crate::object_catalog::SearchRequest<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    page: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sql: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    query_timeout_seconds: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    query_row_limit: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sql_cursor: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sql_span: Option<SqlSpan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    query_bundle: Option<&'a crate::query_bundle::Bundle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    connection_template: Option<&'a crate::connection_template::Template>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preview_csv: Option<PreviewCsv<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parameters: Option<&'a crate::query_parameters::Bindings>,
    #[serde(skip_serializing_if = "Option::is_none")]
    row: Option<&'a BTreeMap<String, Cell>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    field_kind: Option<CellKind>,
    #[serde(skip_serializing_if = "<[Change]>::is_empty")]
    changes: &'a [Change],
    #[serde(skip_serializing_if = "str::is_empty")]
    reviewed_change_digest: &'a str,
    #[serde(skip_serializing_if = "<[crate::data_controls::Filter]>::is_empty")]
    filters: &'a [crate::data_controls::Filter],
    #[serde(skip_serializing_if = "<[crate::data_controls::Sort]>::is_empty")]
    sorts: &'a [crate::data_controls::Sort],
    #[serde(skip_serializing_if = "Option::is_none")]
    transfer: Option<crate::transfer::Transfer<'a>>,
    #[serde(skip_serializing_if = "<[MigrationStep]>::is_empty")]
    migration: &'a [MigrationStep],
    #[serde(skip)]
    root: Option<&'a str>,
    /// Runs behind the user's back (SQL suggestions): it shows no progress and leaves the error and status alone.
    #[serde(skip)]
    background: bool,
}

impl<'a> Request<'a> {
    pub fn new(operation: &'static str) -> Self {
        Self {
            operation,
            object: None,
            select_columns: None,
            index_name: None,
            trigger_name: None,
            object_search: None,
            page: None,
            sql: None,
            query_timeout_seconds: None,
            query_row_limit: None,
            sql_cursor: None,
            sql_span: None,
            query_bundle: None,
            connection_template: None,
            preview_csv: None,
            parameters: None,
            row: None,
            field: None,
            field_kind: None,
            changes: &[],
            reviewed_change_digest: "",
            filters: &[],
            sorts: &[],
            transfer: None,
            migration: &[],
            root: None,
            background: false,
        }
    }

    pub fn object(mut self, object: &'a Object) -> Self {
        self.object = Some(object);
        self
    }

    pub(crate) fn select_columns(mut self, columns: Option<&'a [String]>) -> Self {
        self.select_columns = columns;
        self
    }

    pub(crate) fn index_name(mut self, name: &'a str) -> Self {
        self.index_name = Some(name);
        self
    }

    pub(crate) fn trigger_name(mut self, name: &'a str) -> Self {
        self.trigger_name = Some(name);
        self
    }

    pub(crate) fn search_objects(mut self, search: crate::object_catalog::SearchRequest<'a>) -> Self {
        self.object_search = Some(search);
        self
    }

    pub fn page(mut self, page: usize) -> Self {
        self.page = Some(page);
        self
    }

    pub fn sql(mut self, sql: &'a str) -> Self {
        self.sql = Some(sql);
        self
    }

    pub fn sql_cursor(mut self, cursor: Option<usize>, expected: Option<SqlSpan>) -> Self {
        self.sql_cursor = cursor;
        self.sql_span = expected;
        self
    }

    pub fn query_timeout(mut self, seconds: Option<u16>) -> Self {
        self.query_timeout_seconds = seconds;
        self
    }

    pub fn query_row_limit(mut self, rows: Option<u16>) -> Self {
        self.query_row_limit = rows.filter(|&rows| rows != DEFAULT_QUERY_PREVIEW_ROWS);
        self
    }

    pub fn parameters(mut self, parameters: Option<&'a crate::query_parameters::Bindings>) -> Self {
        self.parameters = parameters;
        self
    }

    pub fn row(mut self, row: &'a BTreeMap<String, Cell>) -> Self {
        self.row = Some(row);
        self
    }

    pub fn field(mut self, field: &'a str, kind: CellKind) -> Self {
        self.field = Some(field);
        self.field_kind = Some(kind);
        self
    }

    pub fn migration(mut self, steps: &'a [MigrationStep]) -> Self {
        self.migration = steps;
        self
    }

    pub(crate) fn browse(mut self, options: &'a crate::BrowseOptions) -> Self {
        self.sorts = &options.sorts;
        self.filters(&options.filters)
    }

    pub(crate) fn filters(mut self, filters: &'a [crate::data_controls::Filter]) -> Self {
        self.filters = filters;
        self
    }

    pub fn changes(mut self, changes: &'a [Change]) -> Self {
        self.changes = changes;
        self
    }

    pub fn reviewed_changes(mut self, digest: &'a str) -> Self {
        self.reviewed_change_digest = digest;
        self
    }

    pub fn background(mut self) -> Self {
        self.background = true;
        self
    }

    pub fn transfer(mut self, transfer: crate::transfer::Transfer<'a>, root: &'a str) -> Self {
        self.transfer = Some(transfer);
        self.root = Some(root);
        self
    }
}

pub(crate) enum RequestFailure {
    Rejected(Error),
    OutcomeUnknown(Error),
}

impl From<Error> for RequestFailure {
    fn from(error: Error) -> Self {
        Self::Rejected(error)
    }
}

impl RequestFailure {
    fn into_error(self) -> Error {
        match self {
            Self::Rejected(error) | Self::OutcomeUnknown(error) => error,
        }
    }
}

pub(crate) async fn run(ctx: &Context, source: &Source, request: Request<'_>) -> Result<Response> {
    run_with_outcome(ctx, source, request).await.map_err(RequestFailure::into_error)
}

pub(crate) async fn export_sql_file(ctx: &Context, root: &str, path: &str, sql: &str) -> Result<()> {
    export_workspace_file(ctx, root, path, Request::new("export-sql-file").sql(sql)).await.map(|_| ())
}

pub(crate) async fn export_query_bundle(ctx: &Context, root: &str, path: &str, bundle: &crate::query_bundle::Bundle) -> Result<()> {
    let mut request = Request::new("export-query-bundle");
    request.query_bundle = Some(bundle);
    export_workspace_file(ctx, root, path, request).await.map(|_| ())
}

pub(crate) async fn export_query_preview_csv(ctx: &Context, root: &str, path: &str, text: &str, rows: usize) -> Result<()> {
    let mut request = Request::new("export-query-preview-csv");
    request.preview_csv = Some(PreviewCsv { text, rows });
    let result = export_workspace_file(ctx, root, path, request).await?;
    if result.rows != rows {
        return Err(Error::Other("The driver returned an unexpected row count for the CSV preview export.".into()));
    }
    Ok(())
}

async fn export_workspace_file(ctx: &Context, root: &str, path: &str, request: Request<'_>) -> Result<crate::transfer::TransferResult> {
    let request = request.transfer(crate::transfer::Transfer::file(path), root);
    let response = spawn(ctx, None, request, Some(root)).await.map_err(RequestFailure::into_error)?;
    response.transfer.ok_or_else(|| Error::Other("The driver did not confirm the file export.".into()))
}

pub(crate) async fn export_connection_template(ctx: &Context, root: &str, path: &str, template: &crate::connection_template::Template) -> Result<()> {
    let mut request = Request::new("export-connection-template");
    request.connection_template = Some(template);
    export_workspace_file(ctx, root, path, request).await?;
    Ok(())
}

pub(crate) async fn run_with_outcome(ctx: &Context, source: &Source, request: Request<'_>) -> std::result::Result<Response, RequestFailure> {
    let _busy = (!request.background).then(|| crate::activity::Busy::start(ctx, request.operation));
    if matches!(request.operation, "apply" | "import-csv" | "import-jsonl") && !source.allows_writes() {
        return Err(Error::Invalid("This connection is configured for read-only access.".into()).into());
    }
    match source {
        Source::File { uri, root, remote, host_id } => {
            let check_host = || {
                if *remote == ctx.env().remote && *host_id == ctx.workspace_host_id() {
                    Ok(())
                } else {
                    Err(Error::Invalid("Open this SQLite file again on the current workspace host.".into()))
                }
            };
            check_host()?;
            ctx.stat(uri).await?;
            check_host()?;
            spawn(ctx, Some(Connection { engine: Engine::Sqlite, path: Some(path(uri)), server: None }), request, Some(root)).await
        }
        Source::Server(profile) => {
            let credential = load_credential(ctx, profile).await?;
            let root = request.root;
            let mut connection = server_connection(profile, &credential);
            if matches!(
                request.operation,
                "connection-diagnostics"
                    | "session-activity"
                    | "storage-usage"
                    | "indexes"
                    | "index-definition"
                    | "triggers"
                    | "trigger-definition"
                    | "constraints"
                    | "sql-catalog"
                    | "build-select-draft"
            ) && let Some(server) = &mut connection.server
            {
                server.read_only = true;
            }
            spawn(ctx, Some(connection), request, root).await
        }
    }
}

pub(crate) async fn load_credential(ctx: &Context, profile: &Profile) -> Result<Credential> {
    crate::profiles::ensure_current(ctx, profile)?;
    if profile.client_certificate != (profile.credential_chunks != 0) || profile.credential_chunks > MAX_CREDENTIAL_PARTS {
        return Err(Error::Invalid("Replace this connection's saved client certificate and password.".into()));
    }
    let mut value = String::new();
    for key in profile.credential_keys() {
        let part = ctx.secret(&key).await?.ok_or_else(|| Error::NotFound("Update this connection's credentials in Saved connections.".into()))?;
        if part.len() > KEYCHAIN_VALUE_BYTES {
            return Err(Error::Invalid("A saved credential contains an invalid keychain part.".into()));
        }
        value.push_str(&part);
    }
    crate::profiles::ensure_current(ctx, profile)?;
    let credential = if profile.client_certificate {
        serde_json::from_str::<Credential>(&value).map_err(|_| Error::Invalid("Replace this connection's saved client certificate and password.".into()))?
    } else {
        Credential::from(value)
    };
    credential.validate(profile)?;
    Ok(credential)
}

pub(crate) async fn probe_profile(ctx: &Context, candidate: &Profile, credential: &Credential) -> Result<()> {
    credential.validate(candidate)?;
    let response =
        spawn(ctx, Some(server_connection(candidate, credential)), Request::new("verify-profile"), None).await.map_err(RequestFailure::into_error)?;
    if !response.profile_verified {
        return Err(Error::Other("The database driver did not confirm the connection settings.".into()));
    }
    Ok(())
}

fn server_connection<'a>(profile: &'a Profile, credential: &'a Credential) -> Connection<'a> {
    Connection {
        engine: profile.engine,
        path: None,
        server: Some(Server {
            host: &profile.host,
            port: profile.port,
            database: &profile.database,
            user: &profile.user,
            password: &credential.password,
            local_plaintext: profile.uses_loopback_plaintext(),
            read_only: !profile.allows_writes(),
            ca_certificate_pem: profile.ca_certificate_pem.as_deref(),
            client_certificate_pem: credential.client_identity.as_ref().map(|identity| identity.certificate_pem.as_str()),
            client_private_key_pem: credential.client_identity.as_ref().map(|identity| identity.private_key_pem.as_str()),
        }),
    }
}

async fn spawn(ctx: &Context, connection: Option<Connection<'_>>, request: Request<'_>, root: Option<&str>) -> std::result::Result<Response, RequestFailure> {
    let _busy = (!request.background).then(|| crate::activity::Busy::start(ctx, request.operation));
    let command = Command::new(PROGRAM).arg(request.operation);
    let command = if let Some(root) = root { command.cwd(root) } else { command };
    #[derive(Serialize)]
    struct Envelope<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        source: Option<Connection<'a>>,
        #[serde(flatten)]
        request: Request<'a>,
    }
    let payload = serde_json::to_vec(&Envelope { source: connection, request }).map_err(Error::from)?;
    let output = ctx.run(command.stdin(payload)).await.map_err(|error| match error {
        Error::Denied(_) | Error::NotFound(_) | Error::Invalid(_) => RequestFailure::Rejected(error),
        _ => RequestFailure::OutcomeUnknown(error),
    })?;
    if !output.success() {
        return Err(RequestFailure::OutcomeUnknown(Error::Other("The database driver exited before returning a result.".into())));
    }
    let response: Response = serde_json::from_slice(&output.stdout).map_err(|error| RequestFailure::OutcomeUnknown(error.into()))?;
    if response.change_outcome_unknown {
        let error = response.error.unwrap_or_else(|| "The database did not confirm the commit.".into());
        return Err(RequestFailure::OutcomeUnknown(Error::Other(error)));
    }
    if let Some(error) = response.error {
        return Err(Error::Other(error).into());
    }
    Ok(response)
}

pub(crate) fn path(uri: &str) -> &str {
    let path = uri.strip_prefix("file://").unwrap_or(uri);
    if path.as_bytes().get(2) == Some(&b':') { path.strip_prefix('/').unwrap_or(path) } else { path }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_identity_only_serializes_with_the_correct_keychain_profile_format() {
        let mut profile: Profile = serde_json::from_value(serde_json::json!({
            "id": 9, "name": "Test", "engine": "postgres", "host": "localhost", "port": 5432,
            "database": "test", "user": "reader", "local_plaintext": false,
        }))
        .unwrap();
        let legacy = Credential::from(r#"{"password":"looks like JSON"}"#.to_owned());
        assert_eq!(legacy.keychain_value(&profile).unwrap(), legacy.password);
        let identity = Credential {
            password: "fixture password".into(),
            client_identity: Some(ClientIdentity { certificate_pem: "fixture certificate".into(), private_key_pem: "fixture private key".into() }),
        };
        assert!(identity.keychain_value(&profile).is_err());
        profile.client_certificate = true;
        let persisted = serde_json::to_string(&profile).unwrap();
        assert!(!persisted.contains("fixture certificate") && !persisted.contains("fixture private key"));
        let raw = identity.keychain_value(&profile).unwrap();
        let decoded: Credential = serde_json::from_str(&raw).unwrap();
        assert_eq!(decoded.password, identity.password);
        assert_eq!(decoded.client_identity.unwrap().private_key_pem, "fixture private key");
        profile.local_plaintext = true;
        assert!(identity.keychain_value(&profile).is_err());
    }

    #[test]
    fn client_credential_is_split_without_exceeding_the_host_limit_or_splitting_unicode() {
        let mut profile: Profile = serde_json::from_value(serde_json::json!({
            "id": 9, "name": "Test", "engine": "postgres", "host": "localhost", "port": 5432,
            "database": "test", "user": "reader", "local_plaintext": false, "client_certificate":true, "credential_revision": 17,
        }))
        .unwrap();
        let credential = Credential {
            password: "🙂".repeat(1100),
            client_identity: Some(ClientIdentity { certificate_pem: "C".repeat(9000), private_key_pem: "K".repeat(3000) }),
        };
        let parts = credential.keychain_parts(&profile).unwrap();
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|part| part.len() <= KEYCHAIN_VALUE_BYTES));
        assert_eq!(parts.concat(), credential.keychain_value(&profile).unwrap());
        profile.credential_chunks = parts.len() as u8;
        assert_eq!(profile.credential_keys().len(), parts.len());
        assert_eq!(profile.credential_keys()[0], "database-profile-9-17-part-1");
    }
}
