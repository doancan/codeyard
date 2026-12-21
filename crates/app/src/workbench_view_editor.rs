//! Workbench: rendering: editor area, tabs, breadcrumb, title bar, empty screen.

use super::*;

pub(super) const WINDOWS_TITLEBAR_H: f32 = 34.;

/// Logical width that keeps 80 screen points free for the macOS traffic lights at any interface scale.
pub(crate) fn traffic_light_room(ui_scale: f32) -> f32 {
    80. / ui_scale
}

fn grid_minimum(node: &crate::editor_layout::Node) -> gpui::Size<gpui::Pixels> {
    use crate::editor_layout::{Axis, Node};
    match node {
        Node::Group { .. } => gpui::size(px(160.), px(96.)),
        Node::Split { axis, first, second, .. } => {
            let (a, b) = (grid_minimum(first), grid_minimum(second));
            match axis {
                Axis::Horizontal => gpui::size(a.width + b.width + px(layout::SASH), a.height.max(b.height)),
                Axis::Vertical => gpui::size(a.width.max(b.width), a.height + b.height + px(layout::SASH)),
            }
        }
    }
}

enum GridPlacement {
    Pane(u8, gpui::Bounds<gpui::Pixels>),
    Sash(u8, gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>),
}

fn grid_placements(node: &crate::editor_layout::Node, bounds: gpui::Bounds<gpui::Pixels>, out: &mut Vec<GridPlacement>) {
    use crate::editor_layout::{Axis, Node};
    let Node::Split { id, axis, ratio, first, second } = node else {
        let Node::Group { id } = node else { unreachable!() };
        out.push(GridPlacement::Pane(*id, bounds));
        return;
    };
    let (a, b) = (grid_minimum(first), grid_minimum(second));
    let sash = px(layout::SASH);
    let (first_bounds, sash_bounds, second_bounds) = match axis {
        Axis::Horizontal => {
            let available = (bounds.size.width - sash).max(a.width + b.width);
            let width = (available * *ratio).clamp(a.width, (available - b.width).max(a.width));
            (
                gpui::Bounds::new(bounds.origin, gpui::size(width, bounds.size.height)),
                gpui::Bounds::new(gpui::point(bounds.left() + width, bounds.top()), gpui::size(sash, bounds.size.height)),
                gpui::Bounds::new(gpui::point(bounds.left() + width + sash, bounds.top()), gpui::size(available - width, bounds.size.height)),
            )
        }
        Axis::Vertical => {
            let available = (bounds.size.height - sash).max(a.height + b.height);
            let height = (available * *ratio).clamp(a.height, (available - b.height).max(a.height));
            (
                gpui::Bounds::new(bounds.origin, gpui::size(bounds.size.width, height)),
                gpui::Bounds::new(gpui::point(bounds.left(), bounds.top() + height), gpui::size(bounds.size.width, sash)),
                gpui::Bounds::new(gpui::point(bounds.left(), bounds.top() + height + sash), gpui::size(bounds.size.width, available - height)),
            )
        }
    };
    grid_placements(first, first_bounds, out);
    out.push(GridPlacement::Sash(*id, sash_bounds, bounds));
    grid_placements(second, second_bounds, out);
}

/// The group the floating debug toolbar sits in: of the groups along the top of the grid, the one with the most width
/// in view, the one nearest the middle on a tie. `viewport` is the grid's size in the last frame (none yet: `None`) and
/// `offset` its scroll. It follows the layout and the window, not focus. Both come from the last frame, so after a
/// resize the toolbar may stay a frame in its old group (always inside one group).
fn toolbar_group(root: &crate::editor_layout::Node, viewport: gpui::Size<gpui::Pixels>, offset: gpui::Point<gpui::Pixels>) -> Option<u8> {
    const SAME: f32 = 0.5;
    if viewport.width <= px(0.) || viewport.height <= px(0.) {
        return None;
    }
    let content = viewport.max(&grid_minimum(root));
    let mut placements = Vec::new();
    grid_placements(root, gpui::Bounds::new(offset, content), &mut placements);
    let view = gpui::Bounds::new(gpui::Point::default(), viewport);
    // (group, width in view, distance of its middle from the view's middle), for the groups along the top.
    let top_row: Vec<(u8, f32, f32)> = placements
        .iter()
        .filter_map(|part| match part {
            GridPlacement::Pane(id, bounds) if (bounds.top() - offset.y) / px(1.) < SAME => {
                let shown = bounds.intersect(&view);
                Some((*id, shown.size.width / px(1.), ((shown.center().x - view.center().x) / px(1.)).abs()))
            }
            _ => None,
        })
        .collect();
    let widest = top_row.iter().map(|(_, width, _)| *width).fold(0., f32::max);
    top_row.iter().filter(|(_, width, _)| widest > 0. && widest - width < SAME).min_by(|a, b| a.2.total_cmp(&b.2)).map(|(id, _, _)| *id)
}

/// `content` at `width` (logical px) in the middle of the area, or the whole area where that is narrower. The editor's own
/// bounds are the column, so wrapping, hit-testing, the minimap and the scrollbars follow it.
fn centered_column(content: AnyElement, width: f32) -> AnyElement {
    div()
        .size_full()
        .flex()
        .justify_center()
        .child(div().debug_selector(|| "centered-column".into()).h_full().w_full().max_w(px(width)).min_w_0().child(content))
        .into_any_element()
}

