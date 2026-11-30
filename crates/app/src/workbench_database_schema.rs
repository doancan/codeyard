//! Read-only structure view for a native SQLite data tab.

use database::{RelationKind, SchemaColumnKind, SchemaIndexPartKind, SchemaRelation};

use super::*;

#[path = "workbench_database_relationships.rs"]
pub(super) mod relationships;

const DISPLAY_ENTRIES: usize = 128;
const DISPLAY_DDL: usize = 8192;

#[derive(Default)]
pub(super) enum Structure {
    #[default]
    Data,
    Loading,
    Ready(Box<Ready>),
    Failed(String),
}

pub(super) struct Ready {
    relation: SchemaRelation,
    graph: Option<relationships::Graph>,
    show_diagram: bool,
    diagram_focus: FocusHandle,
}

impl Structure {
    pub(super) fn visible(&self) -> bool {
        !matches!(self, Self::Data)
    }

    pub(super) fn render(&self, p: &Palette) -> AnyElement {
        match self {
            Self::Data => div().into_any_element(),
            Self::Loading => structure_status(t("Reading schema…"), p, false).into_any_element(),
            Self::Failed(error) => structure_status(error, p, true).into_any_element(),
            Self::Ready(ready) => {
                if let Some(graph) = ready.graph.as_ref().filter(|_| ready.show_diagram) {
                    div()
                        .id("sqlite-er-scroll")
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .overflow_y_scroll()
                        .p(px(12.))
                        .child(relationships::diagram(graph, p))
                        .into_any_element()
                } else {
                    render_structure(&ready.relation, p).into_any_element()
                }
            }
        }
    }
}

impl DatabasePage {
    pub(super) fn structure_visible(&self) -> bool {
        self.tabs.active().is_some_and(|tab| tab.state.structure.visible())
    }

    pub(super) fn structure_loading(&self) -> bool {
        self.tabs.active().is_some_and(|tab| matches!(tab.state.structure, Structure::Loading))
    }

    pub(super) fn active_definition(&self) -> Option<&str> {
        let Structure::Ready(ready) = &self.tabs.active()?.state.structure else { return None };
        if ready.show_diagram { None } else { ready.relation.ddl.as_deref() }
    }

