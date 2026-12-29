//! Workbench: rendering of the whole window (`Render`).

use super::*;

/// The width the editor keeps when the window is narrow: the side bars give way first, down to `layout::SIDEBAR_MIN`.
const EDITOR_KEEP: f32 = 300.;

/// The width each of `sides` side bars is drawn at: the `wanted` width the user chose, but no more than leaves the editor
/// `EDITOR_KEEP` of `room` (the row's width without the activity bar and the projects list), and never under the minimum.
fn side_bar_width(wanted: f32, room: f32, sides: usize) -> f32 {
    if sides == 0 {
        return wanted;
    }
    wanted.min((room - EDITOR_KEEP) / sides as f32).max(layout::SIDEBAR_MIN)
}

/// How the window's row is shared out this frame: the activity bar drawn on the left (`bar`), the width the side bars and the
/// editor share (`room`) and how many side bars are open (`sides`).
#[derive(Clone, Copy)]
struct SideLayout {
    bar: f32,
    room: f32,
    sides: usize,
}

impl Workbench {
    /// The layout render draws the side bars with; the sash drag reads the same so the edge follows the pointer.
    fn side_layout(&self, window: &Window, cx: &App) -> SideLayout {
        let zen = self.chrome.zen.is_some();
        let bar = if !zen && cx.global::<Settings>().activity_bar { layout::ACTIVITYBAR_W } else { 0. };
        let rail = if !zen && Self::projects_open(cx) { cx.global::<project_rail::ProjectsOpen>().width() } else { 0. };
        let sides = usize::from(self.primary_side_view().is_some()) + usize::from(self.chrome.secondary.is_some() && !zen);
        SideLayout { bar, room: window.viewport_size().width / px(1.) - bar - rail, sides }
    }

