//! Rendering for the SQLite document tab strip.

use super::*;

impl DatabasePage {
    pub(super) fn tab_strip(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.tabs.active().map(|tab| tab.id);
        let enabled = self.tabs.can_open_sql();
        let mut add = Control::new(t("Database Manager"), "sqlite-new-sql", accesskit::Role::Button, t("New SQL tab")).focus(self.new_tab_focus.clone());
        add.disabled = !enabled;
        if enabled {
            add = add.on_entity(cx.entity().downgrade(), Self::new_sql);
        } else {
            add = add.description(tabs::new_sql_tab_hint(false));
        }
        div()
            .id("sqlite-tab-strip")
            .debug_selector(|| "sqlite-tab-strip".into())
            .flex_none()
            .flex()
            .items_center()
            .bg(c(p.surface))
            .border_b_1()
            .border_color(c(p.border))
            .child(
                div()
                    .id("sqlite-tabs")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_x_scroll()
                    .track_scroll(&self.tab_scroll)
                    .track_focus(&self.tab_focus.clone().tab_stop(!self.tabs.tabs().is_empty()))
                    .on_key_down(cx.listener(Self::tab_key))
                    .children(self.tabs.tabs().iter().map(|tab| {
                        let id = tab.id;
                        let key = usize::try_from(id).unwrap_or(0);
                        let (name, glyph) = match &tab.kind {
                            TabKind::Data(relation) => {
                                (relation.name.clone(), if relation.kind == database::RelationKind::Table { "file-data" } else { "list" })
                            }
                            TabKind::Sql => (tab.state.sql.as_ref().map_or_else(|| "SQL".into(), |sql| format!("SQL {}", sql.number)), "code"),
                        };
                        let selected = current == Some(id);
                        let mut semantic = Control::new(t("Database Manager"), format!("sqlite-tab-{id}"), accesskit::Role::Tab, name.clone())
                            .selected(selected)
                            .on_entity(cx.entity().downgrade(), move |this, window, cx| {
                                window.focus(&this.tab_focus);
                                this.select_tab_with_preview(id, window, cx);
                            });
                        let blocked = self.sqlite_edit_tab_blocked(id);
                        if blocked {
                            semantic = semantic.description(t("Pending edits"));
                        }
                        let close = Control::button(t("Database Manager"), format!("sqlite-close-{id}"), tf("Close {}", &[&name]), {
                            let page = cx.entity().downgrade();
                            move |window, cx| {
                                page.update(cx, |this, cx| this.close_tab(id, window, cx)).ok();
                            }
                        });
                        div()
                            .id(("sqlite-tab", key))
                            .relative()
                            .h(px(30.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(8.))
                            .border_r_1()
                            .border_color(c(p.border))
                            .cursor_pointer()
                            .when(selected, |element| element.bg(c(p.bg)))
                            .when(!selected, |element| element.text_color(c(p.text_muted)).hover(|element| element.bg(c(p.surface_hover))))
                            .child(control(semantic))
                            .child(icon(glyph, 13., if selected { p.accent } else { p.text_muted }))
                            .child(div().max_w(px(140.)).truncate().child(name))
                            .when(blocked, |tab| tab.child(div().text_color(c(p.accent)).child("•")))
                            .when(!blocked, |tab| {
                                tab.child(
                                    div()
                                        .id(("sqlite-close", key))
                                        .relative()
                                        .size(px(18.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(3.))
                                        .hover(|element| element.bg(c(p.surface_hover)))
                                        .child(control(close))
                                        .child(icon("x", 12., p.text_muted))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.close_tab(id, window, cx);
                                        })),
                                )
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                window.focus(&this.tab_focus);
                                this.select_tab_with_preview(id, window, cx);
                            }))
                    })),
            )
            .child(
                div()
                    .id("sqlite-new-sql")
                    .debug_selector(|| "sqlite-new-sql".into())
                    .relative()
                    .size(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .track_focus(&self.new_tab_focus.clone().tab_stop(enabled))
                    .focus(|element| element.bg(c(p.surface_active)))
                    .child(control(add))
                    .child(icon("plus", 15., if enabled { p.text } else { p.text_muted }))
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(tabs::new_sql_tab_hint(enabled).into())).into())
                    .when(enabled, |element| {
                        element
                            .cursor_pointer()
                            .hover(|element| element.bg(c(p.surface_hover)))
                            .on_click(cx.listener(|this, event: &gpui::ClickEvent, window, cx| {
                                if !event.is_keyboard() {
                                    this.new_sql(window, cx);
                                }
                            }))
                            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    this.new_sql(window, cx);
                                }
                            }))
                    }),
            )
    }
}
