//! Connection setup and lifecycle for the native PostgreSQL workspace.

use std::io::Read;

#[path = "workbench_database_connection_form.rs"]
mod connection_form;

use database::Preview;

use super::*;
use crate::database_sql_completion::{PostgresCompletion, PostgresCompletionRelation};
use crate::picker::InputKind;

#[path = "workbench_database_postgres_audit.rs"]
mod audit;
#[path = "workbench_database_postgres_audit_delivery.rs"]
mod audit_delivery;
#[path = "workbench_database_postgres_audit_enrollment.rs"]
pub(super) mod audit_enrollment;
#[path = "workbench_database_postgres_audit_heartbeat.rs"]
pub(super) mod audit_heartbeat;
#[cfg(test)]
#[path = "workbench_database_postgres_audit_tests.rs"]
mod audit_tests;
#[path = "workbench_database_postgres_audit_ui.rs"]
mod audit_ui;
#[path = "workbench_database_postgres_backup.rs"]
mod backup;
#[path = "workbench_database_postgres_client_check.rs"]
pub(crate) mod client_check;
#[path = "workbench_database_postgres_client_identity_ui.rs"]
mod client_identity_ui;
#[path = "workbench_database_postgres_data_compare_model.rs"]
mod data_compare_model;
#[path = "workbench_database_device_file.rs"]
mod device_file;
#[path = "workbench_database_postgres_draft_cache.rs"]
mod draft_cache;
#[path = "workbench_database_postgres_driver.rs"]
mod driver;
#[path = "workbench_database_postgres_edit.rs"]
mod edit;
#[path = "workbench_database_jobs_ui.rs"]
mod jobs_ui;
#[path = "workbench_database_objects.rs"]
mod objects;
#[path = "workbench_database_postgres_password.rs"]
mod password;
#[path = "workbench_database_postgres_policy.rs"]
mod policy;
#[cfg(test)]
#[path = "workbench_database_postgres_policy_tests.rs"]
mod policy_tests;
#[path = "workbench_database_postgres_browse.rs"]
pub(super) mod postgres_browse;
#[path = "workbench_database_postgres_profiles.rs"]
mod profiles;
#[path = "workbench_database_postgres_recovery_headless.rs"]
pub(super) mod recovery_headless;
#[path = "workbench_database_postgres_recovery_jobs_ui.rs"]
mod recovery_jobs_ui;
#[path = "workbench_database_postgres_recovery_runner.rs"]
pub(super) mod recovery_runner;
#[cfg(test)]
#[path = "workbench_database_recovery_schedule_tests.rs"]
mod recovery_schedule_tests;
#[path = "workbench_database_postgres_export.rs"]
mod remote_export;
#[path = "workbench_database_postgres_import.rs"]
mod remote_import;
#[path = "workbench_database_postgres_restore.rs"]
mod restore;
#[path = "workbench_database_postgres_saved.rs"]
mod saved;
#[cfg(all(test, unix))]
#[path = "workbench_database_postgres_saved_login_tests.rs"]
mod saved_login_tests;
#[path = "workbench_database_postgres_saved_tls.rs"]
mod saved_tls;
#[cfg(test)]
#[path = "workbench_database_postgres_saved_tls_tests.rs"]
mod saved_tls_tests;
#[path = "workbench_database_postgres_schema_compare.rs"]
mod schema_compare;
#[path = "workbench_database_schema_compare_model.rs"]
mod schema_compare_model;
#[path = "workbench_database_schema_migration_preview.rs"]
mod schema_migration_preview;
#[path = "workbench_database_postgres_schema_refresh.rs"]
mod schema_refresh;
#[path = "workbench_database_postgres_sqlserver_plan.rs"]
mod sqlserver_plan;
#[path = "workbench_database_postgres_structure.rs"]
mod structure;
#[path = "workbench_database_postgres_time_zone.rs"]
mod time_zone;
#[path = "workbench_database_postgres_transfer_jobs_list.rs"]
mod transfer_jobs_list;
#[path = "workbench_database_postgres_workspace.rs"]
mod workspace;

pub(crate) use policy::{CHECK_DATABASE_WRITE_POLICY_ARG, check_database_write_policy_cli};
use profiles::{Environment, Profile};
use saved::saved_connection_lease_notice;
pub(super) use workspace::display_text;
#[path = "workbench_database_postgres_ssh.rs"]
mod ssh;

#[cfg(test)]
#[path = "workbench_database_postgres_ssh_tests.rs"]
mod ssh_tests;

#[path = "workbench_database_postgres_profile_sharing.rs"]
mod profile_sharing;
#[path = "workbench_database_postgres_profile_template.rs"]
mod profile_template;

#[cfg(test)]
#[path = "workbench_database_postgres_profile_template_tests.rs"]
mod profile_template_tests;

use workspace::sql::SqlMode;

const MAX_CA_BYTES: u64 = 32 * 1024;

pub(crate) const CHECK_DATABASE_DRIVER_ARG: &str = "--check-database-driver";

/// Check the installed companion without opening a window or a database connection.
pub(crate) fn check_database_driver_cli(mut args: impl Iterator<Item = std::ffi::OsString>) -> i32 {
    if args.next().is_some() {
        eprintln!("usage: codeyard {CHECK_DATABASE_DRIVER_ARG}");
        return 2;
    }
    match driver::check_compatibility() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Engine {
    #[default]
    Postgres,
    Mysql,
    SqlServer,
}

impl Engine {
    fn recovery_engine(self) -> Option<super::recovery_jobs_store::Engine> {
        match self {
            Self::Postgres => Some(super::recovery_jobs_store::Engine::Postgres),
            Self::Mysql => Some(super::recovery_jobs_store::Engine::Mysql),
            Self::SqlServer => None,
        }
    }

    fn supports_full_workspace(self) -> bool {
        matches!(self, Self::Postgres | Self::Mysql)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL / MariaDB",
            Self::SqlServer => "SQL Server",
        }
    }

    fn port(self) -> u16 {
        match self {
            Self::Postgres => 5432,
            Self::Mysql => 3306,
            Self::SqlServer => 1433,
        }
    }
}

#[path = "workbench_database_postgres_client_identity.rs"]
mod client_identity;
use client_identity::{valid_endpoint_host, valid_ssh_bastion};

#[path = "workbench_database_postgres_endpoint.rs"]
mod endpoint;
use endpoint::Endpoint;

#[derive(Default)]
pub(super) struct PostgresPreview {
    connection_form: Option<connection_form::ConnectionForm>,
    saved_connections: saved::SavedConnectionList,
    policy: policy::Policy,
    policy_loading: bool,
    picker: Option<browse::InlinePicker>,
    item_generation: u64,
    work: Option<Work>,
    notice: Option<Notice>,
    pub(super) session: Option<workspace::Session>,
    drafts: drafts::DraftCache<(String, Endpoint)>,
    completion_load: Option<CompletionLoad>,
    completion_note: Option<CompletionNote>,
    schema_report: Option<schema_compare::Report>,
    data_report: Option<schema_compare::data::Report>,
    import: Option<remote_import::Flow>,
}

struct CompletionLoad {
    _task: gpui::Task<()>,
    cancellation: QueryCancellation,
}