    fn tab_moves_focus(&mut self, ev: &gpui::KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        if ev.keystroke.key != "tab" || m.control || m.alt || m.platform || m.function {
            return;
        }
        // A picker, a menu or the commit message dialog is left with Escape, not by Tab moving the keyboard out from under it.
        if self.overlay.is_some() || self.menu.is_some() || self.vcs.message_dialog.is_some() {
            return;
        }
        if let Some(stops) = self.consent_tab_stops(cx) {
            let at = stops.iter().position(|h| h.is_focused(window));
            let next = match (at, m.shift) {
                (Some(i), false) => (i + 1) % stops.len(),
                (Some(i), true) => (i + stops.len() - 1) % stops.len(),
                (None, false) => 0,
                (None, true) => stops.len() - 1,
            };
            window.focus(&stops[next]);
        } else if m.shift {
            window.focus_prev();
        } else {
            window.focus_next();
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// While the SSH connection is down: a bar at the top of the window that stays until it is back (a notice can be closed or
    /// replaced; this cannot be missed). *Reconnect* connects again and brings the folder, its tabs, the terminals that kept
    /// running on the server and the forwards back where they were.
    fn connection_banner(&self, top: f32, p: &Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let alias = self.conn_alias()?;
        let (glyph, text): (&str, String) = match &self.remote.conn {
            Conn::Reconnecting { attempt, .. } => ("loader", crate::i18n::tf("Connection to {0} dropped. Reconnecting… (attempt {1})", &[&alias, attempt])),
            Conn::Failed { .. } => {
                ("plug", crate::i18n::tf("Disconnected from {}. Reconnect to go on where you left off: files, terminals and ports come back.", &[&alias]))
            }
            _ => return None,
        };
        let shortcut = Command { label: String::new(), run: Run::Action(Box::new(ReconnectHost)) }.shortcut(cx);
        let tip: SharedString = match shortcut {
            Some(k) => format!("{} ({k})", crate::i18n::t("Reconnect")).into(),
            None => crate::i18n::t("Reconnect").into(),
        };
        Some(
            div()
                .id("connection-banner")
                .debug_selector(|| "connection-banner".into())
                .absolute()
                .top(px(top))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE[3]))
                        .max_w(px(720.))
                        .px(px(theme::SPACE[4]))
                        .py(px(theme::SPACE[2]))
                        .bg(c(p.surface_raised))
                        .border_1()
                        .border_color(c(p.border_input))
                        .rounded(px(theme::radius::MD))
                        .shadow_lg()
                        .occlude()
                        .text_size(px(text::SM.0))
                        .text_color(c(p.text))
                        .child(icon(glyph, 15., p.text))
                        .child(div().flex_1().min_w_0().child(text))
                        .child(
                            div()
                                .id("connection-banner-reconnect")
                                .flex_none()
                                .h(px(24.))
                                .px(px(theme::SPACE[4]))
                                .flex()
                                .items_center()
                                .rounded(px(theme::radius::SM))
                                .bg(c(p.accent))
                                .text_color(c(p.on_accent))
                                .text_size(px(text::XS.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .hover(|d| d.bg(c(crate::ui::hover_fill(p.accent, p.on_accent))))
                                .child(crate::i18n::t("Reconnect"))
                                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                                .on_click(cx.listener(|this, _, window, cx| this.reconnect_host(&ReconnectHost, window, cx))),
                        ),
                ),
        )
    }

    /// The card at bottom right, above the status bar: an error, or any notice with buttons (under its text); closed with ×.
    fn error_toast(&self, p: &Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.toast_is_card() {
            return None;
        }
        let (glyph, tone, message) = match self.notice()? {
            Notice::Error(m) => ("circle-x", p.danger, m),
            Notice::Warning(m) => ("alert", p.warning, m),
            Notice::Info(m) => ("info", p.info, m),
        };
        let buttons = self.toast_action_buttons(p, cx);
        Some(
            div()
                .id("error-toast")
                .absolute()
                .right(px(theme::SPACE[6]))
                .bottom(px(layout::STATUSBAR_H + theme::SPACE[4]))
                .w(px(420.))
                .flex()
                .items_start()
                .gap(px(theme::SPACE[3]))
                .p(px(theme::SPACE[4]))
                .bg(c(p.surface_raised))
                .border_1()
                .border_color(c(p.border))
                .rounded(px(theme::radius::MD))
                .shadow_lg()
                .text_size(px(text::SM.0))
                .text_color(c(p.text))
                .occlude()
                .child(div().flex_none().pt(px(1.)).child(icon(glyph, 16., tone)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(theme::SPACE[3]))
                        .child(message)
                        .when(!buttons.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(theme::SPACE[2])).children(buttons))),
                )
                // (An SSH project has its Reconnect in the bar at the top.)
                .when(matches!(self.remote.conn, Conn::Failed { .. }) && self.conn_alias().is_none(), |d| {
                    d.child(
                        div()
                            .id("error-toast-reconnect")
                            .relative()
                            .child(crate::a11y_controls::control(
                                crate::a11y_controls::Control::button(crate::i18n::t("Error"), "reconnect", crate::i18n::t("Reconnect"), |_, _| {})
                                    .on_entity(cx.entity().downgrade(), |this, w, cx| this.reconnect_lost(w, cx)),
                            ))
                            .flex_none()
                            .h(px(22.))
                            .px(px(theme::SPACE[4]))
                            .flex()
                            .items_center()
                            .rounded(px(theme::radius::SM))
                            .bg(c(p.accent))
                            .text_color(c(p.on_accent))
                            .text_size(px(text::XS.0))
                            .cursor_pointer()
                            .hover(|d| d.bg(c(crate::ui::hover_fill(p.accent, p.on_accent))))
                            .child(crate::i18n::t("Reconnect"))
                            .on_click(cx.listener(|this, _, window, cx| this.reconnect_lost(window, cx))),
                    )
                })
                .child(
                    div()
                        .id("error-toast-close")
                        .relative()
                        .child(crate::a11y_controls::control(
                            crate::a11y_controls::Control::button(self.toast_surface(), "close", crate::i18n::t("Close"), |_, _| {}).on_entity(
                                cx.entity().downgrade(),
                                |this, _, cx| {
                                    this.close_notice_card();
                                    cx.notify();
                                },
                            ),
                        ))
                        .flex_none()
                        .size(px(20.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::radius::SM))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .child(icon("x", 14., p.text_muted))
                        .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Close").into())).into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_notice_card();
                            cx.notify();
                        })),
                ),
        )
    }

    /// A side view's content, for whichever side bar shows it.
    pub(super) fn side_view(&mut self, panel: Panel, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        match panel {
            Panel::Explorer => self.explorer_panel(p, cx),
            Panel::Search => div()
                .flex()
                .flex_col()
                .size_full()
                .child(self.view_header(crate::i18n::heading(crate::i18n::t("Search")), p))
                .child(div().flex_1().min_h_0().child(self.search.clone()))
                .into_any_element(),
            Panel::Scm => self.scm.clone().into_any_element(),
            Panel::Debug => self.run_debug_view(p, cx),
            Panel::Testing => self.testing_view(p, cx),
            Panel::Remote => self.remote_view(p, cx),
            Panel::Containers => self.explorer_panel(p, cx),
            Panel::Extensions => self.extensions_view(p, cx),
            Panel::ExtView => self.ext_view_in(ext_manifest::ViewLocation::Sidebar, p, cx),
        }
    }

    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        if self.sections.end_drag() {
            self.persist_sections(cx);
        }
        self.finish_rail_resize(cx);
        if std::mem::take(&mut self.chrome.resizing_sidebar) {
            if let Some(s) = &self.persist.state
                && let Err(e) = s.set("sidebar_w", &format!("{:.0}", self.chrome.sidebar_w))
            {
                self.persist_failed(crate::workbench::notifications_glue::failures::Area::Layout, &e);
            }
            cx.notify();
        }
        if std::mem::take(&mut self.chrome.resizing_split) {
            self.tabs.resizing = None;
            self.persist_session(cx);
            cx.notify();
        }
        if std::mem::take(&mut self.chrome.resizing_panel) {
            if let Some(s) = &self.persist.state {
                if let Err(e) = s.set("panel_h", &format!("{:.0}", self.chrome.panel_h)) {
                    self.persist_failed(crate::workbench::notifications_glue::failures::Area::Layout, &e);
                }
                if let Err(e) = s.set("panel_w", &format!("{:.0}", self.chrome.panel_w)) {
                    self.persist_failed(crate::workbench::notifications_glue::failures::Area::Layout, &e);
                }
            }
            cx.notify();
        }
    }

    /// The open context menu over the window, from `top` down (a click outside closes it).
    pub(super) fn menu_layer(&self, top: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (menu, position, anchor, under_bar) =
            self.menu.as_ref().map(|m| (m.menu.clone(), m.position, m.menu.read(cx).anchor(), m.menu.read(cx).stays_below()))?;
        let margin = gpui::Edges::all(px(crate::menu::WINDOW_MARGIN));
        // A menu opened at the pointer opens the other way where that fits (upward from a pointer near the bottom, to
        // the left near the right edge); a menu under its bar's title only moves back inside the window. A menu taller
        // than the window scrolls (`ContextMenu::max_height`).
        let popup = gpui::anchored().position(position).anchor(anchor);
        let popup = if under_bar { popup.snap_to_window_with_margin(margin) } else { popup.switch_anchor_with_margin(margin) };
        Some(
            deferred(
                div()
                    .id("menu-backdrop")
                    // While a menu is open what lies under it takes no hover: no highlight and no tooltip, not even from
                    // the button that opened it.
                    .occlude()
                    .absolute()
                    .top(px(top))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.close_menu(window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, window, cx| {
                            this.close_menu(window, cx);
                        }),
                    )
                    .child(popup.child(menu)),
            )
            .into_any_element(),
        )
    }

    /// The open picker (command palette, quick open, go to line), `top` below the window's top edge.
    pub(super) fn picker_layer(&self, top: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.overlay.as_ref()?.picker.clone();
        // A list keeps the palette's width whatever its rows (short names, a filter that leaves one).
        Some(
            deferred(
                div()
                    .id("picker-backdrop")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .justify_center()
                    .pt(px(top))
                    // A window narrower than the picker keeps it whole inside, with a margin.
                    .px(px(theme::SPACE[3]))
                    // Click outside = Esc.
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.on_overlay_event(&PickerEvent::Dismiss, window, cx)))
                    .child(
                        div()
                            .id("picker-layer")
                            .occlude()
                            .min_w_0()
                            .max_w_full()
                            .w(px(layout::PALETTE_W))
                            .debug_selector(|| "picker-layer".into())
                            .child(picker),
                    ),
            )
            .into_any_element(),
        )
    }
}

