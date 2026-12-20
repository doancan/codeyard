//! Context menu: opens at the mouse position (or from a given corner), navigated with the keyboard. The look follows the menu of the platform it runs on
//! (`Flavor`): on macOS rounded corners and a blue highlight; on Windows and Linux a neutral highlight and taller rows.

use gpui::{App, BoxShadow, Context, Corner, EventEmitter, FocusHandle, Focusable, MouseButton, SharedString, Window, actions, div, point, prelude::*, px};

use crate::ui::{c, ca, palette};

/// The widest a menu grows: a longer label or detail is cut short with an ellipsis.
const MAX_W: f32 = 480.;
/// How much shorter a heading is than a row.
const HEADING_SHRINK: f32 = 4.;
/// The room a menu leaves between itself and the window's edges when it would otherwise touch them.
pub const WINDOW_MARGIN: f32 = 8.;
/// The height of the arrow at the edge of a menu that scrolls, where more items are.
const SCROLL_CUE_H: f32 = 16.;
/// How often a menu scrolls by a row while the pointer rests on one of its arrows.
const HOVER_SCROLL_EVERY: std::time::Duration = std::time::Duration::from_millis(50);
/// How far a pointer held down since the menu opened must move before a release over an item chooses it.
const DRAG_TO_CHOOSE: f32 = 4.;

actions!(menu, [MenuPrev, MenuNext, MenuConfirm, MenuDismiss, MenuLeft, MenuRight, ShowContextMenu]);

/// Which platform's menu look is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    MacOs,
    Windows,
    Linux,
}

/// Dimensions of a menu look (logical pixels). `Flavor::metrics` gives values close to the platform's own menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// Corner radius and inner padding of the menu box.
    pub radius: f32,
    pub pad: f32,
    /// Row height, corner radius and horizontal padding.
    pub row_h: f32,
    pub row_radius: f32,
    pub row_px: f32,
    /// Label and shortcut font size.
    pub font: f32,
    pub shortcut_font: f32,
    pub min_w: f32,
    /// Minimum gap between the label and the shortcut.
    pub gap: f32,
    /// Inset of the separator line from the left and right, and its vertical spacing.
    pub sep_inset: f32,
    pub sep_my: f32,
    /// `true`: the selected row is filled with the accent color (macOS); `false`: neutral hover color (Windows, Linux).
    pub accent_highlight: bool,
    /// Shadow: blur, vertical offset, darkness.
    pub shadow_blur: f32,
    pub shadow_dy: f32,
    pub shadow_alpha: f32,
}

impl Flavor {
    pub const fn current() -> Flavor {
        if cfg!(target_os = "macos") {
            Flavor::MacOs
        } else if cfg!(windows) {
            Flavor::Windows
        } else {
            Flavor::Linux
        }
    }

    /// `macos`, `windows` or `linux` (any case); anything else is `None`.
    pub fn parse(s: &str) -> Option<Flavor> {
        match s.trim().to_ascii_lowercase().as_str() {
            "macos" | "mac" => Some(Flavor::MacOs),
            "windows" | "win" => Some(Flavor::Windows),
            "linux" => Some(Flavor::Linux),
            _ => None,
        }
    }

    /// The look to draw: the running platform's, or the one named by `CODEYARD_MENU_FLAVOR` so that a reviewer can check the
    /// Windows and Linux menus on a Mac (and the other way round). Tests never read the variable.
    pub fn detect() -> Flavor {
        if cfg!(test) {
            return Flavor::current();
        }
        std::env::var("CODEYARD_MENU_FLAVOR").ok().and_then(|v| Flavor::parse(&v)).unwrap_or(Flavor::current())
    }