impl Drop for CompletionLoad {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

enum CompletionNote {
    Partial,
    Unavailable,
}

struct Work {
    id: u64,
    kind: WorkKind,
    cancellation: QueryCancellation,
}

#[derive(Clone, Copy)]
enum PasswordOrigin {
    Supplied,
    Entered,
    ConnectionForm,
}

struct ConnectionTarget {
    endpoint: Endpoint,
    ca: Option<String>,
    profile: Option<Profile>,
    lease: Option<profiles::CatalogTransaction>,
}

#[derive(Clone, Copy)]
enum WorkKind {
    Profiles,
    TestingConnection,
    Certificate,
    ClientIdentityFiles,
    SshHosts,
    ReadingProfileTemplate,
    ReadingAudit,
    ExportingAudit,
    RecoveryJobs,
    ReadingDatabaseJobs,
    ReadingTransferJobs,
    RemovingTransferJobRecord,
    UpdatingRecoveryService,
    CheckingRecoveryTools,
    BackingUpServer,
    ReviewingServerRestore,
    ApplyingServerRestore,
    ExportingProfileTemplate,
    Credentials,
    Connecting,
    VerifyingPassword,
    SavingPassword,
    VerifyingTlsTrust,
    SavingTlsTrust,
    Reading,
    RefreshingSchema,
    ReadingStructure,
    ComparingStructure,
    ChoosingSchemaTarget,
    ReadingSchemaNames,
    ComparingSchemas,
    ReviewingSchemaMigration,
    ApplyingSchemaMigration,
    ReadingDataTargets,
    ComparingData,
    ReviewingDataTransfer,
    ApplyingDataTransfer,
    Sql(SqlMode),
    SqlScript(sql_results::ScriptPhase),
    ReviewingSqlWrite,
    ApplyingSqlWrite,
    Exporting,
    InspectingImport,
    ReviewingImport,
    ApplyingImport,
    CheckingEditEligibility,
    ReviewingEdits,
    ApplyingEdits,
    ReconcilingEdits,
    Saving,
    Removing,
}

enum Notice {
    InvalidAddress,
    ConnectionTestPassed,
    InvalidSessionTimeZone,
    InvalidCertificate,
    InvalidClientIdentity,
    DatabaseAccessDenied,
    InvalidProfile,
    ProfilesUnavailable,
    SavedConnectionBusy,
    KeychainUnavailable,
    ProfileSaved,
    PasswordUpdated,
    PasswordProfileChanged,
    TlsTrustUpdated,
    TlsTrustProfileChanged,
    ProfileTemplateImported,
    ProfileTemplateInvalid,
    ProfileNameExists,
    ProfileRemoved,
    ProfileSaveFailed,
    PendingEdits,
    SelectedRowsCannotBeDeleted,
    ProfileWriteChanged,
    AuditUnavailable,
    AuditDeliveryUnavailable,
    AuditUnreadable,
    MysqlEditTableUnsupported,
    SqlServerEditTableUnsupported,
    SqlServerEditPrivileges,
    SqlServerEditStale,
    EditReviewRejected,
    EditApplyRejected,
    EditApplied,
    EditAppliedReloadFailed,
    EditOutcomeUnknown,
    StructureIncomplete,
    SqlServerColumnComparisonIncomplete,
    StructureCopied,
    SchemaRefreshed,
    SchemaCompareProfileChanged,
    SchemaComparisonUnavailable,
    DataComparison(String),
    SchemaComparisonNeedsConnection,
    MigrationSqlCopied,
    DataTabLimit,
    Exported(String),
    ExportCancelled,
    QueryCancelled,
    NoRelatedRecord,
    BuildSelectRequiresVisibleSearchColumns,
    ExportDestinationExists,
    ExportSourceChanged,
    ExportFileFailed,
    RecoveryStatus { message: String, error: bool },
    RecoveryCertificateRequired(Engine),
    Imported(String),
    ImportIssue(String),
    Failed(driver::ProbeError),
}

impl Notice {
    fn label(&self) -> &str {
        match self {
            Self::InvalidAddress => t("Enter a database address in the form user@host:port database."),
            Self::ConnectionTestPassed => t("Connection test passed."),
            Self::InvalidSessionTimeZone => t("Enter a UTC offset from -13:59 to +14:00, such as +00:00."),
            Self::InvalidCertificate => t("Choose a PEM certificate file no larger than 32 KiB."),
            Self::InvalidClientIdentity => t("Choose a PEM client certificate and an unencrypted PEM private key."),
            Self::DatabaseAccessDenied => t("The database account does not have permission to open this database."),
            Self::InvalidProfile => t("Enter a valid connection name."),
            Self::ProfilesUnavailable => t("Saved database connections could not be read."),
            Self::SavedConnectionBusy => t("Saved database connections are busy. Try again in a moment."),
            Self::KeychainUnavailable => t("The system credential store could not complete the operation."),
            Self::ProfileTemplateImported => t("Connection template imported."),
            Self::ProfileTemplateInvalid => t("Choose a valid Codeyard connection template of 32 KiB or smaller."),
            Self::ProfileNameExists => t("A saved connection already uses this name."),
            Self::ProfileSaved => t("Database connection saved."),
            Self::PasswordUpdated => t("The saved database password was updated."),
            Self::PasswordProfileChanged => t("This saved connection changed. Reconnect and try again."),
            Self::TlsTrustUpdated => t("Saved TLS trust updated."),
            Self::TlsTrustProfileChanged => t("The saved connection changed. Choose it again to update TLS trust."),
            Self::ProfileRemoved => t("Database connection removed."),
            Self::ProfileSaveFailed => t("The database connection could not be saved. Check the name and available storage."),
            Self::SelectedRowsCannotBeDeleted => t("Some selected rows cannot be staged for deletion."),
            Self::PendingEdits => t("Apply or discard the staged edits before changing connections."),
            Self::AuditUnavailable => t("Database audit history is unavailable. No write was started."),
            Self::AuditDeliveryUnavailable => t("Central database audit delivery could not be confirmed. No write was started."),
            Self::AuditUnreadable => t("Database audit history could not be read."),
            Self::ProfileWriteChanged => t("The saved connection could not be verified. Check the profile before editing."),
            Self::MysqlEditTableUnsupported => t("Row editing requires an InnoDB table without triggers and a direct TRIGGER grant on the table or database."),
            Self::SqlServerEditTableUnsupported => t("This SQL Server table does not meet the requirements for reviewed row editing."),
            Self::SqlServerEditPrivileges => t("The SQL Server account lacks the permissions required to review this cell."),
            Self::SqlServerEditStale => t("The SQL Server row or table changed. Discard the staged edit and reload the table."),
            Self::EditReviewRejected => t("The database could not prepare these edits. Check the primary key, column values, and permissions."),
            Self::EditApplyRejected => t("The database rejected the reviewed edits. Discard the draft and refresh the table to inspect its current values."),
            Self::EditApplied => t("Reviewed edits applied."),
            Self::EditAppliedReloadFailed => t("Reviewed edits applied. Reload the table to see the new values."),
            Self::EditOutcomeUnknown => t("The database did not confirm the commit. Reload the table and verify the affected rows before editing again."),
            Self::StructureIncomplete => t("The structure comparison requires complete metadata for both relations."),
            Self::SqlServerColumnComparisonIncomplete => t("Column comparison requires complete column metadata for both tables."),
            Self::StructureCopied => t("Copied to clipboard."),
            Self::SchemaRefreshed => t("Schema refreshed."),
            Self::SchemaCompareProfileChanged => t("A saved connection changed. Select the comparison again."),
            Self::SchemaComparisonUnavailable => t("Could not compare the selected schemas."),
            Self::DataComparison(message) => message,
            Self::SchemaComparisonNeedsConnection => t("Save another connection for this database engine to compare schemas."),
            Self::MigrationSqlCopied => t("Copied migration SQL to clipboard."),
            Self::DataTabLimit => t("Close a data tab before opening another table or view."),
            Self::Exported(message) => message,
            Self::ExportCancelled => t("Export cancelled."),
            Self::QueryCancelled => t("Query cancelled."),
            Self::NoRelatedRecord => t("No reachable foreign-key records for this row."),
            Self::BuildSelectRequiresVisibleSearchColumns => t("Clear the row search to build a SELECT for this wide relation."),
            Self::ExportSourceChanged => t("The export source changed. Choose the result again."),
            Self::ExportDestinationExists => t("The export file already exists. Choose a new filename."),
            Self::ExportFileFailed => t("Could not save the export. Check the destination and available space."),
            Self::RecoveryStatus { message, .. } => message,
            Self::RecoveryCertificateRequired(Engine::Postgres) => t("Add a CA certificate to use PostgreSQL backup and restore on Windows."),
            Self::RecoveryCertificateRequired(Engine::Mysql) => t("Add a CA certificate to use MySQL or MariaDB backup and restore."),
            Self::RecoveryCertificateRequired(Engine::SqlServer) => t("Read-only"),
            Self::Imported(message) | Self::ImportIssue(message) => message,
            Self::Failed(error) => match error {
                driver::ProbeError::Unavailable => t("The database driver is missing from this Codeyard build."),
                driver::ProbeError::IncompatibleDriver => t("The database driver is incompatible. Update or reinstall the complete Codeyard package."),
                driver::ProbeError::Cancelled => t("Database operation cancelled."),
                driver::ProbeError::TimedOut => t("Database operation timed out."),
                driver::ProbeError::PolicyDenied => t("Managed database policy blocks writes for this environment."),
                driver::ProbeError::BackupToolsUnavailable => t("Install the database client tools to create a backup."),
                driver::ProbeError::PostgresBackupCertificateRequired => t("Add a CA certificate to use PostgreSQL backup and restore on Windows."),
                driver::ProbeError::BackupTooLarge => t("The backup exceeds the supported size or verification limit."),
                driver::ProbeError::BackupUnsupported => t("Some database objects are outside the supported backup scope."),
                driver::ProbeError::Rejected => t("The server rejected the request. Check the connection and database permissions."),
                driver::ProbeError::ReadIssue(issue) => issue.label(),
                driver::ProbeError::OutputFailed => t("Could not save the export. Check the destination and available space."),
                driver::ProbeError::ExportTimeZoneRequired => t("Use a fixed session time zone, such as +00:00, to export MySQL or MariaDB TIMESTAMP columns."),
                driver::ProbeError::Ssh(issue) => match issue {
                    driver::SshIssue::InvalidAlias => {
                        t("Enter an SSH alias beginning with a letter or digit. Use letters, digits, dots, hyphens or underscores.")
                    }
                    driver::SshIssue::TlsRequired => t("A database connection through SSH requires verified database TLS."),
                    driver::SshIssue::ClientUnavailable => t("Install the system OpenSSH client to connect through a bastion."),
                    driver::SshIssue::ConnectionFailed => {
                        t("Could not open the SSH connection. Check the bastion address, trusted host key and authentication.")
                    }
                },
                driver::ProbeError::InvalidResponse | driver::ProbeError::DriverFailed => t("The database driver could not complete the request."),
            },
        }
    }