impl Workbench {
    /// Render every group once inside the validated split tree.
    pub(super) fn editor_area(&self, main: AnyElement, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut panes = std::collections::BTreeMap::new();
        let mut focused_main = Some(main);
        let groups = self.tabs.layout.groups();
        let maximized = self.tabs.maximized();
        let toolbar_group = maximized
            .or_else(|| toolbar_group(self.tabs.layout.root(), self.tabs.grid_viewport.get(), self.tabs.grid_scroll.offset()))
            .unwrap_or_else(|| self.tabs.layout.focused());
        for (index, &id) in groups.iter().enumerate() {
            if maximized.is_some_and(|shown| shown != id) {
                continue;
            }
            let key = self.tabs.key(id).expect("layout group has state");
            let state = self.tabs.group(id).expect("layout group has state");
            let focused = id == self.tabs.layout.focused();
            let empty_split = groups.len() > 1 && state.is_empty();
            let hint = || center(p).text_color(c(p.text_muted)).child(crate::i18n::t("Empty group: ⌘P opens a file here")).into_any_element();
            let body = if focused {
                if empty_split && state.open_error.is_none() {
                    hint()
                } else {
                    let main = focused_main.take().expect("one focused group");
                    match self.centered_width(cx).filter(|_| !state.diff_active && !state.large_active && !state.page_active && state.open_error.is_none()) {
                        Some(width) => centered_column(main, width),
                        None => main,
                    }
                }
            } else if let Some((path, message)) = &state.open_error {
                center(p).child(ui::file_name(path).to_string()).child(message.clone()).into_any_element()
            } else if state.page_active {
                match state.page.clone() {
                    Some(Page::Settings(view)) => view.into_any_element(),
                    Some(Page::Markdown(view)) => view.into_any_element(),
                    Some(Page::Shortcuts(view)) => view.into_any_element(),
                    Some(Page::LanguageServices(view)) => view.into_any_element(),
                    Some(Page::Merge(view)) => view.into_any_element(),
                    Some(Page::Compare(view)) => view.into_any_element(),
                    Some(Page::Changes(view)) => view.into_any_element(),
                    Some(Page::Search(view)) => view.into_any_element(),
                    Some(Page::Refactor(view)) => view.into_any_element(),
                    Some(Page::ExtView(id)) => self.ext_view_frame(&id, p, cx),
                    Some(Page::Terminal(view)) => self.editor_terminal_view(view, p),
                    Some(Page::Welcome) => self.welcome_view(p, cx).into_any_element(),
                    Some(Page::Containers) => self.container_dashboard_view(p, cx).into_any_element(),
                    Some(Page::Extension) => self.extension_page(p, cx),
                    Some(Page::ExtensionInspector) => self.extension_inspector(p, cx),
                    None => hint(),
                }
            } else if state.diff_active {
                state.diff.clone().map(|v| v.into_any_element()).unwrap_or_else(hint)
            } else if state.large_active {
                state.large.clone().map(|v| v.into_any_element()).unwrap_or_else(hint)
            } else {
                state.active.and_then(|a| state.editors.get(a)).map(|ed| editor::slot_view(ed.clone(), usize::from(id)).into_any_element()).unwrap_or_else(hint)
            };
            let shows_tabs = (!state.editors.is_empty() && cx.global::<Settings>().show_tabs)
                || state.diff.is_some()
                || state.large.is_some()
                || state.page.is_some()
                || !state.searches.is_empty()
                || !state.terminals.is_empty();
            let pane = div()
                .id(("editor-group", usize::from(id)))
                .debug_selector(move || format!("editor-group-{id}"))
                .relative()
                .size_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .when(shows_tabs, |d| d.child(self.tabs(key, p, cx)))
                .when(focused, |d| {
                    d.children(
                        (!state.diff_active && !state.large_active && !state.page_active && cx.global::<Settings>().breadcrumbs)
                            .then(|| self.breadcrumbs(p, cx))
                            .flatten(),
                    )
                    .children(self.data_query_bar(p, cx))
                })
                .child(div().relative().flex_1().min_w_0().min_h_0().child(body).when(
                    focused && self.tab_editor().is_some() && !state.diff_active && !state.large_active && !state.page_active && state.open_error.is_none(),
                    |d| d.child(a11y::landmark(a11y::Landmark::Editor, cx)),
                ))
                .when(id == toolbar_group, |d| d.children(self.debug_toolbar(shows_tabs, p, cx)))
                .when(empty_split, |d| {
                    let label = crate::i18n::t("View: Close Empty Editor Group");
                    let surface = crate::i18n::tf("Editor group {}", &[&(index + 1)]);
                    d.child(
                        self.pressable(
                            ui::icon_button(("close-empty-group", usize::from(id)), "x", label, p)
                                .debug_selector(move || format!("close-empty-group-{id}"))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                            crate::a11y_controls::Control::button(surface, "close-empty-group", label, |_, _| {}),
                            cx,
                            move |this, window, cx| {
                                this.remove_empty_group(key, window, cx);
                            },
                        )
                        .absolute()
                        .top(px(theme::SPACE[3]))
                        .right(px(theme::SPACE[3])),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        if this.tabs.contains_key(key) && key != this.tabs.current_key() {
                            this.tabs.focus(key);
                            this.sync_slots(cx);
                            this.refresh_active_flags(cx);
                            cx.notify();
                        }
                    }),
                );
            panes.insert(id, pane.into_any_element());
        }
        self.editor_grid(panes, p, cx)
    }