/// Every open window (closed windows' painted controls are dropped).
fn open_all_windows(cx: &App) -> Vec<gpui::WindowId> {
    cx.windows().iter().map(|w| w.window_id()).collect()
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Accept restored legacy sidebar routes, but keep a single inventory surface.
        if self.view_shown(Panel::Containers) && cx.global::<Settings>().docker_enabled {
            self.show_containers(cx);
        }
        let me = window.window_handle().window_id();
        self.chrome.a11y_bounds.clear(me);
        // Below the title bar, over the top of the editor area.
        let banner_top = if cfg!(target_os = "windows") { view_editor_glue::WINDOWS_TITLEBAR_H } else { layout::TITLEBAR_H } + theme::SPACE[3];
        let open: Vec<gpui::WindowId> = std::iter::once(me).chain(self.chrome.view_windows.iter().map(|w| w.window.window_id())).collect();
        self.chrome.a11y_bounds.retain(&open);
        crate::a11y_controls::Controls::clear(cx, me);
        let all = open_all_windows(cx);
        crate::a11y_controls::Controls::retain(cx, &all);
        crate::editor_zoom::retain(cx, &all);
        self.step_panel_anim(window, cx.background_executor().now());
        self.sync_agent_project(cx);
        self.reveal_active_terminal_tab();
        self.open_clicked_banner(window, cx);
        self.ask_trust_on_open(window, cx);
        // The repository search waits until Source Control is on screen (connecting opens a home folder: no scan unasked).
        if self.view_shown(Panel::Scm) {
            self.discover_if_pending(cx);
        }
        self.update_title(window, cx);
        self.chrome.window_bounds = Some(window.window_bounds());
        self.sync_manage_menu(window, cx);
        self.track_notice(cx);
        self.settle_notifications(window, cx);
        self.sync_watches(cx);
        self.sync_ext_scm(window, cx);
        self.sync_slots(cx);
        self.sync_timeline(cx);
        self.sync_outline(cx);
        self.sync_search_scope(cx);
        self.sync_ext_views_frame(cx);
        self.sync_update_window(window, cx);
        // Whatever had the keyboard went away (a tab closed with the old folder when a workspace opened, for one): the
        // keyboard stays in the window, or no shortcut works until something is clicked.
        if window.focused(cx).is_none() {
            window.focus(&self.focus_handle);
        }
        if let Some(ws) = self.persist.pending_restore.take() {
            self.restore_tabs(ws, window, cx);
            // A terminal asked for before the restore started, when no restore of the panel followed after all.
            if !self.persist.panel_restoring {
                self.open_wanted_terminal(window, cx);
            }
        }
        let p = *palette(cx);
        let main: AnyElement = match (self.tab_editor(), &self.tabs.open_error) {
            (_, Some((path, msg))) => center(&p)
                .child(icon("alert", 32., p.warning))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(ui::file_name(path).to_string()))
                .child(div().max_w(px(480.)).text_color(c(p.text_muted)).child(msg.clone()))
                .when(msg.contains("binary file") || *msg == crate::i18n::t("This looks like a binary file, so it was not opened as text."), |d| {
                    let target = path.clone();
                    let entity = cx.entity();
                    d.child(button("open-hex", crate::i18n::t("Open as Hex"), true, &p, move |_, window, cx| {
                        let target = target.clone();
                        entity.update(cx, |this, cx| this.open_hex_of(target, window, cx));
                    }))
                })
                .into_any_element(),
            (_, None) if self.tabs.page_active && self.tabs.page.is_some() => match self.tabs.page.clone().unwrap() {
                Page::Welcome => self.welcome_view(&p, cx),
                Page::Containers => self.container_dashboard_view(&p, cx),
                Page::Extension => self.extension_page(&p, cx),
                Page::ExtensionInspector => self.extension_inspector(&p, cx),
                Page::Settings(view) => view.into_any_element(),
                Page::Markdown(view) => view.into_any_element(),
                Page::Shortcuts(view) => view.into_any_element(),
                Page::LanguageServices(view) => view.into_any_element(),
                Page::Merge(view) => view.into_any_element(),
                Page::Compare(view) => view.into_any_element(),
                Page::Changes(view) => view.into_any_element(),
                Page::Search(view) => view.into_any_element(),
                Page::Refactor(view) => view.into_any_element(),
                Page::ExtView(id) => self.ext_view_frame(&id, &p, cx),
                Page::Terminal(view) => self.editor_terminal_view(view, &p),
            },
            (_, None) if self.tabs.diff_active && self.tabs.diff.is_some() => self.tabs.diff.clone().unwrap().into_any_element(),
            (_, None) if self.tabs.large_active && self.tabs.large.is_some() => self.tabs.large.clone().unwrap().into_any_element(),
            (Some(ed), None) => editor::slot_view(ed.clone(), self.focused_slot()).into_any_element(),
            (None, None) => self.empty_state(&p, cx),
        };
        // A view asked for in the primary side bar that lives in the secondary one opens there.
        self.place_views();
        self.place_window_views(window, cx);
        let sidebar = self.primary_side_view().map(|panel| self.side_view(panel, &p, cx));
        let secondary = self.chrome.secondary.map(|panel| self.side_view(panel, &p, cx));
        let rail = self.project_rail(window, &p, cx);
        // While a view is dragged: drop zones over each side (at least `ZONE_MIN` wide, also where no side bar is open).
        const ZONE_MIN: f32 = 180.;
        // A narrow window: the side bars give way so that the editor keeps a usable width (the chosen width is kept).
        let SideLayout { bar, room, sides } = self.side_layout(window, cx);
        let side_w = side_bar_width(self.chrome.sidebar_w, room, sides);
        let left_w = (bar + if sidebar.is_some() { side_w } else { 0. }).max(ZONE_MIN);
        let right_w = if secondary.is_some() { side_w } else { ZONE_MIN };
        let drop_zones = self.view_drop_zones(left_w, right_w, &p, cx);

        self.with_actions(div().id("workbench"), cx)
            .key_context("Workbench")
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(|this, _, _, cx| {
                ui::set_keyboard_focus(true, cx);
                this.leave_editor_window();
            }))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                ui::set_keyboard_focus(false, cx);
                this.leave_editor_window();
            }))
            // Tab and Shift+Tab that nothing on the way took (the editor, the terminal, a field, a picker or a dialog keep
            // them) move the keyboard to the next or previous control, in the order they are drawn.
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| this.tab_moves_focus(ev, window, cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(c(p.surface))
            .font_family(cx.global::<Settings>().ui_font.clone().map_or(SharedString::from(ui::UI_FONT), SharedString::from))
            .text_size(px(text::SM.0))
            .line_height(px(text::SM.1))
            .text_color(c(p.text))
            // Sidebar resizing: the drag is tracked everywhere in the window.
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                // A release outside the window may not have delivered a mouse-up event.
                if ev.pressed_button != Some(MouseButton::Left) {
                    this.finish_resize(cx);
                    return;
                }
                if this.sections.dragging() && this.sections.drag_to(ev.position.y / px(1.), window.viewport_size().height / px(1.) - 220.) {
                    cx.notify();
                }
                if this.chrome.resizing_sidebar {
                    // The width saved is the width drawn: no wider than the window can show beside the editor.
                    let SideLayout { bar, room, sides } = this.side_layout(window, cx);
                    let shown = side_bar_width(layout::SIDEBAR_MAX, room, sides);
                    this.chrome.sidebar_w = (ev.position.x / px(1.) - bar).clamp(layout::SIDEBAR_MIN, layout::SIDEBAR_MAX).min(shown);
                    cx.notify();
                }
                this.rail_resize_to(ev.position.x / px(1.), window.viewport_size().width / px(1.), cx);
                if let Some(resize) = this.tabs.resizing.clone() {
                    if this.tabs.contains_key(resize.anchor) && this.tabs.revision == resize.revision {
                        let bounds = resize.bounds.get();
                        let (position, start, size) = match resize.axis {
                            crate::editor_layout::Axis::Horizontal => (ev.position.x, bounds.origin.x, bounds.size.width),
                            crate::editor_layout::Axis::Vertical => (ev.position.y, bounds.origin.y, bounds.size.height),
                        };
                        let ratio = (position - start) / size.max(px(1.));
                        if this.tabs.layout.set_ratio(resize.split, ratio) {
                            cx.notify();
                        }
                    } else {
                        this.finish_resize(cx);
                    }
                }
                // Docked left, the panel starts at the editor area's left edge and is resized from its right edge.
                let left_dock = (this.chrome.panel_dock == docks_glue::PanelDock::Left).then(|| this.chrome.panel_area.map_or(0., |a| a.origin.x / px(1.)));
                if this.chrome.resizing_panel && this.chrome.panel_dock.beside() {
                    let total = window.viewport_size().width / px(1.);
                    let w = match left_dock {
                        Some(x) => ev.position.x / px(1.) - x,
                        None => total - ev.position.x / px(1.),
                    };
                    this.chrome.panel_w = w.clamp(PANEL_MIN * 2., (total - 300.).max(PANEL_MIN * 2.));
                    cx.notify();
                } else if this.chrome.resizing_panel {
                    let total = window.viewport_size().height / px(1.);
                    let h = total - ev.position.y / px(1.) - layout::STATUSBAR_H;
                    this.chrome.panel_h = h.clamp(PANEL_MIN, (total - 200.).max(PANEL_MIN));
                    cx.notify();
                }
            }))
            // Finish before editor/terminal handlers can consume the release.
            .capture_any_mouse_up(cx.listener(|this, ev: &gpui::MouseUpEvent, window, cx| {
                if ev.button == MouseButton::Left {
                    this.finish_resize(cx);
                    // The drop zones go; a drop on one is still delivered for this release.
                    this.end_view_drag(cx);
                    // A tab released inside the window is the drop targets' business.
                    this.end_tab_drag(ev.position, window, cx);
                }
            }))
            .child(editor::watch_text_drag())
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseUpEvent, window, cx| {
                    this.finish_resize(cx);
                    // A tab released outside the window leaves it.
                    this.end_tab_drag(ev.position, window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &crate::menus::FileMenu, w, cx| this.open_application_menu_by_index(0, w, cx)))
            .on_action(cx.listener(|this, _: &crate::menus::EditMenu, w, cx| this.open_application_menu_by_index(1, w, cx)))
            .on_action(cx.listener(|this, _: &crate::menus::SelectionMenu, w, cx| this.open_application_menu_by_index(2, w, cx)))
            .on_action(cx.listener(|this, _: &crate::menus::ViewMenu, w, cx| this.open_application_menu_by_index(3, w, cx)))
            .on_action(cx.listener(|this, _: &crate::menus::GoMenu, w, cx| this.open_application_menu_by_index(4, w, cx)))
            .on_action(cx.listener(|this, _: &crate::menus::TerminalMenu, w, cx| this.open_application_menu_by_index(5, w, cx)))
            .on_action(cx.listener(|this, _: &crate::menus::WindowMenu, w, cx| this.open_application_menu_by_index(6, w, cx)))
            .on_action(cx.listener(|this, _: &crate::menus::HelpMenu, w, cx| this.open_application_menu_by_index(7, w, cx)))
            .when(cfg!(target_os = "macos"), |d| d.child(self.title_bar(window, &p, cx)))
            .when(cfg!(target_os = "windows") && !window.is_fullscreen(), |d| d.child(self.windows_title_bar(window, &p, cx)))
            .when(!cfg!(target_os = "macos") && self.chrome.zen.is_none(), |d| d.child(self.application_menu_bar(&p, cx)))
            .when(self.docker_connected() && self.remote.docker.monitor.return_workspace.is_some(), |d| {
                d.child(
                    div()
                        .id("container-return-workspace")
                        .debug_selector(|| "container-return-workspace".into())
                        .relative()
                        .child(crate::a11y_controls::control(
                            crate::a11y_controls::Control::button(
                                crate::i18n::t("Containers"),
                                "return-workspace",
                                crate::i18n::t("Back to SSH workspace and container details"),
                                |_, _| {},
                            )
                            .on_entity(cx.entity().downgrade(), |this, w, cx| this.return_from_container(w, cx)),
                        ))
                        .w_full()
                        .min_h(px(30.))
                        .px(px(theme::SPACE[5]))
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE[3]))
                        .bg(c(p.surface_active))
                        .text_color(c(p.text))
                        .text_size(px(text::SM.0))
                        .cursor_pointer()
                        .child(icon("arrow-left", 14., p.text))
                        .child(crate::i18n::t("Back to SSH workspace and container details"))
                        .on_click(cx.listener(|this, _, window, cx| this.return_from_container(window, cx))),
                )
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(self.chrome.zen.is_none() && cx.global::<Settings>().activity_bar, |d| d.child(self.activity_bar(&p, cx)))
                    .when_some(sidebar, |d, s| {
                        let resizing = self.chrome.resizing_sidebar;
                        d.child(
                            div()
                                .debug_selector(|| "primary-side-bar".into())
                                .relative()
                                .w(px(side_w))
                                .flex_none()
                                .bg(c(p.surface))
                                .border_r_1()
                                .border_color(c(p.border))
                                .child(s)
                                .child(
                                    div()
                                        .id("sidebar-sash")
                                        .absolute()
                                        // Keep the explorer row underneath from receiving the mouse press (drag and drop).
                                        .occlude()
                                        .top_0()
                                        .bottom_0()
                                        .right(px(-layout::SASH / 2.))
                                        .w(px(layout::SASH))
                                        .cursor(gpui::CursorStyle::ResizeLeftRight)
                                        .child(crate::ui_sash::highlight(p.accent, resizing))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.chrome.resizing_sidebar = true;
                                                cx.notify();
                                            }),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .relative()
                            .when(!self.chrome.panel_dock.beside(), |d| d.flex_col())
                            .child(Self::panel_area_probe(cx))
                            // Docked left, the panel comes before the editor.
                            .when(self.chrome.panel_open && self.chrome.panel_dock == docks_glue::PanelDock::Left, |d| d.child(self.panel(&p, cx)))
                            // A maximized panel takes the editor's place; while it grows or shrinks, the editor gives way.
                            .when(!(self.chrome.panel_open && self.chrome.panel_max) || self.chrome.panel_anim.is_some(), |d| {
                                d.child(
                                    div()
                                        .debug_selector(|| "editor-area".into())
                                        .relative()
                                        .overflow_hidden()
                                        .flex_1()
                                        .min_w_0()
                                        .min_h_0()
                                        .flex()
                                        .flex_col()
                                        .child(self.editor_area(main, &p, cx)),
                                )
                            })
                            .when(self.chrome.panel_open && self.chrome.panel_dock != docks_glue::PanelDock::Left, |d| d.child(self.panel(&p, cx))),
                    )
                    // The secondary side bar: views moved to the right of the editor.
                    .when_some(secondary.filter(|_| self.chrome.zen.is_none()), |d, s| {
                        d.child(
                            div()
                                .debug_selector(|| "secondary-side-bar".into())
                                .w(px(side_w))
                                .flex_none()
                                .bg(c(p.surface))
                                .border_l_1()
                                .border_color(c(p.border))
                                .child(s),
                        )
                    })
                    .children(rail)
                    .children(drop_zones),
            )
            .when(self.chrome.zen.is_none() && cx.global::<Settings>().status_bar, |d| d.child(self.status_bar(&p, window.viewport_size().width / px(1.), cx)))
            .children(self.connection_banner(banner_top, &p, cx))
            .children(self.error_toast(&p, cx))
            .children(self.notifications_panel(&p, cx))
            .children(self.update_dialog(&p, cx))
            .children(self.trust_dialog(&p, cx))
            .children(self.message_dialog(&p, cx))
            .child(self.cast.overlay.clone())
            // A menu or picker opened from an editor's own window is drawn there.
            .when(self.hosted_editor().is_none() && self.view_host_window().is_none(), |d| {
                let menu_top = if self.menu.as_ref().is_some_and(|m| m.app_path.is_some()) { self.application_menu_bottom(window) } else { 0. };
                let picker_top = if cfg!(target_os = "macos") {
                    layout::TITLEBAR_H + 4.
                } else if cfg!(target_os = "windows") && !window.is_fullscreen() {
                    view_editor_glue::WINDOWS_TITLEBAR_H + 4.
                } else {
                    theme::SPACE[4]
                };
                d.children(self.menu_layer(menu_top, cx)).children(self.picker_layer(picker_top, cx))
            })
    }
}

