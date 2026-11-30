//! Workbench: rendering: activity bar, explorer, timeline, outline.

use super::notifications_glue::failures::Area;
use super::*;

/// Whether the activity bar's view buttons continue above and below what is visible.
/// Icons of the activity bar: a little larger than `layout::ICON_LG`, which the rest of the window uses.
const ACTIVITY_ICON: f32 = 22.;

fn activity_hints(scroll: &gpui::ScrollHandle) -> (bool, bool) {
    let (offset, max) = (scroll.offset().y, scroll.max_offset().height);
    (offset < px(-0.5), max > px(0.5) && offset > -max + px(0.5))
}

/// Largest count an activity bar badge shows in full; a bigger one reads "999+".
const BADGE_MAX: usize = 999;

/// A badge's text: the count itself up to three digits, then "999+".
fn badge_label(count: usize) -> String {
    if count > BADGE_MAX { format!("{BADGE_MAX}+") } else { count.to_string() }
}

impl Workbench {
    /// The activity bar's own views in the order drawn: (view, label, badge, shown).
    pub(super) fn activity_items(&self, cx: &App) -> Vec<(Panel, &'static str, usize, bool)> {
        let changes = self.vcs.status.as_ref().map_or(0, |g| g.changes.len());
        let mut items = vec![
            (Panel::Explorer, crate::i18n::t("Explorer (⇧⌘E)"), 0),
            (Panel::Search, crate::i18n::t("Search (⇧⌘F)"), 0),
            (Panel::Scm, crate::i18n::t("Source Control (⌃⇧G)"), changes),
            (Panel::Debug, crate::i18n::t("Run and Debug (⌃⇧D)"), 0),
            (Panel::Testing, crate::i18n::t("Testing"), self.failed_test_count()),
            (Panel::Remote, crate::i18n::t("Remote Explorer"), 0),
            (Panel::Extensions, crate::i18n::t("Extensions"), 0),
        ];
        if cx.global::<Settings>().docker_enabled {
            items.push((Panel::Containers, crate::i18n::t("Containers"), 0));
        }
        items
            .into_iter()
            .map(|(panel, label, badge)| {
                let shown = self.primary_side_view() == Some(panel)
                    || (panel == Panel::Containers && self.tabs.page_active && matches!(self.tabs.page, Some(Page::Containers)));
                (panel, label, badge, shown)
            })
            .collect()
    }

    /// A click on a view of the activity bar: it is shown, or hidden when it is the one shown.
    pub(super) fn activity_click(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        if panel == Panel::Containers {
            self.show_containers(cx);
            return;
        }
        // A view's button in agent mode (where the side bars are away) leaves it and shows that view.
        let from_agent_mode = self.chrome.agent_mode.is_some();
        self.leave_agent_mode(cx);
        if panel == Panel::Explorer && self.uses_database_explorer_layout() {
            self.chrome.database_explorer_open = from_agent_mode || !self.chrome.database_explorer_open;
        } else {
            self.chrome.panel = if self.chrome.panel == Some(panel) && !from_agent_mode { None } else { Some(panel) };
            if self.database_page_active() && !self.chrome.in_secondary.contains(&panel) && !self.in_view_window(panel) {
                self.chrome.database_explorer_open = self.chrome.panel == Some(Panel::Explorer);
            }
        }
        if self.view_shown(Panel::Explorer) {
            window.focus(&self.roots.primary.focus_handle(cx));
        }
        if self.view_shown(Panel::Remote) {
            self.refresh_remote_view(cx);
        }
        if self.view_shown(Panel::Debug) {
            self.load_launch_catalog(cx);
        }
        if self.view_shown(Panel::Testing) {
            self.testing_opened(window, cx);
        }
        if self.view_shown(Panel::Extensions) {
            self.extensions_opened(window, cx);
        }
        cx.notify();
    }

