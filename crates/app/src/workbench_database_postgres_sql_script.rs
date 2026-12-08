//! Run a complete read-only draft and keep each result tied to its statement.

use super::{Results as EditorResults, *};
use crate::workbench::database_glue::sql_parameters::Bindings;
use crate::workbench::database_glue::sql_results;
use crate::workbench::database_glue::sql_results::ScriptPhase;
use futures::channel::oneshot;

pub(in crate::workbench::database_glue::postgres) struct Results {
    generation: u64,
    active: usize,
    previews: Vec<ResultPreview>,
}

impl Results {
    pub(super) fn active(&self) -> &ResultPreview {
        &self.previews[self.active]
    }

    pub(super) fn active_mut(&mut self) -> &mut ResultPreview {
        &mut self.previews[self.active]
    }
}

pub(super) struct Attempt {
    draft: String,
    spans: Vec<std::ops::Range<usize>>,
}

impl Attempt {
    pub(super) fn matches_editor(&self, editor: &Editor, cx: &App) -> bool {
        editor.field.read(cx).text() == self.draft
    }
}

impl DatabasePage {
    pub(in crate::workbench::database_glue::postgres) fn execute_postgres_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.document_switch_allowed(cx) {
            return;
        }
        let Some(session) = self.postgres.session.as_mut().filter(|session| session.sql_active() && !session.sql.write_panel_open()) else { return };
        if !session.endpoint.engine.supports_full_workspace() {
            return;
        }
        let Some(dialect) = dialect(session.endpoint.engine) else { return };
        session.sql.parameter_prompt = None;
        let draft = session.sql.field.read(cx).text().to_owned();
        let spans = match database::sql_statement_spans(&draft, dialect) {
            Ok(spans) if !spans.is_empty() => spans,
            _ => {
                session.sql.set_error(invalid_script());
                cx.notify();
                return;
            }
        };
        self.start_postgres_script(Attempt { draft, spans }, None, window, cx);
    }

    pub(super) fn start_postgres_script(&mut self, attempt: Attempt, bindings: Option<Bindings>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.postgres.session.as_mut() else { return };
        session.sql.field.update(cx, |field, cx| field.dismiss_sql_suggestions(cx));
        let connection = session.connection_id();
        let owner = session.sql.field.entity_id();
        let (endpoint, ca, password) = (session.endpoint.clone(), session.ca.clone(), session.password.clone());
        session.sql.clear_error();
        let (id, token) = self.postgres.start_work(WorkKind::SqlScript(ScriptPhase::Processing));
        let cancellation = token.clone();
        let started_at = std::time::Instant::now();
        let (on_start, started) = oneshot::channel();
        let task = self.spawn_sql_read(
            move || {
                let input = driver::SqlScript { sql: &attempt.draft, ranges: &attempt.spans, bindings: bindings.as_ref() };
                let result = driver::query_script(endpoint, password, ca.as_deref(), input, &token, on_start);
                (attempt, result)
            },
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let (attempt, result) = sql_results::wait_for_script(task, started, || {
                this.update_in(cx, |page, _, cx| {
                    if let Some(work) = page.postgres.work.as_mut()
                        && work.id == id
                        && matches!(work.kind, WorkKind::SqlScript(ScriptPhase::Processing))
                        && !work.cancellation.is_cancelled()
                    {
                        work.kind = WorkKind::SqlScript(ScriptPhase::Running);
                        cx.notify();
                    }
                })
                .ok();
            })
            .await;
            this.update_in(cx, |page, window, cx| {
                if !page.postgres.finish_work(id) {
                    return;
                }
                let Some(session) = page.postgres.session.as_mut().filter(|session| session.connection_id() == connection) else { return };
                if cancellation.is_cancelled()
                    || matches!(
                        &result,
                        Err(driver::ScriptError::Driver(driver::ProbeError::Cancelled) | driver::ScriptError::Issue(driver::ScriptIssueCode::Cancelled, _))
                    )
                {
                    page.postgres.notice = Some(Notice::QueryCancelled);
                } else {
                    match result {
                        Ok(driver::ScriptOutcome::Results(results)) => {
                            let previews = results
                                .into_iter()
                                .zip(attempt.spans)
                                .map(|(result, span)| ResultPreview {
                                    preview: result.preview,
                                    widths: ColumnWidths::default(),
                                    mode: SqlMode::Run,
                                    statement: attempt.draft[span].to_owned(),
                                    parameters: result.parameter_names,
                                })
                                .collect();
                            session.install_script_results(owner, id, previews);
                            if let Some(editor) = session.sql_editor_mut(owner) {
                                editor.elapsed = Some(started_at.elapsed());
                            }
                        }
                        Ok(driver::ScriptOutcome::Parameters(names)) => {
                            let active = session.sql_active() && session.sql.field.entity_id() == owner;
                            if let Some(editor) = session.sql_editor_mut(owner)
                                && attempt.matches_editor(editor, cx)
                                && let Some(prompt) = read::Prompt::script(attempt, names, cx)
                            {
                                if active {
                                    window.focus(&prompt.focus_handle(cx));
                                }
                                editor.parameter_prompt = Some(prompt);
                            }
                        }
                        Err(error) => {
                            if let Some(editor) = session.sql_editor_mut(owner) {
                                editor.set_error(script_error(error));
                            }
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(in crate::workbench::database_glue::postgres) fn postgres_script_selector(
        &self,
        session: &Session,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let editor = &session.sql;
        let EditorResults::Script(results) = editor.result.as_ref()? else { return None };
        let owner = editor.field.entity_id();
        let generation = results.generation;
        let selection = sql_results::Selection { active: results.active, count: results.previews.len(), enabled: self.document_switch_allowed(cx) };
        editor.script_controls.render(selection, p, cx, move |page, index, _, cx| {
            if !page.document_switch_allowed(cx) {
                return;
            }
            let Some(session) = page.postgres.session.as_mut().filter(|session| session.sql_active() && session.sql.field.entity_id() == owner) else {
                return;
            };
            let Some(EditorResults::Script(results)) = &mut session.sql.result else { return };
            if results.generation == generation && results.active != index && index < results.previews.len() {
                results.active = index;
                session.sql.grid.reset();
                cx.notify();
            }
        })
    }
}

impl Session {
    fn install_script_results(&mut self, owner: EntityId, generation: u64, mut previews: Vec<ResultPreview>) {
        let Some(editor) = std::iter::once(&mut self.sql).chain(&mut self.parked_sql).find(|editor| editor.field.entity_id() == owner) else { return };
        for result in &previews {
            self.history.record(&result.statement);
        }
        if let Some(EditorResults::Script(previous)) = editor.result.as_mut() {
            for (previous, next) in previous.previews.iter_mut().zip(&mut previews) {
                if previous.preview.columns == next.preview.columns {
                    next.widths = std::mem::take(&mut previous.widths);
                }
            }
        }
        editor.result_revision = editor.result_revision.wrapping_add(1);
        editor.result = Some(EditorResults::Script(Results { generation, active: 0, previews }));
        editor.grid.reset();
        editor.elapsed = None;
        editor.clear_error();
    }
}

fn invalid_script() -> String {
    tf("Run up to {} read-only SQL statements in a script.", &[&database::MAX_SCRIPT_STATEMENTS])
}

fn script_error(error: driver::ScriptError) -> String {
    use driver::{ReadIssue, ScriptError, ScriptIssueCode};
    match error {
        ScriptError::Driver(error) => Notice::Failed(error).label().into(),
        ScriptError::Issue(ScriptIssueCode::Timeout, _) => Notice::Failed(driver::ProbeError::TimedOut).label().into(),
        ScriptError::Issue(ScriptIssueCode::Cancelled, _) => Notice::QueryCancelled.label().into(),
        ScriptError::Issue(ScriptIssueCode::InvalidParameters, _) => t("Check the SQL script parameters and try again.").into(),
        ScriptError::Issue(ScriptIssueCode::UnsupportedStatement, Some(ordinal)) => tf("Statement {} is unsupported in a read-only script.", &[&ordinal]),
        ScriptError::Issue(ScriptIssueCode::AuthenticationFailed, _) => ReadIssue::AuthenticationFailed.label().into(),
        ScriptError::Issue(ScriptIssueCode::PermissionDenied, Some(ordinal)) => {
            tf("The database account does not have permission to run statement {}.", &[&ordinal])
        }
        ScriptError::Issue(ScriptIssueCode::PermissionDenied, None) => ReadIssue::PermissionDenied.label().into(),
        ScriptError::Issue(ScriptIssueCode::TlsFailed, _) => ReadIssue::TlsFailed.label().into(),
        ScriptError::Issue(ScriptIssueCode::ConnectionFailed, _) => ReadIssue::ConnectionFailed.label().into(),
        ScriptError::Issue(ScriptIssueCode::SyntaxError, Some(ordinal)) => tf("The server reported a SQL syntax error in statement {}.", &[&ordinal]),
        ScriptError::Issue(ScriptIssueCode::SyntaxError, None) => ReadIssue::SyntaxError.label().into(),
        ScriptError::Issue(ScriptIssueCode::Failed, Some(ordinal)) => tf("The server could not run statement {}.", &[&ordinal]),
        ScriptError::Issue(ScriptIssueCode::Failed, None) => Notice::Failed(driver::ProbeError::DriverFailed).label().into(),
        ScriptError::Issue(_, _) => invalid_script(),
    }
}
