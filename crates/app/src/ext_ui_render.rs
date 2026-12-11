//! Workbench: drawing extension views (docs/extensions/reference/ui.md). Every element is drawn from the theme on each
//! frame: tones are theme colours and spacing steps are the theme's spacing scale, so a theme change redraws a view
//! without asking its extension. Lists, tables and trees are `uniform_list`s that build only the rows on screen.
//! Everything stays inside the view's frame (no element floats or overlays), and the frame names the publisher.
//! State and events are in `workbench_ext_views.rs`.

use std::cell::Cell;
use std::rc::Rc;

use ext_manifest::ViewLocation;
use ext_ui::{Element, ImageSource, InputState, Key, KeyPath, Kind, Node, PageToken, Selection, Space, Tone};
use gpui::{Bounds, DispatchPhase, ElementId, KeyDownEvent, MouseButton, Pixels, RenderOnce, ScrollHandle, relative, uniform_list};

use super::ext_views_glue::{HostedView, content_hash};
use super::*;

/// A spacing step (0–4) on the theme's spacing scale.
pub(super) fn space(s: Space) -> f32 {
    theme::SPACE[[0, 2, 4, 5, 6][s.0.min(Space::MAX) as usize]]
}

/// The theme colour of a tone.
pub(super) fn tone_color(t: Tone, p: &Palette) -> u32 {
    match t {
        Tone::Neutral => p.text,
        Tone::Accent => p.accent,
        Tone::Success => p.success,
        Tone::Warning => p.warning,
        Tone::Danger => p.danger,
        Tone::Muted => p.text_muted,
    }
}

/// An extension's icon: a product icon by name, or a neutral placeholder for a name this version does not have.
fn ext_icon(name: &str, size: f32, color: u32) -> gpui::Svg {
    icon(if ui::has_icon(name) { name } else { "circle-dashed" }, size, color)
}

/// One row of a tree as drawn: an item (`at`: child indices from the tree) at `depth`, or the "Load more" row of a level
/// (`more`: the item whose level it is, none for the top, and the page token).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TreeRow {
    pub(super) depth: usize,
    pub(super) at: Vec<u32>,
    pub(super) more: Option<(Option<Key>, PageToken)>,
}

/// The rows of a tree on screen: items of expanded levels in order, each loaded level followed by its "Load more" row
/// when it has a `more` token.
pub(super) fn tree_rows(tree: &Node, st: Option<&InputState>) -> Vec<TreeRow> {
    fn walk(node: &Node, at: &mut Vec<u32>, depth: usize, item: Option<&Key>, st: Option<&InputState>, out: &mut Vec<TreeRow>) {
        for (i, c) in node.children.iter().enumerate() {
            at.push(i as u32);
            out.push(TreeRow { depth, at: at.clone(), more: None });
            let open = c.key.as_ref().is_some_and(|k| st.is_some_and(|s| s.expanded.contains(k)));
            if open && !c.children.is_empty() {
                walk(c, at, depth + 1, c.key.as_ref(), st, out);
            }
            at.pop();
        }
        if let Element::Tree { more: Some(page), .. } = &node.element
            && (depth == 0 || !node.children.is_empty())
        {
            out.push(TreeRow { depth, at: at.clone(), more: Some((item.cloned(), page.clone())) });
        }
    }
    let mut out = Vec::new();
    walk(tree, &mut Vec::new(), 0, None, st, &mut out);
    out
}

/// The elements Tab reaches, in order: interactive elements with a key, and lists, tables and trees as one stop each
/// (their rows are reached with the arrow keys).
pub(super) fn focus_order(tree: &Node) -> Vec<KeyPath> {
    let mut out = Vec::new();
    let mut stack: Vec<(&Node, KeyPath)> = vec![(tree, Vec::new())];
    while let Some((n, mut path)) = stack.pop() {
        if let Some(k) = &n.key {
            path.push(k.clone());
            if n.kind().is_interactive() && !disabled(&n.element) {
                out.push(path.clone());
            }
        }
        if !n.kind().has_rows() {
            stack.extend(n.children.iter().rev().map(|c| (c, path.clone())));
        }
    }
    out
}

pub(super) fn disabled(e: &Element) -> bool {
    matches!(
        e,
        Element::Button { disabled: true, .. }
            | Element::TextInput { disabled: true, .. }
            | Element::CodeInput { disabled: true, .. }
            | Element::Checkbox { disabled: true, .. }
            | Element::Select { disabled: true, .. }
    )
}

const TABLE_COLUMN_MIN: f32 = 116.;
const TABLE_COLUMN_GAP: f32 = theme::SPACE[3];
const TABLE_SIDE_PADDING: f32 = theme::SPACE[2];

#[derive(Clone, Copy)]
struct TableColumn {
    basis: f32,
    grow: f32,
}

fn table_columns(labels: &[String], rows: &[Node]) -> Rc<[TableColumn]> {
    fn estimate(text: &str) -> f32 {
        let length = text.chars().take(64).take_while(|&ch| ch != '\n').count();
        TABLE_COLUMN_MIN.max(8. + 7.5 * length as f32)
    }

    let mut widths: Vec<_> = labels.iter().map(|label| estimate(label)).collect();
    let samples = rows.len().min(24);
    for sample in 0..samples {
        let row = &rows[sample * (rows.len() - 1) / samples.saturating_sub(1).max(1)];
        for (width, cell) in widths.iter_mut().zip(&row.children) {
            let text = match &cell.element {
                Element::Text { text, .. } | Element::Heading { text, .. } | Element::Badge { text, .. } => text,
                Element::Button { label, .. } | Element::Link { label, .. } => label,
                Element::Code { source, .. } => source,
                _ => continue,
            };
            *width = width.max(estimate(text));
        }
    }
    let evenly = widths.iter().all(|&width| width == TABLE_COLUMN_MIN);
    widths.into_iter().map(|basis| TableColumn { basis, grow: if evenly { 1. } else { basis - TABLE_COLUMN_MIN } }).collect()
}

fn table_cell(column: TableColumn) -> gpui::Div {
    let mut cell = div().min_w(px(TABLE_COLUMN_MIN)).truncate();
    let style = cell.style();
    style.flex_basis = Some(px(column.basis).into());
    style.flex_grow = Some(column.grow);
    cell
}

#[derive(Default)]
struct TableScroll {
    handle: ScrollHandle,
    grab: Rc<Cell<Option<Pixels>>>,
    overflow: bool,
}