    pub(super) fn activity_bar(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |(panel, label, badge, selected): (Option<Panel>, &'static str, usize, bool), cx: &mut Context<Self>| {
            let id = panel.map_or("act-database", super::a11y::view_part);
            let name = match panel {
                Some(Panel::Explorer) => "files",
                Some(Panel::Search) => "search",
                Some(Panel::Scm) => "git-branch",
                Some(Panel::Debug) => "bug-play",
                Some(Panel::Testing) => "flask-conical",
                Some(Panel::Remote) => "screen-share",
                Some(Panel::Extensions) => "blocks",
                None => "file-data",
                _ => "server",
            };
            div()
                .id(id)
                // A side view can be dragged to the other side bar.
                .when_some(panel, |element, panel| self.view_drag(panel, element, cx))
                .debug_selector(|| id.to_string())
                .group(id)
                .relative()
                .child(super::a11y::part_frame(super::a11y::Part::Control(id), cx))
                .flex_none()
                .w(px(layout::ACTIVITYBAR_W))
                .h(px(layout::ACTIVITYBAR_W))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                // Hover: rounded background (same as the app's other icon buttons) + the icon brightens.
                .child(
                    div()
                        .size(px(layout::ACTIVITYBAR_W - 12.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::radius::MD))
                        .border_1()
                        .border_color(ui::ca(p.border, if selected { 1. } else { 0. }))
                        // The selected view gets a permanent background (stronger than hover); hover only on unselected ones.
                        .when(selected, |d| d.bg(c(p.surface_active)))
                        .when(!selected, |d| d.group_hover(id, |s| s.bg(c(p.surface_hover))))
                        .child(icon(name, ACTIVITY_ICON, if selected { p.accent } else { p.text_muted }).group_hover(id, |s| s.text_color(c(p.text)))),
                )
                .when(badge > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(8.))
                            .bottom(px(10.))
                            .min_w(px(14.))
                            .h(px(14.))
                            .px(px(3.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(c(p.accent))
                            .text_color(c(p.on_accent))
                            .text_size(px(text::BADGE.0))
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(badge_label(badge)),
                    )
                })
                .tooltip(move |_, cx| cx.new(|_| Tooltip(label.into())).into())
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(panel) = panel {
                        this.activity_click(panel, window, cx);
                    } else {
                        this.open_database_manager(window, cx);
                    }
                }))
        };
        // `tip`: tooltip only while the menu is closed so it can't cover the open menu's last row (native apps hide it too).
        let bottom = |id: &'static str, name: &'static str, label: SharedString, badge: Option<(u32, bool)>, tip: bool, cx: &Context<Self>| {
            div()
                .id(id)
                .debug_selector(|| id.to_string())
                .group(id)
                .relative()
                .child(super::a11y::part_frame(super::a11y::Part::Control(id), cx))
                .flex_none()
                .w(px(layout::ACTIVITYBAR_W))
                // A little shorter than the view buttons: in a very small window the room for them is what is left above it.
                .h(px(layout::ACTIVITYBAR_W - 4.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(
                    div()
                        .size(px(layout::ACTIVITYBAR_W - 12.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::radius::MD))
                        .group_hover(id, |s| s.bg(c(p.surface_hover)))
                        .child(icon(name, ACTIVITY_ICON - 2., p.text_muted).group_hover(id, |s| s.text_color(c(p.text)))),
                )
                // An update is on offer, on its way or waiting for a restart: a dot in its tone (a spinner while it works).
                .when_some(badge, |d, (tone, busy)| {
                    d.child(
                        div()
                            .id("act-manage-badge")
                            .debug_selector(|| "act-manage-badge".into())
                            .absolute()
                            .right(px(9.))
                            .top(px(9.))
                            .size(px(11.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_2()
                            .border_color(c(p.surface))
                            .bg(c(tone))
                            .when(busy, |d| d.child(ui::spinner("act-manage-badge-spinner", 6., p.surface))),
                    )
                })
                .when(tip, |d| d.tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into()))
        };
        // The gear carries the update: its badge and tooltip say what is happening, its menu does it.
        let (manage_label, manage_badge): (SharedString, _) = match self.update_status_item() {
            Some(item) => (
                crate::i18n::tf("Manage: {}", &[&item.tip.to_string()]).into(),
                Some((super::view_update_glue::tone_color(item.tone, p), item.icon == "loader")),
            ),
            None => (crate::i18n::t("Manage: About, Settings, Color Theme…").into(), None),
        };
        let scroll = &self.chrome.activity_scroll;
        let (more_above, more_below) = activity_hints(scroll);
        self.chrome.activity_hints.set((more_above, more_below));
        // The scroll range is only known after layout: when a resize or zoom changed it, draw the hints again.
        let recheck = {
            let (scroll, entity) = (scroll.clone(), cx.entity().downgrade());
            gpui::canvas(
                move |_, _, _| activity_hints(&scroll),
                move |_, hints, _, cx| {
                    // A view cannot be invalidated while it is being drawn: ask right after this frame.
                    let entity = entity.clone();
                    cx.defer(move |cx| {
                        entity
                            .update(cx, |wb, cx| {
                                if wb.chrome.activity_hints.get() != hints {
                                    cx.notify();
                                }
                            })
                            .ok();
                    });
                },
            )
            .absolute()
            .size_0()
        };
        // A faint strip with a chevron at the clipped edge; it takes no clicks, so the button under it still works.
        let more_hint = |id: &'static str, glyph: &'static str, top: bool| {
            div()
                .debug_selector(move || id.to_string())
                .absolute()
                .left_0()
                .right_0()
                .when(top, |d| d.top_0().border_b_1())
                .when(!top, |d| d.bottom_0().border_t_1())
                .h(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .bg(c(p.surface))
                .border_color(c(p.border))
                .child(icon(glyph, 10., p.text_muted))
        };
        let views = div()
            .id("activity-views")
            .debug_selector(|| "activity-views".into())
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .children({
                let items = self.activity_items(cx);
                let (own, containers): (Vec<_>, Vec<_>) = items.into_iter().partition(|i| i.0 != Panel::Containers);
                let render_panel = |(panel, label, badge, shown), cx: &mut Context<Self>| item((Some(panel), label, badge, shown), cx).into_any_element();
                // The mode switch comes first: it changes what the editor area is, the views below change what the side bar is.
                let agent_mode = bottom("act-agent-mode", "terminal", crate::i18n::t("Agent mode").to_string().into(), None, self.menu.is_none(), cx)
                    .when(self.chrome.agent_mode.is_some(), |d| d.bg(c(p.surface_active)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.toggle_agent_mode(&ToggleAgentMode, window, cx);
                        }),
                    );
                let mut out: Vec<gpui::AnyElement> = vec![agent_mode.into_any_element()];
                out.extend(own.into_iter().map(|i| render_panel(i, cx)));
                out.extend(self.ext_view_activity_items(p, cx).into_iter().map(|e| e.into_any_element()));
                out.extend(containers.into_iter().map(|panel| render_panel(panel, cx)));
                if cx.global::<Settings>().database_enabled {
                    let shown = self.tabs.page_active && matches!(self.tabs.page, Some(Page::Database(_)));
                    out.push(item((None, crate::i18n::t("Database Manager"), 0, shown), cx).into_any_element());
                }
                out
            });
        div()
            .w(px(layout::ACTIVITYBAR_W))
            .flex_none()
            .flex()
            .flex_col()
            .bg(c(p.surface))
            .border_r_1()
            .border_color(c(p.border))
            // The views scroll when the window is too short for all of them (a small window, or a large interface
            // scale); the manage button stays pinned at the bottom. A chevron at the clipped edge says more are there.
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(views)
                    .child(recheck)
                    .when(more_above, |d| d.child(more_hint("activity-more-above", "chevron-up", true)))
                    .when(more_below, |d| d.child(more_hint("activity-more-below", "chevron-down", false))),
            )
            .child(
                // A single "manage" button: the menu opens to the right of the icon, bottom edge aligned with it (see `open_manage_menu`).
                bottom("act-manage", "settings", manage_label, manage_badge, self.menu.is_none(), cx).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_manage_menu(window, cx);
                    }),
                ),
            )
    }

    pub(super) fn view_header(&self, title: impl Into<SharedString>, p: &Palette) -> impl IntoElement {
        view_header(title, p)
    }
}