    pub const fn metrics(self) -> Metrics {
        match self {
            // NSMenu: 10 corner radius, 5 padding, 13 pt text, blue highlight, thin separator that starts inset.
            Flavor::MacOs => Metrics {
                radius: 10.,
                pad: 5.,
                row_h: 24.,
                row_radius: 5.,
                row_px: 10.,
                font: 13.,
                shortcut_font: 13.,
                min_w: 200.,
                gap: 28.,
                sep_inset: 10.,
                sep_my: 5.,
                accent_highlight: true,
                shadow_blur: 28.,
                shadow_dy: 10.,
                shadow_alpha: 0.38,
            },
            // Windows 11: 8 corner radius, 4 padding, 32 px row, 14 px text, neutral highlight, full-width separator.
            Flavor::Windows => Metrics {
                radius: 8.,
                pad: 4.,
                row_h: 32.,
                row_radius: 4.,
                row_px: 12.,
                font: 14.,
                shortcut_font: 12.,
                min_w: 216.,
                gap: 32.,
                sep_inset: 0.,
                sep_my: 4.,
                accent_highlight: false,
                shadow_blur: 16.,
                shadow_dy: 8.,
                shadow_alpha: 0.30,
            },
            // GTK/Qt: in between the two; neutral highlight.
            Flavor::Linux => Metrics {
                radius: 6.,
                pad: 4.,
                row_h: 28.,
                row_radius: 4.,
                row_px: 10.,
                font: 13.,
                shortcut_font: 12.,
                min_w: 200.,
                gap: 28.,
                sep_inset: 0.,
                sep_my: 4.,
                accent_highlight: false,
                shadow_blur: 14.,
                shadow_dy: 6.,
                shadow_alpha: 0.35,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub label: SharedString,
    pub shortcut: Option<SharedString>,
    /// Dim text at the right of the label (where a shortcut would be), cut short with an ellipsis when the menu is too narrow.
    pub detail: Option<SharedString>,
    /// What assistive technology says after the label, when that is more than the shortcut (a folder's full path and host).
    pub description: Option<SharedString>,
    /// A group's title: small and dim, never selected, skipped by the keyboard, read as a label rather than a choice.
    pub heading: bool,
    pub enabled: bool,
    /// Separator line before this item.
    pub separator: bool,
    pub submenu: bool,
    /// A toggle or one-of-many choice: `Some(true)` draws a check in front of the label.
    pub checked: Option<bool>,
}

impl MenuItem {
    pub fn new(label: &str) -> Self {
        MenuItem {
            label: label.to_string().into(),
            shortcut: None,
            detail: None,
            description: None,
            heading: false,
            enabled: true,
            separator: false,
            submenu: false,
            checked: None,
        }
    }

    /// The title of the group of items under it (see `heading`).
    pub fn heading(label: &str) -> Self {
        MenuItem { heading: true, enabled: false, ..MenuItem::new(label) }
    }

    pub fn detail(mut self, text: impl Into<SharedString>) -> Self {
        self.detail = Some(text.into());
        self
    }

    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    pub fn shortcut(mut self, k: Option<String>) -> Self {
        self.shortcut = k.map(Into::into);
        self
    }

    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    pub fn separator(mut self) -> Self {
        self.separator = true;
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }
}

pub enum MenuEvent {
    Select(usize),
    Dismiss,
    Horizontal(bool),
}

pub struct ContextMenu {
    items: Vec<MenuItem>,
    selected: Option<usize>,
    focus_handle: FocusHandle,
    /// Which corner of the menu sits at the given position (default: top left, for the mouse position).
    anchor: Corner,
    flavor: Flavor,
    scroll: gpui::ScrollHandle,
    /// Where each item was painted in the last frame (accessibility).
    bounds: crate::painted::RowBounds<usize>,
    /// The menu stays below this line (an application menu under its bar): a longer one scrolls instead of being pushed up
    /// over the bar to fit the window.
    stay_below: Option<gpui::Pixels>,
    /// The scroll arrows drawn in the last frame: (more above, more below).
    cues: (bool, bool),
    /// A left button release chooses an item only once the pointer has hovered, pressed, or been dragged `DRAG_TO_CHOOSE`
    /// in the menu: the release of the click that opened it, over an item that appeared under the pointer, is not a choice.
    armed: bool,
    /// Where the press that opened the menu was (or, when not given, where the pointer was first seen over an item with
    /// the button held).
    pressed_at: Option<gpui::Point<gpui::Pixels>>,
    /// Scrolls by a row every `HOVER_SCROLL_EVERY` while the pointer rests on an arrow; dropped when it leaves.
    hover_scroll: Option<gpui::Task<()>>,
    /// The wheel or an arrow scrolled other items under the pointer: once they are painted in place the highlight follows
    /// the pointer (`follow_pointer`). Keyboard scrolling does not set it: the highlight stays where the keyboard put it.
    follow_pending: bool,
}

impl EventEmitter<MenuEvent> for ContextMenu {}

impl Focusable for ContextMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ContextMenu {
    pub fn new(items: Vec<MenuItem>, cx: &mut Context<Self>) -> Self {
        ContextMenu {
            items,
            selected: None,
            focus_handle: cx.focus_handle(),
            anchor: Corner::TopLeft,
            flavor: Flavor::detect(),
            scroll: gpui::ScrollHandle::new(),
            bounds: Default::default(),
            stay_below: None,
            cues: (false, false),
            armed: false,
            pressed_at: None,
            hover_scroll: None,
            follow_pending: false,
        }
    }

    /// Keep the menu below `y` (see `stay_below`).
    pub fn stay_below(&mut self, y: gpui::Pixels) {
        self.stay_below = Some(y);
    }

    /// The pointer was at `at` when the menu opened: a drag from there chooses on release (`pointer_moved`).
    pub fn opened_at(&mut self, at: gpui::Point<gpui::Pixels>) {
        self.pressed_at = Some(at);
    }

    /// Whether the menu is kept below a line (an application menu under its bar).
    pub fn stays_below(&self) -> bool {
        self.stay_below.is_some()
    }

    /// The tallest the menu may be in a window `viewport` high whose client area is `inset` in from its edges (Linux
    /// client-side decorations): the window less its margins, or the room under `stay_below` less the bottom margin.
    pub fn max_height(&self, viewport: gpui::Pixels, inset: gpui::Pixels) -> gpui::Pixels {
        let top = self.stay_below.unwrap_or(inset + px(WINDOW_MARGIN));
        (viewport - top - inset - px(WINDOW_MARGIN)).max(px(24.))
    }

    /// Whether items are scrolled out of view above and below, as laid out in the last frame.
    fn overflow(&self) -> (bool, bool) {
        let scrolled = -self.scroll.offset().y;
        let max = self.scroll.max_offset().height;
        (scrolled > px(0.5), max - scrolled > px(0.5))
    }

    /// Scrolls by a page (the visible items less one row), as a click on a scroll arrow does.
    fn page(&mut self, down: bool, cx: &mut Context<Self>) {
        let row = px(self.flavor.metrics().row_h);
        self.scroll_by((self.scroll.bounds().size.height - row).max(row), down, cx);
    }

    /// Scrolls `step` down or up, within the items; whether there is more that way afterwards.
    fn scroll_by(&mut self, step: gpui::Pixels, down: bool, cx: &mut Context<Self>) -> bool {
        let offset = self.scroll.offset();
        let max = self.scroll.max_offset().height;
        let y = (if down { offset.y - step } else { offset.y + step }).clamp(-max, px(0.));
        self.scroll.set_offset(point(offset.x, y));
        self.follow_pending = true;
        cx.notify();
        if down { -y < max } else { y < px(0.) }
    }

    /// While the pointer rests on an arrow the menu scrolls a row at a time that way, as a native menu does.
    fn hover_arrow(&mut self, down: bool, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            self.hover_scroll = None;
            return;
        }
        let row = px(self.flavor.metrics().row_h);
        self.hover_scroll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(HOVER_SCROLL_EVERY).await;
                let more = this.update(cx, |this, cx| this.scroll_by(row, down, cx)).unwrap_or(false);
                if !more {
                    break;
                }
            }
        }));
    }

    /// A pointer moved over an item: a plain hover arms the menu; with the button still held from the press that opened
    /// it, a drag of `DRAG_TO_CHOOSE` does (press, drag, release chooses; a slight shake does not).
    fn pointer_moved(&mut self, event: &gpui::MouseMoveEvent) {
        if event.pressed_button.is_none() {
            self.armed = true;
            return;
        }
        let since = *self.pressed_at.get_or_insert(event.position);
        let moved = event.position - since;
        if moved.x.abs().max(moved.y.abs()) >= px(DRAG_TO_CHOOSE) {
            self.armed = true;
        }
    }

    /// After the wheel or an arrow scrolled the items, the highlight is set as if the pointer had just moved there: an item
    /// that can be chosen under the pointer at `at` takes it; over anything else (a disabled item, a heading, a separator,
    /// an arrow) the highlighted item keeps it while it is whole in view and loses it once scrolled out, so Enter never
    /// chooses an item the user cannot see.
    fn follow_pointer(&mut self, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        self.follow_pending = false;
        let painted = self.bounds.borrow();
        let row_h = px(self.flavor.metrics().row_h);
        // Neighbouring rows share an edge: the lower one takes it, as with hover (it is painted later).
        let under = painted.iter().filter(|(i, bounds)| self.items[**i].enabled && bounds.contains(&at)).map(|(i, _)| *i).max();
        let whole_in_view = |i: &usize| painted.get(i).is_some_and(|bounds| bounds.size.height >= row_h - px(0.5));
        let selected = under.or(self.selected.filter(whole_in_view));
        drop(painted);
        if selected != self.selected {
            self.selected = selected;
            cx.notify();
        }
    }

    /// The painted, visible bounds of the first `count` items (physical pixels; `None` while scrolled out of view).
    pub fn item_bounds(&self, count: usize, window: &Window) -> Vec<Option<accesskit::Rect>> {
        (0..count).map(|i| crate::painted::physical(&self.bounds, &i, window)).collect()
    }

    /// Which corner of the menu the position corresponds to: menus that open upward next to a button want `Corner::BottomLeft`.
    pub fn set_anchor(&mut self, anchor: Corner) {
        self.anchor = anchor;
    }

    pub fn anchor(&self) -> Corner {
        self.anchor
    }

    /// The items and the highlighted one, as assistive technology reads them.
    pub fn items(&self) -> &[MenuItem] {
        &self.items
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Chooses an item as a click on it does: a disabled one does nothing.
    pub fn activate(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.items.get(i).is_some_and(|item| item.enabled) {
            cx.emit(MenuEvent::Select(i));
        }
    }

    #[cfg(test)]
    pub fn labels(&self) -> Vec<String> {
        self.items.iter().map(|i| i.label.to_string()).collect()
    }

    /// The check mark of the item labelled `label` (`None`: no such item, or not a toggle).
    #[cfg(test)]
    pub fn checked_for_test(&self, label: &str) -> Option<bool> {
        self.items.iter().find(|i| i.label == label)?.checked
    }

    /// Whether the item labelled `label` can be chosen (`None`: no such item).
    #[cfg(test)]
    pub fn enabled_for_test(&self, label: &str) -> Option<bool> {
        Some(self.items.iter().find(|i| i.label == label)?.enabled)
    }

    /// The scroll arrows drawn in the last frame: (more above, more below).
    #[cfg(test)]
    pub fn scroll_cues_for_test(&self) -> (bool, bool) {
        self.cues
    }

    /// Before which item there is a separator line (tests verify the grouping).
    #[cfg(test)]
    pub fn separators(&self) -> Vec<bool> {
        self.items.iter().map(|i| i.separator).collect()
    }

    #[cfg(test)]
    pub fn select_for_test(&mut self, label: &str, cx: &mut Context<Self>) {
        let i = self.items.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("not in the menu: {label}"));
        cx.emit(MenuEvent::Select(i));
    }

    /// Highlight item `i` (an enabled one) as the keyboard would, e.g. the current option of a select.
    pub fn highlight(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.items.get(i).is_some_and(|item| item.enabled) {
            self.selected = Some(i);
            self.follow_pending = false;
            self.scroll.scroll_to_item(i);
            cx.notify();
        }
    }

    /// The next/previous enabled item (disabled ones are skipped).
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        let mut i = self.selected.unwrap_or(if forward { n - 1 } else { 0 });
        for _ in 0..n {
            i = if forward { (i + 1) % n } else { (i + n - 1) % n };
            if self.items[i].enabled {
                self.selected = Some(i);
                self.follow_pending = false;
                self.scroll.scroll_to_item(i);
                break;
            }
        }
        cx.notify();
    }

    fn prev(&mut self, _: &MenuPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.step(false, cx);
    }

    fn next(&mut self, _: &MenuNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step(true, cx);
    }

    fn confirm(&mut self, _: &MenuConfirm, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.selected.filter(|&i| self.items[i].enabled) {
            cx.emit(MenuEvent::Select(i));
        }
    }

    fn dismiss(&mut self, _: &MenuDismiss, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(MenuEvent::Dismiss);
    }

    fn left(&mut self, _: &MenuLeft, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(MenuEvent::Horizontal(false));
    }

    fn right(&mut self, _: &MenuRight, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.selected.filter(|&i| self.items[i].enabled && self.items[i].submenu) {
            cx.emit(MenuEvent::Select(i));
        } else {
            cx.emit(MenuEvent::Horizontal(true));
        }
    }
}