struct HorizontalThumb {
    viewport: Bounds<Pixels>,
    range: Pixels,
    width: Pixels,
    left: Pixels,
}

impl HorizontalThumb {
    fn measure(scroll: &ScrollHandle) -> Option<Self> {
        let range = scroll.max_offset().width;
        let viewport = scroll.bounds();
        let track = viewport.size.width;
        if range <= px(0.) || track <= px(1.) {
            return None;
        }
        let width = (track * (track / (track + range))).max(px(24.).min(track / 2.));
        let left = (track - width) * (-scroll.offset().x / range);
        Some(Self { viewport, range, width, left })
    }

    fn scroll_to(&self, scroll: &ScrollHandle, mouse_x: Pixels, grab: Pixels) {
        let progress = (mouse_x - self.viewport.left() - grab) / (self.viewport.size.width - self.width);
        scroll.set_offset(gpui::point(-self.range * progress.clamp(0., 1.), px(0.)));
    }
}

#[derive(IntoElement)]
struct TableViewport {
    id: String,
    frame: gpui::Stateful<gpui::Div>,
    content: AnyElement,
    palette: Palette,
    focus: Option<FocusHandle>,
}

impl RenderOnce for TableViewport {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(ElementId::Name(self.id.clone().into()), cx, |_, _| TableScroll::default());
        let TableScroll { handle, grab, overflow } = state.read(cx);
        let overflow = *overflow;
        let (scroll, drag_grab) = (handle.clone(), grab.clone());
        let (click_scroll, click_grab) = (handle.clone(), grab.clone());
        let paint_scroll = handle.clone();
        let (keyboard, release_grab) = (handle.clone(), grab.clone());
        let track_id = self.id.clone();
        let thumb_color = self.palette.text_muted;
        let track = div()
            .id(ElementId::Name(self.id.into()))
            .debug_selector(move || track_id)
            .flex_none()
            .h(px(if overflow { 12. } else { 0. }))
            .bg(c(self.palette.surface))
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                if let Some(thumb) = HorizontalThumb::measure(&click_scroll) {
                    let at = event.position.x - thumb.viewport.left() - thumb.left;
                    let grab = if at >= px(0.) && at <= thumb.width {
                        at
                    } else {
                        let middle = thumb.width / 2.;
                        thumb.scroll_to(&click_scroll, event.position.x, middle);
                        middle
                    };
                    click_grab.set(Some(grab));
                    window.refresh();
                    cx.stop_propagation();
                }
            })
            .child(
                gpui::canvas(
                    move |_, _, _| HorizontalThumb::measure(&paint_scroll),
                    move |bounds, thumb, window, cx| {
                        if overflow != thumb.is_some() {
                            let overflow = thumb.is_some();
                            cx.defer(move |cx| {
                                state.update(cx, |state, cx| {
                                    state.overflow = overflow;
                                    cx.notify();
                                })
                            });
                        }
                        let Some(thumb) = thumb.filter(|_| overflow) else { return };
                        let origin = bounds.origin + gpui::point(thumb.left, px(3.));
                        let thumb_bounds = Bounds::new(origin, gpui::size(thumb.width, px(6.)));
                        let mut fill = gpui::fill(thumb_bounds, ui::ca(thumb_color, if drag_grab.get().is_some() { 0.65 } else { 0.48 }));
                        fill.corner_radii = px(3.).into();
                        window.paint_quad(fill);
                        // Keep dragging after the pointer leaves the track.
                        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture
                                && let Some(grab) = drag_grab.get()
                            {
                                if event.dragging() {
                                    thumb.scroll_to(&scroll, event.position.x, grab);
                                    cx.stop_propagation();
                                } else {
                                    drag_grab.set(None);
                                }
                                window.refresh();
                            }
                        });
                        window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, _| {
                            if phase == DispatchPhase::Capture && event.button == MouseButton::Left && release_grab.take().is_some() {
                                window.refresh();
                            }
                        });
                    },
                )
                .size_full(),
            );

        self.frame
            .on_key_down(move |event, window, cx| {
                let key = &event.keystroke;
                if key.modifiers != gpui::Modifiers::none() || !self.focus.as_ref().is_some_and(|focus| focus.is_focused(window)) {
                    return;
                }
                let direction = match key.key.as_str() {
                    "left" => 1.,
                    "right" => -1.,
                    _ => return,
                };
                let range = keyboard.max_offset().width;
                if range > px(0.) {
                    let offset = (keyboard.offset().x + px(TABLE_COLUMN_MIN * direction)).clamp(-range, px(0.));
                    keyboard.set_offset(gpui::point(offset, px(0.)));
                    window.refresh();
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .id("horizontal-viewport")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .track_scroll(handle)
                    .map(|mut d| {
                        d.style().restrict_scroll_to_axis = Some(true);
                        d
                    })
                    .child(self.content),
            )
            .child(track)
    }
}

/// Split panes and virtual row containers fill the available height and manage their own scrolling.
fn fills_height(n: &Node) -> bool {
    let mut stack = vec![n];
    while let Some(n) = stack.pop() {
        if n.kind().has_rows() || n.kind() == Kind::Split {
            return true;
        }
        stack.extend(&n.children);
    }
    false
}

#[derive(IntoElement)]
struct SplitPanes {
    id: String,
    navigator: AnyElement,
    content: AnyElement,
    navigator_fills_height: bool,
    content_fills_height: bool,
    border: u32,
}