pub struct Tooltip(pub SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *palette(cx);
        let tip = self.0.clone();
        div()
            .debug_selector(move || format!("tooltip:{tip}"))
            .font_family(ui::UI_FONT)
            .text_size(px(text::XS.0))
            .px(px(theme::SPACE[4]))
            .py(px(theme::SPACE[2]))
            .bg(c(p.surface_raised))
            .border_1()
            .border_color(c(p.border))
            .rounded(px(theme::radius::MD))
            .text_color(c(p.text))
            .child(self.0.clone())
    }
}

#[cfg(test)]
mod resize_tests {
    use super::*;
    use gpui::{Modifiers, TestAppContext, VisualTestContext, point};

    /// Compare rendered bounds rather than only the tokens: a stray padding or minimum
    /// height must not put the Explorer rule below the neighbouring editor tabs again.
    #[gpui::test]
    fn primary_pane_headers_share_the_same_grid(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let project = crate::qa_workbench_tests::project("header-alignment");
        crate::qa_workbench_tests::open(&wb, &project, cx);
        crate::qa_workbench_tests::open_in(&wb, &project.join("src/main.rs"), cx);
        wb.update(cx, |wb, cx| {
            wb.chrome.panel_open = true;
            wb.chrome.bottom = Bottom::Output;
            cx.notify();
        });
        for width in [800., 1280., 1600.] {
            cx.simulate_resize(gpui::size(px(width), px(900.)));
            cx.run_until_parked();
            let explorer = cx.debug_bounds("explorer-header").expect("Explorer header");
            let tabs = cx.debug_bounds("editor-tab-bar").expect("editor tabs");
            let panel = cx.debug_bounds("panel-header").expect("panel toolbar");
            assert_eq!(explorer.size.height, px(40.), "primary header design contract");
            assert_eq!(explorer.top(), tabs.top(), "headers start on the same row at {width}");
            assert_eq!(explorer.bottom(), tabs.bottom(), "separators meet at {width}");
            assert_eq!(panel.size.height, tabs.size.height, "panel toolbar shares the header height");
        }
    }