    fn is_error(&self) -> bool {
        !matches!(
            self,
            Self::ProfileSaved
                | Self::ConnectionTestPassed
                | Self::PasswordUpdated
                | Self::TlsTrustUpdated
                | Self::ProfileTemplateImported
                | Self::ProfileRemoved
                | Self::EditApplied
                | Self::StructureCopied
                | Self::SchemaRefreshed
                | Self::MigrationSqlCopied
                | Self::Exported(_)
                | Self::ExportCancelled
                | Self::QueryCancelled
                | Self::NoRelatedRecord
                | Self::RecoveryStatus { error: false, .. }
                | Self::Imported(_)
                | Self::Failed(driver::ProbeError::Cancelled)
        )
    }
}

impl PostgresPreview {
    pub(super) fn connection_form_is_open(&self) -> bool {
        self.connection_form.is_some()
    }
    pub(super) fn notebook_owner(&self) -> Option<gpui::EntityId> {
        self.session.as_ref().map(workspace::Session::connection_id)
    }

    pub(super) fn notebook_query(
        &self,
        sql: String,
        cancellation: QueryCancellation,
        cx: &mut Context<DatabasePage>,
    ) -> Option<gpui::Task<Result<database::Preview, String>>> {
        let session = self.session.as_ref()?;
        let (endpoint, password, ca) = (session.endpoint.clone(), session.password.clone(), session.ca.clone());
        Some(cx.background_spawn(async move {
            let input = driver::SqlRead { sql: &sql, range: None, explain: false, values: None };
            match driver::sql_preview(endpoint, password, ca.as_deref(), input, &cancellation) {
                Ok(driver::SqlOutcome::Preview(preview)) => Ok(preview),
                Ok(driver::SqlOutcome::Parameters(_)) => Err(t("Run parameterized queries in a SQL tab.").into()),
                Err(error) => Err(Notice::Failed(error).label().to_owned()),
            }
        }))
    }

    pub(super) fn analysis_sources(&self) -> Option<(super::result_analysis::Snapshot, Vec<super::result_analysis::Snapshot>)> {
        self.session.as_ref()?.analysis_sources()
    }

    pub(super) fn schema_diagram_owner(&self) -> Option<gpui::EntityId> {
        self.session.as_ref().filter(|session| session.endpoint.engine.supports_full_workspace()).map(workspace::Session::connection_id)
    }

    pub(super) fn schema_diagram_task(
        &self,
        cancellation: QueryCancellation,
        cx: &mut Context<DatabasePage>,
    ) -> Option<gpui::Task<Result<super::schema_diagram::SchemaGraph, String>>> {
        use super::schema_diagram::{DiagramTable, SchemaGraph};
        use super::schema_view::relationships::{Edge, Node};

        let session = self.session.as_ref().filter(|session| session.endpoint.engine.supports_full_workspace())?;
        let endpoint = session.endpoint.clone();
        let password = session.password.clone();
        let ca = session.ca.clone();
        let schema = session
            .data
            .selected
            .as_ref()
            .map(|relation| relation.schema.clone())
            .or_else(|| session.catalog.relations.first().map(|relation| relation.schema.clone()))
            .unwrap_or_else(|| if endpoint.engine == Engine::Mysql { endpoint.database.clone() } else { "public".into() });
        Some(cx.background_spawn(async move {
            let snapshot =
                driver::schema_snapshot(endpoint, password, ca.as_deref(), &schema, &cancellation).map_err(|error| Notice::Failed(error).label().to_owned())?;
            let tables: Vec<_> = snapshot
                .tables
                .iter()
                .filter(|table| table.object.kind == "table")
                .map(|table| DiagramTable {
                    node: Node { schema: table.object.schema.clone(), name: table.object.name.clone() },
                    columns: table.columns.iter().map(|column| (column.name.clone(), column.data_type.clone(), column.primary_key > 0)).collect(),
                })
                .collect();
            let mut edges = Vec::new();
            for table in snapshot.tables {
                let from = Node { schema: table.object.schema, name: table.object.name };
                for key in table.foreign_keys {
                    let to = Node { schema: key.target_schema, name: key.target_name };
                    edges.push(Edge {
                        name: Some(key.name),
                        from: from.clone(),
                        target_visible: tables.iter().any(|table| table.node == to),
                        to,
                        columns: key.columns.into_iter().map(|column| (column.from, column.to)).collect(),
                        on_update: key.on_update,
                        on_delete: key.on_delete,
                    });
                }
            }
            Ok(SchemaGraph { scope: schema, tables, edges, limited: !snapshot.scope_complete || snapshot.relationships_limited })
        }))
    }

    pub(super) fn design_scope(&self) -> Option<(database::SqlDialect, Option<String>)> {
        let session = self.session.as_ref()?;
        let dialect = match session.endpoint.engine {
            Engine::Postgres => database::SqlDialect::Postgres,
            Engine::Mysql => database::SqlDialect::Mysql,
            Engine::SqlServer => database::SqlDialect::SqlServer,
        };
        let schema = session
            .data
            .selected
            .as_ref()
            .map(|relation| relation.schema.clone())
            .or_else(|| matches!(session.endpoint.engine, Engine::Mysql).then(|| session.endpoint.database.clone()));
        Some((dialect, schema))
    }

    fn clear_comparison_reports(&mut self) {
        self.schema_report = None;
        self.data_report = None;
    }