    pub(super) fn copy_definition(&mut self, cx: &mut Context<Self>) {
        if let Some(ddl) = self.active_definition() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(ddl.to_owned()));
            self.info = Some(t("Copied to clipboard.").into());
            cx.notify();
        }
    }

    pub(super) fn structure_toolbar(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(5.))
            .border_b_1()
            .border_color(c(p.border))
            .child(self.button(ToolbarAction::Structure, p, cx))
            .when(self.active_definition().is_some(), |row| row.child(self.button(ToolbarAction::CopyDefinition, p, cx)))
            .children(self.tabs.active().and_then(|tab| match &tab.state.structure {
                Structure::Ready(ready) if ready.graph.is_some() => Some(self.er_button(ready, p, cx)),
                _ => None,
            }))
    }

    fn er_button(&self, ready: &Ready, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let id = "sqlite-er-diagram";
        let label = if ready.show_diagram { t("Back to structure") } else { t("ER diagram") };
        let semantic = Control::new(t("Database Manager"), id, accesskit::Role::Button, label).focus(ready.diagram_focus.clone());
        crate::a11y_controls::press_on(
            div()
                .id(id)
                .debug_selector(|| "sqlite-er-diagram".into())
                .track_focus(&ready.diagram_focus.clone().tab_stop(true))
                .flex()
                .items_center()
                .h(px(26.))
                .px(px(9.))
                .rounded(px(theme::radius::SM))
                .border_1()
                .border_color(c(p.border))
                .focus(|button| button.border_color(c(p.accent)))
                .cursor_pointer()
                .hover(|button| button.bg(c(p.surface_hover)))
                .child(label)
                .on_key_down(cx.listener(|page, event: &gpui::KeyDownEvent, _, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        page.toggle_sqlite_er(cx);
                    }
                })),
            semantic,
            cx,
            |page, _, cx| page.toggle_sqlite_er(cx),
        )
    }

    fn toggle_sqlite_er(&mut self, cx: &mut Context<Self>) {
        if self.choosing_file || !cx.global::<Settings>().database_enabled {
            return;
        }
        let Some(tab) = self.tabs.active().map(|tab| tab.id).and_then(|id| self.tabs.get_mut(id)) else { return };
        if let Structure::Ready(ready) = &mut tab.state.structure
            && ready.graph.is_some()
        {
            ready.show_diagram = !ready.show_diagram;
            cx.notify();
        }
    }

    pub(super) fn toggle_structure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing_file || self.sqlite_schema_refresh || !cx.global::<Settings>().database_enabled {
            return;
        }
        let Some(catalog) = &self.catalog else { return };
        let Some(tab_id) = self.tabs.active().map(|tab| tab.id) else { return };
        if self.sqlite_edit_tab_blocked(tab_id) {
            return;
        }
        let Some(tab) = self.tabs.get_mut(tab_id) else { return };
        let TabKind::Data(relation) = &tab.kind else { return };
        match tab.state.structure {
            Structure::Loading => return,
            Structure::Ready(_) | Structure::Failed(_) => {
                tab.state.structure = Structure::Data;
                self.info = None;
                cx.notify();
                return;
            }
            Structure::Data => {}
        }
        self.inline_picker = None;
        self.info = None;
        tab.state.structure = Structure::Loading;
        let path = catalog.path.clone();
        let relation = relation.clone();
        let revision = self.catalog_revision;
        let task = cx.background_spawn(async move {
            database::sqlite_schema(&path).map_err(|error| tf("Could not read the SQLite schema. {}", &[&error])).and_then(|schema| {
                let graph = (relation.kind == RelationKind::Table).then(|| relationships::sqlite_graph(&schema, &relation));
                let selected = schema
                    .relations
                    .into_iter()
                    .find(|item| item.relation == relation)
                    .ok_or_else(|| t("The selected relation is no longer available in the SQLite schema.").to_owned())?;
                Ok((selected, graph))
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |page, _, cx| {
                // Data tabs have unique ids, including after switching files.
                if page.catalog_revision == revision
                    && let Some(tab) = page.tabs.get_mut(tab_id)
                {
                    tab.state.structure = result.map_or_else(Structure::Failed, |(relation, graph)| {
                        Structure::Ready(Box::new(Ready { relation, graph, show_diagram: false, diagram_focus: cx.focus_handle() }))
                    });
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

fn structure_status(message: &str, p: &Palette, failed: bool) -> impl IntoElement {
    div()
        .relative()
        .p(px(12.))
        .text_color(c(if failed { p.danger } else { p.text_muted }))
        .child(control(Control::text(t("Database Manager"), "sqlite-structure-status", accesskit::Role::Status, message)))
        .child(message.to_owned())
}

fn render_structure(relation: &SchemaRelation, p: &Palette) -> impl IntoElement {
    div()
        .id("sqlite-structure")
        .debug_selector(|| "sqlite-structure".into())
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll()
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(section(
            t("Columns"),
            relation.columns.len(),
            relation.columns.iter().map(|column| {
                let mut detail = vec![preview_text(&column.declared_type, 100)];
                if let Some(order) = column.primary_key_order {
                    detail.push(tf("Primary key {}", &[&order]));
                }
                if column.not_null {
                    detail.push("NOT NULL".into());
                }
                match column.kind {
                    SchemaColumnKind::Normal => {}
                    SchemaColumnKind::Hidden => detail.push(t("Hidden").into()),
                    SchemaColumnKind::GeneratedVirtual => detail.push(t("Generated (virtual)").into()),
                    SchemaColumnKind::GeneratedStored => detail.push(t("Generated (stored)").into()),
                }
                if let Some(default) = &column.default_sql {
                    detail.push(format!("DEFAULT {}", preview_text(default, 100)));
                }
                (preview_text(&column.name, 100), detail.join("  ·  "))
            }),
            p,
        ))
        .when(!relation.indexes.is_empty(), |view| {
            view.child(section(
                t("Indexes"),
                relation.indexes.len(),
                relation.indexes.iter().map(|index| {
                    let parts = index.parts.iter().filter(|part| part.key).take(16).map(|part| {
                        let name = match &part.kind {
                            SchemaIndexPartKind::Column(name) => preview_text(name, 100),
                            SchemaIndexPartKind::RowId => "rowid".into(),
                            SchemaIndexPartKind::Expression => t("Expression").into(),
                        };
                        if part.descending { format!("{name} DESC") } else { name }
                    });
                    let mut detail: Vec<_> = parts.collect();
                    if index.unique {
                        detail.push(t("Unique").into());
                    }
                    if index.partial {
                        detail.push(t("Partial index").into());
                    }
                    (preview_text(&index.name, 100), detail.join("  ·  "))
                }),
                p,
            ))
        })
        .when(!relation.foreign_keys.is_empty(), |view| {
            view.child(section(
                t("Foreign keys"),
                relation.foreign_keys.len(),
                relation.foreign_keys.iter().map(|key| {
                    let pairs = key.columns.iter().take(16).map(|pair| {
                        format!(
                            "{} → {}",
                            preview_text(&pair.from, 100),
                            pair.to.as_deref().map_or_else(|| t("Primary key").into(), |name| preview_text(name, 100))
                        )
                    });
                    (preview_text(&key.target_table, 100), pairs.collect::<Vec<_>>().join(", "))
                }),
                p,
            ))
        })
        .when(!relation.triggers.is_empty(), |view| {
            view.child(section(
                t("Triggers"),
                relation.triggers.len(),
                relation.triggers.iter().map(|trigger| (preview_text(&trigger.name, 100), String::new())),
                p,
            ))
        })
        .when_some(relation.ddl.as_deref(), |view, ddl| {
            view.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(t("Definition")))
                    .child(div().p(px(8.)).bg(c(p.surface)).child(preview_text(ddl, DISPLAY_DDL)))
                    .when(ddl.chars().nth(DISPLAY_DDL).is_some(), |row| {
                        row.child(div().text_color(c(p.text_muted)).child(t("Display shortened. Copy keeps the full value.")))
                    }),
            )
        })
}

fn section(title: &str, count: usize, entries: impl Iterator<Item = (String, String)>, p: &Palette) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .child(div().pb(px(4.)).font_weight(gpui::FontWeight::SEMIBOLD).child(title.to_owned()))
        .children(entries.take(DISPLAY_ENTRIES).map(|(name, detail)| {
            div()
                .flex()
                .gap(px(8.))
                .py(px(3.))
                .border_b_1()
                .border_color(c(p.border))
                .child(div().w(px(160.)).max_w_full().flex_none().truncate().child(name))
                .child(div().min_w_0().flex_1().truncate().text_color(c(p.text_muted)).child(detail))
        }))
        .when(count > DISPLAY_ENTRIES, |section| {
            section.child(div().pt(px(4.)).text_color(c(p.text_muted)).child(tf("Showing {} of {}", &[&DISPLAY_ENTRIES, &count])))
        })
}

fn preview_text(value: &str, count: usize) -> String {
    let mut chars = value.chars();
    let mut text = chars.by_ref().take(count).map(|ch| if ext_manifest::is_deceptive(ch) && ch != '\n' && ch != '\t' { '�' } else { ch }).collect::<String>();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn sqlite_structure_view_copies_definition_and_preserves_table_results(cx: &mut gpui::TestAppContext) {
        let path = crate::qa_workbench_tests::fresh("native-database-structure").join("schema.sqlite");
        let connection = rusqlite::Connection::open(&path).unwrap();
        let ddl = r#"CREATE TABLE inventory (
            id INTEGER PRIMARY KEY, label TEXT, tenant INTEGER, parent_id INTEGER,
            FOREIGN KEY (tenant, parent_id) REFERENCES "parent.""peer" ("Tenant", id)
        )"#;
        connection.execute(r#"CREATE TABLE "parent.""peer" ("Tenant" INTEGER, id INTEGER, PRIMARY KEY ("Tenant", id))"#, []).unwrap();
        connection.execute(ddl, []).unwrap();
        connection.execute("INSERT INTO inventory (id, label) VALUES (1, 'part')", []).unwrap();
        let (workbench, cx) = crate::qa_workbench_tests::setup(cx);
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        workbench.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(OpenDatabaseManager), cx));
        let page = workbench.read_with(cx, |workbench, _| match workbench.tabs.page.clone() {
            Some(Page::Database(page)) => page,
            _ => panic!("Database Manager did not open"),
        });
        page.update_in(cx, |page, window, cx| page.load(path, window, cx));
        cx.run_until_parked();
        let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
            let center = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is not drawn")).center();
            cx.simulate_click(center, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        click(cx, "sqlite-relation-0");
        let revision = page.read_with(cx, |page, _| page.tabs.active().unwrap().state.output.as_ref().unwrap().revision);
        click(cx, "sqlite-show-structure");
        assert!(cx.debug_bounds("sqlite-structure").is_some());
        assert!(page.read_with(cx, |page, _| matches!(page.tabs.active().unwrap().state.structure, Structure::Ready(_))));
        click(cx, "sqlite-copy-definition");
        assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()).as_deref(), Some(ddl));
        cx.simulate_resize(gpui::size(px(660.), px(780.)));
        cx.run_until_parked();
        click(cx, "sqlite-er-diagram");
        assert!(cx.debug_bounds("database-er-diagram").is_some());
        page.read_with(cx, |page, _| {
            let Structure::Ready(ready) = &page.tabs.active().unwrap().state.structure else { panic!("Structure changed") };
            assert!(ready.show_diagram);
            let edge = &ready.graph.as_ref().unwrap().edges()[0];
            assert_eq!(edge.to.name, "parent.\"peer");
            assert_eq!(edge.columns, [("tenant".into(), Some("Tenant".into())), ("parent_id".into(), Some("id".into()))]);
        });
        click(cx, "sqlite-er-diagram");
        assert!(page.read_with(cx, |page, _| matches!(&page.tabs.active().unwrap().state.structure, Structure::Ready(ready) if !ready.show_diagram)));
        assert!(cx.debug_bounds("sqlite-structure").is_some());
        click(cx, "sqlite-show-data");
        assert!(page.read_with(cx, |page, _| !page.structure_visible()));
        assert!(cx.debug_bounds("sqlite-cell-0-0").is_some());
        assert_eq!(page.read_with(cx, |page, _| page.tabs.active().unwrap().state.output.as_ref().unwrap().revision), revision);
    }
}