impl RenderOnce for SplitPanes {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const STACK_AT: f32 = 600.;
        const NAV_WIDTH: f32 = 220.;
        const NAV_STACK_MAX_HEIGHT: f32 = 208.;
        let mode = window.use_keyed_state(ElementId::Name(self.id.clone().into()), cx, |_, _| false);
        let stacked = *mode.read(cx);
        // The split's own bounds let narrow docks adapt independently.
        let measure = gpui::canvas(
            |bounds, _, _| bounds.size.width < px(STACK_AT),
            move |_, measured, _, cx| {
                if measured != stacked {
                    cx.defer(move |cx| {
                        mode.update(cx, |value, cx| {
                            if *value != measured {
                                *value = measured;
                                cx.notify();
                            }
                        });
                    });
                }
            },
        )
        .absolute()
        .size_full();
        let navigator_id = format!("{}:navigator", self.id);
        let content_id = format!("{}:content", self.id);
        let panel = |id: String| div().id(ElementId::Name(id.clone().into())).debug_selector(move || id.clone()).flex().flex_col().min_w_0().min_h_0();
        let navigator = panel(navigator_id)
            .flex_none()
            .border_color(c(self.border))
            .when(stacked, |d| d.w_full().h(relative(0.42)).max_h(px(NAV_STACK_MAX_HEIGHT)).border_b_1().pb(px(theme::SPACE[4])))
            .when(!stacked, |d| d.w(px(NAV_WIDTH)).h_full().border_r_1().pr(px(theme::SPACE[4])))
            .when(!self.navigator_fills_height, |d| d.overflow_y_scroll())
            .child(self.navigator);
        let content = panel(content_id).flex_1().when(!self.content_fills_height, |d| d.overflow_y_scroll()).child(self.content);
        div()
            .relative()
            .w_full()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .gap(px(theme::SPACE[4]))
            .when(stacked, |d| d.flex_col())
            .child(measure)
            .child(navigator)
            .child(content)
    }
}

/// What every element of one view is drawn with.
struct Draw<'a> {
    id: &'a str,
    /// Prefix of element ids: the view's index, so two views never share an id.
    tag: usize,
    h: &'a HostedView,
    p: Palette,
}

impl Draw<'_> {
    fn eid(&self, slot: &str) -> ElementId {
        ElementId::Name(format!("xv{}:{slot}", self.tag).into())
    }
}

pub(super) const FOCUS_RING_WIDTH: f32 = 2.;
/// Badge text: never below the 11 px floor.
pub(super) const BADGE_TEXT: (f32, f32, u16) = text::XXS;

/// A focus ring, drawn inside the control's own bounds so no clipping container can cut it. Without `outer` it is the
/// control's 2 px border in `inner`. With `outer` it is doubled: the 2 px border in `outer`, then a 2 px band in
/// `inner` (the control's own fill, showing in its `FOCUS_RING_WIDTH` padding around a content child that carries the
/// visible fill).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ring {
    pub(super) inner: u32,
    pub(super) outer: Option<u32>,
}

impl Ring {
    pub(super) fn plain(p: &Palette) -> Self {
        Ring { inner: p.focus_ring, outer: None }
    }
}

/// How a button is drawn: fill, label, hover fill and focus ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ButtonLook {
    pub(super) bg: u32,
    pub(super) fg: u32,
    pub(super) hover: u32,
    pub(super) ring: Ring,
}

/// The accent pressed (selected or hovered): moved away from `on_accent`, so the label only gains contrast.
fn pressed_accent(p: &Palette) -> u32 {
    let light_label = theme::themes::contrast(p.on_accent, 0x000000) >= theme::themes::contrast(p.on_accent, 0xffffff);
    ui::mix(p.accent, if light_label { 0x000000 } else { 0xffffff }, 0.25)
}

/// A button's look from its tone and `selected`. On an accent fill the theme's ring is often the accent itself, so the
/// ring is doubled: `on_accent` inside (4.5:1 or more against the accent in every theme, `guard_contrast`) and
/// `focus_ring` outside, against the page.
pub(super) fn button_look(tone: Tone, selected: bool, p: &Palette) -> ButtonLook {
    if tone == Tone::Accent {
        let pressed = pressed_accent(p);
        return ButtonLook {
            bg: if selected { pressed } else { p.accent },
            fg: p.on_accent,
            hover: pressed,
            ring: Ring { inner: p.on_accent, outer: Some(p.focus_ring) },
        };
    }
    let fg = if tone == Tone::Neutral { p.text } else { tone_color(tone, p) };
    ButtonLook { bg: if selected { p.surface_active } else { p.surface_hover }, fg, hover: p.surface_active, ring: Ring::plain(p) }
}

/// A focus ring that shows only while the element has the keyboard (see `Ring`).
fn focus_ring<E: Styled + InteractiveElement>(e: E, ring: Ring) -> E {
    let Ring { inner, outer } = ring;
    let edge = outer.unwrap_or(inner);
    let mut e = e.border_color(ui::ca(edge, 0.)).focus(move |s| {
        let s = s.border_color(c(edge));
        if outer.is_some() { s.bg(c(inner)) } else { s }
    });
    e.style().border_widths = gpui::EdgesRefinement {
        top: Some(px(FOCUS_RING_WIDTH).into()),
        right: Some(px(FOCUS_RING_WIDTH).into()),
        bottom: Some(px(FOCUS_RING_WIDTH).into()),
        left: Some(px(FOCUS_RING_WIDTH).into()),
    };
    e
}

/// A control's hint, shown on hover whether or not the control is enabled.
fn with_hint(e: gpui::Stateful<gpui::Div>, hint: &Option<String>) -> gpui::Stateful<gpui::Div> {
    match hint.clone() {
        Some(tip) => e.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone().into())).into()),
        None => e,
    }
}