impl Render for ContextMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *palette(cx);
        let m = self.flavor.metrics();
        let selected = self.selected;
        // A menu with toggles keeps a check column in front of every label so the labels stay aligned.
        let checks = self.items.iter().any(|i| i.checked.is_some());
        // Items record where they are painted in this frame.
        self.bounds.borrow_mut().clear();
        let bounds = self.bounds.clone();
        // The arrows follow the last frame's scroll position; `after_paint` asks for another frame when this one moved it.
        self.cues = self.overflow();
        let (more_above, more_below) = self.cues;
        let items = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let separator = item.separator && i > 0;
                let line = div().h(px(1.)).mx(px(m.sep_inset)).my(px(m.sep_my)).bg(c(p.border));
                let wrap = div().flex().flex_none().flex_col().when(separator, |d| d.child(line));
                if item.heading {
                    return wrap.child(Self::heading_row(i, item, &bounds, &m, &p));
                }
                let active = selected == Some(i) && item.enabled;
                // macOS: the highlighted row is filled with the accent color, text and shortcut stay readable on top; others use a neutral background.
                let on_accent = active && m.accent_highlight;
                let label_color = if !item.enabled {
                    p.text_muted
                } else if on_accent {
                    p.on_accent
                } else {
                    p.text
                };
                let shortcut_color = if on_accent { p.on_accent } else { p.text_muted };
                wrap.child(
                    div()
                        .id(("menu-item", i))
                        .debug_selector(move || format!("menu-item-{i}"))
                        .relative()
                        .child(crate::painted::probe(&bounds, i))
                        .h(px(m.row_h))
                        .flex_none()
                        .px(px(m.row_px))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(m.gap))
                        .rounded(px(m.row_radius))
                        .text_color(c(label_color))
                        .when(active, |d| d.bg(c(if m.accent_highlight { p.accent } else { p.surface_hover })))
                        .when(item.enabled, |d| {
                            d.cursor_pointer()
                                .on_mouse_move(cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                                    this.pointer_moved(event);
                                    if this.selected != Some(i) {
                                        this.selected = Some(i);
                                        cx.notify();
                                    }
                                }))
                                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.armed = true))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                // A long label is cut short rather than widening the menu past its limit.
                                .min_w_0()
                                .when(item.detail.is_some(), |d| d.flex_shrink_0().max_w(px(MAX_W * 0.5)))
                                .when(checks, |d| {
                                    d.child(
                                        div().w(px(14.)).flex_none().when(item.checked == Some(true), |d| d.child(crate::ui::icon("check", 14., label_color))),
                                    )
                                })
                                .child(div().min_w_0().truncate().child(item.label.clone())),
                        )
                        .when_some(item.detail.clone(), |d, detail| {
                            // Dim, at the right; cut short with an ellipsis when there is no room.
                            d.child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_right()
                                    .truncate()
                                    .text_size(px(m.shortcut_font))
                                    .text_color(c(shortcut_color))
                                    .opacity(if item.enabled { 0.85 } else { 0.6 })
                                    .child(detail),
                            )
                        })
                        .when_some(item.shortcut.clone(), |d, k| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_size(px(m.shortcut_font))
                                    .text_color(c(shortcut_color))
                                    .opacity(if item.enabled { 0.85 } else { 0.6 })
                                    .child(k),
                            )
                        })
                        .when(item.submenu, |d| d.child(crate::ui::icon("chevron-right", 12., shortcut_color)))
                        .when(item.enabled, |d| {
                            d.on_mouse_up(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    if this.armed {
                                        cx.emit(MenuEvent::Select(i));
                                    }
                                }),
                            )
                        }),
                )
            })
            .collect::<Vec<_>>();
        div()
            .id("context-menu")
            .debug_selector(|| "context-menu".into())
            .key_context("ContextMenu")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::prev))
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .occlude()
            .min_w(px(m.min_w))
            .max_w(px(MAX_W))
            .max_h(self.max_height(window.viewport_size().height, window.client_inset().unwrap_or_default()))
            .p(px(m.pad))
            .flex()
            .flex_col()
            .bg(c(p.surface_raised))
            .border_1()
            .border_color(c(p.border))
            .rounded(px(m.radius))
            .shadow(vec![BoxShadow {
                color: ca(0x000000, m.shadow_alpha).into(),
                offset: point(px(0.), px(m.shadow_dy)),
                blur_radius: px(m.shadow_blur),
                spread_radius: px(0.),
            }])
            .text_size(px(m.font))
            .when(more_above, |d| d.child(self.scroll_cue(false, &p, cx)))
            .child(
                div()
                    .id("context-menu-items")
                    .debug_selector(|| "context-menu-items".into())
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_shrink()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                        this.follow_pending = true;
                        cx.notify();
                    }))
                    .children(items),
            )
            .when(more_below, |d| d.child(self.scroll_cue(true, &p, cx)))
            .child(self.after_paint(cx))
    }
}