    fn comparison_open(&self) -> bool {
        self.schema_report.is_some() || self.data_report.is_some()
    }
    pub(super) fn saved_query_owner(&self) -> Option<SavedQueryOwner> {
        let session = self.session.as_ref()?;
        let document = if session.sql_active() { session.sql.tab_id } else { session.data.id };
        let scope_key = session.profile.as_ref().map_or_else(
            || {
                let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
                digest.update(session.endpoint.engine.label().as_bytes());
                digest.update(b"\0");
                let plain = session.endpoint.clone().with_ssh_bastion(None).and_then(|endpoint| endpoint.with_mysql_session_time_zone(None));
                if Endpoint::parse_for(session.endpoint.engine, &session.endpoint.address()) == plain {
                    digest.update(session.endpoint.address().as_bytes());
                } else {
                    digest.update(b"structured\0");
                    for value in [&session.endpoint.user, &session.endpoint.host, &session.endpoint.database] {
                        digest.update(value.as_bytes());
                        digest.update(b"\0");
                    }
                    digest.update(&session.endpoint.port.to_be_bytes());
                }
                digest.update(b"\0");
                digest.update(session.ca.as_deref().unwrap_or_default().as_bytes());
                if let Some(alias) = session.endpoint.ssh_bastion() {
                    digest.update(b"\0ssh\0");
                    digest.update(alias.as_bytes());
                }
                if let Some(identity) = session.endpoint.client_identity_digest.as_deref() {
                    digest.update(b"\0client-identity\0");
                    digest.update(identity.as_bytes());
                }
                if let Some(zone) = session.endpoint.mysql_session_time_zone() {
                    digest.update(b"\0mysql-session-time-zone\0");
                    digest.update(zone.as_bytes());
                }
                let fingerprint: String = digest.finish().as_ref().iter().map(|byte| format!("{byte:02x}")).collect();
                format!("endpoint/{fingerprint}")
            },
            |profile| format!("profile/{}", profile.id()),
        );
        Some(SavedQueryOwner::Remote { connection: session.connection_id(), document, scope_key })
    }

    pub(super) fn saved_query_sql(&self) -> Option<&Entity<TextField>> {
        let session = self.session.as_ref().filter(|session| session.sql_active())?;
        Some(&session.sql.field)
    }

    pub(super) fn can_open_saved_query(&self) -> bool {
        self.session.as_ref().is_some_and(workspace::Session::can_open_sql)
    }

    pub(super) fn picker_is_open(&self) -> bool {
        self.picker.is_some()
    }

    pub(super) fn active_picker(&self) -> Option<&Entity<Picker>> {
        self.picker.as_ref().map(|state| &state.picker)
    }

    pub(super) fn stop(&mut self, cx: &App) {
        self.connection_form = None;
        if !self.applying() {
            self.clear_comparison_reports();
        }
        if !self.applying() && self.import.as_ref().is_none_or(|flow| !flow.outcome_unknown()) {
            self.import = None;
        }
        // Retain drafts and unconfirmed outcomes if the module is disabled.
        if self.navigation_blocked() {
            if !self.applying() {
                self.picker = None;
                self.cancel_work();
            }
            return;
        }
        self.picker = None;
        self.notice = None;
        self.park_sql_drafts(cx);
        self.session = None;
        self.completion_load = None;
        self.completion_note = None;
        self.cancel_work();
    }

    fn cancel_work(&mut self) {
        if let Some(work) = self.work.take() {
            work.cancellation.cancel();
        }
    }

    fn start_work(&mut self, kind: WorkKind) -> (u64, QueryCancellation) {
        self.cancel_work();
        self.item_generation = self.item_generation.wrapping_add(1);
        let cancellation = QueryCancellation::default();
        self.work = Some(Work { id: self.item_generation, kind, cancellation: cancellation.clone() });
        self.notice = None;
        (self.item_generation, cancellation)
    }

    fn finish_work(&mut self, id: u64) -> bool {
        if self.work.as_ref().is_none_or(|work| work.id != id) {
            return false;
        }
        self.work.take();
        true
    }

    pub(super) fn running(&self) -> bool {
        self.work.is_some()
    }

    pub(super) fn can_cancel(&self) -> bool {
        self.work.as_ref().is_some_and(|work| {
            !work.cancellation.is_cancelled()
                && !matches!(
                    work.kind,
                    WorkKind::Saving
                        | WorkKind::SavingPassword
                        | WorkKind::SavingTlsTrust
                        | WorkKind::Removing
                        | WorkKind::RemovingTransferJobRecord
                        | WorkKind::ExportingAudit
                        | WorkKind::ApplyingEdits
                        | WorkKind::ApplyingImport
                        | WorkKind::ApplyingDataTransfer
                        | WorkKind::ReviewingSchemaMigration
                        | WorkKind::ApplyingSchemaMigration
                        | WorkKind::ApplyingSqlWrite
                        | WorkKind::ApplyingServerRestore
                        | WorkKind::UpdatingRecoveryService
                )
        })
    }

    pub(super) fn exporting(&self) -> bool {
        self.work.as_ref().is_some_and(|work| matches!(work.kind, WorkKind::Exporting | WorkKind::ExportingProfileTemplate))
    }

    fn applying(&self) -> bool {
        self.work.as_ref().is_some_and(|work| {
            matches!(
                work.kind,
                WorkKind::ApplyingEdits
                    | WorkKind::ApplyingImport
                    | WorkKind::ApplyingDataTransfer
                    | WorkKind::ApplyingSchemaMigration
                    | WorkKind::ApplyingSqlWrite
                    | WorkKind::ApplyingServerRestore
                    | WorkKind::SavingPassword
                    | WorkKind::SavingTlsTrust
            )
        })
    }

    pub(super) fn navigation_blocked(&self) -> bool {
        self.applying() || self.import.is_some() || self.session.as_ref().is_some_and(workspace::Session::has_pending_edits)
    }

    fn environment(&self) -> Environment {
        self.session.as_ref().and_then(|session| session.profile.as_ref()).map_or(Environment::default(), |profile| profile.environment)
    }

    fn effective_environment(&self) -> Environment {
        self.session.as_ref().map_or(Environment::Unclassified, |session| effective_environment(&self.policy, &session.endpoint, self.environment()))
    }

    pub(super) fn environment_indicator(&self, p: &Palette) -> (String, u32) {
        let environment = self.effective_environment();
        let label = if self.managed_environment() { tf("{} (managed)", &[&environment.label()]) } else { environment.label().to_owned() };
        let color = match environment {
            Environment::Unclassified => p.text_muted,
            Environment::Development => p.success,
            Environment::Staging => p.warning,
            Environment::Production => p.danger,
        };
        (label, color)
    }

    fn managed_environment(&self) -> bool {
        self.session.as_ref().is_some_and(|session| matches!(self.policy.classification(&session.endpoint), policy::Classification::Managed(_)))
    }

    pub(super) fn editing_armed(&self) -> bool {
        self.session.as_ref().is_some_and(|session| session.data_active() && session.data.edit.armed) && self.row_edits_available()
    }

    pub(super) fn running_sql(&self) -> bool {
        self.work.as_ref().is_some_and(|work| matches!(work.kind, WorkKind::Sql(_) | WorkKind::SqlScript(_)))
    }

    pub(super) fn sql_editor_visible(&self) -> bool {
        self.import.is_none() && !self.comparison_open() && self.session.as_ref().is_some_and(workspace::Session::sql_active)
    }

    pub(super) fn uses_workspace_catalog(&self) -> bool {
        self.import.is_none() && self.schema_report.is_none() && !self.data_report.as_ref().is_some_and(|report| report.is_paged())
    }

    pub(super) fn can_save(&self) -> bool {
        !self.running() && self.unsaved()
    }

    pub(super) fn unsaved(&self) -> bool {
        self.session.as_ref().is_some_and(|session| session.profile.is_none())
    }

    pub(super) fn connected(&self) -> bool {
        self.session.is_some()
    }

    pub(super) fn client_identity_active(&self) -> bool {
        self.session.as_ref().is_some_and(|session| session.endpoint.client_identity_required())
    }