    #[gpui::test]
    fn status_bar_keeps_resource_control_visible_with_long_content(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let project = crate::qa_workbench_tests::project("status-overflow");
        crate::qa_workbench_tests::open_in(&wb, &project.join("src/main.rs"), cx);
        wb.update(cx, |wb, cx| {
            wb.vcs.branch = Some("feature/very-long-branch-name-".repeat(12).into());
            wb.notify(NoticeSource::App, Notice::Info("A long workbench notification. ".repeat(80).into()));
            cx.notify();
        });
        for width in [480., 800., 1280.] {
            cx.simulate_resize(gpui::size(px(width), px(800.)));
            cx.run_until_parked();
            let bar = cx.debug_bounds("status-bar").unwrap();
            assert_eq!(bar.size.height, px(layout::STATUSBAR_H));
            let bell = cx.debug_bounds("sb-notifications").expect("notification control");
            assert!(bar.contains(&bell.center()), "the notification control remains inside the status bar");
        }
    }

    /// The notice's text box is sized from the width left beside the other items; the bell and its count are among them, so the
    /// text is cut with an ellipsis inside its area instead of running under the bell.
    #[gpui::test]
    fn the_status_notice_leaves_room_for_the_bell(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        wb.update(cx, |wb, cx| {
            for i in 0..120 {
                wb.notify(NoticeSource::Git, Notice::Error(format!("failure {i}").into()));
            }
            wb.notify(NoticeSource::App, Notice::Info("A long workbench notification. ".repeat(40).into()));
            cx.notify();
        });
        // Narrow logical widths are what a 150 % interface scale gives a 480 px window.
        for width in [320., 360., 480., 520., 800., 1280.] {
            cx.simulate_resize(gpui::size(px(width), px(800.)));
            cx.run_until_parked();
            let (bar, area) = (cx.debug_bounds("status-bar").unwrap(), cx.debug_bounds("status-notice-area").unwrap());
            let (text, bell) = (cx.debug_bounds("status-notice").unwrap(), cx.debug_bounds("sb-notifications").unwrap());
            assert!(bell.left() >= bar.left() && bell.right() <= bar.right(), "the bell at {width}: {bell:?} inside {bar:?}");
            assert!(area.right() <= bell.left() + px(0.5), "the notice area ends before the bell at {width}: {area:?} / {bell:?}");
            assert!(text.right() <= area.right() + px(0.5), "the notice text fits its area at {width}: {text:?} / {area:?}");
        }
    }