/// A disabled control: dimmed, and a click on it neither acts nor moves the keyboard to it (gpui focuses a tracked
/// handle on mouse down unless the default is prevented).
fn inert(e: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    e.opacity(0.5).on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// The debug selector of an interactive element: `ext-view-<tag>:<kind>:<key path>`.
fn control_selector(tag: usize, kind: &str, path: &KeyPath) -> String {
    format!("ext-view-{tag}:{kind}:{}", path.iter().map(ext_ui::Key::as_str).collect::<Vec<_>>().join("/"))
}

impl Workbench {
    /// The sidebar's or the bottom panel's extension view.
    pub(super) fn ext_view_in(&self, location: ViewLocation, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id = match location {
            ViewLocation::Sidebar => self.cfg.exts.views.sidebar.clone(),
            ViewLocation::Bottom => self.cfg.exts.views.bottom.clone(),
            ViewLocation::Editor => None,
        };
        match id {
            Some(id) => self.ext_view_frame(&id, p, cx),
            None => div().into_any_element(),
        }
    }

    /// A view with its header (title and publisher) and its body, clipped to its place.
    pub(super) fn ext_view_frame(&self, id: &str, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some((tag, h)) = self.cfg.exts.views.hosted.iter().enumerate().find(|(_, h)| h.decl.id == id) else {
            return div().p(px(theme::SPACE[6])).text_color(c(p.text_muted)).child(crate::i18n::t("This view is not available.")).into_any_element();
        };
        let d = &h.decl;
        let sidebar = d.location == ViewLocation::Sidebar;
        let show_identity = d.shows_identity_header();
        let title_menu = self.ext_view_title_menu(id, p, cx);
        let header =
            (show_identity || title_menu.is_some()).then(|| {
                div()
                    .h(px(layout::VIEW_HEADER_H))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[2]))
                    .px(px(theme::SPACE[6]))
                    .text_size(px(text::XXS.0))
                    .text_color(c(p.text_muted))
                    .children(show_identity.then(|| {
                        div().min_w_0().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(if sidebar {
                            crate::i18n::heading(&d.title)
                        } else {
                            d.title.clone()
                        })
                    }))
                    .children(show_identity.then(|| {
                        div().flex_none().debug_selector(move || format!("ext-view-publisher-{tag}")).child(crate::i18n::tf("by {}", &[&d.publisher()]))
                    }))
                    .children(title_menu)
            });
        let draw = Draw { id, tag, h, p: *p };
        let body: AnyElement = match (&h.error, &h.tree) {
            (Some(e), _) => {
                let view = id.to_string();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(theme::SPACE[2]))
                    .p(px(theme::SPACE[4]))
                    .child(banner(crate::i18n::tf("{0} could not draw this view: {1}", &[&d.extension, e]), Tone::Danger, p))
                    .child(
                        super::ext_view_glue::action_button("ext-view-retry", crate::i18n::t("Try Again"), p)
                            .on_click(cx.listener(move |this, _, w, cx| this.request_ext_view_render(&view, w, cx))),
                    )
                    .into_any_element()
            }
            (None, None) => div()
                .flex()
                .items_center()
                .gap(px(theme::SPACE[2]))
                .p(px(theme::SPACE[4]))
                .text_color(c(p.text_muted))
                .child(ui::spinner("ext-view-loading", 14., p.text_muted))
                .child(crate::i18n::t("Loading…"))
                .into_any_element(),
            (None, Some(tree)) => {
                let root = self.ext_node(&draw, tree, &Vec::new(), "r", &mut Vec::new(), cx);
                let grow = fills_height(tree);
                div()
                    .id(draw.eid("body"))
                    .debug_selector(move || format!("ext-view-{tag}:body"))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px(px(theme::SPACE[4]))
                    .pb(px(theme::SPACE[4]))
                    .when(!grow, |d| d.overflow_y_scroll())
                    .child(root)
                    .into_any_element()
            }
        };
        #[cfg(test)]
        self.cfg.exts.views.drawn_with.set(p.bg);
        div()
            .id(draw.eid("frame"))
            .debug_selector(move || format!("ext-view-{tag}"))
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_size(px(text::SM.0))
            .text_color(c(p.text))
            .tab_group()
            // `views.keystroke_frame_ms` (CODEYARD_PERF): a key that reaches the view, to the frame that shows its effect.
            .capture_key_down(|_, window, _| crate::perf::view_key(window))
            .on_key_down(|event: &KeyDownEvent, window, cx| {
                let m = event.keystroke.modifiers;
                if event.keystroke.key == "tab" && !m.control && !m.alt && !m.platform && !m.function {
                    if m.shift {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }
            })
            .children(header)
            .child(body)
            .into_any_element()
    }

    /// One element and its children. `path`: the keys above it; `slot`: its place by index, for element ids.
    fn ext_node(&self, draw: &Draw, node: &Node, path: &KeyPath, slot: &str, ancestors: &mut Vec<Kind>, cx: &mut Context<Self>) -> AnyElement {
        let mut path = path.clone();
        if let Some(k) = &node.key {
            path.push(k.clone());
        }
        let p = &draw.p;
        let view = draw.id.to_string();
        let focus = draw.h.focus.get(&path).cloned();
        let children = |this: &Self, ancestors: &mut Vec<Kind>, cx: &mut Context<Self>| -> Vec<AnyElement> {
            ancestors.push(node.kind());
            let out = node.children.iter().enumerate().map(|(i, c)| this.ext_node(draw, c, &path, &format!("{slot}.{i}"), ancestors, cx)).collect();
            ancestors.pop();
            out
        };
        match &node.element {
            Element::Column { gap, pad } => div()
                .flex()
                .flex_col()
                .gap(px(space(*gap)))
                .p(px(space(*pad)))
                .when(fills_height(node), |d| d.flex_1().min_h_0())
                .children(children(self, ancestors, cx))
                .into_any_element(),
            Element::Row { gap, pad } => div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(space(*gap)))
                .p(px(space(*pad)))
                .when(fills_height(node), |d| d.flex_1().min_h_0())
                .children(children(self, ancestors, cx))
                .into_any_element(),
            Element::Split {} => {
                let [navigator_node, content_node] = node.children.as_slice() else {
                    return div().into_any_element();
                };
                ancestors.push(Kind::Split);
                let navigator = self.ext_node(draw, navigator_node, &path, &format!("{slot}.0"), ancestors, cx);
                let content = self.ext_node(draw, content_node, &path, &format!("{slot}.1"), ancestors, cx);
                ancestors.pop();
                SplitPanes {
                    id: format!("ext-view-{}:{slot}:split", draw.tag),
                    navigator,
                    content,
                    navigator_fills_height: fills_height(navigator_node),
                    content_fills_height: fills_height(content_node),
                    border: p.border,
                }
                .into_any_element()
            }
            Element::Text { text, tone } => div().min_w_0().text_color(c(tone_color(*tone, p))).child(text.clone()).into_any_element(),
            Element::Heading { text: t, level } => {
                let size = match level {
                    1 => text::XL,
                    2 => text::LG,
                    _ => text::BASE,
                };
                div()
                    .pt(px(theme::SPACE[2]))
                    .text_size(px(size.0))
                    .line_height(px(size.1))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(t.clone())
                    .into_any_element()
            }
            Element::Icon { icon: name, tone, .. } => ext_icon(&name.0, layout::ICON, tone_color(*tone, p)).into_any_element(),
            Element::Image { source, alt } => {
                let image = match source {
                    ImageSource::Bytes(b) => draw.h.images.get(&content_hash(b)).cloned().flatten(),
                    ImageSource::Url(u) => draw.h.remote.image(u.as_str()),
                };
                match image {
                    Some(img) => gpui::img(gpui::ImageSource::Image(img)).max_w_full().max_h(px(320.)).object_fit(gpui::ObjectFit::Contain).into_any_element(),
                    None => div()
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE[2]))
                        .text_color(c(p.text_muted))
                        .child(icon("file-image", layout::ICON, p.text_muted))
                        .child(alt.clone())
                        .into_any_element(),
                }
            }
            Element::Button { label, icon: glyph, tone, disabled, hint, selected } => {
                let look = button_look(*tone, *selected, p);
                #[cfg(test)]
                self.cfg.exts.views.drawn_buttons.borrow_mut().insert(path.iter().map(ext_ui::Key::as_str).collect::<Vec<_>>().join("/"), look);
                let ButtonLook { bg, fg, hover, ring } = look;
                let group: SharedString = format!("xv{}:{slot}:button", draw.tag).into();
                let parts = || {
                    let glyph = glyph.as_ref().map(|g| ext_icon(&g.0, 14., fg).into_any_element());
                    glyph.into_iter().chain([div().min_w_0().truncate().child(label.clone()).into_any_element()]).collect::<Vec<_>>()
                };
                let b = div()
                    .id(draw.eid(slot))
                    .debug_selector(|| control_selector(draw.tag, "button", &path))
                    .flex_none()
                    .min_w_0()
                    .max_w_full()
                    .min_h(px(26.))
                    .flex()
                    .rounded(px(theme::radius::SM))
                    .bg(c(bg))
                    .text_color(c(fg));
                // A doubled ring needs the fill on a child inset by the ring, so the band between them can turn `inner`.
                let b = if ring.outer.is_some() {
                    let fill = div()
                        .debug_selector(|| control_selector(draw.tag, "button-fill", &path))
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE[2]))
                        .children(parts())
                        .flex_1()
                        .min_w_0()
                        .px(px(theme::SPACE[4] - 2. * FOCUS_RING_WIDTH))
                        .line_height(px(26. - 4. * FOCUS_RING_WIDTH))
                        .rounded(px(theme::radius::SM - FOCUS_RING_WIDTH))
                        .bg(c(bg))
                        .when(!*disabled, |d| d.group_hover(group.clone(), move |s| s.bg(c(hover))));
                    b.group(group).p(px(FOCUS_RING_WIDTH)).child(fill)
                } else {
                    b.px(px(theme::SPACE[4])).items_center().gap(px(theme::SPACE[2])).children(parts())
                };
                let b = focus_ring(b, ring);
                // A disabled control keeps its focus handle, so it keeps the keyboard when it goes disabled; it takes
                // no click and shows no hover. Its handle is not a tab stop (`prepare_ext_view`).
                let b = with_hint(b, hint).when_some(focus, |b, f| b.track_focus(&f));
                if *disabled {
                    return inert(b).into_any_element();
                }
                b.cursor_pointer()
                    .hover(move |s| s.bg(c(hover)))
                    .on_click(cx.listener(move |this, _, w, cx| this.ext_view_click(&view, path.clone(), w, cx)))
                    .into_any_element()
            }
            Element::TextInput { label, disabled, .. } | Element::CodeInput { label, disabled, .. } => {
                let code = node.kind() == Kind::CodeInput;
                let multiline = matches!(node.element, Element::TextInput { multiline: true, .. });
                let hint = match &node.element {
                    Element::TextInput { hint, .. } => hint,
                    _ => &None,
                };
                let field = draw.h.fields.get(&path).map(|(f, _)| f.clone());
                let input = match field {
                    // Disabled, it is the same field made read-only: caret, selection, scroll and focus stay.
                    Some(f) => {
                        // `focused: true` is the box without a hover; disabled, it keeps the plain border.
                        let b = ui::input_box(draw.eid(slot), p, if *disabled { p.surface } else { p.bg }, *disabled)
                            .debug_selector(|| control_selector(draw.tag, "text-input", &path))
                            .when(multiline, |d| d.h_auto().min_h(px(56.)).py(px(theme::SPACE[2])))
                            .when(code, |d| d.h_auto().px_0())
                            .when(*disabled, |d| d.opacity(0.6).border_color(c(ui::input_border(p))))
                            .child(f);
                        with_hint(b, hint).into_any_element()
                    }
                    None => ui::input_box(draw.eid(slot), p, p.surface, false)
                        .opacity(0.6)
                        .when(code, |d| {
                            d.h(px(crate::input::CODE_VIEW_HEIGHT + 2.)).items_start().py(px(theme::SPACE[2])).overflow_hidden().font_family(ui::MONO_FONT)
                        })
                        .child(draw.h.state.get(&path).map(|s| s.text.clone()).unwrap_or_default())
                        .into_any_element(),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(theme::SPACE[1]))
                    .child(div().text_size(px(text::XS.0)).text_color(c(p.text_muted)).child(label.clone()))
                    .child(input)
                    .into_any_element()
            }
            Element::CodeSuggestions { .. } => div().into_any_element(),
            Element::Checkbox { label, disabled, hint, .. } => {
                let checked = draw.h.state.get(&path).is_some_and(|s| s.checked);
                let b = focus_ring(
                    div()
                        .id(draw.eid(slot))
                        .debug_selector(|| control_selector(draw.tag, "checkbox", &path))
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE[2]))
                        .px(px(theme::SPACE[1]))
                        .rounded(px(theme::radius::SM))
                        .child(
                            div()
                                .size(px(14.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(theme::radius::SM))
                                .border_1()
                                .border_color(c(if checked { p.accent } else { ui::input_border(p) }))
                                .when(checked, |d| d.bg(c(p.accent)).child(icon("check", 12., p.on_accent))),
                        )
                        .child(label.clone()),
                    Ring::plain(p),
                );
                let b = with_hint(b, hint).when_some(focus, |b, f| b.track_focus(&f));
                if *disabled {
                    return inert(b).into_any_element();
                }
                b.cursor_pointer().on_click(cx.listener(move |this, _, w, cx| this.ext_view_toggle(&view, path.clone(), w, cx))).into_any_element()
            }
            Element::Select { label, options, disabled, hint, .. } => {
                let chosen = draw.h.state.get(&path).and_then(|s| s.choice.clone());
                let shown = chosen.and_then(|k| options.iter().find(|o| o.key == k)).map_or_else(|| crate::i18n::t("Choose…").to_string(), |o| o.label.clone());
                let b = focus_ring(
                    div()
                        .id(draw.eid(slot))
                        .debug_selector(|| control_selector(draw.tag, "select", &path))
                        .h(px(28.))
                        .px(px(theme::SPACE[3]))
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE[2]))
                        .rounded(px(theme::radius::MD))
                        .bg(c(p.bg))
                        .child(div().flex_1().min_w_0().truncate().child(shown))
                        .child(icon("chevron-down", 14., p.text_muted)),
                    Ring::plain(p),
                );
                let b = with_hint(b, hint).when_some(focus, |b, f| b.track_focus(&f));
                let b = if *disabled {
                    inert(b)
                } else {
                    let (v1, v2, p1, p2) = (view.clone(), view, path.clone(), path);
                    b.cursor_pointer()
                        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, w, cx| {
                            let at = ev.position();
                            this.ext_view_open_select(&v1, p1.clone(), gpui::point(at.x, at.y + px(12.)), w, cx)
                        }))
                        .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, w, cx| {
                            let step = match ev.keystroke.key.as_str() {
                                "up" => -1,
                                "down" => 1,
                                _ => return,
                            };
                            this.ext_view_step_choice(&v2, p2.clone(), step, w, cx);
                            cx.stop_propagation();
                        }))
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(theme::SPACE[1]))
                    .child(div().text_size(px(text::XS.0)).text_color(c(p.text_muted)).child(label.clone()))
                    .child(b)
                    .into_any_element()
            }
            Element::List { .. } | Element::Table { .. } | Element::Tree { .. } => self.ext_rows(draw, node, path, slot, ancestors, focus, cx),
            Element::Badge { text: t, tone } => {
                let color = tone_color(*tone, p);
                div()
                    .flex_none()
                    .px(px(theme::SPACE[2]))
                    .rounded(px(theme::radius::LG))
                    .bg(c(ui::tinted_bg(p.surface, color, 0.18, p.text)))
                    .text_color(c(if *tone == Tone::Neutral { p.text } else { color }))
                    .text_size(px(BADGE_TEXT.0))
                    .line_height(px(BADGE_TEXT.1))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(t.clone())
                    .into_any_element()
            }
            Element::Progress { label, percent } => {
                let bar = match percent {
                    Some(pc) => div()
                        .h(px(4.))
                        .w_full()
                        .rounded(px(2.))
                        .bg(c(p.surface_active))
                        .child(div().h_full().rounded(px(2.)).bg(c(p.accent)).w(gpui::relative(f32::from(*pc) / 100.)))
                        .into_any_element(),
                    None => ui::activity_bars(draw.eid(slot), 14., p.accent),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(theme::SPACE[1]))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_size(px(text::XS.0))
                            .child(label.clone())
                            .children(percent.map(|pc| div().text_color(c(p.text_muted)).child(format!("{pc}%")))),
                    )
                    .child(bar)
                    .into_any_element()
            }
            Element::Markdown { source } => {
                let blocks = draw.h.markdown.get(&content_hash(source)).cloned().unwrap_or_default();
                let link = cx.entity().downgrade();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(theme::SPACE[2]))
                    .children(crate::markdown::untrusted_document_view(&blocks, &format!("xv{}:{slot}:md", draw.tag), p, move |url, window, cx| {
                        link.update(cx, |this, cx| this.confirm_open_link(url.to_string(), window, cx)).ok();
                    }))
                    .into_any_element()
            }
            Element::Code { source, .. } => div()
                .id(draw.eid(slot))
                .overflow_x_scroll()
                .p(px(theme::SPACE[3]))
                .rounded(px(theme::radius::SM))
                .bg(c(p.surface))
                .font_family(ui::MONO_FONT)
                .text_size(px(text::CODE.0))
                .line_height(px(text::CODE.1))
                .children(source.lines().map(|l| div().whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l.to_string() })))
                .into_any_element(),
            Element::KeyValue { pairs } => div()
                .flex()
                .flex_col()
                .gap(px(theme::SPACE[1]))
                .children(pairs.iter().map(|pair| {
                    div()
                        .flex()
                        .gap(px(theme::SPACE[3]))
                        .child(div().w(px(120.)).flex_none().truncate().text_color(c(p.text_muted)).child(pair.name.clone()))
                        .child(div().flex_1().min_w_0().child(pair.value.clone()))
                }))
                .into_any_element(),
            Element::Banner { text: t, tone } => banner(t.clone(), *tone, p).into_any_element(),
            Element::Link { label, url } => {
                let tip = url.as_ref().map(|u| u.as_str().to_string());
                focus_ring(div().id(draw.eid(slot)).rounded(px(theme::radius::SM)), Ring::plain(p))
                    .flex_none()
                    .cursor_pointer()
                    .text_color(c(p.accent))
                    .hover(|s| s.underline())
                    .child(label.clone())
                    .when_some(focus, |b, f| b.track_focus(&f))
                    .when_some(tip, |b, tip| b.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone().into())).into()))
                    .on_click(cx.listener(move |this, _, w, cx| this.ext_view_link(&view, path.clone(), w, cx)))
                    .into_any_element()
            }
            Element::Divider => div().h(px(1.)).w_full().flex_none().bg(c(p.border)).into_any_element(),
            Element::EmptyState { title, text: t, icon: glyph } => div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(theme::SPACE[3]))
                .py(px(theme::SPACE[7]))
                .px(px(theme::SPACE[4]))
                .text_center()
                .children(glyph.as_ref().map(|g| ext_icon(&g.0, 32., p.text_muted)))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title.clone()))
                .when(!t.is_empty(), |d| d.child(div().text_color(c(p.text_muted)).child(t.clone())))
                .child(div().flex().flex_wrap().justify_center().gap(px(theme::SPACE[2])).children(children(self, ancestors, cx)))
                .into_any_element(),
        }
    }

    /// A list, table or tree: a header for a table, then only the rows on screen. The container takes the keyboard:
    /// arrows move between rows, Space and Enter select, Right and Left expand and collapse tree items.
    #[allow(clippy::too_many_arguments)]
    fn ext_rows(
        &self,
        draw: &Draw,
        node: &Node,
        path: KeyPath,
        slot: &str,
        ancestors: &[Kind],
        focus: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &draw.p;
        let kind = node.kind();
        let st = draw.h.state.get(&path);
        let count = match kind {
            Kind::Tree => tree_rows(node, st).len(),
            _ => node.children.len(),
        };
        let (view, rows_path) = (draw.id.to_string(), path.clone());
        let mut ancestors = ancestors.to_vec();
        ancestors.push(kind);
        let tag = draw.tag;
        let list_slot = slot.to_string();
        let tracks = match &node.element {
            Element::Table { columns, .. } => Some(table_columns(columns, &node.children)),
            _ => None,
        };
        let row_tracks = tracks.clone();
        let list = uniform_list(
            draw.eid(&format!("{slot}:rows")),
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
                let n = range.len();
                let rows = this.ext_row_range(&view, tag, &rows_path, &list_slot, &ancestors, row_tracks.as_deref(), range, window, cx);
                this.cfg.exts.views.built_rows.insert(rows_path.clone(), n);
                rows
            }),
        )
        .when_some(draw.h.scroll.get(&path), |l, s| l.track_scroll(s.clone()))
        .flex_1()
        .min_h(px(layout::ROW_H * (count.clamp(1, 3) as f32)));
        let (v1, p1) = (draw.id.to_string(), path);
        let frame = focus_ring(div().id(draw.eid(&format!("{slot}:box"))), Ring::plain(p))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(theme::radius::SM))
            .when_some(focus.clone(), |d, f| d.track_focus(&f))
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, w, cx| {
                if this.ext_rows_key(&v1, &p1, &ev.keystroke, w, cx) {
                    cx.stop_propagation();
                }
            }));
        let (Element::Table { columns, .. }, Some(tracks)) = (&node.element, tracks) else {
            return frame.child(list).into_any_element();
        };

        let width = px(columns.len() as f32 * TABLE_COLUMN_MIN + columns.len().saturating_sub(1) as f32 * TABLE_COLUMN_GAP + 2. * (TABLE_SIDE_PADDING + 1.));
        let tag = draw.tag;
        let header = div()
            .flex()
            .flex_none()
            .h(px(layout::ROW_H))
            .items_center()
            .gap(px(TABLE_COLUMN_GAP))
            .px(px(TABLE_SIDE_PADDING + 1.))
            .border_b_1()
            .border_color(c(p.border))
            .bg(c(p.surface))
            .text_size(px(text::XS.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(c(p.text_muted))
            .children(
                columns
                    .iter()
                    .zip(tracks.iter())
                    .enumerate()
                    .map(|(i, (label, track))| table_cell(*track).debug_selector(|| format!("ext-view-{tag}:{slot}:header:{i}")).child(label.clone())),
            );
        // One horizontal viewport keeps the stationary header and the virtual rows on the same column tracks.
        // The list handles vertical scrolling within it.
        TableViewport {
            id: format!("ext-view-{tag}:{slot}:table-scrollbar"),
            frame: frame.min_w_0(),
            content: div()
                .w_full()
                .min_w(width)
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(header)
                .child(list.map(|mut l| {
                    l.style().restrict_scroll_to_axis = Some(true);
                    l
                }))
                .into_any_element(),
            palette: *p,
            focus,
        }
        .into_any_element()
    }

    /// Rows `range` of the list, table or tree at `path`.
    #[allow(clippy::too_many_arguments)]
    fn ext_row_range(
        &self,
        id: &str,
        tag: usize,
        path: &KeyPath,
        slot: &str,
        ancestors: &[Kind],
        table_tracks: Option<&[TableColumn]>,
        range: std::ops::Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(h) = self.ext_view(id) else { return Vec::new() };
        let Some(node) = h.find(path) else { return Vec::new() };
        let draw = Draw { id, tag, h, p: *palette(cx) };
        let p = draw.p;
        let st = h.state.get(path);
        let focused = h.focus.get(path).is_some_and(|f| f.is_focused(window));
        let cursor = h.cursor.get(path).copied().unwrap_or(0);
        let selectable = !matches!(
            node.element,
            Element::List { selection: Selection::None, .. }
                | Element::Table { selection: Selection::None, .. }
                | Element::Tree { selection: Selection::None, .. }
        );
        let kind = node.kind();
        let tree = (kind == Kind::Tree).then(|| tree_rows(node, st));
        let mut out = Vec::with_capacity(range.len());
        for ix in range {
            let row_base = |selected: bool| {
                div()
                    .id(ElementId::Name(format!("xv{tag}:{slot}:row{ix}").into()))
                    .debug_selector(|| format!("ext-view-{tag}:{slot}:row{ix}"))
                    .h(px(layout::ROW_H))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[2]))
                    .px(px(theme::SPACE[2]))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(c(if focused { ui::focused_selection(&p) } else { p.surface_active })))
                    .when(!selected, |d| d.hover(|d| d.bg(c(p.surface_hover))))
                    .when(kind == Kind::Table || (focused && ix == cursor), |d| {
                        d.border_1().border_color(ui::ca(p.focus_ring, if focused && ix == cursor { 1. } else { 0. }))
                    })
            };
            let mut anc = ancestors.to_vec();
            let el = match &tree {
                None => {
                    let Some(row) = node.children.get(ix) else { continue };
                    let key = row.key.clone().unwrap_or_else(|| Key::new(""));
                    let selected = st.is_some_and(|s| s.selected.contains(&key));
                    let cells: Vec<AnyElement> = if let Some(tracks) = table_tracks {
                        anc.push(Kind::Row);
                        let mut rp = path.clone();
                        rp.push(key.clone());
                        row.children
                            .iter()
                            .zip(tracks)
                            .enumerate()
                            .map(|(i, (cell, track))| {
                                table_cell(*track)
                                    .debug_selector(|| format!("ext-view-{tag}:{slot}:cell:{ix}:{i}"))
                                    .child(self.ext_node(&draw, cell, &rp, &format!("{slot}:{ix}.{i}"), &mut anc, cx))
                                    .into_any_element()
                            })
                            .collect()
                    } else {
                        vec![self.ext_node(&draw, row, path, &format!("{slot}:{ix}"), &mut anc, cx)]
                    };
                    let (view, lp) = (id.to_string(), path.clone());
                    row_base(selected)
                        .gap(px(TABLE_COLUMN_GAP))
                        .children(cells)
                        .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, w, cx| {
                            this.ext_view_move_cursor(&view, &lp, ix, cx);
                            if let Some(f) = this.ext_view(&view).and_then(|h| h.focus.get(&lp)).cloned() {
                                w.focus(&f);
                            }
                            if selectable {
                                let m = ev.modifiers();
                                this.ext_view_select_row(&view, lp.clone(), key.clone(), m.platform || m.control, w, cx);
                            }
                        }))
                        .into_any_element()
                }
                Some(rows) => {
                    let Some(r) = rows.get(ix) else { continue };
                    let indent = px(theme::SPACE[2] + layout::TREE_INDENT * r.depth as f32);
                    let (view, tp) = (id.to_string(), path.clone());
                    match &r.more {
                        Some((item, page)) => {
                            let (item, page) = (item.clone(), page.clone());
                            row_base(false)
                                .pl(indent + px(layout::TREE_INDENT))
                                .text_color(c(p.accent))
                                .child(crate::i18n::t("Load more"))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.ext_view_move_cursor(&view, &tp, ix, cx);
                                    this.ext_view_load_more(&view, tp.clone(), item.clone(), page.clone(), w, cx)
                                }))
                                .into_any_element()
                        }
                        None => {
                            let Some(item) = node.get(&r.at) else { continue };
                            let Element::Tree { label, description, icon: glyph, more, .. } = &item.element else { continue };
                            let key = item.key.clone().unwrap_or_else(|| Key::new(""));
                            let expandable = !item.children.is_empty() || more.is_some();
                            let open = st.is_some_and(|s| s.expanded.contains(&key));
                            let selected = st.is_some_and(|s| s.selected.contains(&key));
                            let (v2, tp2, k2) = (view.clone(), tp.clone(), key.clone());
                            row_base(selected)
                                .pl(indent)
                                .child(div().id(ElementId::Name(format!("xv{tag}:{slot}:tw{ix}").into())).size(px(layout::ICON)).flex_none().when(
                                    expandable,
                                    |d| {
                                        d.child(icon(if open { "chevron-down" } else { "chevron-right" }, 14., p.text_muted)).on_click(cx.listener(
                                            move |this, _, w, cx| {
                                                cx.stop_propagation();
                                                this.ext_view_expand(&v2, tp2.clone(), k2.clone(), !open, w, cx)
                                            },
                                        ))
                                    },
                                ))
                                .children(glyph.as_ref().map(|g| ext_icon(&g.0, layout::ICON, p.text_muted)))
                                .child(div().min_w_0().truncate().child(label.clone()))
                                .children(
                                    description.clone().map(|d| div().min_w_0().truncate().text_size(px(text::XS.0)).text_color(c(p.text_muted)).child(d)),
                                )
                                .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, w, cx| {
                                    this.ext_view_move_cursor(&view, &tp, ix, cx);
                                    if let Some(f) = this.ext_view(&view).and_then(|h| h.focus.get(&tp)).cloned() {
                                        w.focus(&f);
                                    }
                                    if selectable {
                                        let m = ev.modifiers();
                                        this.ext_view_select_row(&view, tp.clone(), key.clone(), m.platform || m.control, w, cx);
                                    } else if expandable {
                                        this.ext_view_expand(&view, tp.clone(), key.clone(), !open, w, cx);
                                    }
                                }))
                                .into_any_element()
                        }
                    }
                }
            };
            out.push(el);
        }
        out
    }

    /// A key on a focused list, table or tree. True when it was used.
    fn ext_rows_key(&mut self, id: &str, path: &KeyPath, key: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(h) = self.ext_view(id) else { return false };
        let Some(node) = h.find(path) else { return false };
        let st = h.state.get(path);
        let tree = (node.kind() == Kind::Tree).then(|| tree_rows(node, st));
        let count = tree.as_ref().map_or(node.children.len(), Vec::len);
        if count == 0 {
            return false;
        }
        let cursor = h.cursor.get(path).copied().unwrap_or(0).min(count - 1);
        let page = 10;
        let to = match key.key.as_str() {
            "up" => Some(cursor.saturating_sub(1)),
            "down" => Some((cursor + 1).min(count - 1)),
            "home" => Some(0),
            "end" => Some(count - 1),
            "pageup" => Some(cursor.saturating_sub(page)),
            "pagedown" => Some((cursor + page).min(count - 1)),
            _ => None,
        };
        if let Some(to) = to {
            self.ext_view_move_cursor(id, path, to, cx);
            return true;
        }
        let toggle = key.modifiers.platform || key.modifiers.control;
        match (key.key.as_str(), &tree) {
            ("space" | "enter", None) => {
                let Some(k) = node.children.get(cursor).and_then(|r| r.key.clone()) else { return false };
                self.ext_view_select_row(id, path.clone(), k, toggle || key.key == "space", window, cx);
                true
            }
            (k, Some(rows)) => {
                let Some(r) = rows.get(cursor) else { return false };
                if let Some((item, page)) = &r.more {
                    if k == "enter" || k == "space" {
                        self.ext_view_load_more(id, path.clone(), item.clone(), page.clone(), window, cx);
                        return true;
                    }
                    return false;
                }
                let Some(item) = node.get(&r.at) else { return false };
                let Some(ik) = item.key.clone() else { return false };
                let open = st.is_some_and(|s| s.expanded.contains(&ik));
                match k {
                    "right" if !open => self.ext_view_expand(id, path.clone(), ik, true, window, cx),
                    "right" => self.ext_view_move_cursor(id, path, (cursor + 1).min(count - 1), cx),
                    "left" if open => self.ext_view_expand(id, path.clone(), ik, false, window, cx),
                    "left" => {
                        // To the parent item: the nearest row above with a smaller depth.
                        if let Some(up) = rows[..cursor].iter().rposition(|x| x.more.is_none() && x.depth < r.depth) {
                            self.ext_view_move_cursor(id, path, up, cx);
                        }
                    }
                    "space" | "enter" => self.ext_view_select_row(id, path.clone(), ik, toggle || k == "space", window, cx),
                    _ => return false,
                }
                true
            }
            _ => false,
        }
    }
}

/// A line of text on a tinted background with the tone's icon.
fn banner(t: String, tone: Tone, p: &Palette) -> gpui::Div {
    let color = tone_color(tone, p);
    let glyph = match tone {
        Tone::Danger => "circle-x",
        Tone::Warning => "alert",
        Tone::Success => "circle-check",
        _ => "info",
    };
    div()
        .flex()
        .items_start()
        .gap(px(theme::SPACE[2]))
        .px(px(theme::SPACE[3]))
        .py(px(theme::SPACE[2]))
        .rounded(px(theme::radius::SM))
        .bg(c(ui::tinted_bg(p.surface, color, 0.14, p.text)))
        .border_l_2()
        .border_color(c(color))
        .child(icon(glyph, 14., color))
        .child(div().flex_1().min_w_0().child(t))
}