    pub(super) fn connection_label(&self) -> Option<&str> {
        let session = self.session.as_ref()?;
        Some(session.profile.as_ref().map_or(&session.endpoint.database, |profile| &profile.name))
    }

    pub(super) fn reviewed_writes_available(&self) -> bool {
        self.session
            .as_ref()
            .filter(|session| session.endpoint.engine.supports_full_workspace() && !session.endpoint.client_identity_required())
            .and_then(|session| session.profile.as_ref())
            .is_some_and(|profile| self.policy.allows_for(&profile.endpoint, profile.environment))
    }

    fn row_edits_available(&self) -> bool {
        if let Some(session) = self.session.as_ref().filter(|session| session.endpoint.engine == Engine::SqlServer) {
            return session.profile.as_ref().is_some_and(|profile| {
                profile.endpoint == session.endpoint
                    && profile.ca == session.ca
                    && self.policy.allows_sqlserver_row_write(&profile.endpoint, profile.environment)
            });
        }
        self.reviewed_writes_available()
    }

    pub(super) fn write_access_label(&self) -> &'static str {
        if self.client_identity_active() {
            t("Read-only")
        } else if self.editing_armed() {
            t("Staged edits enabled")
        } else if self.session.as_ref().is_some_and(|session| session.endpoint.engine == Engine::SqlServer) {
            if self.row_edits_available() { t("Row edits require review") } else { t("Read-only") }
        } else if self.reviewed_writes_available() {
            t("Writes require review")
        } else if let Some(label) = self.managed_policy_block_label() {
            label
        } else if self.unsaved() {
            t("Read-only until saved")
        } else {
            t("Read-only")
        }
    }