    #[gpui::test]
    fn dense_status_bar_preserves_controls_in_a_narrow_window(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let project = crate::qa_workbench_tests::project("status-dense");
        let path = project.join("src/main.rs");
        std::fs::write(&path, "<<<<<<< HEAD\nfn first() {}\n=======\nfn second() {}\n>>>>>>> qa\n").unwrap();
        crate::qa_workbench_tests::open_in(&wb, &path, cx);
        wb.update(cx, |wb, cx| {
            wb.active_editor().unwrap().update(cx, |ed, cx| ed.insert_at_for_test(0, "// unsaved\n", cx));
            wb.vcs.branch = Some("feature/long-branch-name-".repeat(12).into());
            wb.vcs.status = Some(std::sync::Arc::new(crate::git::Status { ahead: 1294, behind: 982, ..Default::default() }));
            wb.lsp.progress = Some("Indexing a large workspace… ".repeat(20).into());
            cx.notify();
        });
        for width in [480., 640., 800., 1100., 1280., 1920.] {
            cx.simulate_resize(gpui::size(px(width), px(800.)));
            cx.run_until_parked();
            let bar = cx.debug_bounds("status-bar").unwrap();
            for id in ["sb-conflicts", "sb-unsaved"] {
                let item = cx.debug_bounds(id).unwrap();
                assert!(item.left() >= bar.left() && item.right() <= bar.right(), "{id} at {width}: {item:?} inside {bar:?}");
            }
        }
    }

    #[gpui::test]
    fn explorer_sections_resize_from_above_their_headers(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let project = crate::qa_workbench_tests::project("section-edges");
        crate::qa_workbench_tests::open(&wb, &project, cx);
        wb.update(cx, |wb, cx| {
            wb.chrome.panel = Some(Panel::Explorer);
            wb.vcs.status = Some(std::sync::Arc::new(crate::git::Status::default()));
            cx.notify();
        });
        cx.run_until_parked();
        for (id, sash_id, header_id) in [("outline", "sash-outline", "sec-outline"), ("timeline", "sash-timeline", "sec-timeline")] {
            let sash = cx.debug_bounds(sash_id).unwrap();
            let header = cx.debug_bounds(header_id).unwrap();
            assert!(sash.bottom() <= header.top(), "{id}: the resize target must be above the header");
            let at = sash.center();
            let before = wb.read_with(cx, |wb, _| wb.sections.height(id, 170.));
            cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_move(at - point(px(0.), px(40.)), Some(MouseButton::Left), Modifiers::none());
            cx.simulate_mouse_up(at - point(px(0.), px(40.)), MouseButton::Left, Modifiers::none());
            assert_eq!(wb.read_with(cx, |wb, _| wb.sections.height(id, 170.)), before + 40.);
            assert!(wb.read_with(cx, |wb, _| wb.sections.is_open(id, true)), "resizing must not collapse the section");
            assert!(!wb.read_with(cx, |wb, _| wb.sections.dragging()));
        }
    }