    /// Each pane has one independent layout root. Deep flex nesting otherwise
    /// repeatedly measures the same subtrees while resolving intrinsic sizes.
    fn editor_grid(&self, mut panes: std::collections::BTreeMap<u8, AnyElement>, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        use crate::editor_layout::{Axis, Node};
        fn collect(node: &Node, out: &mut Vec<(u8, Axis)>) {
            if let Node::Split { id, axis, first, second, .. } = node {
                out.push((*id, *axis));
                collect(first, out);
                collect(second, out);
            }
        }
        // A maximized group is laid out as if it were the only one: no other panes and no dividers.
        let root = match self.tabs.maximized() {
            Some(id) => Node::Group { id },
            None => self.tabs.layout.root().clone(),
        };
        let minimum = grid_minimum(&root);
        let mut splits = Vec::new();
        collect(&root, &mut splits);
        let anchor = self.tabs.current_key();
        let revision = self.tabs.revision;
        let mut sashes = std::collections::BTreeMap::new();
        for (id, axis) in splits {
            // The split being dragged keeps its cell, so every frame of the drag updates the bounds the drag reads.
            let held = self.tabs.resizing.as_ref().filter(|r| r.split == id).map(|r| r.bounds.clone());
            let resizing = held.is_some();
            let bounds = held.unwrap_or_else(|| std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::<gpui::Pixels>::default())));
            let captured = bounds.clone();
            let horizontal = axis == Axis::Horizontal;
            let sash = div()
                .id(("group-sash", usize::from(id)))
                .debug_selector(move || format!("group-sash-{id}"))
                .size_full()
                .bg(c(p.border))
                .cursor(if horizontal { gpui::CursorStyle::ResizeLeftRight } else { gpui::CursorStyle::ResizeUpDown })
                .child(crate::ui_sash::highlight(p.accent, resizing))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this.tabs.contains_key(anchor) || this.tabs.revision != revision {
                            return;
                        }
                        this.chrome.resizing_split = true;
                        this.tabs.resizing = Some(GroupResize { split: id, axis, bounds: captured.clone(), anchor, revision });
                        cx.notify();
                    }),
                )
                .into_any_element();
            sashes.insert(id, (sash, bounds));
        }
        let reveal = self.tabs.reveal_group.clone();
        let scroll = self.tabs.grid_scroll.clone();
        let previous_viewport = self.tabs.grid_viewport.clone();
        let repaint = cx.entity().downgrade();
        let grid = gpui::canvas(
            move |bounds, window, cx| {
                let mut placements = Vec::new();
                grid_placements(&root, bounds, &mut placements);
                let viewport = scroll.bounds();
                if previous_viewport.replace(viewport.size) != viewport.size {
                    reveal.set(Some(anchor));
                }
                if reveal.get() == Some(anchor)
                    && let Some(bounds) = placements.iter().find_map(|part| match part {
                        GridPlacement::Pane(id, bounds) if *id == anchor.id => Some(*bounds),
                        _ => None,
                    })
                {
                    let delta = |start, end, near, far| {
                        if start < near || end - start > far - near {
                            near - start
                        } else if end > far {
                            far - end
                        } else {
                            px(0.)
                        }
                    };
                    let previous = scroll.offset();
                    let maximum = scroll.max_offset();
                    let next = gpui::point(
                        (previous.x + delta(bounds.left(), bounds.right(), viewport.left(), viewport.right())).clamp(-maximum.width, px(0.)),
                        (previous.y + delta(bounds.top(), bounds.bottom(), viewport.top(), viewport.bottom())).clamp(-maximum.height, px(0.)),
                    );
                    reveal.set(None);
                    if next != previous {
                        scroll.set_offset(next);
                        window.defer(cx, move |_, cx| {
                            repaint.update(cx, |_, cx| cx.notify()).ok();
                        });
                    }
                }
                let mut elements = Vec::with_capacity(placements.len());
                for placement in placements {
                    let (mut element, bounds) = match placement {
                        GridPlacement::Pane(id, bounds) => (panes.remove(&id).expect("one pane per group"), bounds),
                        GridPlacement::Sash(id, bounds, parent) => {
                            let (element, measured) = sashes.remove(&id).expect("one sash per split");
                            measured.set(parent);
                            (element, bounds)
                        }
                    };
                    let clipped = bounds.intersect(&viewport);
                    if clipped.size.width <= px(0.) || clipped.size.height <= px(0.) {
                        continue;
                    }
                    element.prepaint_as_root(bounds.origin, bounds.size.map(gpui::AvailableSpace::Definite), window, cx);
                    elements.push(element);
                }
                elements
            },
            |_, mut elements, window, cx| {
                for element in &mut elements {
                    element.paint(window, cx);
                }
            },
        )
        .size_full()
        .min_w(minimum.width)
        .min_h(minimum.height);
        div().id("editor-grid-viewport").flex_1().min_w_0().min_h_0().overflow_scroll().track_scroll(&self.tabs.grid_scroll).child(grid).into_any_element()
    }

    /// Stable group identity follows every tab action, including events from a previous frame.
    pub(super) fn tabs(&self, key: GroupKey, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.tabs.group(key.id).expect("layout group has state");
        let (editors, active_ix) = (&state.editors, state.active);
        let diff_here = state.diff_active || state.large_active || state.page_active;
        // The Markdown preview is shown inside the tab of its file (the eye button toggles it), not as a tab of its own.
        let previewed = match &state.page {
            Some(Page::Markdown(v)) if state.page_active => Some(v.read(cx).source()),
            _ => None,
        };
        // Files with the same name: folder name next to it (like VS Code "main.rs  a").
        let root = self.root(cx).map(|r| format!("{}/", r.trim_end_matches('/')));
        let rels: Vec<String> = editors
            .iter()
            .map(|e| {
                let p = &e.read(cx).path;
                root.as_deref().and_then(|r| p.strip_prefix(r)).unwrap_or(p).to_string()
            })
            .collect();
        let hints = twin_hints(&rels);
        // The accessibility tree lists the focused group's tabs: theirs are the frames it reports. Another group's tabs
        // are painted controls of their own group ("Editor group 2"), which bring that group forward.
        let focused_group = key.id == self.tabs.layout.focused();
        let group_number = self.tabs.layout.groups().iter().position(|g| *g == key.id).map_or(1, |i| i + 1);
        let weak = cx.entity().downgrade();
        let tab_surface = if focused_group { crate::i18n::t("Tab actions").to_string() } else { crate::i18n::tf("Editor group {}", &[&group_number]) };
        // The large-file, diff and page tabs of the focused group join the "Editor tabs" list.
        let list_surface = if focused_group { crate::i18n::t("Editor tabs").to_string() } else { tab_surface.clone() };
        let single_tab = |what: &'static str, label: String, active: bool, f: fn(&mut Workbench, &mut Window, &mut Context<Workbench>)| {
            crate::a11y_controls::control(
                crate::a11y_controls::Control::new(list_surface.clone(), what, accesskit::Role::Tab, label).selected(active).on_entity(
                    weak.clone(),
                    move |this, w, cx| {
                        if this.ensure_group(key) {
                            f(this, w, cx)
                        }
                    },
                ),
            )
        };
        let tab_button = |what: &str, label: String, name: String, f: Box<dyn Fn(&mut Workbench, &mut Window, &mut Context<Workbench>)>| {
            crate::a11y_controls::control(
                crate::a11y_controls::Control::button(tab_surface.clone(), format!("{what}:{name}"), label, |_, _| {}).description(name).on_entity(
                    weak.clone(),
                    move |this, w, cx| {
                        if this.ensure_group(key) {
                            f(this, w, cx)
                        }
                    },
                ),
            )
        };
        let (tab_icons, close_mode, highlight_modified) = {
            let st = cx.global::<Settings>();
            (st.tab_icons, st.tab_close.clone(), st.highlight_modified_tabs)
        };
        div()
            .id(SharedString::from(format!("tabs-{}", key.id)))
            .debug_selector(|| "editor-tab-bar".into())
            .h(px(layout::TABBAR_H))
            .flex_none()
            .flex()
            .overflow_x_scroll()
            .track_scroll(&state.tab_scroll)
            // Dropping on the empty area right of the tabs: goes to the end.
            .on_drop(cx.listener(move |this, d: &DraggedTab, window, cx| {
                this.drop_tab(d.editor.clone(), d.from, key, None, window, cx);
            }))
            .on_drop(cx.listener(move |this, d: &term_tabs_glue::DraggedTerminalTab, window, cx| {
                this.drop_terminal_tab(d.term.clone(), d.from, key, window, cx);
            }))
            .bg(c(p.surface))
            .border_b_1()
            .border_color(c(p.border))
            // Pill tabs: each tab floats in the bar with a little air around it; the active one takes the editor's colour.
            .items_center()
            .gap(px(theme::SPACE[1]))
            .px(px(theme::SPACE[3]))
            .children(editors.iter().enumerate().map(|(ix, ed)| {
                let ed = ed.read(cx);
                let previewing = previewed.as_ref() == Some(&editors[ix]);
                let active = (active_ix == Some(ix) && !diff_here) || previewing;
                let dirty = ed.is_dirty();
                let (preview, pinned) = (ed.preview, ed.pinned);
                let group: SharedString = format!("tabg-{}-{ix}", key.id).into();
                let rel = rels[ix].clone();
                let hint = hints[ix].clone();
                let dragged = DraggedTab { editor: editors[ix].clone(), from: key, name: ed.name.clone() };
                let home = cx.entity().downgrade();
                let drop_on = editors[ix].clone();
                let accent = p.accent;
                let frame = focused_group.then(|| a11y::part_frame(a11y::Part::EditorTab(ix), cx));
                let other_group_tab = (!focused_group).then(|| {
                    crate::a11y_controls::control(
                        crate::a11y_controls::Control::new(tab_surface.clone(), format!("tab:{}", ed.path), accesskit::Role::Tab, ed.name.to_string())
                            .selected(active)
                            .on_entity(weak.clone(), move |this, w, cx| {
                                if this.ensure_group(key) {
                                    this.activate(ix, w, cx)
                                }
                            }),
                    )
                });
                let name = ed.name.to_string();
                div()
                    .id(SharedString::from(format!("tab-{}-{ix}", key.id)))
                    .debug_selector(move || format!("tab-{}-{ix}", key.id))
                    .children(other_group_tab)
                    .on_drag(dragged, move |d, _, _, cx| {
                        // Remembered, so a release outside the window can take the tab out of it.
                        home.update(cx, |wb, _| wb.start_tab_drag(d.editor.clone(), d.from)).ok();
                        cx.new(|_| d.clone())
                    })
                    .drag_over::<DraggedTab>(move |s, _, _, _| s.border_l_2().border_color(c(accent)))
                    .on_drop(cx.listener(move |this, d: &DraggedTab, window, cx| {
                        this.drop_tab(d.editor.clone(), d.from, key, Some(drop_on.clone()), window, cx);
                    }))
                    .group(group.clone())
                    .relative()
                    .children(frame)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(theme::SPACE[3]))
                    .min_w(px(100.))
                    .max_w(px(220.))
                    .h(px(layout::TABBAR_H - 10.))
                    .rounded(px(theme::radius::MD))
                    .border_1()
                    .border_color(ui::ca(p.border, if active { 1. } else { 0. }))
                    .pl(px(theme::SPACE[4]))
                    .pr(px(theme::SPACE[2]))
                    .cursor_pointer()
                    .text_color(c(if active { p.text } else { p.text_muted }))
                    .when(!active, |d| d.hover(|d| d.bg(c(p.surface_hover))))
                    .when(active, |d| d.bg(c(p.bg)).font_weight(gpui::FontWeight::MEDIUM))
                    .when(highlight_modified && dirty, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "tab-modified-line".into())
                                .absolute()
                                .top_0()
                                .left(px(theme::radius::MD))
                                .right(px(theme::radius::MD))
                                .h(px(2.))
                                .rounded_b(px(2.))
                                .bg(c(p.warning)),
                        )
                    })
                    .when(tab_icons, |d| d.child(crate::icon_theme::file_icon_el(&ed.name, layout::ICON, p)))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_baseline()
                            .gap(px(theme::SPACE[2]))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when(preview, |d| d.italic())
                            // The tab name of a modified or new file takes its git colour.
                            .when_some(self.git_mark_of(&ed.path), |d, m| d.text_color(c(m.color(p))))
                            .child(ed.name.clone())
                            .when_some(hint, |d, h| d.child(div().text_size(px(text::XS.0)).text_color(c(p.text_muted)).child(h))),
                    )
                    .when(
                        active && ed.path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown")),
                        |d| {
                            let tip = if previewing { crate::i18n::t("Show the Markdown source") } else { crate::i18n::t("Read") };
                            d.child(
                                ui::icon_button("markdown-read", if previewing { "code" } else { "eye" }, tip, p)
                                    .debug_selector(move || if previewing { "markdown-toggle-on" } else { "markdown-toggle-off" }.into())
                                    .when(previewing, |b| b.bg(c(p.surface_active)))
                                    .relative()
                                    .child(tab_button(
                                        "read",
                                        tip.into(),
                                        name.clone(),
                                        Box::new(|this, w, cx| this.open_markdown_preview(&OpenMarkdownPreview, w, cx)),
                                    ))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        if !this.ensure_group(key) {
                                            return;
                                        }
                                        this.open_markdown_preview(&OpenMarkdownPreview, window, cx);
                                    })),
                            )
                        },
                    )
                    .when(active && cx.global::<Settings>().web_preview_enabled && crate::web_preview::is_html(&ed.path), |d| {
                        d.child(
                            ui::icon_button("html-preview", "eye", crate::i18n::t("Preview HTML in your browser"), p)
                                .debug_selector(|| "html-preview".into())
                                .relative()
                                .child(tab_button(
                                    "html",
                                    crate::i18n::t("Preview HTML in your browser").into(),
                                    name.clone(),
                                    Box::new(|this, w, cx| this.open_web_preview(w, cx)),
                                ))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if !this.ensure_group(key) {
                                        return;
                                    }
                                    this.open_web_preview(window, cx);
                                })),
                        )
                    })
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(rel.clone().into())).into())
                    .when(pinned && !dirty, |d| {
                        // Pinned: a pin instead of close (click: unpin).
                        d.child(
                            div()
                                .id(SharedString::from(format!("tab-pin-{}-{ix}", key.id)))
                                .relative()
                                .child(tab_button("unpin", crate::i18n::t("Unpin").into(), name.clone(), Box::new(move |this, _, cx| this.toggle_pin(ix, cx))))
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(theme::radius::SM))
                                .hover(|d| d.bg(c(p.surface_hover)))
                                .child(icon("pin", 13., p.text_muted))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.ensure_group(key) {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    this.toggle_pin(ix, cx);
                                })),
                        )
                    })
                    .when((!pinned || dirty) && (close_mode != "off" || dirty), |d| {
                        d.child(
                            // Close: visible on the active tab and on hover; a dot if dirty.
                            div()
                                .id(SharedString::from(format!("tab-close-{}-{ix}", key.id)))
                                .relative()
                                .child(tab_button(
                                    "close",
                                    crate::i18n::t("Close").into(),
                                    name.clone(),
                                    Box::new(move |this, w, cx| this.close_editor_at(ix, w, cx)),
                                ))
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(theme::radius::MD))
                                .hover(|d| d.bg(c(p.surface_active)))
                                .when(!active && !dirty && close_mode == "hover", |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
                                .child(if dirty {
                                    div().size(px(8.)).rounded_full().bg(c(p.text)).into_any_element()
                                } else {
                                    icon("x", 14., p.text_muted).into_any_element()
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if !this.ensure_group(key) {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    this.close_editor_at(ix, window, cx);
                                })),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| {
                            if !this.ensure_group(key) {
                                return;
                            }
                            this.close_editor_at(ix, window, cx)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                            if !this.ensure_group(key) {
                                return;
                            }
                            this.open_tab_menu(ix, ev.position, window, cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        this.record_nav(cx);
                        if !this.ensure_group(key) {
                            return;
                        }
                        if ev.click_count() >= 2 {
                            this.tabs.editors[ix].update(cx, |e, _| e.preview = false); // double click: make permanent
                        }
                        this.activate(ix, window, cx);
                    }))
            }))
            .children(state.searches.iter().enumerate().map(|(ix, ed)| {
                let active = state.page_active && matches!(&state.page, Some(Page::Search(p)) if p == ed);
                let (title, stale) = {
                    let e = ed.read(cx);
                    (e.title(), e.doc.stale.is_some() || !e.doc.is_current_and_complete())
                };
                let (show, close, middle) = (ed.clone(), ed.clone(), ed.clone());
                div()
                    .id(SharedString::from(format!("tab-search-{}-{ix}", key.id)))
                    .relative()
                    .children(focused_group.then(|| a11y::part_frame(a11y::Part::SearchTab(ix), cx)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(theme::SPACE[3]))
                    .max_w(px(260.))
                    .h(px(layout::TABBAR_H - 10.))
                    .rounded(px(theme::radius::MD))
                    .pl(px(theme::SPACE[4]))
                    .pr(px(theme::SPACE[2]))
                    .cursor_pointer()
                    .text_color(c(if active { p.text } else { p.text_muted }))
                    .when(!active, |d| d.hover(|d| d.bg(c(p.surface_hover))))
                    .when(active, |d| d.bg(c(p.bg)).font_weight(gpui::FontWeight::MEDIUM))
                    .child(icon("search", layout::ICON, if stale { p.warning } else { p.accent }))
                    .child(div().overflow_hidden().whitespace_nowrap().child(title.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!("tab-search-close-{}-{ix}", key.id)))
                            .relative()
                            .child({
                                let close = close.clone();
                                tab_button(
                                    "close-search",
                                    crate::i18n::t("Close").into(),
                                    title.to_string(),
                                    Box::new(move |this, _, cx| this.close_search_editor(&close, cx)),
                                )
                            })
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(theme::radius::SM))
                            .hover(|d| d.bg(c(p.surface_hover)))
                            .child(icon("x", 14., p.text_muted))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.ensure_group(key) {
                                    return;
                                }
                                this.close_search_editor(&close, cx);
                            })),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _, cx| {
                            if this.ensure_group(key) {
                                this.close_search_editor(&middle, cx);
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.ensure_group(key) {
                            return;
                        }
                        this.show_search_editor(show.clone(), window, cx);
                    }))
            }))
            .children(self.editor_terminal_tabs(key, state, p, cx))
            .when_some(state.large.clone(), |d, view| {
                let active = state.large_active;
                let name = view.read(cx).name.clone();
                let (glyph, suffix) = if view.read(cx).is_preview() {
                    (view.read(cx).preview_icon(), crate::i18n::t("preview"))
                } else {
                    ("file-text", crate::i18n::t("read-only"))
                };
                d.child(
                    div()
                        .id("tab-large")
                        .relative()
                        .child(single_tab("large", format!("{name} ({suffix})"), active, |this, w, cx| this.show_large_tab(w, cx)))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(theme::SPACE[3]))
                        .h(px(layout::TABBAR_H - 10.))
                        .rounded(px(theme::radius::MD))
                        .pl(px(theme::SPACE[4]))
                        .pr(px(theme::SPACE[2]))
                        .cursor_pointer()
                        .text_color(c(if active { p.text } else { p.text_muted }))
                        .when(!active, |d| d.hover(|d| d.bg(c(p.surface_hover))))
                        .when(active, |d| d.bg(c(p.bg)).font_weight(gpui::FontWeight::MEDIUM))
                        .child(icon(glyph, layout::ICON, p.text_muted))
                        .child(div().whitespace_nowrap().child(format!("{name} ({suffix})")))
                        .child(
                            div()
                                .id("tab-large-close")
                                .relative()
                                .child(tab_button(
                                    "close-large",
                                    crate::i18n::t("Close").into(),
                                    name.to_string(),
                                    Box::new(|this, w, cx| this.close_large(w, cx)),
                                ))
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(theme::radius::SM))
                                .hover(|d| d.bg(c(p.surface_hover)))
                                .child(icon("x", 14., p.text_muted))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if !this.ensure_group(key) {
                                        return;
                                    }
                                    this.close_large(window, cx);
                                })),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.ensure_group(key) {
                                this.show_large_tab(window, cx);
                            }
                        })),
                )
            })
            .when_some(state.diff.clone(), |d, view| {
                let active = state.diff_active;
                let name = view.read(cx).name.clone();
                d.child(
                    div()
                        .id("tab-diff")
                        .relative()
                        .child(single_tab("diff", crate::i18n::tf("{} (diff)", &[&name]), active, |this, w, cx| this.show_diff_tab(w, cx)))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(theme::SPACE[3]))
                        .h(px(layout::TABBAR_H - 10.))
                        .rounded(px(theme::radius::MD))
                        .pl(px(theme::SPACE[4]))
                        .pr(px(theme::SPACE[2]))
                        .cursor_pointer()
                        .text_color(c(if active { p.text } else { p.text_muted }))
                        .when(!active, |d| d.hover(|d| d.bg(c(p.surface_hover))))
                        .when(active, |d| d.bg(c(p.bg)).font_weight(gpui::FontWeight::MEDIUM))
                        .child(icon("git-compare", layout::ICON, p.info))
                        .child(div().italic().whitespace_nowrap().child(crate::i18n::tf("{} (diff)", &[&name])))
                        .child(
                            div()
                                .id("tab-diff-close")
                                .relative()
                                .child(tab_button(
                                    "close-diff",
                                    crate::i18n::t("Close").into(),
                                    name.to_string(),
                                    Box::new(|this, w, cx| this.close_diff(w, cx)),
                                ))
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(theme::radius::SM))
                                .hover(|d| d.bg(c(p.surface_hover)))
                                .child(icon("x", 14., p.text_muted))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if !this.ensure_group(key) {
                                        return;
                                    }
                                    this.close_diff(window, cx);
                                })),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.ensure_group(key) {
                                this.show_diff_tab(window, cx);
                            }
                        })),
                )
            })
            .when_some(state.page.clone().filter(|page| !matches!(page, Page::Search(_) | Page::Terminal(_) | Page::Markdown(_))), |d, page| {
                let active = state.page_active;
                let (glyph, title): (&str, String) = match &page {
                    Page::Welcome => ("rocket", crate::i18n::t("Welcome").into()),
                    Page::Containers => ("server", crate::i18n::t("Container Resources").into()),
                    Page::Extension => ("blocks", self.extension_page_title()),
                    Page::ExtensionInspector => ("bug-play", crate::i18n::t("Extension Inspector").into()),
                    Page::Settings(_) => ("settings", crate::i18n::t("Settings").into()),
                    Page::Markdown(v) => ("eye", v.read(cx).title(cx)),
                    Page::Shortcuts(_) => ("keyboard", crate::i18n::t("Keyboard Shortcuts").into()),
                    Page::LanguageServices(_) => ("code", crate::i18n::t("Language Services").into()),
                    Page::Merge(v) => ("git-compare", v.read(cx).title(cx)),
                    Page::Compare(v) => ("git-compare", v.read(cx).title()),
                    Page::Changes(v) => ("git-compare", v.read(cx).title()),
                    Page::Search(v) => ("search", v.read(cx).title()),
                    Page::Refactor(v) => ("pencil", v.read(cx).title().to_string()),
                    Page::ExtView(id) => ("plug", self.ext_view_title(id)),
                    Page::Terminal(v) => ("terminal", v.read(cx).title.to_string()),
                };
                let page_tab = single_tab("page", title.clone(), active, |this, w, cx| this.show_page_tab(w, cx));
                let page_close = tab_button("close-page", crate::i18n::t("Close").into(), title.clone(), Box::new(|this, _, cx| this.close_page(cx)));
                d.child(
                    div()
                        .id("tab-page")
                        .relative()
                        .child(page_tab)
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(theme::SPACE[3]))
                        .h(px(layout::TABBAR_H - 10.))
                        .rounded(px(theme::radius::MD))
                        .pl(px(theme::SPACE[4]))
                        .pr(px(theme::SPACE[2]))
                        .cursor_pointer()
                        .text_color(c(if active { p.text } else { p.text_muted }))
                        .when(!active, |d| d.hover(|d| d.bg(c(p.surface_hover))))
                        .when(active, |d| d.bg(c(p.bg)).font_weight(gpui::FontWeight::MEDIUM))
                        .child(icon(glyph, layout::ICON, p.accent))
                        .child(div().whitespace_nowrap().child(title))
                        .child(
                            div()
                                .id("tab-page-close")
                                .relative()
                                .child(page_close)
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(theme::radius::SM))
                                .hover(|d| d.bg(c(p.surface_hover)))
                                .child(icon("x", 14., p.text_muted))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if !this.ensure_group(key) {
                                        return;
                                    }
                                    this.close_page(cx);
                                })),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.ensure_group(key) {
                                this.show_page_tab(window, cx);
                            }
                        })),
                )
            })
            // The free part of the strip: a double click there shows this group alone, or the whole grid again.
            .child(
                div()
                    .id(SharedString::from(format!("tab-strip-empty-{}", key.id)))
                    .debug_selector(move || format!("tab-strip-empty-{}", key.id))
                    .flex_1()
                    .min_w(px(theme::SPACE[6]))
                    .h_full()
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        if ev.click_count() == 2 && this.tabs.contains_key(key) {
                            this.focus_group_key(key, window, cx);
                            this.toggle_maximize_group(&ToggleMaximizeEditorGroup, window, cx);
                        }
                    })),
            )
    }

    /// The large-file tab of the focused group to the front, with the keyboard.
    fn show_large_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_editor_area(window, cx);
        self.tabs.large_active = true;
        self.tabs.page_active = false;
        self.tabs.diff_active = false;
        if let Some(v) = &self.tabs.large {
            window.focus(&v.focus_handle(cx));
        }
        cx.notify();
    }

    /// The diff tab of the focused group to the front, with the keyboard.
    fn show_diff_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_editor_area(window, cx);
        self.tabs.diff_active = true;
        self.tabs.page_active = false;
        self.tabs.large_active = false;
        if let Some(v) = &self.tabs.diff {
            window.focus(&v.focus_handle(cx));
        }
        cx.notify();
    }

    /// The page tab of the focused group to the front (Settings focuses its search).
    fn show_page_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_editor_area(window, cx);
        self.tabs.page_active = true;
        self.tabs.diff_active = false;
        self.tabs.large_active = false;
        if let Some(Page::Settings(v)) = &self.tabs.page {
            v.read(cx).focus_search(window, cx);
        }
        cx.notify();
    }

    /// A breadcrumb's click: the Explorer shows the file (or folder) and takes the keyboard.
    fn reveal_crumb(&mut self, target: &str, file: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.chrome.panel = Some(Panel::Explorer);
        self.roots.primary.update(cx, |t, cx| if file { t.reveal(target, cx) } else { t.reveal_dir(target, cx) });
        window.focus(&self.roots.primary.focus_handle(cx));
        cx.notify();
    }

    /// The path above the editor: the folders of the open file (src › app), then the symbol it is in. The file's own
    /// name is not repeated here: its tab already shows it. A folder item shows that folder in the explorer.
    pub(super) fn breadcrumbs(&self, p: &Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let path = self.tab_editor()?.read(cx).path.clone();
        let root = self.roots.primary.read(cx).root().map(str::to_string);
        let mut crumbs = crumb_paths(root.as_deref(), &path);
        crumbs.pop();
        let mut items = Vec::new();
        for (i, (part, target)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                items.push(icon("chevron-right", 12., p.text_muted).into_any_element());
            }
            let reveal = target.clone();
            items.push(
                div()
                    .id(SharedString::from(format!("crumb-{i}")))
                    .relative()
                    .child(crate::a11y_controls::control(
                        crate::a11y_controls::Control::new(crate::i18n::t("Breadcrumbs"), format!("{i}:{reveal}"), accesskit::Role::Link, part.clone())
                            .description(crate::i18n::t("Show in the Explorer"))
                            .on_entity(cx.entity().downgrade(), move |this, window, cx| this.reveal_crumb(&reveal, false, window, cx)),
                    ))
                    .flex()
                    .items_center()
                    .px(px(theme::SPACE[2]))
                    .h(px(layout::BREADCRUMBS_H - 6.))
                    .rounded(px(theme::radius::MD))
                    .cursor_pointer()
                    .hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text)))
                    .child(part)
                    .on_click(cx.listener(move |this, _, window, cx| this.reveal_crumb(&target, false, window, cx)))
                    .into_any_element(),
            );
        }
        let symbols = self.symbol_crumbs(p, cx);
        if items.is_empty() && symbols.is_empty() {
            return None;
        }
        // On a narrow editor the folders give way (their start is cut off) so the symbols stay visible.
        Some(
            div()
                .h(px(layout::BREADCRUMBS_H))
                .flex_none()
                .flex()
                .items_center()
                .px(px(theme::SPACE[4]))
                .bg(c(p.bg))
                .text_size(px(text::XS.0))
                .text_color(c(p.text_muted))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(div().flex().flex_shrink().min_w_0().overflow_hidden().justify_end().items_center().gap(px(theme::SPACE[1])).children(items))
                .child(div().flex().flex_none().items_center().gap(px(theme::SPACE[1])).children(symbols)),
        )
    }

    /// Native hit-test areas preserve Windows dragging, snapping and WM_CLOSE guards.
    pub(super) fn windows_title_bar(&self, window: &Window, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *p;
        let projects_tip: SharedString = match Command::action("", ToggleProjectRail).shortcut(cx) {
            Some(key) => format!("{} ({key})", crate::i18n::t("Toggle Projects")).into(),
            None => crate::i18n::t("Toggle Projects").into(),
        };
        let projects_open = Self::projects_open(cx);
        let control = |id: &'static str, glyph: &'static str, label: &'static str, area: gpui::WindowControlArea| {
            div()
                .id(id)
                .relative()
                .child(a11y::part_frame(a11y::Part::Control(id), cx))
                .debug_selector(move || id.into())
                .w(px(46.))
                .h_full()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .window_control_area(area)
                .hover(move |s| s.bg(c(if id == "window-close" { ui::tinted_bg(p.surface, p.danger, 0.28, p.text) } else { p.surface_hover })))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(label.into())).into())
                .child(icon(glyph, 14., p.text))
        };
        div()
            .id("windows-title-bar")
            // Keep the focus-tracking workbench from preventing native caption defaults.
            // Occlusion excludes its hitbox without stopping event propagation to Windows.
            .occlude()
            .pt(px(3.))
            .debug_selector(|| "windows-title-bar".into())
            .h(px(WINDOWS_TITLEBAR_H))
            .flex_none()
            .flex()
            .items_center()
            .bg(c(p.surface))
            .border_b_1()
            .border_color(c(p.border))
            .child(
                div()
                    .id("window-drag-region")
                    .debug_selector(|| "window-drag-region".into())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(theme::SPACE[4]))
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[4]))
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .child(div().text_size(px(text::XS.0)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(c(p.text)).child("Codeyard")) // i18n-keep: application name.
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(text::XS.0))
                            .text_color(c(if window.is_window_active() { p.text } else { p.text_muted }))
                            .child(if self.title == "Codeyard" { String::new() } else { self.title.clone() }),
                    ),
            )
            .child(
                div()
                    .id("tb-projects")
                    .debug_selector(|| "tb-projects".into())
                    .relative()
                    .child(a11y::part_frame(a11y::Part::Control("tb-projects"), cx))
                    .child(self.ctl(crate::i18n::t("Title bar"), "tb-projects", projects_tip.clone(), cx, |this, _, cx| this.flip_projects(cx)))
                    .size(px(24.))
                    .mr(px(theme::SPACE[3]))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::radius::MD))
                    .cursor_pointer()
                    .when(projects_open, |d| d.bg(c(p.surface_active)))
                    .hover(move |d| d.bg(c(p.surface_hover)))
                    .child(icon("panel-right", layout::ICON, if projects_open { p.text } else { p.text_muted }))
                    .tooltip(move |_, cx| cx.new(|_| Tooltip(projects_tip.clone())).into())
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.flip_projects(cx);
                    })),
            )
            .child(control("window-minimize", "minus", crate::i18n::t("Minimize window"), gpui::WindowControlArea::Min))
            .child(control(
                "window-maximize",
                if window.is_maximized() { "copy" } else { "square" },
                if window.is_maximized() { crate::i18n::t("Restore window") } else { crate::i18n::t("Maximize window") },
                gpui::WindowControlArea::Max,
            ))
            .child(control("window-close", "x", crate::i18n::t("Close window"), gpui::WindowControlArea::Close))
    }

    /// macOS: the native title is transparent, we draw it (so it follows the theme color). Back /
    /// forward, then the command center (the folder name; click to search files) in the middle.
    /// The command center's label: the folder (and the SSH host), or "Search".
    pub(super) fn command_center_label(&self, cx: &App) -> String {
        let root = self.roots.primary.read(cx).root().map(|r| ui::file_name(r).to_string());
        let remote = match &self.remote.conn {
            Conn::Connected { alias } | Conn::Reconnecting { alias, .. } => Some(alias.to_string()),
            _ => None,
        };
        match (&root, &remote) {
            (Some(r), Some(a)) => format!("{r} [SSH: {a}]"),
            (Some(r), None) => r.clone(),
            (None, Some(a)) => format!("[SSH: {a}]"),
            (None, None) => crate::i18n::t("Search").into(),
        }
    }

    /// The layout switches at the right end of the title bar: side bar, panel (terminal) and secondary side bar. Each
    /// stays pressed while what it shows is open.
    pub(super) fn layout_switches(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let switch = |id: &'static str, glyph: &'static str, tip: SharedString, on: bool, cx: &Context<Self>| {
            div()
                .id(id)
                .relative()
                .debug_selector(move || id.into())
                .child(a11y::part_frame(a11y::Part::Control(id), cx))
                .size(px(22.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(theme::radius::MD))
                .cursor_pointer()
                .when(on, |d| d.bg(c(p.surface_active)))
                .hover(|d| d.bg(c(p.surface_hover)))
                .child(icon(glyph, layout::ICON, if on { p.text } else { p.text_muted }))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
        };
        let shortcut = |action: Box<dyn gpui::Action>, cx: &Context<Self>| Command { label: String::new(), run: Run::Action(action) }.shortcut(cx);
        let tip = |label: &str, key: Option<String>| -> SharedString {
            match key {
                Some(k) => format!("{label} ({k})").into(),
                None => label.to_string().into(),
            }
        };
        let side_tip = tip(crate::i18n::t("Toggle Sidebar"), shortcut(Box::new(ToggleSidebar), cx));
        let panel_tip = tip(crate::i18n::t("Toggle Panel"), shortcut(Box::new(TogglePanel), cx));
        let secondary_tip = tip(crate::i18n::t("Toggle Secondary Side Bar"), shortcut(Box::new(ToggleSecondarySideBar), cx));
        let beside = self.chrome.panel_dock.beside();
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(2.))
            .pr(px(theme::SPACE[3]))
            .children(self.waiting_chip(p, cx))
            .child(
                switch("tb-sidebar", "panel-left", side_tip.clone(), self.primary_side_view().is_some(), cx)
                    .child(self.ctl(crate::i18n::t("Title bar"), "tb-sidebar", side_tip, cx, |this, w, cx| this.toggle_sidebar(&ToggleSidebar, w, cx)))
                    .on_click(cx.listener(|this, _, w, cx| {
                        cx.stop_propagation();
                        this.toggle_sidebar(&ToggleSidebar, w, cx);
                    })),
            )
            .child(
                switch("tb-panel", if beside { "panel-right" } else { "panel-bottom" }, panel_tip.clone(), self.chrome.panel_open, cx)
                    .child(self.ctl(crate::i18n::t("Title bar"), "tb-panel", panel_tip, cx, |this, w, cx| this.toggle_panel(&TogglePanel, w, cx)))
                    .on_click(cx.listener(|this, _, w, cx| {
                        cx.stop_propagation();
                        this.toggle_panel(&TogglePanel, w, cx);
                    })),
            )
            .child(
                switch("tb-secondary", "panel-right", secondary_tip.clone(), self.chrome.secondary.is_some() || Self::projects_open(cx), cx)
                    .child(self.ctl(crate::i18n::t("Title bar"), "tb-secondary", secondary_tip, cx, |this, _, cx| this.toggle_secondary(cx)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_secondary(cx);
                    })),
            )
    }

    pub(super) fn title_bar(&self, window: &Window, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let root = self.roots.primary.read(cx).root().map(|r| ui::file_name(r).to_string());
        let label: SharedString = self.command_center_label(cx).into();
        let tip: SharedString = match &root {
            Some(r) => crate::i18n::tf("Search {}", &[r]).into(),
            None => crate::i18n::t("Search files by name").into(),
        };
        let shortcut = Command { label: String::new(), run: Run::Action(Box::new(QuickOpen)) }.shortcut(cx);
        let tip: SharedString = match shortcut {
            Some(k) => format!("{tip} ({k})").into(),
            None => tip,
        };
        let nav = |id: &'static str, glyph: &'static str, enabled: bool, tip: &'static str, cx: &Context<Self>| {
            div()
                .id(id)
                .relative()
                .child(a11y::part_frame(a11y::Part::Control(id), cx))
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::radius::MD))
                .child(icon(glyph, layout::ICON, if enabled { p.text_muted } else { ui::mix(p.surface, p.text_muted, 0.45) }))
                .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(c(p.surface_hover))))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.into())).into())
        };
        let (can_back, can_forward) = (!self.nav.back.is_empty(), !self.nav.forward.is_empty());
        div()
            .id("title-bar")
            .debug_selector(|| "title-bar".into())
            .h(px(layout::TITLEBAR_H))
            .flex_none()
            .flex()
            .items_center()
            .bg(c(p.surface))
            .border_b_1()
            .border_color(c(p.border))
            .on_click(|ev, window, _| {
                if ev.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
            // Room for the traffic lights, mirrored on the right so the navigation group stays in the middle of the window.
            // The system draws them at a fixed size in screen points, so the room does not follow the interface scale.
            .child(div().w(px(traffic_light_room(window.ui_scale()))).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(theme::SPACE[1]))
                    .child(nav("tb-back", "arrow-left", can_back, crate::i18n::t("Back"), cx).when(can_back, |d| {
                        d.on_click(cx.listener(|this, _, w, cx| {
                            cx.stop_propagation();
                            this.go_back(&GoBack, w, cx);
                        }))
                    }))
                    .child(nav("tb-forward", "arrow-right", can_forward, crate::i18n::t("Forward"), cx).when(can_forward, |d| {
                        d.on_click(cx.listener(|this, _, w, cx| {
                            cx.stop_propagation();
                            this.go_forward(&GoForward, w, cx);
                        }))
                    }))
                    .child(
                        div()
                            .id("command-center")
                            .relative()
                            .child(a11y::part_frame(a11y::Part::Control("command-center"), cx))
                            .ml(px(theme::SPACE[2]))
                            // Sits a point below the middle, level with the traffic lights' optical centre.
                            .w(gpui::relative(0.38))
                            .max_w(px(600.))
                            .min_w(px(160.))
                            .h(px(26.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .border_1()
                            // Drawn on the title bar itself: only a faint outline marks the box until it is hovered.
                            .border_color(c(p.border))
                            .bg(c(p.bg))
                            .text_size(px(text::XS.0))
                            .text_color(c(p.text_muted))
                            .cursor_pointer()
                            .hover(|d| d.bg(c(p.surface_hover)).border_color(c(p.border)).text_color(c(p.text)))
                            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
                            .on_click(cx.listener(|this, _, w, cx| {
                                cx.stop_propagation();
                                this.quick_open(&QuickOpen, w, cx);
                            }))
                            .gap(px(theme::SPACE[3]))
                            .child(icon("search", 13., p.text_muted))
                            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(label)),
                    ),
            )
            .child(div().min_w(px(traffic_light_room(window.ui_scale()))).flex_none().flex().justify_end().child(self.layout_switches(p, cx)))
    }

    /// An action row on the welcome screen: icon, name, shortcut (from the keymap).
    pub(super) fn start_row(
        &self,
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        action: impl gpui::Action,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shortcut = Command { label: label.into(), run: Run::Action(action.boxed_clone()) }.shortcut(cx);
        div()
            .id(id)
            .h(px(28.))
            .flex()
            .items_center()
            .gap(px(theme::SPACE[4]))
            .px(px(theme::SPACE[3]))
            .rounded(px(theme::radius::MD))
            .cursor_pointer()
            .hover(|d| d.bg(c(p.surface_hover)))
            .child(icon(glyph, layout::ICON, p.accent))
            .child(div().flex_1().text_color(c(p.text)).child(label))
            .when_some(shortcut, |d, k| d.child(kbd(k, p)))
            .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
    }

    pub(super) fn empty_state(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let has_root = self.roots.primary.read(cx).root().is_some();
        let idle = self.tabs.opening.is_none();
        // Like VS Code: the welcome page greets an empty window; once a folder is open (local or over SSH) the editor area stays quiet.
        if idle && !has_root && cx.global::<Settings>().shows_welcome() {
            return self.welcome_view(p, cx);
        }
        if idle {
            // A quiet grey of the theme's own muted text, so the mark sits behind the window instead of drawing the eye.
            return center(p).child(icon("codeyard-mark", 96., p.text_muted).text_color(ui::ca(p.text_muted, 0.2))).into_any_element();
        }
        if has_root {
            let opening = self.tabs.opening.is_some();
            return center(p)
                .child(div().text_color(c(p.text_muted)).child(if opening {
                    crate::i18n::t("Opening…")
                } else {
                    crate::i18n::t("Pick a file from the tree, or:")
                }))
                .child(
                    div()
                        .w(px(320.))
                        .flex()
                        .flex_col()
                        .gap(px(theme::SPACE[1]))
                        .child(self.start_row("es-file", "search", crate::i18n::t("Go to File"), QuickOpen, p, cx))
                        .child(self.start_row("es-cmd", "terminal", crate::i18n::t("Command Palette"), CommandPalette, p, cx))
                        .child(self.start_row("es-side", "panel-left", crate::i18n::t("Toggle Sidebar"), ToggleSidebar, p, cx))
                        .child(self.start_row("es-theme", "palette", crate::i18n::t("Color Theme"), SelectTheme, p, cx)),
                )
                .into_any_element();
        }

        let recent = self.persist.recent.clone();
        let heading = |t: String| div().text_size(px(text::XXS.0)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(c(p.text_muted)).child(t);
        center(p)
            .child(
                div()
                    .w(px(680.))
                    .flex()
                    .flex_col()
                    .gap(px(theme::SPACE[8]))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(theme::SPACE[2]))
                            .child(div().text_size(px(text::DISPLAY.0)).font_weight(gpui::FontWeight::SEMIBOLD).child("Codeyard")) // i18n-keep: product name
                            .child(div().text_color(c(p.text_muted)).child(crate::i18n::t("Lightweight editing, on this machine or over SSH."))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(theme::SPACE[9]))
                            .child(
                                div()
                                    .w(px(300.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(theme::SPACE[1]))
                                    .child(heading(crate::i18n::heading(crate::i18n::t("Start"))))
                                    .child(self.start_row("st-open", "folder", crate::i18n::t("Open Folder…"), OpenFolder, p, cx))
                                    .child(self.start_row("st-ssh", "server", crate::i18n::t("Connect over SSH"), super::ConnectToSshHost, p, cx))
                                    .child(self.start_row("st-cmd", "search", crate::i18n::t("Command Palette"), CommandPalette, p, cx))
                                    .child(self.start_row("st-theme", "palette", crate::i18n::t("Color Theme"), SelectTheme, p, cx)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(theme::SPACE[1]))
                                    .child(heading(crate::i18n::heading(crate::i18n::t("Recent"))))
                                    .when(recent.is_empty(), |d| {
                                        d.child(div().px(px(theme::SPACE[3])).text_color(c(p.text_muted)).child(crate::i18n::t("Nothing yet.")))
                                    })
                                    .children(recent.into_iter().enumerate().map(|(i, r)| {
                                        let remote = r.host.clone();
                                        let name = ui::file_name(&r.path).to_string();
                                        let detail = match &remote {
                                            Some(h) => format!("ssh://{h}{}", r.path),
                                            None => tilde(&r.path),
                                        };
                                        div()
                                            .id(("recent", i))
                                            .h(px(28.))
                                            .flex()
                                            .items_center()
                                            .gap(px(theme::SPACE[4]))
                                            .px(px(theme::SPACE[3]))
                                            .rounded(px(theme::radius::MD))
                                            .cursor_pointer()
                                            .hover(|d| d.bg(c(p.surface_hover)))
                                            .child(icon(if remote.is_some() { "server" } else { "folder" }, layout::ICON, p.text_muted))
                                            .child(div().flex_none().text_color(c(p.text)).child(name))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_size(px(text::XS.0))
                                                    .text_color(c(p.text_muted))
                                                    .child(detail),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| this.open_recent(r.clone(), window, cx)))
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}