    pub(super) fn managed_policy_block_label(&self) -> Option<&'static str> {
        let session = self.session.as_ref()?;
        let environment = self.environment();
        if self.policy.status() == policy::Status::Unavailable {
            return environment.allows_reviewed_writes().then(|| t("Managed database policy unavailable"));
        }
        match self.policy.classification(&session.endpoint) {
            policy::Classification::Managed(managed) if session.profile.is_some() && managed != environment => {
                Some(t("Profile environment differs from managed policy"))
            }
            policy::Classification::Unlisted => Some(t("Endpoint unlisted by managed policy")),
            policy::Classification::Conflict => Some(t("Managed endpoint policies disagree")),
            _ if environment.allows_reviewed_writes() && !self.row_edits_available() => Some(t("Writes blocked by managed policy")),
            _ => None,
        }
    }

    pub(super) fn ssh_label(&self) -> Option<String> {
        self.session.as_ref().and_then(|session| ssh::route_label(&session.endpoint))
    }

    pub(super) fn connection_security(&self) -> Option<(&'static str, String)> {
        let session = self.session.as_ref()?;
        let trust = if session.ca.is_some() { t("TLS · Custom CA") } else { t("TLS · System trust") };
        let mut route = if session.endpoint.client_identity_required() {
            t("Direct connection with client certificate").to_owned()
        } else {
            self.ssh_label().unwrap_or_else(|| t("Direct connection").to_owned())
        };
        if let Some(zone) = session.endpoint.mysql_session_time_zone() {
            route.push_str(&format!(" · UTC{zone}"));
        }
        Some((trust, route))
    }

    pub(super) fn engine_label(&self) -> Option<&'static str> {
        self.session.as_ref().map(|session| session.endpoint.engine.label())
    }

    pub(super) fn panel(&self, p: &Palette) -> impl IntoElement {
        let message = if let Some(work) = &self.work {
            (!matches!(work.kind, WorkKind::Profiles)).then(|| {
                (
                    match work.kind {
                        WorkKind::Profiles => t("Reading saved connections…"),
                        WorkKind::TestingConnection => t("Testing database connection…"),
                        WorkKind::Certificate => t("Choosing a CA certificate…"),
                        WorkKind::ClientIdentityFiles => t("Reading TLS client identity…"),
                        WorkKind::SshHosts => t("Reading SSH hosts…"),
                        WorkKind::ReadingProfileTemplate => t("Reading connection template…"),
                        WorkKind::ReadingAudit => t("Reading database audit history…"),
                        WorkKind::ExportingAudit => t("Exporting database audit history…"),
                        WorkKind::RecoveryJobs => t("Reading recovery jobs…"),
                        WorkKind::ReadingDatabaseJobs => t("Reading database jobs…"),
                        WorkKind::ReadingTransferJobs => t("Reading transfer jobs…"),
                        WorkKind::RemovingTransferJobRecord => t("Removing transfer record…"),
                        WorkKind::UpdatingRecoveryService => t("Updating background scheduling…"),
                        WorkKind::CheckingRecoveryTools => t("Checking database recovery tools…"),
                        WorkKind::BackingUpServer if work.cancellation.is_cancelled() => t("Cancelling backup…"),
                        WorkKind::BackingUpServer => t("Creating and verifying database backup…"),
                        WorkKind::ReviewingServerRestore => t("Verifying backup and destination…"),
                        WorkKind::ApplyingServerRestore => t("Creating and restoring database…"),
                        WorkKind::ExportingProfileTemplate if work.cancellation.is_cancelled() => t("Cancelling export…"),
                        WorkKind::ExportingProfileTemplate => t("Exporting connection template…"),
                        WorkKind::Credentials => t("Reading the system credential store…"),
                        WorkKind::Connecting => t("Connecting to the database…"),
                        WorkKind::VerifyingPassword => t("Verifying the new password…"),
                        WorkKind::VerifyingTlsTrust => t("Verifying TLS trust…"),
                        WorkKind::Reading => t("Reading database rows…"),
                        WorkKind::RefreshingSchema => t("Refreshing schema…"),
                        WorkKind::ReadingStructure => t("Reading database structure…"),
                        WorkKind::ComparingStructure => t("Comparing database structures…"),
                        WorkKind::ChoosingSchemaTarget => t("Reading saved comparison connections…"),
                        WorkKind::ReadingSchemaNames => t("Reading source and target schemas…"),
                        WorkKind::ComparingSchemas => t("Comparing schemas…"),
                        WorkKind::ReviewingSchemaMigration => t("Verifying schema changes…"),
                        WorkKind::ApplyingSchemaMigration => t("Applying schema changes…"),
                        WorkKind::ReadingDataTargets => t("Reading target tables…"),
                        WorkKind::ComparingData => t("Comparing table data…"),
                        WorkKind::ReviewingDataTransfer => t("Preparing row transfer SQL…"),
                        WorkKind::ApplyingDataTransfer => t("Transferring selected rows…"),
                        WorkKind::Sql(_) | WorkKind::SqlScript(_) if work.cancellation.is_cancelled() => t("Cancelling query…"),
                        WorkKind::Sql(SqlMode::Run) => t("Running query…"),
                        WorkKind::Sql(SqlMode::Explain) => t("Reading query plan…"),
                        WorkKind::SqlScript(phase) => phase.label(),
                        WorkKind::ReviewingSqlWrite => t("Checking SQL write…"),
                        WorkKind::ApplyingSqlWrite => t("Applying reviewed SQL…"),
                        WorkKind::Exporting if work.cancellation.is_cancelled() => t("Cancelling export…"),
                        WorkKind::Exporting => t("Exporting data…"),
                        WorkKind::InspectingImport => t("Reading import file and destination columns…"),
                        WorkKind::ReviewingImport => t("Validating import rows…"),
                        WorkKind::ApplyingImport => t("Importing rows…"),
                        WorkKind::CheckingEditEligibility => t("Checking table editing requirements…"),
                        WorkKind::ReviewingEdits => t("Preparing change review…"),
                        WorkKind::ApplyingEdits => t("Applying reviewed edits…"),
                        WorkKind::ReconcilingEdits => t("Reloading table data…"),
                        WorkKind::Saving | WorkKind::SavingPassword | WorkKind::SavingTlsTrust => t("Saving database connection…"),
                        WorkKind::Removing => t("Removing database connection…"),
                    },
                    false,
                )
            })
        } else {
            self.notice.as_ref().map(|notice| (notice.label(), notice.is_error())).or_else(|| {
                if !self.session.as_ref().is_some_and(workspace::Session::sql_active) {
                    return None;
                }
                self.completion_note.as_ref().map(|note| {
                    (
                        match note {
                            CompletionNote::Partial => t("SQL completion is using a partial catalog."),
                            CompletionNote::Unavailable => t("Column suggestions are unavailable. Table suggestions are still available."),
                        },
                        false,
                    )
                })
            })
        };
        div().flex_none().min_w_0().when_some(message, |panel, (label, error)| {
            let label = label.to_owned();
            panel.child(
                div()
                    .debug_selector(|| "postgres-probe-status".into())
                    .relative()
                    .px(px(10.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(c(p.border))
                    .text_color(c(if error { p.danger } else { p.text_muted }))
                    .child(control(Control::live_status(t("Database Manager"), "postgres-probe-status", label.clone())))
                    .child(label),
            )
        })
    }
}

impl Drop for PostgresPreview {
    fn drop(&mut self) {
        if !self.applying() {
            self.cancel_work();
        }
    }
}

fn effective_environment(policy: &policy::Policy, endpoint: &Endpoint, local: Environment) -> Environment {
    match policy.classification(endpoint) {
        policy::Classification::Local => local,
        policy::Classification::Managed(environment) => environment,
        policy::Classification::Unlisted if policy.status() == policy::Status::Unavailable => local,
        policy::Classification::Unlisted | policy::Classification::Conflict => Environment::Unclassified,
    }
}

fn profile_write_error(error: &(dyn std::error::Error + 'static)) -> Notice {
    if error.downcast_ref::<policy::Denied>().is_some() {
        Notice::Failed(driver::ProbeError::PolicyDenied)
    } else if error.downcast_ref::<audit_delivery::Unavailable>().is_some() {
        Notice::AuditDeliveryUnavailable
    } else if error.downcast_ref::<audit::Unavailable>().is_some() {
        Notice::AuditUnavailable
    } else {
        Notice::ProfileWriteChanged
    }
}

impl DatabasePage {
    pub(super) fn watch_database_policy(&mut self, cx: &mut Context<Self>) {
        self.refresh_database_policy(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                if this.update(cx, |page, cx| page.refresh_database_policy(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn refresh_database_policy(&mut self, cx: &mut Context<Self>) {
        if self.postgres.policy_loading || !cx.global::<Settings>().database_enabled {
            return;
        }
        self.postgres.policy_loading = true;
        let read = cx.background_spawn(async { policy::Policy::read() });
        cx.spawn(async move |page, cx| {
            let policy = read.await;
            page.update(cx, |page, cx| {
                page.postgres.policy_loading = false;
                if page.postgres.policy != policy {
                    page.postgres.policy = policy;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn open_postgres_probe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_file
            || self.query_cancel.is_some()
            || self.postgres.running_sql()
            || self.sqlite_recovery_work.is_some()
            || self.sqlite_edit_navigation_blocked()
            || self.sqlite_import_blocks_navigation()
            || !cx.global::<Settings>().database_enabled
        {
            return;
        }
        if self.postgres.running() {
            if self.postgres.can_cancel() {
                if let Some(work) = self
                    .postgres
                    .work
                    .as_ref()
                    .filter(|work| matches!(work.kind, WorkKind::Exporting | WorkKind::ExportingProfileTemplate | WorkKind::BackingUpServer))
                {
                    work.cancellation.cancel();
                } else {
                    self.postgres.cancel_work();
                    self.postgres.notice = Some(Notice::Failed(driver::ProbeError::Cancelled));
                }
                cx.notify();
            }
            return;
        }
        if self.postgres.navigation_blocked() {
            self.postgres.notice = Some(Notice::PendingEdits);
            cx.notify();
            return;
        }
        if self.postgres.picker.is_some() {
            self.dismiss_postgres_picker(window, cx);
            return;
        }
        self.inline_picker = None;
        let (id, _) = self.postgres.start_work(WorkKind::Profiles);
        cx.spawn_in(window, async move |this, cx| {
            let result = saved::load_saved_connections(cx).await;
            this.update_in(cx, |page, window, cx| {
                if !page.postgres.finish_work(id) {
                    return;
                }
                match result {
                    Ok((store, saved)) => page.pick_postgres_profile(store, saved, window, cx),
                    Err(_) => {
                        page.prompt_database_engine(window, cx);
                        page.postgres.notice = Some(Notice::ProfilesUnavailable);
                    }
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn set_postgres_picker(
        &mut self,
        picker: Entity<Picker>,
        confirm: impl FnMut(&mut Self, &Entity<Picker>, Pick, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_postgres_picker_with_focus(picker, None, confirm, window, cx);
    }

    fn set_postgres_picker_with_focus(
        &mut self,
        picker: Entity<Picker>,
        return_focus: Option<FocusHandle>,
        mut confirm: impl FnMut(&mut Self, &Entity<Picker>, Pick, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe_in(&picker, window, move |page, picker, event: &PickerEvent, window, cx| {
            if page.postgres.picker.as_ref().is_none_or(|active| &active.picker != picker) {
                return;
            }
            match event {
                PickerEvent::Confirm(pick) => confirm(page, picker, *pick, window, cx),
                PickerEvent::Dismiss => {
                    page.dismiss_postgres_picker(window, cx);
                    if let Some(focus) = &return_focus {
                        window.focus(focus);
                    }
                }
                _ => {}
            }
        });
        window.focus(&picker.focus_handle(cx));
        self.postgres.picker = Some(browse::InlinePicker { picker, _subscription: subscription });
        cx.notify();
    }

    fn prompt_database_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let engines = [Engine::Postgres, Engine::Mysql, Engine::SqlServer];
        let mut items: Vec<_> = engines.iter().map(|engine| pick_item(engine.label(), None)).collect();
        let recovery = (!self.postgres.connected()).then_some(items.len());
        if recovery.is_some() {
            items.push(pick_item(t("SQLite backup and restore…"), None));
        }
        let jobs = items.len();
        items.push(pick_item(t("Recovery jobs…"), None));
        let transfers = items.len();
        items.push(pick_item(t("Transfer jobs…"), None));
        let picker = cx.new(|cx| {
            Picker::new(vec![Source::List { prefix: "", items }], t("Choose a database engine"), "", None, cx).with_action_menu([engines.len(), 0, 0, 0])
        });
        self.set_postgres_picker(
            picker,
            move |page, _, pick, window, cx| {
                if let Pick::Item { index, .. } = pick {
                    if let Some(&engine) = engines.get(index) {
                        page.open_database_connection_form(engine, window, cx);
                    } else if Some(index) == recovery {
                        page.open_sqlite_recovery(window, cx);
                    } else if index == jobs {
                        page.open_recovery_jobs(window, cx);
                    } else if index == transfers {
                        page.open_transfer_jobs(window, cx);
                    }
                }
            },
            window,
            cx,
        );
    }

    #[cfg(test)]
    fn prompt_postgres_address(&mut self, engine: Engine, window: &mut Window, cx: &mut Context<Self>) {
        if !driver::available() {
            self.dismiss_postgres_picker(window, cx);
            self.postgres.notice = Some(Notice::Failed(driver::ProbeError::Unavailable));
            cx.notify();
            return;
        }
        self.postgres.notice = None;
        let source = Source::Input { verb: t("Connection security"), kind: InputKind::Text };
        let picker = cx.new(|cx| {
            Picker::new(vec![source], &tf("{} address", &[&engine.label()]), "", None, cx)
                .with_message(tf("Use user@host:port database. The default port is {}.", &[&engine.port()]))
        });
        self.set_postgres_picker(
            picker,
            move |page, picker, _, window, cx| match Endpoint::parse_for(engine, picker.read(cx).query()) {
                Some(endpoint) => page.prompt_postgres_trust(endpoint, window, cx),
                None => {
                    page.postgres.notice = Some(Notice::InvalidAddress);
                    cx.notify();
                }
            },
            window,
            cx,
        );
    }

    fn choose_postgres_ca(&mut self, endpoint: Endpoint, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_postgres_picker(window, cx);
        let (id, _) = self.postgres.start_work(WorkKind::Certificate);
        let selection = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("Choose a PEM CA certificate…").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = match selection.await {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        let task = cx.background_spawn(async move { read_ca(&path) });
                        Some(task.await)
                    } else {
                        None
                    }
                }
                Ok(Err(_)) => Some(Err(std::io::Error::other("certificate selection failed"))),
                _ => None,
            };
            this.update_in(cx, |page, window, cx| {
                if !page.postgres.finish_work(id) {
                    return;
                }
                match result {
                    Some(Ok(ca)) => page.prompt_postgres_password(endpoint, Some(ca), None, window, cx),
                    Some(Err(_)) => {
                        page.prompt_postgres_trust(endpoint, window, cx);
                        page.postgres.notice = Some(Notice::InvalidCertificate);
                    }
                    None => page.prompt_postgres_trust(endpoint, window, cx),
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn prompt_postgres_password(&mut self, endpoint: Endpoint, ca: Option<String>, profile: Option<Profile>, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_postgres_password_for_job(endpoint, ca, profile, None, window, cx);
    }

    fn prompt_postgres_password_for_job(
        &mut self,
        endpoint: Endpoint,
        ca: Option<String>,
        profile: Option<Profile>,
        job: Option<schema_compare::data::OpenTransferJob>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.postgres.notice = None;
        let source = Source::Secret { verb: t("Connect") };
        let picker =
            cx.new(|cx| Picker::new(vec![source], t("Database password"), "", None, cx).with_message(t("The password is kept in memory while connected.")));
        let mut connection = Some((endpoint, ca, profile, job));
        self.set_postgres_picker(
            picker,
            move |page, picker, _, window, cx| {
                if let Some((endpoint, ca, profile, job)) = connection.take() {
                    let password = picker.read(cx).query().to_owned();
                    picker.update(cx, |picker, cx| picker.set_query(String::new(), cx));
                    page.dismiss_postgres_picker(window, cx);
                    let target = ConnectionTarget { endpoint, ca, profile, lease: None };
                    page.connect_postgres_for_job(target, password, PasswordOrigin::Entered, job, window, cx);
                }
            },
            window,
            cx,
        );
    }

    pub(super) fn dismiss_postgres_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.postgres.picker = None;
        self.postgres.notice = None;
        window.focus(&self.toolbar_focus[ToolbarAction::ProbePostgres as usize]);
        cx.notify();
    }

    pub(super) fn open_remote_saved_query(&mut self, sql: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.postgres.session.as_mut() else { return };
        if session.open_sql(window, cx) {
            self.postgres.schema_report = None;
            self.postgres.data_report = None;
            session.reveal_document(session.sql.tab_id);
            session.sql.field.update(cx, |field, cx| field.set_text(sql, cx));
            window.focus(&session.sql.field.focus_handle(cx));
            cx.notify();
        }
    }

    #[cfg(test)]
    fn connect_postgres(
        &mut self,
        endpoint: Endpoint,
        ca: Option<String>,
        profile: Option<Profile>,
        password: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = ConnectionTarget { endpoint, ca, profile, lease: None };
        self.connect_postgres_for_job(target, password, PasswordOrigin::Supplied, None, window, cx);
    }

    fn connect_postgres_for_job(
        &mut self,
        target: ConnectionTarget,
        password: String,
        origin: PasswordOrigin,
        job: Option<schema_compare::data::OpenTransferJob>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ConnectionTarget { endpoint, ca, profile, lease } = target;
        if self.postgres.navigation_blocked()
            || self.sqlite_edit_navigation_blocked()
            || self.sqlite_import_blocks_navigation()
            || !cx.global::<Settings>().database_enabled
        {
            return;
        }
        let ad_hoc_sql_server = matches!(origin, PasswordOrigin::Entered) && endpoint.engine == Engine::SqlServer && profile.is_none() && job.is_none();
        let retry = (!endpoint.client_identity_required() && (profile.is_some() || ad_hoc_sql_server)).then(|| (endpoint.clone(), ca.clone(), profile.clone()));
        let (id, token) = self.postgres.start_work(WorkKind::Connecting);
        let task = cx.background_spawn(async move {
            let result = (|| {
                if job.as_ref().is_some_and(|job| !job.current()) {
                    return Err(schema_compare::data::transfer_job_changed_notice());
                }
                let mut lease = lease;
                if let Some(saved) = &profile {
                    if saved.endpoint != endpoint || saved.ca != ca {
                        return Err(saved_connection_lease_notice(profiles::ConnectionLeaseError::Changed, job.is_some()));
                    }
                    if let Some(transaction) = &lease {
                        transaction.require_current_connection(saved).map_err(|error| saved_connection_lease_notice(error, job.is_some()))?;
                    } else {
                        let store = profiles::Store::open_default().map_err(|_| Notice::ProfilesUnavailable)?;
                        lease = Some(store.lease_current_connection(saved).map_err(|error| saved_connection_lease_notice(error, job.is_some()))?);
                    }
                }
                driver::verify(endpoint.clone(), password.clone(), ca.as_deref(), &token).map_err(Notice::Failed)?;
                let catalog = driver::objects(endpoint.clone(), password.clone(), ca.as_deref(), &token).map_err(Notice::Failed)?;
                if let (Some(lease), Some(saved)) = (&lease, &profile) {
                    lease.require_current_connection(saved).map_err(|error| saved_connection_lease_notice(error, job.is_some()))?;
                }
                Ok((endpoint, ca, profile, password, catalog, lease))
            })();
            (result, job)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result, job) = task.await;
            this.update_in(cx, |page, window, cx| {
                if !page.postgres.finish_work(id) {
                    return;
                }
                match result {
                    Ok((endpoint, ca, profile, password, catalog, lease)) => {
                        if page.postgres.navigation_blocked() || !cx.global::<Settings>().database_enabled {
                            cx.notify();
                            return;
                        }
                        page.postgres.clear_comparison_reports();
                        page.postgres.connection_form = None;
                        page.saved_query_notice = None;
                        let entered_saved_password =
                            matches!(origin, PasswordOrigin::Entered) && profile.is_some() && job.is_none() && !endpoint.client_identity_required();
                        let mut session = workspace::Session::new(endpoint, ca, password, catalog, profile, window, cx);
                        session.entered_saved_password = entered_saved_password;
                        page.postgres.replace_sql_drafts(&mut session, window, cx);
                        window.focus(&session.focus_handle(cx));
                        page.postgres.session = Some(session);
                        drop(lease);
                        page.load_postgres_completion(cx);
                        if let Some(job) = job {
                            page.compare_saved_transfer_source(job, window, cx);
                        }
                    }
                    Err(notice) => {
                        if matches!(origin, PasswordOrigin::ConnectionForm) {
                            page.show_connection_form_error(notice, window);
                            cx.notify();
                            return;
                        }
                        if let Some((endpoint, ca, profile)) = retry
                            && (profile.is_some()
                                || (page.document_switch_allowed(cx)
                                    && !page.postgres.navigation_blocked()
                                    && !page.sqlite_edit_navigation_blocked()
                                    && !page.sqlite_import_blocks_navigation()))
                        {
                            match notice {
                                Notice::Failed(driver::ProbeError::ReadIssue(driver::ReadIssue::AuthenticationFailed)) => {
                                    page.prompt_postgres_password_for_job(endpoint, ca, profile, job, window, cx);
                                }
                                Notice::Failed(driver::ProbeError::ReadIssue(driver::ReadIssue::TlsFailed)) if profile.is_none() => {
                                    page.prompt_postgres_trust(endpoint, window, cx);
                                }
                                _ => {}
                            }
                        }
                        page.postgres.notice = Some(match notice {
                            Notice::Failed(driver::ProbeError::ReadIssue(driver::ReadIssue::PermissionDenied)) => Notice::DatabaseAccessDenied,
                            notice => notice,
                        });
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn disconnect_postgres(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.postgres.navigation_blocked() {
            return;
        }
        self.postgres.stop(cx);
        self.saved_query_notice = None;
        window.focus(&self.toolbar_focus[ToolbarAction::ProbePostgres as usize]);
        cx.notify();
    }

    fn open_postgres_relation(&mut self, relation: driver::RemoteRelation, window: &mut Window, cx: &mut Context<Self>) {
        if !self.document_switch_allowed(cx) {
            return;
        }
        let Some(session) = self.postgres.session.as_mut() else { return };
        if !session.catalog.relations.contains(&relation) {
            return;
        }
        if !session.open_data(relation.clone(), cx) {
            self.postgres.notice = Some(Notice::DataTabLimit);
            cx.notify();
            return;
        }
        self.postgres.schema_report = None;
        self.postgres.data_report = None;
        session.show_data();
        if session.data.preview.is_some() || session.data.edit.has_pending() {
            cx.notify();
            return;
        }
        let owner = (session.connection_id(), session.data.id);
        let request = session.data.browse.request.clone();
        self.read_postgres_browse(owner, relation, request, window, cx);
    }

    fn active_postgres_browse(&self, identity: gpui::EntityId, tab_id: u64) -> Option<(&driver::BrowseRequest, &Preview)> {
        let session =
            self.postgres.session.as_ref().filter(|session| session.data_active() && session.connection_id() == identity && session.data.id == tab_id)?;
        Some((&session.data.browse.request, session.data.preview.as_ref()?))
    }

    fn request_postgres_browse(&mut self, identity: gpui::EntityId, tab_id: u64, request: driver::BrowseRequest, window: &mut Window, cx: &mut Context<Self>) {
        if !self.document_switch_allowed(cx) || self.active_postgres_browse(identity, tab_id).is_none() {
            return;
        }
        let Some(session) = self.postgres.session.as_ref().filter(|session| !session.data.edit.has_pending()) else { return };
        let Some(relation) = session.data.selected.clone() else { return };
        self.read_postgres_browse((identity, tab_id), relation, request, window, cx);
    }

    fn read_postgres_browse(
        &mut self,
        owner: (gpui::EntityId, u64),
        relation: driver::RemoteRelation,
        request: driver::BrowseRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.postgres.session.as_ref() else { return };
        let (endpoint, ca, password) = (session.endpoint.clone(), session.ca.clone(), session.password.clone());
        let (id, token) = self.postgres.start_work(WorkKind::Reading);
        let task = cx.background_spawn(async move {
            let result = driver::browse_object(endpoint, password, ca.as_deref(), &relation, &request, &token);
            (relation, request, result)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (relation, request, result) = task.await;
            this.update_in(cx, |page, _, cx| {
                if !page.postgres.finish_work(id) {
                    return;
                }
                match result {
                    Ok(preview) => {
                        if let Some(session) = page
                            .postgres
                            .session
                            .as_mut()
                            .filter(|session| (session.connection_id(), session.data.id) == owner && session.data.selected.as_ref() == Some(&relation))
                        {
                            session.set_preview(preview);
                            session.data.browse.request = request;
                        }
                    }
                    Err(error) => page.postgres.notice = Some(Notice::Failed(error)),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn load_postgres_completion(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.postgres.session else { return };
        let sql_server = session.endpoint.engine == Engine::SqlServer;
        let identity = session.connection_id();
        let revision = session.schema_revision;
        // SQL Server's browser also lists relations outside the editor's SELECT scope.
        let tables = session
            .catalog
            .relations
            .iter()
            .filter(|_| !sql_server)
            .map(|relation| PostgresCompletionRelation {
                schema: relation.schema.clone(),
                name: relation.name.clone(),
                columns: Vec::new(),
                unqualified_visible: false,
            })
            .collect::<Vec<_>>();
        let relation_matcher = Arc::new(completion_matcher(&session.endpoint, &tables));
        session.set_completion(relation_matcher, cx);
        let sql_server_objects = sql_server.then(|| session.catalog.relations.clone());
        let (endpoint, ca, password) = (session.endpoint.clone(), session.ca.clone(), session.password.clone());
        self.postgres.completion_note = None;
        let cancellation = QueryCancellation::default();
        let token = cancellation.clone();
        let task = cx.background_spawn(async move {
            let mut catalog = driver::sql_catalog(endpoint.clone(), password, ca.as_deref(), None, &token)?;
            if let Some(objects) = sql_server_objects {
                catalog.truncated |= schema_refresh::retain_sqlserver_completion_tables(&objects, &mut catalog.tables);
            }
            let matcher = Arc::new(completion_matcher(&endpoint, &catalog.tables));
            Ok((matcher, catalog.truncated))
        });
        let completion = cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |page, cx| {
                let Some(session) = page.postgres.session.as_mut().filter(|session| session.connection_id() == identity && session.schema_revision == revision)
                else {
                    return;
                };
                match result {
                    Ok((matcher, truncated)) => {
                        session.set_completion(matcher, cx);
                        page.postgres.completion_note = truncated.then_some(CompletionNote::Partial);
                    }
                    Err(driver::ProbeError::Cancelled) => return,
                    Err(_) => page.postgres.completion_note = Some(CompletionNote::Unavailable),
                }
                cx.notify();
            })
            .ok();
        });
        self.postgres.completion_load = Some(CompletionLoad { _task: completion, cancellation });
    }

    pub(super) fn cancel_postgres_query(&mut self, cx: &mut Context<Self>) {
        if let Some(work) =
            self.postgres.work.as_ref().filter(|work| matches!(work.kind, WorkKind::Sql(_) | WorkKind::SqlScript(_)) && !work.cancellation.is_cancelled())
        {
            work.cancellation.cancel();
            cx.notify();
        }
    }

    pub(super) fn render_postgres_workspace(&self, compact: bool, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        self.postgres_workspace(compact, p, cx)
    }

    pub(super) fn postgres_focus(&self, cx: &App) -> Option<FocusHandle> {
        if let Some(report) = &self.postgres.data_report {
            return Some(report.focus_handle());
        }
        if let Some(report) = &self.postgres.schema_report {
            return Some(report.focus_handle());
        }
        self.postgres.session.as_ref().map(|session| session.focus_handle(cx))
    }
}

fn pick_item(label: &str, detail: Option<String>) -> PickItem {
    PickItem { label: label.to_owned().into(), detail: detail.map(Into::into), keys: None }
}

fn completion_matcher(endpoint: &Endpoint, tables: &[PostgresCompletionRelation]) -> PostgresCompletion {
    match endpoint.engine {
        Engine::Postgres => PostgresCompletion::new(tables),
        Engine::Mysql => PostgresCompletion::for_mysql(&endpoint.database, tables),
        Engine::SqlServer => PostgresCompletion::for_sql_server(tables),
    }
}

fn read_ca(path: &Path) -> std::io::Result<String> {
    let certificate = read_pem_file(path, MAX_CA_BYTES)?;
    if !profiles::certificate_bundle(&certificate) {
        return Err(std::io::Error::other("invalid certificate file"));
    }
    Ok(certificate)
}

fn read_pem_file(path: &Path, limit: u64) -> std::io::Result<String> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("invalid certificate file type"));
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("invalid certificate file type"));
    }
    let mut bytes = Vec::new();
    if file.take(limit + 1).read_to_end(&mut bytes)? as u64 > limit {
        return Err(std::io::Error::other("PEM file exceeds its size limit"));
    }
    String::from_utf8(bytes).map_err(std::io::Error::other)
}

#[cfg(test)]
#[path = "workbench_database_postgres_tests.rs"]
mod tests;