impl ContextMenu {
    /// The arrow at the top (`down` false) or bottom edge of a menu that has more items that way: resting on it scrolls a
    /// row at a time, a click scrolls a page.
    fn scroll_cue(&self, down: bool, p: &crate::ui::Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let id = if down { "menu-more-below" } else { "menu-more-above" };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex_none()
            .h(px(SCROLL_CUE_H))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            // Full text color: a thin 12-14 px chevron in the muted color stays under 3:1 against the menu.
            .child(crate::ui::icon(if down { "chevron-down" } else { "chevron-up" }, 14., p.text))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| this.hover_arrow(down, *hovered, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.page(down, cx);
                }),
            )
    }

    /// Drawn after the items. Asks for another frame when this frame's layout or keyboard scrolling changed which arrows are
    /// due (the scroll position and range are known only once the items are laid out); in a frame whose arrows are in
    /// place, lets a pending highlight follow the pointer over the items as painted (`follow_pointer`).
    fn after_paint(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (scroll, drawn, view) = (self.scroll.clone(), self.cues, cx.entity_id());
        let menu = self.follow_pending.then(|| cx.entity().downgrade());
        gpui::canvas(
            move |_, _, cx| {
                let scrolled = -scroll.offset().y;
                let due = (scrolled > px(0.5), scroll.max_offset().height - scrolled > px(0.5));
                if due != drawn {
                    // A notification during drawing is dropped: it is sent once this frame is done.
                    cx.defer(move |cx| cx.notify(view));
                }
                due == drawn
            },
            move |_, settled, window, cx| {
                let Some(menu) = menu.filter(|_| settled) else { return };
                let at = window.mouse_position();
                // The menu may have closed by the time this runs: then there is nothing to highlight.
                cx.defer(move |cx| menu.update(cx, |menu, cx| menu.follow_pointer(at, cx)).unwrap_or_default());
            },
        )
        .absolute()
        .size_0()
    }

    /// A group's title: smaller, dim and semibold, shorter than a row; no highlight, no pointer, no click.
    fn heading_row(i: usize, item: &MenuItem, bounds: &crate::painted::RowBounds<usize>, m: &Metrics, p: &crate::ui::Palette) -> gpui::Div {
        div()
            .debug_selector(move || format!("menu-item-{i}"))
            .relative()
            .child(crate::painted::probe(bounds, i))
            .h(px(m.row_h - HEADING_SHRINK))
            .flex_none()
            .px(px(m.row_px))
            .flex()
            .items_end()
            .pb(px(2.))
            .text_size(px(m.font - 2.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(c(p.text_muted))
            .child(div().min_w_0().truncate().child(item.label.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Flavor; 3] = [Flavor::MacOs, Flavor::Windows, Flavor::Linux];

    #[gpui::test]
    fn long_menus_keep_row_height_and_scroll_to_keyboard_selection(cx: &mut gpui::TestAppContext) {
        crate::qa_workbench_tests::globals(cx);
        let (menu, cx) = cx.add_window_view(|_, cx| ContextMenu::new((0..40).map(|i| MenuItem::new(&format!("Item {i}"))).collect(), cx));
        cx.simulate_resize(gpui::size(px(500.), px(300.)));
        cx.run_until_parked();
        let height = menu.read_with(cx, |menu, _| menu.flavor.metrics().row_h);
        assert_eq!(cx.debug_bounds("menu-item-0").unwrap().size.height, px(height));
        menu.update(cx, |menu, cx| menu.step(false, cx));
        cx.run_until_parked();
        assert_eq!(menu.read_with(cx, |menu, _| menu.selected), Some(39));
        assert!(menu.read_with(cx, |menu, _| menu.scroll.offset().y) < px(-100.), "keyboard navigation reveals the last item");
        let last = cx.debug_bounds("menu-item-39").unwrap();
        let bounds = cx.debug_bounds("context-menu").unwrap();
        assert_eq!(last.size.height, px(height));
        assert!(last.bottom() <= bounds.bottom() && last.top() >= bounds.top(), "selected item must be visible: {last:?} inside {bounds:?}");
    }

    /// With the button still held from the press that opened the menu, a shake under `DRAG_TO_CHOOSE` over an item that
    /// appeared under the pointer chooses nothing on release; a drag from the press does.
    #[gpui::test]
    fn a_release_chooses_only_after_a_drag_from_the_opening_press(cx: &mut gpui::TestAppContext) {
        use std::{cell::RefCell, rc::Rc};
        crate::qa_workbench_tests::globals(cx);
        let (menu, cx) = cx.add_window_view(|_, cx| ContextMenu::new((0..3).map(|i| MenuItem::new(&format!("Item {i}"))).collect(), cx));
        cx.run_until_parked();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        cx.update(|_, cx| {
            cx.subscribe(&menu, move |_, event: &MenuEvent, _| {
                if let MenuEvent::Select(i) = event {
                    sink.borrow_mut().push(*i);
                }
            })
            .detach()
        });
        let item = cx.debug_bounds("menu-item-1").unwrap().center();
        menu.update(cx, |menu, _| menu.opened_at(item));
        let held = |cx: &mut gpui::VisualTestContext, at| cx.simulate_mouse_move(at, MouseButton::Left, gpui::Modifiers::none());
        held(cx, item + point(px(1.), px(0.)));
        held(cx, item + point(px(DRAG_TO_CHOOSE - 1.), px(0.)));
        cx.simulate_mouse_up(item, MouseButton::Left, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(chosen.borrow().is_empty(), "a shake is not a choice");
        held(cx, item + point(px(DRAG_TO_CHOOSE + 2.), px(0.)));
        cx.simulate_mouse_up(item, MouseButton::Left, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(*chosen.borrow(), [1], "a drag from the press chooses on release");
    }

    type Chosen = std::rc::Rc<std::cell::RefCell<Vec<usize>>>;

    /// How many items `long_menu` has.
    const ITEMS: usize = 100;

    /// A long menu in a 500×500 window, built by `item` from each index, and the items it emits as chosen.
    fn long_menu(cx: &mut gpui::TestAppContext, item: impl Fn(usize) -> MenuItem) -> (gpui::Entity<ContextMenu>, &mut gpui::VisualTestContext, Chosen) {
        crate::qa_workbench_tests::globals(cx);
        let (menu, cx) = cx.add_window_view(|_, cx| ContextMenu::new((0..ITEMS).map(item).collect(), cx));
        cx.simulate_resize(gpui::size(px(500.), px(500.)));
        cx.run_until_parked();
        let chosen = Chosen::default();
        let sink = chosen.clone();
        cx.update(|_, cx| {
            cx.subscribe(&menu, move |_, event: &MenuEvent, _| {
                if let MenuEvent::Select(i) = event {
                    sink.borrow_mut().push(*i);
                }
            })
            .detach()
        });
        (menu, cx, chosen)
    }

    fn row(cx: &mut gpui::VisualTestContext, i: usize) -> gpui::Bounds<gpui::Pixels> {
        // Debug selectors are looked up by a 'static name; a test leaks the few it builds.
        cx.debug_bounds(Box::leak(format!("menu-item-{i}").into_boxed_str())).unwrap_or_else(|| panic!("item {i} is laid out"))
    }

    /// The item whose row is in view under `at` (laid out rows scrolled out of view are not).
    fn row_at(cx: &mut gpui::VisualTestContext, at: gpui::Point<gpui::Pixels>) -> Option<usize> {
        let area = cx.debug_bounds("context-menu-items").expect("the items are drawn");
        area.contains(&at).then(|| (0..ITEMS).find(|&i| row(cx, i).contains(&at))).flatten()
    }

    fn hover(cx: &mut gpui::VisualTestContext, at: gpui::Point<gpui::Pixels>) {
        cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        cx.run_until_parked();
    }

    /// Turns the wheel with the pointer at `at` so the items move up by `by` (down for a negative `by`).
    fn wheel(cx: &mut gpui::VisualTestContext, at: gpui::Point<gpui::Pixels>, by: gpui::Pixels) {
        let delta = gpui::ScrollDelta::Pixels(point(px(0.), -by));
        cx.simulate_event(gpui::ScrollWheelEvent { position: at, delta, ..Default::default() });
        cx.run_until_parked();
    }

    /// Turns the wheel at `at` until the point `y` of the items is under it.
    fn wheel_to(cx: &mut gpui::VisualTestContext, at: gpui::Point<gpui::Pixels>, y: gpui::Pixels) {
        wheel(cx, at, y - at.y);
    }

    fn selected(menu: &gpui::Entity<ContextMenu>, cx: &mut gpui::VisualTestContext) -> Option<usize> {
        menu.read_with(cx, |menu, _| menu.selected())
    }

    /// Enter, as the key binding sends it to the menu.
    fn confirm(menu: &gpui::Entity<ContextMenu>, cx: &mut gpui::VisualTestContext) {
        menu.update_in(cx, |menu, window, cx| menu.confirm(&MenuConfirm, window, cx));
        cx.run_until_parked();
    }

    /// The wheel moves other items under a resting pointer: the highlight follows to the item now under it, so Enter
    /// chooses what the user sees there, not an item scrolled out of view. The keyboard then moves it from there and the
    /// resting pointer does not take it back.
    #[gpui::test]
    fn the_wheel_moves_the_highlight_to_the_item_under_the_pointer(cx: &mut gpui::TestAppContext) {
        let (menu, cx, chosen) = long_menu(cx, |i| MenuItem::new(&format!("Item {i}")));
        let at = row(cx, 2).center();
        hover(cx, at);
        assert_eq!(selected(&menu, cx), Some(2), "hover highlights");
        // A turn that is not a whole number of rows, and the first one: the arrow above appears and shifts the rows.
        let height = row(cx, 0).size.height;
        wheel(cx, at, height * 3.5);
        let under = row_at(cx, at).expect("an item is under the pointer");
        assert!(under > 2, "the items moved: {under}");
        assert_eq!(selected(&menu, cx), Some(under), "the highlight follows to the item under the pointer");
        confirm(&menu, cx);
        assert_eq!(*chosen.borrow(), [under], "Enter chooses the item under the pointer");

        menu.update(cx, |menu, cx| menu.step(true, cx));
        cx.run_until_parked();
        assert_eq!(selected(&menu, cx), Some(under + 1), "the keyboard moves on from there and the pointer leaves it");
        menu.update(cx, |menu, cx| menu.step(false, cx));
        menu.update(cx, |menu, cx| menu.step(false, cx));
        cx.run_until_parked();
        assert_eq!(selected(&menu, cx), Some(under - 1));
    }

    /// Up from an item the pointer rests on goes to the last item and scrolls it into view; the resting pointer, now over
    /// another item, does not take the highlight back.
    #[gpui::test]
    fn keyboard_scrolling_keeps_its_highlight_under_a_resting_pointer(cx: &mut gpui::TestAppContext) {
        let (menu, cx, chosen) = long_menu(cx, |i| MenuItem::new(&format!("Item {i}")));
        let at = row(cx, 3).center();
        hover(cx, at);
        menu.update(cx, |menu, cx| menu.step(false, cx));
        menu.update(cx, |menu, cx| menu.step(false, cx));
        menu.update(cx, |menu, cx| menu.step(false, cx));
        menu.update(cx, |menu, cx| menu.step(false, cx));
        cx.run_until_parked();
        assert_eq!(selected(&menu, cx), Some(ITEMS - 1), "wrapped to the last item");
        assert_ne!(row_at(cx, at), Some(3), "the keyboard scrolled other items under the pointer");
        assert_eq!(selected(&menu, cx), Some(ITEMS - 1), "the highlight stays where the keyboard put it");
        confirm(&menu, cx);
        assert_eq!(*chosen.borrow(), [ITEMS - 1]);
    }

    /// Under the pointer after a turn of the wheel: over a heading, a disabled item or a separator nothing new is
    /// highlighted; the item highlighted before keeps it while it is still in view (as when the pointer moves off it) and
    /// loses it once scrolled out, so Enter then chooses nothing.
    #[gpui::test]
    fn the_wheel_never_highlights_what_cannot_be_chosen(cx: &mut gpui::TestAppContext) {
        let (menu, cx, chosen) = long_menu(cx, |i| match i {
            30 => MenuItem::heading("Group").separator(),
            32 | 80 => MenuItem::new("Unavailable").enabled(false),
            34 => MenuItem::new("After a line").separator(),
            _ => MenuItem::new(&format!("Item {i}")),
        });
        // The pointer low in the menu, so the item highlighted there stays in view while a few rows scroll past it.
        let low = bottom_row_in_view(cx).expect("items in view") - 1;
        let at = row(cx, low).center();
        hover(cx, at);
        let one_row = row(cx, 0).size.height;
        wheel(cx, at, one_row);
        let target = row(cx, 28).center().y;
        wheel_to(cx, at, target);
        assert_eq!(row_at(cx, at), Some(28));
        let kept = 28;
        assert_eq!(selected(&menu, cx), Some(kept), "the highlight followed");

        let target = row(cx, 30).center().y;
        wheel_to(cx, at, target);
        assert_eq!(row_at(cx, at), Some(30), "the heading is under the pointer");
        assert_eq!(selected(&menu, cx), Some(kept), "a heading takes no highlight; the item above is still in view");
        let target = row(cx, 32).center().y;
        wheel_to(cx, at, target);
        assert_eq!(row_at(cx, at), Some(32), "the disabled item is under the pointer");
        assert_eq!(selected(&menu, cx), Some(kept), "a disabled item takes no highlight");
        let line = row(cx, 34).top() - px(Flavor::detect().metrics().sep_my) - px(0.5);
        wheel_to(cx, at, line);
        assert_eq!(row_at(cx, at), None, "the separator line is under the pointer");
        assert_eq!(selected(&menu, cx), Some(kept), "a separator takes no highlight");

        let target = row(cx, 80).center().y;
        wheel_to(cx, at, target);
        assert_eq!(row_at(cx, at), Some(80), "a disabled item far below is under the pointer");
        assert_eq!(top_row_in_view(cx).map(|top| top > kept), Some(true), "the item highlighted before is scrolled out");
        assert_eq!(selected(&menu, cx), None, "and loses the highlight");
        confirm(&menu, cx);
        assert!(chosen.borrow().is_empty(), "Enter chooses nothing out of sight");
    }

    /// Resting on the "more below" arrow scrolls other items into place: the highlight stays on the item the pointer left
    /// while that is in view and is dropped once it is scrolled out, so Enter never chooses an item out of sight. A click on
    /// the arrow (a page) does the same.
    #[gpui::test]
    fn scrolling_by_the_arrow_drops_a_highlight_scrolled_out_of_view(cx: &mut gpui::TestAppContext) {
        let (menu, cx, chosen) = long_menu(cx, |i| MenuItem::new(&format!("Item {i}")));
        let below = cx.debug_bounds("menu-more-below").expect("the arrow").center();
        let left = bottom_row_in_view(cx).expect("items in view");
        let target = row(cx, left).center();
        hover(cx, target);
        hover(cx, below);
        cx.executor().advance_clock(HOVER_SCROLL_EVERY);
        cx.run_until_parked();
        assert!(cx.debug_bounds("menu-more-above").is_some(), "it scrolled");
        assert_eq!(selected(&menu, cx), Some(left), "the item just left is still in view and keeps the highlight");

        for _ in 0..40 {
            cx.executor().advance_clock(HOVER_SCROLL_EVERY);
            cx.run_until_parked();
        }
        assert_eq!(top_row_in_view(cx).map(|top| top > left), Some(true), "the item left is scrolled out");
        assert_eq!(selected(&menu, cx), None, "and loses the highlight");
        confirm(&menu, cx);
        assert!(chosen.borrow().is_empty(), "Enter chooses nothing out of sight");

        let top = top_row_in_view(cx).expect("items in view");
        let target = row(cx, top).center();
        hover(cx, target);
        assert_eq!(selected(&menu, cx), Some(top));
        let below = cx.debug_bounds("menu-more-below").expect("more below").center();
        cx.simulate_click(below, gpui::Modifiers::none());
        cx.run_until_parked();
        assert_eq!(top_row_in_view(cx).map(|first| first > top), Some(true), "a page down scrolls it out");
        assert_eq!(selected(&menu, cx), None, "and drops its highlight");
    }

    /// The items whose rows are whole in view, top to bottom.
    fn rows_in_view(cx: &mut gpui::VisualTestContext) -> Vec<usize> {
        let area = cx.debug_bounds("context-menu-items").expect("the items are drawn");
        (0..ITEMS)
            .filter(|&i| {
                let r = row(cx, i);
                r.top() >= area.top() - px(0.5) && r.bottom() <= area.bottom() + px(0.5)
            })
            .collect()
    }

    fn top_row_in_view(cx: &mut gpui::VisualTestContext) -> Option<usize> {
        rows_in_view(cx).first().copied()
    }

    fn bottom_row_in_view(cx: &mut gpui::VisualTestContext) -> Option<usize> {
        rows_in_view(cx).last().copied()
    }

    /// A heading is skipped by the keyboard and cannot be chosen; a row's long detail is cut short instead of widening the menu
    /// past its limit, and the label keeps its place next to it.
    #[gpui::test]
    fn headings_are_skipped_and_long_details_do_not_widen_the_menu(cx: &mut gpui::TestAppContext) {
        crate::qa_workbench_tests::globals(cx);
        let long = format!("~/{}", "çok-uzun-bir-klasör/".repeat(30));
        let items = vec![
            MenuItem::heading("This computer"),
            MenuItem::new("notes").detail(long),
            MenuItem::heading("box (not connected)").separator(),
            MenuItem::new("api").detail("/srv"),
        ];
        let (menu, cx) = cx.add_window_view(|_, cx| ContextMenu::new(items, cx));
        cx.simulate_resize(gpui::size(px(1200.), px(600.)));
        cx.run_until_parked();
        menu.update(cx, |menu, cx| menu.step(true, cx));
        assert_eq!(menu.read_with(cx, |menu, _| menu.selected), Some(1), "past the heading");
        menu.update(cx, |menu, cx| menu.step(true, cx));
        assert_eq!(menu.read_with(cx, |menu, _| menu.selected), Some(3), "past the second heading");
        let chosen = std::rc::Rc::new(std::cell::Cell::new(None));
        let sink = chosen.clone();
        let _subscription = cx.update(|_, cx| {
            cx.subscribe(&menu, move |_, event: &MenuEvent, _| {
                if let MenuEvent::Select(i) = event {
                    sink.set(Some(*i));
                }
            })
        });
        menu.update(cx, |menu, cx| menu.activate(0, cx));
        assert_eq!(chosen.get(), None, "a heading is never chosen");
        cx.run_until_parked();
        let bounds = cx.debug_bounds("context-menu").expect("drawn");
        assert!(bounds.size.width <= px(MAX_W), "{:?}", bounds.size);
        let row = cx.debug_bounds("menu-item-1").expect("drawn");
        let heading = cx.debug_bounds("menu-item-0").expect("drawn");
        assert!(heading.size.height < row.size.height, "a heading is shorter than a row");
        assert!(row.right() <= bounds.right(), "the row stays inside the menu");
    }

    #[test]
    fn every_flavor_has_sane_proportions() {
        for f in ALL {
            let m = f.metrics();
            // Padding around the text; the row's corner is smaller than the box's (nested rounded corners look consistent).
            assert!(m.row_h >= m.font * 1.5, "{f:?}: row {} for font {}", m.row_h, m.font);
            assert!(m.row_radius < m.radius, "{f:?}: inner radius must be smaller than the box radius");
            assert!(m.shortcut_font <= m.font, "{f:?}: the shortcut is never larger than the label");
            assert!(m.min_w >= 160. && m.gap >= 16., "{f:?}");
            assert!((0.1..=0.6).contains(&m.shadow_alpha), "{f:?}");
        }
    }

    #[test]
    fn macos_follows_nsmenu_and_the_others_use_a_neutral_highlight() {
        let (mac, win, linux) = (Flavor::MacOs.metrics(), Flavor::Windows.metrics(), Flavor::Linux.metrics());
        assert!(mac.accent_highlight, "macOS fills the highlighted row with the accent color");
        assert!(!win.accent_highlight && !linux.accent_highlight, "Windows and Linux use a neutral hover");
        assert!(mac.sep_inset > 0. && win.sep_inset == 0., "macOS separators are inset, Windows ones run the full width");
        assert!(win.row_h > mac.row_h, "Windows rows are taller (touch friendly)");
        assert_eq!((mac.font, win.font), (13., 14.));
    }

    #[test]
    fn flavor_names_parse_and_unknown_ones_do_not() {
        assert_eq!(
            ["macos", "MacOS", " mac ", "windows", "WIN", "linux", "Linux"].map(Flavor::parse),
            [
                Some(Flavor::MacOs),
                Some(Flavor::MacOs),
                Some(Flavor::MacOs),
                Some(Flavor::Windows),
                Some(Flavor::Windows),
                Some(Flavor::Linux),
                Some(Flavor::Linux)
            ]
        );
        assert_eq!(["", "beos", "mac os"].map(Flavor::parse), [None, None, None]);
        assert_eq!(Flavor::detect(), Flavor::current(), "tests ignore the environment variable");
    }

    #[test]
    fn the_current_flavor_matches_the_target_platform() {
        let expect = if cfg!(target_os = "macos") {
            Flavor::MacOs
        } else if cfg!(windows) {
            Flavor::Windows
        } else {
            Flavor::Linux
        };
        assert_eq!(Flavor::current(), expect);
    }
}