/// A side view's title row.
pub(super) fn view_header(title: impl Into<SharedString>, p: &Palette) -> impl IntoElement {
    ui::pane_header(p).px(px(theme::SPACE[6])).text_size(px(text::SM.0)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(c(p.text)).child(title.into())
}

impl Workbench {
    /// Explorer tree events (the first and extra folders' trees use the same path).
    pub(super) fn on_tree_event(&mut self, event: &TreeEvent, window: &mut Window, cx: &mut Context<Self>) {
        let this = self;
        match event {
            TreeEvent::OpenFile { path, preview } => {
                let host = this.remote.host.clone();
                this.open_file_as(host, path.clone(), *preview, window, cx)
            }
            TreeEvent::ContextMenu { path, is_dir, position } => {
                this.open_context_menu(MenuTarget { path: path.clone(), is_dir: *is_dir, tab: None }, *position, window, cx)
            }
            TreeEvent::Rename(path) => this.start_rename(path.clone(), window, cx),
            TreeEvent::Delete(path, is_dir) => this.confirm_delete(path.clone(), *is_dir, window, cx),
            TreeEvent::Copy(path) => this.set_file_clipboard(vec![path.clone()], false, cx),
            TreeEvent::Cut(path) => this.set_file_clipboard(vec![path.clone()], true, cx),
            TreeEvent::CopyMany(paths) => this.set_file_clipboard(paths.clone(), false, cx),
            TreeEvent::CutMany(paths) => this.set_file_clipboard(paths.clone(), true, cx),
            TreeEvent::DeleteMany(paths) => this.delete_file_selection(paths.clone(), window, cx),
            TreeEvent::MoveMany { paths, to_dir } => this.move_file_selection(paths.clone(), to_dir.clone(), window, cx),
            TreeEvent::SelectionChanged { root } => {
                for tree in this.all_trees() {
                    if tree.read(cx).root() != Some(root.as_str()) {
                        tree.update(cx, |t, cx| t.clear_selection(cx));
                    }
                }
            }
            TreeEvent::Paste { dir } => this.paste_entry(dir.clone(), window, cx),
            TreeEvent::Move { from, to_dir } => this.confirm_drop(from.clone(), to_dir.clone(), window, cx),
            TreeEvent::DropFiles { paths, to_dir } => this.drop_external(paths.clone(), to_dir.clone(), window, cx),
            TreeEvent::ExpandedChanged => this.persist_tree(cx),
            TreeEvent::FilterChanged(text) => {
                for tree in this.all_trees() {
                    tree.update(cx, |t, cx| t.set_filter_text(text, cx));
                }
            }
        }
    }

    pub(super) fn explorer_panel(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let root = self.roots.primary.read(cx).root().map(|r| self.root_label(r).to_string());
        let Some(root) = root else {
            // No folder: an empty state saying what to do.
            return div()
                .flex()
                .flex_col()
                .size_full()
                .child(self.view_header(crate::i18n::heading(crate::i18n::t("Explorer")), p))
                .child(
                    div()
                        .px(px(theme::SPACE[6]))
                        .pt(px(theme::SPACE[4]))
                        .flex()
                        .flex_col()
                        .gap(px(theme::SPACE[4]))
                        .text_size(px(text::SM.0))
                        .text_color(c(p.text_muted))
                        .child(crate::i18n::t("No folder is open."))
                        .child(
                            div()
                                .id("explorer-open-folder")
                                .relative()
                                .child(self.ctl(crate::i18n::t("Explorer"), "explorer-open-folder", crate::i18n::t("Open Folder"), cx, |this, w, cx| {
                                    this.open_folder(&OpenFolder, w, cx)
                                }))
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(theme::radius::SM))
                                .bg(c(p.accent))
                                .text_color(c(p.on_accent))
                                .cursor_pointer()
                                .hover(|d| d.opacity(0.9))
                                .child(crate::i18n::t("Open Folder"))
                                .on_click(cx.listener(|this, _, window, cx| this.open_folder(&OpenFolder, window, cx))),
                        )
                        .child(
                            div()
                                .id("explorer-recent")
                                .relative()
                                .child(self.ctl(
                                    crate::i18n::t("Explorer"),
                                    "explorer-recent",
                                    crate::i18n::t("Open recent or connect… (⌃R)"),
                                    cx,
                                    |this, w, cx| this.show_project_switcher(w, cx),
                                ))
                                .w_full()
                                .cursor_pointer()
                                .text_color(c(p.accent))
                                .hover(|d| d.underline())
                                .child(crate::i18n::t("Open recent or connect… (⌃R)"))
                                .on_click(cx.listener(|this, _, window, cx| this.show_project_switcher(window, cx))),
                        ),
                )
                .into_any_element();
        };
        let favorites: Vec<AnyElement> = self
            .roots
            .favorites
            .iter()
            .enumerate()
            .map(|(i, rel)| {
                let rel = rel.clone();
                let open_rel = rel.clone();
                div()
                    .id(("favorite", i))
                    .relative()
                    .child(crate::a11y_controls::control(
                        crate::a11y_controls::Control::new(
                            crate::i18n::t("★ Favorites"),
                            rel.clone(),
                            accesskit::Role::ListItem,
                            ui::file_name(&rel).to_string(),
                        )
                        .description(parent_of(&rel))
                        .on_entity(cx.entity().downgrade(), move |this, w, cx| this.open_favorite(open_rel.clone(), w, cx)),
                    ))
                    .h(px(22.))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[3]))
                    .px(px(theme::SPACE[8]))
                    .text_size(px(text::SM.0))
                    .cursor_pointer()
                    .hover(|d| d.bg(c(p.surface_hover)))
                    .child(crate::icon_theme::file_icon_el(ui::file_name(&rel), 14., p))
                    .child(div().flex_none().text_color(c(p.text)).child(ui::file_name(&rel).to_string()))
                    .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_color(c(p.text_muted)).text_size(px(text::XS.0)).child(parent_of(&rel)))
                    .tooltip({
                        let r = rel.clone();
                        move |_, cx| cx.new(|_| Tooltip(r.clone().into())).into()
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.open_favorite(rel.clone(), window, cx)))
                    .into_any_element()
            })
            .collect();
        let has_favorites = !favorites.is_empty();
        // OPEN EDITORS: open tabs; click → go, ×: close (dot if dirty).
        // Skipped for a single open file: it'd list the same thing as the tree. Starts collapsed with more than two.
        let show_open = cx.global::<Settings>().open_editors && self.tabs.editors.len() >= 2;
        let open_rows: Vec<AnyElement> = if show_open {
            self.tabs
                .editors
                .iter()
                .enumerate()
                .map(|(ix, ed)| {
                    let e = ed.read(cx);
                    let (name, path, dirty) = (e.name.to_string(), e.path.clone(), e.is_dirty());
                    let mark = self.git_mark_of(&path);
                    let active = self.tabs.active == Some(ix);
                    let group: SharedString = format!("open-editor-{ix}").into();
                    div()
                        .id(("open-editor", ix))
                        .group(group.clone())
                        .relative()
                        .child(crate::a11y_controls::control(
                            crate::a11y_controls::Control::new(crate::i18n::t("Open Editors"), format!("open:{path}"), accesskit::Role::ListItem, name.clone())
                                .description(if dirty { crate::i18n::t("(modified)").to_string() } else { String::new() })
                                .selected(active)
                                .on_entity(cx.entity().downgrade(), move |this, w, cx| this.activate(ix, w, cx)),
                        ))
                        .h(px(22.))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE[3]))
                        .pl(px(theme::SPACE[6]))
                        .pr(px(theme::SPACE[3]))
                        .text_size(px(text::SM.0))
                        .cursor_pointer()
                        .when(active, |d| d.bg(c(p.surface_active)))
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .child(crate::icon_theme::file_icon_el(&name, 14., p))
                        .child(div().flex_none().text_color(c(mark.map_or(p.text, |m| m.color(p)))).child(name.clone()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(c(p.text_muted))
                                .text_size(px(text::XS.0))
                                .child(self.rel_in_roots(&path, cx).map(|r| parent_of(&r)).unwrap_or_default()),
                        )
                        .when_some(mark, |d, m| d.child(div().flex_none().text_size(px(text::XS.0)).text_color(c(m.color(p))).child(m.letter())))
                        .child(if dirty {
                            div().flex_none().size(px(8.)).rounded_full().bg(c(p.text_muted)).into_any_element()
                        } else {
                            div()
                                .id(("open-editor-close", ix))
                                .relative()
                                .child(crate::a11y_controls::control(
                                    crate::a11y_controls::Control::button(
                                        crate::i18n::t("Open Editors"),
                                        format!("close:{path}"),
                                        crate::i18n::t("Close"),
                                        |_, _| {},
                                    )
                                    .description(name.clone())
                                    .on_entity(cx.entity().downgrade(), move |this, w, cx| this.close_editor_at(ix, w, cx)),
                                ))
                                .flex_none()
                                .invisible()
                                .group_hover(group, |s| s.visible())
                                .size(px(16.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(theme::radius::SM))
                                .hover(|d| d.bg(c(p.surface_active)))
                                .child(icon("x", 12., p.text_muted))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_editor_at(ix, window, cx);
                                }))
                                .into_any_element()
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.activate(ix, window, cx);
                        }))
                        .into_any_element()
                })
                .collect()
        } else {
            Vec::new()
        };
        let open_count = open_rows.len();
        let sec = |id: &'static str| self.sections.is_open(id, id != "open-editors");
        let (open_open, fav_open, tree_open, time_open) = (sec("open-editors"), sec("favorites"), sec("folders"), sec("timeline"));
        // Section header + toggle on click.
        let head = |id: &'static str, title: &str, count: Option<usize>, open: bool, cx: &mut Context<Self>| {
            let label = match count {
                Some(n) => format!("{title} ({n})"),
                None => title.to_string(),
            };
            let toggle = crate::a11y_controls::control(
                crate::a11y_controls::Control::button(crate::i18n::t("Explorer"), format!("sec-{id}"), label, |_, _| {}).expanded(open).on_entity(
                    cx.entity().downgrade(),
                    move |this: &mut Self, _, cx| {
                        this.sections.toggle(id, id != "open-editors");
                        this.persist_sections(cx);
                    },
                ),
            );
            sections::header(SharedString::from(format!("sec-{id}")), title, count, open, p)
                .relative()
                .child(toggle)
                .debug_selector(move || format!("sec-{id}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sections.toggle(id, id != "open-editors");
                    this.persist_sections(cx);
                }))
        };
        // Bottom edge handle (dragging down grows) and top edge (dragging up grows).
        let sash = |id: &'static str, h: f32, sign: f32, cx: &mut Context<Self>| {
            sections::sash(SharedString::from(format!("sash-{id}")), p, self.sections.dragging_section(id))
                .debug_selector(move || format!("sash-{id}"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let current = this.sections.rendered_height(id, h);
                        this.sections.begin_drag(id, ev.position.y / px(1.), current, sign);
                    }),
                )
        };
        let open_h = self.sections.height("open-editors", (22. * open_count.min(8) as f32).max(22.));
        let time_h = self.sections.height("timeline", 170.);
        let outline_open = sec("outline");
        let outline_h = self.sections.height("outline", 170.);
        let outline_body = outline_open.then(|| self.outline_rows(p, cx));
        let outline_count = (!self.outline.symbols.is_empty()).then_some(self.outline.symbols.len());
        let in_repo = self.vcs.status.is_some();
        let timeline_body = time_open.then(|| self.timeline_rows(p, cx));
        let timeline_count = (!self.timeline.entries.is_empty()).then_some(self.timeline.entries.len());
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                ui::pane_header(p)
                    .debug_selector(|| "explorer-header".into())
                    .gap(px(theme::SPACE[1]))
                    .pl(px(theme::SPACE[6]))
                    .pr(px(theme::SPACE[3]))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(text::SM.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(c(p.text))
                            .child(crate::i18n::heading(crate::i18n::t("Explorer"))),
                    )
                    .child(
                        ui::icon_button("exp-new-file", "file-plus", crate::i18n::t("New File… (⌘N)"), p)
                            .relative()
                            .child(self.ctl(crate::i18n::t("Explorer"), "exp-new-file", crate::i18n::t("New File… (⌘N)"), cx, |this, w, cx| {
                                this.new_file(&NewFile, w, cx)
                            }))
                            .on_click(cx.listener(|this, _, window, cx| this.new_file(&NewFile, window, cx))),
                    )
                    .child(
                        ui::icon_button("exp-new-folder", "folder-plus", crate::i18n::t("New Folder…"), p)
                            .relative()
                            .child(
                                self.ctl(crate::i18n::t("Explorer"), "exp-new-folder", crate::i18n::t("New Folder…"), cx, |this, w, cx| {
                                    this.new_folder(w, cx)
                                }),
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.new_folder(window, cx))),
                    )
                    .child(
                        ui::icon_button("exp-filter", "list-filter", crate::i18n::t("Filter Files…"), p)
                            .relative()
                            .child(self.ctl(crate::i18n::t("Explorer"), "exp-filter", crate::i18n::t("Filter Files…"), cx, |this, w, cx| {
                                this.roots.primary.update(cx, |t, cx| t.toggle_filter(w, cx))
                            }))
                            .on_click(cx.listener(|this, _, window, cx| this.roots.primary.update(cx, |t, cx| t.toggle_filter(window, cx)))),
                    )
                    .child(
                        ui::icon_button("exp-refresh", "refresh-cw", crate::i18n::t("Refresh Explorer"), p)
                            .relative()
                            .child(self.ctl(crate::i18n::t("Explorer"), "exp-refresh", crate::i18n::t("Refresh Explorer"), cx, |this, _, cx| {
                                this.refresh_explorer(cx)
                            }))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_explorer(cx))),
                    )
                    .child(
                        ui::icon_button("exp-expand", "chevrons-up-down", crate::i18n::t("Expand Folders (the selected one, or the open file's folders)"), p)
                            .relative()
                            .child(self.ctl(
                                crate::i18n::t("Explorer"),
                                "exp-expand",
                                crate::i18n::t("Expand Folders (the selected one, or the open file's folders)"),
                                cx,
                                |this, _, cx| this.roots.primary.update(cx, |t, cx| t.expand_selected_recursive(cx)),
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.roots.primary.update(cx, |t, cx| t.expand_selected_recursive(cx));
                            })),
                    )
                    .child(
                        ui::icon_button("exp-collapse", "square-minus", crate::i18n::t("Collapse Folders"), p)
                            .relative()
                            .child(self.ctl(crate::i18n::t("Explorer"), "exp-collapse", crate::i18n::t("Collapse Folders"), cx, |this, _, cx| {
                                this.roots.primary.update(cx, |t, cx| t.collapse_all(cx))
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.roots.primary.update(cx, |t, cx| t.collapse_all(cx));
                            })),
                    ),
            )
            .when(open_count > 0, |d| {
                d.child(head("open-editors", &crate::i18n::tf("Open Editors ({})", &[&open_count]), None, open_open, cx)).when(open_open, |d| {
                    d.child(div().id("open-editors").h(px(open_h)).flex_none().overflow_y_scroll().children(open_rows)).child(sash(
                        "open-editors",
                        open_h,
                        1.,
                        cx,
                    ))
                })
            })
            .when(has_favorites, |d| {
                d.child(head("favorites", crate::i18n::t("★ Favorites"), Some(self.roots.favorites.len()), fav_open, cx))
                    .when(fav_open, |d| d.children(favorites))
            })
            .child(head("folders", &root, None, tree_open, cx).border_t_0().font_weight(gpui::FontWeight::BOLD).text_color(c(p.text)))
            .when(tree_open, |d| {
                d.child(div().relative().flex_1().min_h(px(80.)).child(self.roots.primary.clone()).child(a11y::landmark(a11y::Landmark::Explorer, cx)))
            })
            .children(
                self.roots
                    .extra_trees
                    .iter()
                    .zip(self.roots.extra_roots.iter())
                    .enumerate()
                    .flat_map(|(i, (tree, root))| {
                        let id = extra_folder_id(i);
                        let open = self.sections.is_open(id, true);
                        let title = self.root_label(root);
                        let header = head(id, &title, None, open, cx).font_weight(gpui::FontWeight::BOLD).text_color(c(p.text)).tooltip({
                            let r = root.clone();
                            move |_, cx| cx.new(|_| Tooltip(r.clone().into())).into()
                        });
                        let body = open.then(|| div().flex_1().min_h(px(80.)).child(tree.clone()).into_any_element());
                        [Some(header.into_any_element()), body]
                    })
                    .flatten()
                    .collect::<Vec<_>>(),
            )
            .children(self.unavailable_folder_rows(p, cx))
            .when(outline_open, |d| d.child(sash("outline", outline_h, -1., cx)))
            .child(head("outline", crate::i18n::t("Outline"), outline_count, outline_open, cx).when(outline_open, |d| d.border_t_0()))
            .when_some(outline_body, |d, body| {
                let fixed = tree_open || self.sections.has_height("outline");
                d.child(
                    div()
                        .relative()
                        .when(fixed, |d| d.h(px(outline_h)).flex_shrink())
                        .when(!fixed, |d| d.flex_1())
                        .min_h(px(40.))
                        .child(body)
                        .child(self.sections.measure("outline")),
                )
            })
            // History comes from git, so the section shows only for a folder that is a git repo.
            .when(in_repo && time_open, |d| d.child(sash("timeline", time_h, -1., cx)))
            .when(in_repo, |d| d.child(head("timeline", crate::i18n::t("Timeline"), timeline_count, time_open, cx).when(time_open, |d| d.border_t_0())))
            .when_some(timeline_body.filter(|_| in_repo), |d, body| {
                let fixed = tree_open || self.sections.has_height("timeline");
                d.child(
                    div()
                        .relative()
                        .when(fixed, |d| d.h(px(time_h)).flex_shrink())
                        .when(!fixed, |d| d.flex_1())
                        .min_h(px(40.))
                        .child(body)
                        .child(self.sections.measure("timeline")),
                )
            })
            .into_any_element()
    }

    /// TIMELINE body: the active file's commits, newest first.
    pub(super) fn timeline_rows(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let note = |t: &str| {
            div()
                .relative()
                .child(crate::a11y_controls::control(crate::a11y_controls::Control::text(
                    crate::i18n::t("Explorer"),
                    format!("note:{t}"),
                    accesskit::Role::Label,
                    t,
                )))
                .px(px(theme::SPACE[6]))
                .py(px(theme::SPACE[2]))
                .text_color(c(p.text_muted))
                .text_size(px(text::XS.0))
                .child(t.to_string())
                .into_any_element()
        };
        if self.timeline.key.is_none() {
            return note(crate::i18n::t("Open a file to see its history."));
        }
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let local_rows: Vec<AnyElement> = self
            .timeline
            .local
            .iter()
            .take(15)
            .enumerate()
            .map(|(ix, l)| {
                let ago = crate::git::relative_time((now_ms.saturating_sub(l.at_ms) / 1000) as i64);
                div()
                    .id(("timeline-local", ix))
                    .relative()
                    .child(crate::a11y_controls::control(
                        crate::a11y_controls::Control::new(
                            crate::i18n::t("Timeline"),
                            format!("local:{}", l.at_ms),
                            accesskit::Role::ListItem,
                            crate::i18n::tf("Saved · {}", &[&crate::git::short_ago(&ago)]),
                        )
                        .description(crate::i18n::t("Compare this saved copy with the editor"))
                        .on_entity(cx.entity().downgrade(), move |this, w, cx| this.open_local_history(ix, w, cx)),
                    ))
                    .w_full()
                    .h(px(30.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(theme::SPACE[3]))
                    .pl(px(theme::SPACE[6]))
                    .pr(px(theme::SPACE[3]))
                    .cursor_pointer()
                    .hover(|d| d.bg(c(p.surface_hover)))
                    .child(icon("clock", 14., p.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(text::SM.0))
                            .child(crate::i18n::tf("Saved · {}", &[&crate::git::short_ago(&ago)])),
                    )
                    .child(div().flex_none().text_size(px(text::XXS.0)).text_color(c(p.text_muted)).child(crate::i18n::t("Local")))
                    .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Compare this saved copy with the editor").into())).into())
                    .on_click(cx.listener(move |this, _, window, cx| this.open_local_history(ix, window, cx)))
                    .into_any_element()
            })
            .collect();
        let has_local = !local_rows.is_empty();
        let history_off = self.timeline.key.as_ref().is_some_and(|key| self.history_off_for(&key.0, cx));
        let off_text = crate::i18n::t("Local History is off for this file.");
        if let Some(e) = &self.timeline.error
            && !has_local
        {
            return note(&crate::i18n::tf("Could not read the history: {}", &[&e]));
        }
        if self.timeline.entries.is_empty() && !has_local {
            return note(if history_off && !self.timeline.loading {
                off_text
            } else if self.timeline.loading {
                crate::i18n::t("Loading…")
            } else if self.vcs.status.is_none() {
                crate::i18n::t("No saved copies yet. Save the file to start its local history.")
            } else {
                crate::i18n::t("This file has no commits or saved copies yet.")
            });
        }
        let rows: Vec<AnyElement> = self
            .timeline
            .entries
            .iter()
            .enumerate()
            .map(|(ix, e)| {
                let tip = format!("{}\n{} · {} · {}", e.subject, e.author, e.when, e.short);
                div()
                    .id(("timeline", ix))
                    .relative()
                    .child(crate::a11y_controls::control(
                        crate::a11y_controls::Control::new(
                            crate::i18n::t("Timeline"),
                            format!("commit:{}", e.short),
                            accesskit::Role::ListItem,
                            e.subject.clone(),
                        )
                        .description(format!("{} · {} · {}", e.author, e.when, e.short))
                        .on_entity(cx.entity().downgrade(), move |this, w, cx| this.open_timeline_entry(ix, w, cx)),
                    ))
                    .w_full()
                    .h(px(46.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(theme::SPACE[4]))
                    .pl(px(theme::SPACE[6]))
                    .pr(px(theme::SPACE[3]))
                    .cursor_pointer()
                    .hover(|d| d.bg(c(p.surface_hover)))
                    .child(icon("git-commit", 14., p.accent))
                    .child(ui::commit_lines(
                        e.subject.clone().into(),
                        crate::git::short_ago(&e.when).into(),
                        div().overflow_hidden().whitespace_nowrap().child(e.author.clone()),
                        e.short.clone().into(),
                        false,
                        p,
                    ))
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone().into())).into())
                    .on_click(cx.listener(move |this, _, window, cx| this.open_timeline_entry(ix, window, cx)))
                    .into_any_element()
            })
            .collect();
        div()
            .id("timeline-list")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .children(history_off.then(|| note(off_text)))
            .children(local_rows)
            .children(rows)
            .into_any_element()
    }

    /// Save the open folders (relative to the root) for this workspace.
    pub(super) fn persist_tree(&mut self, cx: &mut Context<Self>) {
        let (Some(ws), Some(s), Some(root)) = (self.persist.workspace_id, &self.persist.state, self.root(cx)) else { return };
        let prefix = format!("{}/", root.trim_end_matches('/'));
        let rels: Vec<String> = self.roots.primary.read(cx).open_dirs().iter().filter_map(|d| d.strip_prefix(&prefix).map(str::to_string)).take(300).collect();
        if let Err(e) = s.set(&format!("tree:{ws}"), &rels.join("\n")) {
            self.persist_failed(Area::Explorer, &e);
        }
        let nests: Vec<String> =
            self.roots.primary.read(cx).open_nests().iter().filter_map(|d| d.strip_prefix(&prefix).map(str::to_string)).take(300).collect();
        if let Err(e) = s.set(&format!("nests:{ws}"), &nests.join("\n")) {
            self.persist_failed(Area::Explorer, &e);
        }
    }

    /// Restore the open folders from the previous session.
    pub(super) fn restore_tree(&mut self, cx: &mut Context<Self>) {
        let (Some(ws), Some(s), Some(root)) = (self.persist.workspace_id, &self.persist.state, self.root(cx)) else { return };
        let nests: Vec<String> =
            s.get(&format!("nests:{ws}")).iter().flat_map(|t| t.lines()).filter(|l| !l.is_empty()).map(|rel| ui::join(&root, rel)).collect();
        self.roots.primary.update(cx, |t, cx| t.restore_nests(nests, cx));
        let Some(text) = s.get(&format!("tree:{ws}")) else { return };
        let dirs: Vec<String> = text.lines().filter(|l| !l.is_empty()).map(|rel| ui::join(&root, rel)).collect();
        self.roots.primary.update(cx, |t, cx| t.restore_expanded(dirs, cx));
    }

    pub(super) fn persist_sections(&mut self, cx: &mut Context<Self>) {
        if let Some(Err(e)) = self.persist.state.as_ref().map(|s| s.set("explorer_sections", &self.sections.encode())) {
            self.persist_failed(Area::Explorer, &e);
        }
        cx.notify();
    }

    /// Folders the workspace file lists that are not available: shown under the open ones with Retry and Remove, so
    /// the workspace can be repaired without editing the file.
    fn unavailable_folder_rows(&self, p: &Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(ws) = self.roots.workspace.as_ref() else { return Vec::new() };
        ws.unavailable
            .iter()
            .enumerate()
            .map(|(ix, u)| {
                let item = u.item;
                let path = u.path.clone();
                div()
                    .id(("ws-missing", ix))
                    .debug_selector(move || format!("ws-missing-{ix}"))
                    .h(px(26.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[2]))
                    .px(px(theme::SPACE[3]))
                    .border_t_1()
                    .border_color(c(p.border))
                    .child(icon("alert", 14., p.warning))
                    .child(
                        div()
                            .id(("ws-missing-label", ix))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(text::XS.0))
                            .text_color(c(p.text_muted))
                            .child(crate::i18n::tf("Workspace folder is unavailable: {}", &[&u.label]))
                            .tooltip(move |_, cx| cx.new(|_| Tooltip(path.clone().into())).into()),
                    )
                    .child(
                        ui::icon_button(("ws-missing-retry", ix), "refresh-cw", crate::i18n::t("Retry"), p)
                            .on_click(cx.listener(|this, _, _, cx| this.reload_workspace(false, cx))),
                    )
                    .child(
                        ui::icon_button(("ws-missing-remove", ix), "x", crate::i18n::t("Remove from the workspace file"), p)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_unavailable_folder(item, cx))),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
mod badge_tests {
    use super::badge_label;

    #[test]
    fn counts_show_up_to_three_digits_then_cap() {
        assert_eq!(badge_label(1), "1");
        assert_eq!(badge_label(99), "99");
        assert_eq!(badge_label(100), "100");
        assert_eq!(badge_label(999), "999");
        assert_eq!(badge_label(1000), "999+");
        assert_eq!(badge_label(usize::MAX), "999+");
    }
}
