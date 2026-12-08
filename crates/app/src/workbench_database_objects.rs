//! Search and open relations in the active native database catalog.

use database::RelationKind;
use gpui::SharedString;

use super::*;

impl DatabasePage {
    pub(in super::super) fn can_pick_database_object(&self, cx: &App) -> bool {
        (self.postgres.connected() || self.catalog.is_some())
            && self.table_designer.is_none()
            && self.schema_diagram.is_none()
            && self.result_analysis.is_none()
            && !self.postgres.connection_form_is_open()
            && !self.notebook.as_ref().is_some_and(crate::workbench::database_glue::notebook::Notebook::visible)
            && !self.busy
            && self.inline_picker.is_none()
            && self.document_switch_allowed(cx)
            && !self.sqlite_import_blocks_navigation()
    }

    pub(in super::super) fn pick_database_object(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_pick_database_object(cx) {
            return;
        }
        let return_focus = window.focused(cx).unwrap_or_else(|| self.toolbar_focus[ToolbarAction::OpenObject as usize].clone());
        if let Some(session) = &self.postgres.session {
            let identity = session.connection_id();
            let relations = session.catalog.relations.clone();
            let picker = object_picker(
                relations.iter().map(|relation| (&*relation.schema, &*relation.name, remote_kind_label(&relation.kind))),
                session.catalog.more,
                cx,
            );
            self.set_postgres_picker_with_focus(
                picker,
                Some(return_focus.clone()),
                move |page, _, pick, window, cx| {
                    let Pick::Item { source: 0, index } = pick else { return };
                    page.postgres.picker = None;
                    if page.can_pick_database_object(cx)
                        && page.postgres.session.as_ref().is_some_and(|session| session.connection_id() == identity)
                        && let Some(relation) = relations.get(index)
                    {
                        page.open_postgres_relation(relation.clone(), window, cx);
                        if let Some(focus) = page.postgres_focus(cx) {
                            window.focus(&focus);
                        }
                    } else {
                        window.focus(&return_focus);
                    }
                    cx.notify();
                },
                window,
                cx,
            );
            return;
        }
        let Some(catalog) = &self.catalog else { return };
        let revision = self.catalog_revision;
        let relations = catalog.relations.clone();
        let picker = object_picker(
            relations.iter().map(|relation| {
                let kind = match relation.kind {
                    RelationKind::Table => t("Table"),
                    RelationKind::View => t("View"),
                };
                ("main", relation.name.as_str(), kind)
            }),
            false,
            cx,
        );
        let subscription = cx.subscribe_in(&picker, window, move |page, picker, event: &PickerEvent, window, cx| {
            if page.inline_picker.as_ref().is_none_or(|active| &active.picker != picker) {
                return;
            }
            match event {
                PickerEvent::Confirm(Pick::Item { source: 0, index }) => {
                    page.inline_picker = None;
                    if page.can_pick_database_object(cx)
                        && !page.postgres.connected()
                        && page.catalog_revision == revision
                        && let Some(index) =
                            relations.get(*index).and_then(|relation| page.catalog.as_ref()?.relations.iter().position(|current| current == relation))
                    {
                        page.open_relation(index, window, cx);
                        window.focus(&page.tab_focus);
                    } else {
                        window.focus(&return_focus);
                    }
                    cx.notify();
                }
                PickerEvent::Dismiss => {
                    page.inline_picker = None;
                    window.focus(&return_focus);
                    cx.notify();
                }
                _ => {}
            }
        });
        window.focus(&picker.focus_handle(cx));
        self.inline_picker = Some(browse::InlinePicker { picker, _subscription: subscription });
        cx.notify();
    }
}

fn object_picker<'a>(relations: impl Iterator<Item = (&'a str, &'a str, &'static str)>, truncated: bool, cx: &mut Context<DatabasePage>) -> Entity<Picker> {
    let (items, search_terms): (Vec<_>, Vec<SharedString>) = relations
        .map(|(schema, name, kind)| {
            let label = format!("{}.{}", identifier_label(schema), identifier_label(name));
            let item = pick_item(&label, Some(kind.to_owned()));
            let terms = format!("{kind} {label} {kind}");
            (item, terms.into())
        })
        .unzip();
    let message = if truncated {
        Some(t("Showing the first 1,000 tables and views."))
    } else if items.is_empty() {
        Some(t("No tables or views"))
    } else {
        None
    };
    cx.new(|cx| {
        let picker = Picker::new(vec![Source::List { prefix: "", items }], t("Open database object"), "", None, cx).with_aliases(0, search_terms);
        if let Some(message) = message { picker.with_message(message) } else { picker }
    })
}

fn identifier_label(identifier: &str) -> String {
    let shown = display_text(identifier);
    if shown.is_empty() || shown.contains(['.', '"']) || shown.chars().any(char::is_whitespace) { format!("\"{}\"", shown.replace('"', "\"\"")) } else { shown }
}

fn remote_kind_label(kind: &str) -> &'static str {
    match kind {
        "view" => t("View"),
        "materialized view" => t("Materialized view"),
        "foreign table" => t("Foreign table"),
        _ => t("Table"),
    }
}