    #[cfg(windows)]
    #[gpui::test]
    fn windows_titlebar_mouse_events_preserve_native_drag_and_close_defaults(cx: &mut TestAppContext) {
        let (_wb, cx) = crate::qa_workbench_tests::setup(cx);
        cx.run_until_parked();
        for id in ["window-drag-region", "window-minimize", "window-maximize", "window-close"] {
            let position = cx.debug_bounds(id).unwrap().center();
            for click_count in [1, 2] {
                cx.update(|window, cx| {
                    window.dispatch_event(
                        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent { position, pressed_button: None, modifiers: Modifiers::none() }),
                        cx,
                    );
                    let down = window.dispatch_event(
                        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                            button: MouseButton::Left,
                            position,
                            modifiers: Modifiers::none(),
                            click_count,
                            first_mouse: false,
                        }),
                        cx,
                    );
                    assert!(down.propagate, "{id} must reach native non-client handling");
                    assert!(!down.default_prevented, "{id} must not trigger the root focus handler");
                    let up = window.dispatch_event(
                        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent { button: MouseButton::Left, position, modifiers: Modifiers::none(), click_count }),
                        cx,
                    );
                    assert!(up.propagate, "{id} must reach native button release handling");
                });
            }
        }
    }

    #[cfg(windows)]
    #[gpui::test]
    fn windows_custom_titlebar_keeps_controls_separate_at_minimum_width(cx: &mut TestAppContext) {
        let (_wb, cx) = crate::qa_workbench_tests::setup(cx);
        for width in [1280., 480.] {
            cx.simulate_resize(gpui::size(px(width), px(800.)));
            cx.run_until_parked();
            let bar = cx.debug_bounds("windows-title-bar").unwrap();
            let drag = cx.debug_bounds("window-drag-region").unwrap();
            let min = cx.debug_bounds("window-minimize").unwrap();
            let max = cx.debug_bounds("window-maximize").unwrap();
            let close = cx.debug_bounds("window-close").unwrap();
            assert_eq!(bar.size.height, px(34.));
            assert!(drag.size.width > px(0.));
            let projects = cx.debug_bounds("tb-projects").unwrap();
            assert!(drag.right() <= projects.left());
            assert!(projects.right() <= min.left());
            assert!(min.right() <= max.left());
            assert!(max.right() <= close.left());
            assert!(close.right() <= bar.right());
            assert!(drag.top() > bar.top(), "keep the native top resize strip clear");
        }
    }

    #[cfg(windows)]
    #[gpui::test]
    fn windows_projects_button_opens_and_closes_the_list(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let before = wb.read_with(cx, |_, cx| Workbench::projects_open(cx));
        for expected in [!before, before] {
            let button = cx.debug_bounds("tb-projects").unwrap();
            cx.simulate_click(button.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            assert_eq!(wb.read_with(cx, |_, cx| Workbench::projects_open(cx)), expected);
        }
    }

    #[cfg(windows)]
    #[gpui::test]
    fn windows_workspace_paths_reuse_tabs_with_both_separators(cx: &mut TestAppContext) {
        use crate::qa_workbench_tests::{open, open_in, project, setup};
        let dir = project("windows-şablon boşluk");
        let path = dir.join("src/main.rs");
        let (wb, cx) = setup(cx);
        open(&wb, &dir, cx);
        open_in(&wb, &path, cx);
        let root = wb.read_with(cx, |wb, cx| wb.root(cx).unwrap());
        assert!(!root.contains('\\'), "{root}");
        assert!(!root.starts_with("//?/"), "{root}");
        let normalized = ui::local_path(&path);
        wb.update_in(cx, |wb, window, cx| wb.open_file(normalized.clone(), window, cx));
        cx.run_until_parked();
        let paths = wb.read_with(cx, |wb, cx| wb.open_paths(cx));
        assert_eq!(paths, vec![normalized]);
    }

    /// A narrow window: the side bar gives up width (down to its minimum) so that the editor keeps a usable width, and gets
    /// it back when the window grows; the width the user chose is kept.
    #[gpui::test]
    fn the_side_bar_gives_way_to_the_editor_in_a_narrow_window(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let chosen = wb.read_with(cx, |wb, _| wb.chrome.sidebar_w);
        assert_eq!(chosen, layout::SIDEBAR_W);
        let width =
            |cx: &mut VisualTestContext, selector: &'static str| cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is drawn")).size.width / px(1.);
        cx.simulate_resize(gpui::size(px(520.), px(600.)));
        cx.run_until_parked();
        let (side, editor) = (width(cx, "primary-side-bar"), width(cx, "editor-area"));
        assert!(side < chosen && side >= layout::SIDEBAR_MIN, "the side bar gives way: {side}");
        assert!(editor >= EDITOR_KEEP - 1., "the editor keeps {EDITOR_KEEP}: {editor}");
        assert_eq!(wb.read_with(cx, |wb, _| wb.chrome.sidebar_w), chosen, "the chosen width is kept");
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        cx.run_until_parked();
        assert_eq!(width(cx, "primary-side-bar"), chosen, "a wide window shows the chosen width again");
    }

    /// Drags the side bar's edge (pressed on its sash) to `x` with the left button held and lets go there.
    fn drag_side_bar_to(wb: &gpui::Entity<Workbench>, x: f32, cx: &mut VisualTestContext) {
        let at = point(px(x), px(300.));
        wb.update(cx, |wb, cx| {
            wb.chrome.resizing_sidebar = true;
            cx.notify();
        });
        cx.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
    }

    /// In a narrow window a drag past what can be shown saves the width drawn, not a width the window cannot show.
    #[gpui::test]
    fn a_drag_in_a_narrow_window_saves_the_width_drawn(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        cx.simulate_resize(gpui::size(px(520.), px(600.)));
        cx.run_until_parked();
        drag_side_bar_to(&wb, 480., cx);
        let drawn = cx.debug_bounds("primary-side-bar").expect("the side bar is drawn").size.width / px(1.);
        let saved = wb.read_with(cx, |wb, _| (wb.chrome.sidebar_w, wb.chrome.resizing_sidebar));
        assert!(!saved.1, "the drag ended");
        assert!((saved.0 - drawn).abs() <= 1., "saved {} is the width drawn {drawn}", saved.0);
        assert!(saved.0 >= layout::SIDEBAR_MIN, "never under the minimum: {}", saved.0);
    }

    /// With the activity bar hidden the side bar starts at the window's edge, so its edge follows the pointer exactly.
    #[gpui::test]
    fn a_drag_without_the_activity_bar_follows_the_pointer(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        cx.update(|_, cx| cx.global_mut::<Settings>().activity_bar = false);
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        cx.run_until_parked();
        let x = layout::SIDEBAR_W + 40.;
        drag_side_bar_to(&wb, x, cx);
        let side = cx.debug_bounds("primary-side-bar").expect("the side bar is drawn");
        assert_eq!(side.size.width / px(1.), x, "drawn as wide as the pointer is far from the edge");
        assert_eq!(side.right() / px(1.), x, "the edge sits under the pointer");
        assert_eq!(wb.read_with(cx, |wb, _| wb.chrome.sidebar_w), x);
    }

    /// The projects list sits at the window's right edge, so with it open the side bar's edge still follows the pointer.
    #[gpui::test]
    fn a_drag_with_the_projects_list_open_follows_the_pointer(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        wb.update_in(cx, |wb, window, cx| wb.toggle_project_rail(&ToggleProjectRail, window, cx));
        cx.run_until_parked();
        assert!(cx.update(|_, cx| Workbench::projects_open(cx)), "the list is open");
        let x = layout::ACTIVITYBAR_W + layout::SIDEBAR_W + 40.;
        drag_side_bar_to(&wb, x, cx);
        let side = cx.debug_bounds("primary-side-bar").expect("the side bar is drawn");
        assert_eq!(side.right() / px(1.), x, "the edge sits under the pointer");
    }

    #[test]
    fn a_side_bar_shares_what_the_editor_does_not_need() {
        let (min, wanted) = (layout::SIDEBAR_MIN, layout::SIDEBAR_W);
        assert_eq!(side_bar_width(wanted, 1200., 1), wanted, "room enough");
        assert_eq!(side_bar_width(wanted, 472., 1), 472. - EDITOR_KEEP, "the editor keeps its width");
        assert_eq!(side_bar_width(wanted, 700., 2), (700. - EDITOR_KEEP) / 2., "two side bars share");
        assert_eq!(side_bar_width(wanted, 300., 1), min, "never below the minimum");
        assert_eq!(side_bar_width(wanted, 300., 0), wanted, "no side bar shown");
    }

    // Exercise the real event dispatch, including releases outside the root hitbox and
    // missed mouse-up events when a drag leaves the window.
    #[gpui::test]
    fn resize_stops_on_release_or_unpressed_move(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        for release in [Some(point(px(500.), px(200.))), Some(point(px(-10.), px(-10.))), None] {
            wb.update(cx, |wb, cx| {
                wb.chrome.resizing_sidebar = true;
                wb.chrome.resizing_panel = true;
                wb.chrome.resizing_split = true;
                cx.notify();
            });
            cx.run_until_parked();
            let sizes = wb.read_with(cx, |wb, _| (wb.chrome.sidebar_w, wb.chrome.panel_h, wb.chrome.panel_w));
            if let Some(position) = release {
                // An unrelated button must not end a left-button drag.
                cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::none());
                assert!(wb.read_with(cx, |wb, _| wb.chrome.resizing_sidebar && wb.chrome.resizing_panel && wb.chrome.resizing_split));
                cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
                assert!(wb.read_with(cx, |wb, _| !wb.chrome.resizing_sidebar && !wb.chrome.resizing_panel && !wb.chrome.resizing_split));
            }
            cx.simulate_mouse_move(point(px(600.), px(300.)), None, Modifiers::none());
            assert!(wb.read_with(cx, |wb, _| !wb.chrome.resizing_sidebar && !wb.chrome.resizing_panel && !wb.chrome.resizing_split));
            assert_eq!(wb.read_with(cx, |wb, _| (wb.chrome.sidebar_w, wb.chrome.panel_h, wb.chrome.panel_w)), sizes);
        }
    }

    /// The layout switches at the right end of the title bar open and close what they name.
    #[cfg(target_os = "macos")]
    #[gpui::test]
    fn the_title_bar_switches_toggle_side_bar_and_panel(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let (bar, switch) = (cx.debug_bounds("title-bar").unwrap(), cx.debug_bounds("tb-panel").unwrap());
        assert!(switch.left() > bar.center().x, "the switches sit in the right half: {switch:?} {bar:?}");
        let before = wb.read_with(cx, |wb, _| wb.chrome.panel_open);
        cx.simulate_click(switch.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_ne!(wb.read_with(cx, |wb, _| wb.chrome.panel_open), before, "the panel switch toggles the panel");
        let side = wb.read_with(cx, |wb, _| wb.chrome.panel.is_some());
        let button = cx.debug_bounds("tb-sidebar").unwrap();
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert_ne!(wb.read_with(cx, |wb, _| wb.chrome.panel.is_some()), side, "the side bar switch toggles the side bar");
    }

    // Moving a maximized panel used to flip only the docking side, which a maximized panel ignores: nothing moved.
    #[gpui::test]
    fn moving_a_maximized_panel_restores_its_size(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let start = wb.read_with(cx, |wb, _| wb.panel_layout_for_test().1);
        cx.dispatch_action(ToggleMaximizedPanel);
        assert_eq!(wb.read_with(cx, |wb, _| wb.panel_layout_for_test()), (true, start, true));
        cx.dispatch_action(TogglePanelPosition);
        assert_eq!(wb.read_with(cx, |wb, _| wb.panel_layout_for_test()), (true, !start, false), "moved and back to its own size");
        cx.dispatch_action(ToggleMaximizedPanel);
        assert_eq!(wb.read_with(cx, |wb, _| wb.panel_layout_for_test()), (true, !start, true), "maximizing on the new side");
    }

    /// Maximize grows the open panel towards the top and restore shrinks it back, both animated; reduced motion jumps.
    #[gpui::test]
    fn maximize_and_restore_animate_the_panel_size(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        wb.update(cx, |wb, cx| {
            wb.chrome.panel_dock = docks_glue::PanelDock::Bottom;
            wb.chrome.panel_open = true;
            cx.notify();
        });
        cx.run_until_parked();
        let own = cx.debug_bounds("panel").unwrap();
        let editor = cx.debug_bounds("editor-area").unwrap();
        let full = own.bottom() - editor.top();
        let frame = |cx: &mut VisualTestContext| {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        };

        cx.dispatch_action(ToggleMaximizedPanel);
        cx.executor().advance_clock(crate::workbench::panels_glue::PANEL_ANIM_FOR_TEST / 2);
        frame(cx);
        let growing = cx.debug_bounds("panel").unwrap();
        assert!(wb.read_with(cx, |wb, _| wb.chrome.panel_anim.is_some()), "an open panel animates");
        assert!(growing.size.height > own.size.height && growing.size.height < full, "halfway from its own size to the whole area: {growing:?}");
        assert_eq!(growing.bottom(), own.bottom(), "it grows towards the top, its bottom stays");
        cx.executor().advance_clock(crate::workbench::panels_glue::PANEL_ANIM_FOR_TEST);
        frame(cx);
        frame(cx);
        assert!(wb.read_with(cx, |wb, _| wb.chrome.panel_anim.is_none() && wb.chrome.panel_max));
        assert_eq!(cx.debug_bounds("panel").unwrap().size.height, full, "maximized: the whole area");

        cx.dispatch_action(ToggleMaximizedPanel);
        cx.executor().advance_clock(crate::workbench::panels_glue::PANEL_ANIM_FOR_TEST / 2);
        frame(cx);
        let shrinking = cx.debug_bounds("panel").unwrap();
        assert!(shrinking.size.height > own.size.height && shrinking.size.height < full, "restore shrinks from the top: {shrinking:?}");
        cx.executor().advance_clock(crate::workbench::panels_glue::PANEL_ANIM_FOR_TEST);
        frame(cx);
        frame(cx);
        assert_eq!(cx.debug_bounds("panel").unwrap().size.height, own.size.height, "back to its own size");

        // Reduced motion: no animation at all.
        cx.update(|_, cx| cx.global_mut::<Settings>().reduce_motion = Some(true));
        cx.dispatch_action(ToggleMaximizedPanel);
        assert!(wb.read_with(cx, |wb, _| wb.chrome.panel_anim.is_none() && wb.chrome.panel_max));
    }

    /// Opening a file while the panel grows ends the animation with the editor visible.
    #[gpui::test]
    fn an_overtaken_maximize_animation_ends_cleanly(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        wb.update(cx, |wb, cx| {
            wb.chrome.panel_open = true;
            cx.notify();
        });
        cx.run_until_parked();
        cx.dispatch_action(ToggleMaximizedPanel);
        wb.update(cx, |wb, cx| {
            wb.chrome.panel_max = false;
            cx.notify();
        });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert!(wb.read_with(cx, |wb, _| wb.chrome.panel_anim.is_none()), "an animation the state no longer wants is dropped");
        assert!(cx.debug_bounds("editor-area").is_some());
    }
}
