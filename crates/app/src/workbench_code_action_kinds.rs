//! Workbench: the language server's code actions of one kind, asked for by name. *Organize Imports* applies the server's
//! action for the whole file at once; *Source Action…* and *Refactor…* list the actions of their kind for the selection.

use gpui::{Context, Window};
use serde_json::json;

use super::{Notice, NoticeSource, Workbench};
use crate::i18n::t;
use crate::lsp;

gpui::actions!(workbench, [OrganizeImports, ShowSourceActions, ShowRefactorActions]);

/// Which code actions a command asks the server for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActionKind {
    OrganizeImports,
    Source,
    Refactor,
}

impl ActionKind {
    /// The kind as the protocol names it.
    fn protocol_name(self) -> &'static str {
        match self {
            Self::OrganizeImports => "source.organizeImports",
            Self::Source => "source",
            Self::Refactor => "refactor",
        }
    }

    /// Whether an action of `kind` is one of these: the kind itself or one under it (`refactor.extract.function`).
    fn covers(self, kind: &str) -> bool {
        kind.strip_prefix(self.protocol_name()).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    }

    /// What the status bar says when the server has none.
    fn nothing_found(self) -> &'static str {
        match self {
            Self::OrganizeImports => t("No import changes for this file"),
            Self::Source => t("No source actions here"),
            Self::Refactor => t("No refactorings here"),
        }
    }

    /// What the list's query field shows while it is empty.
    fn placeholder(self) -> &'static str {
        match self {
            Self::OrganizeImports => t("Organize imports"),
            Self::Source => t("Source action"),
            Self::Refactor => t("Refactor"),
        }
    }
}

/// The server's actions that are of `kind`: a server may send others along with them.
fn of_kind(actions: Vec<lsp::CodeAction>, kind: ActionKind) -> Vec<lsp::CodeAction> {
    actions.into_iter().filter(|a| kind.covers(&a.kind)).collect()
}

impl Workbench {
    /// *Organize Imports*: the server's import clean-up for the whole file, applied as one undo step.
    pub(in crate::workbench) fn organize_imports(&mut self, _: &OrganizeImports, window: &mut Window, cx: &mut Context<Self>) {
        self.code_actions_of_kind(ActionKind::OrganizeImports, window, cx);
    }

    /// *Source Action…*: the file-wide actions the server offers here (organize imports, fix all, generate…).
    pub(in crate::workbench) fn show_source_actions(&mut self, _: &ShowSourceActions, window: &mut Window, cx: &mut Context<Self>) {
        self.code_actions_of_kind(ActionKind::Source, window, cx);
    }

    /// *Refactor…*: the refactorings the server offers for the selection (extract, inline, rewrite…).
    pub(in crate::workbench) fn show_refactor_actions(&mut self, _: &ShowRefactorActions, window: &mut Window, cx: &mut Context<Self>) {
        self.code_actions_of_kind(ActionKind::Refactor, window, cx);
    }

    /// Ask for the actions of `kind`: for the whole file when organizing imports, else for the selection (or the caret).
    /// A lone import clean-up runs at once; otherwise the actions are listed and the chosen one runs.
    fn code_actions_of_kind(&mut self, kind: ActionKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ed, client, path, _, selection, _)) = self.active_lsp(cx) else { return };
        let (range, diagnostics) = match kind {
            ActionKind::OrganizeImports => (((0, 0), ed.read(cx).document_end_lsp_position()), Vec::new()),
            ActionKind::Source | ActionKind::Refactor => (selection, ed.read(cx).diagnostics_at_cursor()),
        };
        let params = json!({
            "textDocument": { "uri": lsp::path_to_uri(&path) },
            "range": { "start": { "line": range.0.0, "character": range.0.1 }, "end": { "line": range.1.0, "character": range.1.1 } },
            "context": { "diagnostics": diagnostics, "only": [kind.protocol_name()], "triggerKind": 1 },
        });
        self.lsp.refactor.listed = self.refactor_snapshot(&client, cx);
        let runs_on = client.clone();
        self.lsp_call(
            client,
            "textDocument/codeAction",
            params,
            cx,
            move |this, v, window, cx| {
                let mut actions = of_kind(lsp::parse_code_actions(&v), kind);
                match (kind, actions.len()) {
                    (_, 0) => {
                        this.notify(NoticeSource::Language, Notice::Info(kind.nothing_found().into()));
                        cx.notify();
                    }
                    (ActionKind::OrganizeImports, 1) => this.run_code_action(runs_on, actions.remove(0), cx),
                    _ => this.show_code_actions(actions, runs_on, kind.placeholder(), window, cx),
                }
            },
            window,
        );
    }
}

#[cfg(test)]
#[path = "workbench_code_action_kinds_tests.rs"]
mod integration_tests;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn action(kind: &str) -> lsp::CodeAction {
        lsp::CodeAction { title: kind.to_string(), kind: kind.to_string(), preferred: false, raw: json!({}) }
    }

    #[test]
    fn a_kind_covers_itself_and_the_kinds_under_it_only() {
        assert!(ActionKind::Refactor.covers("refactor"));
        assert!(ActionKind::Refactor.covers("refactor.extract.function"));
        assert!(!ActionKind::Refactor.covers("refactorx"), "a longer word is another kind");
        assert!(!ActionKind::Refactor.covers("quickfix"));
        assert!(!ActionKind::Refactor.covers(""), "an action without a kind is not asked for");
        assert!(ActionKind::Source.covers("source.organizeImports"));
        assert!(ActionKind::Source.covers("source.fixAll.eslint"));
        assert!(ActionKind::OrganizeImports.covers("source.organizeImports.ruff"));
        assert!(!ActionKind::OrganizeImports.covers("source.fixAll"));
        assert!(!ActionKind::OrganizeImports.covers("source"), "a wider kind is not the clean-up itself");
    }

    #[test]
    fn actions_of_other_kinds_the_server_sends_along_are_left_out() {
        let got =
            of_kind(vec![action("quickfix"), action("refactor.inline"), action("source.organizeImports"), action("refactor.extract")], ActionKind::Refactor);
        assert_eq!(got.iter().map(|a| a.kind.as_str()).collect::<Vec<_>>(), ["refactor.inline", "refactor.extract"]);
    }
}
