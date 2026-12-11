//! Workbench: the tables of extension views (docs/extensions/reference/ui.md). Columns get widths from their labels and
//! a sample of rows; one horizontal viewport keeps the stationary header and the virtual rows on the same tracks.
//! Like a desktop table it copies its selected rows (Cmd/Ctrl+C, a header row then tab-separated cells), selects every
//! row of a many-select table (Cmd/Ctrl+A), extends the selection with Shift+click, and opens the table's row actions
//! on a right click, Shift+F10 or the Menu key.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use ext_ui::{Element, Event as UiEvent, InputState, Key, KeyPath, Kind, Node, Selection};
use gpui::{Bounds, DispatchPhase, ElementId, KeyBinding, MouseButton, Pixels, Point, RenderOnce, ScrollHandle};

use super::*;
use crate::menu::MenuItem;

/// The key context of an extension view's table.
pub(super) const EXT_TABLE: &str = "ExtTable";

gpui::actions!(
    workbench,
    [
        /// Copy the selected rows of the focused extension table as tab-separated text, under a header row.
        CopyTableRows,
        /// Select every row of the focused many-select extension table.
        SelectAllTableRows,
    ]
);

pub(super) const TABLE_COLUMN_MIN: f32 = 116.;
pub(super) const TABLE_COLUMN_GAP: f32 = theme::SPACE[3];
pub(super) const TABLE_SIDE_PADDING: f32 = theme::SPACE[2];

#[derive(Clone, Copy)]
pub(super) struct TableColumn {
    basis: f32,
    grow: f32,
}

pub(super) fn table_columns(labels: &[String], rows: &[Node]) -> Rc<[TableColumn]> {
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

pub(super) fn table_cell(column: TableColumn) -> gpui::Div {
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
impl Workbench {
    /// A table: its stationary header over the virtual rows `list`, in `frame` (the focusable box of the rows).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ext_table(
        &self,
        draw: &Draw,
        path: &KeyPath,
        columns: &[String],
        tracks: Rc<[TableColumn]>,
        frame: gpui::Stateful<gpui::Div>,
        list: gpui::UniformList,
        slot: &str,
        focus: Option<FocusHandle>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &draw.p;
        // Each key does nothing (and goes on up) where it does not apply: Cmd+C with no row selected, Cmd+A outside a
        // many-select, the menu without row actions.
        let (v1, p1, v2, p2, v3, p3) = (draw.id.to_string(), path.clone(), draw.id.to_string(), path.clone(), draw.id.to_string(), path.clone());
        let frame = frame
            .key_context(EXT_TABLE)
            .on_action(cx.listener(move |this, _: &CopyTableRows, _, cx| {
                if !this.ext_table_copy(&v1, &p1, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(move |this, _: &SelectAllTableRows, window, cx| {
                if !this.ext_table_select_all(&v2, &p2, window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(move |this, _: &crate::menu::ShowContextMenu, window, cx| {
                let cursor = this.ext_view(&v3).and_then(|h| h.cursor.get(&p3)).copied().unwrap_or(0);
                if !this.ext_table_row_menu(&v3, &p3, cursor, None, window, cx) {
                    cx.propagate();
                }
            }));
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

    /// The table row keyed `key` of `table`, built as `row`: a click selects (`ext_table_click`) and, when the table has
    /// row actions, a right click opens them. Both find the row by its key in the tree as it is when they run.
    pub(super) fn ext_table_row(&self, row: gpui::Stateful<gpui::Div>, table: &Node, id: &str, path: &KeyPath, key: Key, cx: &mut Context<Self>) -> AnyElement {
        let has_menu = matches!(&table.element, Element::Table { row_actions, .. } if !row_actions.is_empty());
        let (v1, p1, v2, p2, k2) = (id.to_string(), path.clone(), id.to_string(), path.clone(), key.clone());
        row.on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| this.ext_table_click(&v1, &p1, key.clone(), ev.modifiers(), window, cx)))
            .when(has_menu, |row| {
                row.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                        // The table must not take the keyboard back from the menu as the event goes up.
                        window.prevent_default();
                        cx.stop_propagation();
                        let ix = this.ext_table_node(&v2, &p2).and_then(|n| n.children.iter().position(|r| r.key.as_ref() == Some(&k2)));
                        if let Some(ix) = ix {
                            this.ext_table_row_menu(&v2, &p2, ix, Some(ev.position), window, cx);
                        }
                    }),
                )
            })
            .into_any_element()
    }

    /// The cells of table row `ix` (`row`, keyed `key`) on the column `tracks`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ext_table_cells(
        &self,
        draw: &Draw,
        row: &Node,
        path: &KeyPath,
        key: &Key,
        tracks: &[TableColumn],
        slot: &str,
        ix: usize,
        ancestors: &mut Vec<Kind>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let tag = draw.tag;
        ancestors.push(Kind::Row);
        let mut rp = path.clone();
        rp.push(key.clone());
        row.children
            .iter()
            .zip(tracks)
            .enumerate()
            .map(|(i, (cell, track))| {
                table_cell(*track)
                    .debug_selector(|| format!("ext-view-{tag}:{slot}:cell:{ix}:{i}"))
                    .child(self.ext_node(draw, cell, &rp, &format!("{slot}:{ix}.{i}"), ancestors, cx))
                    .into_any_element()
            })
            .collect()
    }
}

/// Rows as text: a header row of `columns`, then `rows`; cells joined by tabs and rows by newlines. A cell holding a
/// tab, a line break or `"` is put in quotes, with its own quotes doubled, so spreadsheets read it as one cell.
pub(super) fn table_tsv(columns: &[String], rows: &[Vec<String>]) -> String {
    fn cell(text: &str) -> Cow<'_, str> {
        if text.contains(['\t', '\n', '\r', '"']) { Cow::Owned(format!("\"{}\"", text.replace('"', "\"\""))) } else { Cow::Borrowed(text) }
    }
    let line = |cells: &[String]| cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join("\t");
    std::iter::once(line(columns)).chain(rows.iter().map(|r| line(r))).collect::<Vec<_>>().join("\n")
}

/// The text a cell shows: the texts in it, concatenated in order (icons and pictures add nothing; inputs and selects,
/// whose text is the user's, neither). The host does not interpret it: a cell that shows `NULL` copies as `NULL`.
pub(super) fn cell_text(cell: &Node) -> String {
    fn walk(n: &Node, out: &mut String) {
        match &n.element {
            Element::Text { text, .. } | Element::Heading { text, .. } | Element::Badge { text, .. } | Element::Banner { text, .. } => out.push_str(text),
            Element::Button { label, .. } | Element::Link { label, .. } | Element::Checkbox { label, .. } | Element::Progress { label, .. } => {
                out.push_str(label)
            }
            Element::Code { source, .. } | Element::Markdown { source } => out.push_str(source),
            Element::KeyValue { pairs } => pairs.iter().for_each(|p| {
                out.push_str(&p.name);
                out.push_str(&p.value);
            }),
            Element::EmptyState { title, text, .. } => {
                out.push_str(title);
                out.push_str(text);
            }
            _ => {}
        }
        for c in &n.children {
            walk(c, out);
        }
    }
    let mut out = String::new();
    walk(cell, &mut out);
    out
}

/// The rows of `table` that are selected, in the order the table shows them.
fn selected_rows<'a>(table: &'a Node, st: Option<&'a InputState>) -> impl Iterator<Item = &'a Node> + 'a {
    table.children.iter().filter(move |r| r.key.as_ref().is_some_and(|k| st.is_some_and(|s| s.selected.contains(k))))
}

/// The table whose row actions' menu is open: the view, the table, the row it was opened on and the actions' keys.
pub(in crate::workbench) struct RowMenu {
    view: String,
    path: KeyPath,
    row: Key,
    actions: Vec<Key>,
}

impl Workbench {
    /// The table at `path` of view `id`, with its node.
    fn ext_table_node(&self, id: &str, path: &KeyPath) -> Option<&Node> {
        self.ext_view(id)?.find(path).filter(|n| n.kind() == Kind::Table)
    }

    /// Cmd/Ctrl+C on a table: its selected rows under a header row, as tab-separated text. False when none is selected.
    pub(super) fn ext_table_copy(&mut self, id: &str, path: &KeyPath, cx: &mut Context<Self>) -> bool {
        let Some(h) = self.ext_view(id) else { return false };
        let Some(node) = self.ext_table_node(id, path) else { return false };
        let Element::Table { columns, .. } = &node.element else { return false };
        let rows: Vec<Vec<String>> = selected_rows(node, h.state.get(path)).map(|r| r.children.iter().map(cell_text).collect()).collect();
        if rows.is_empty() {
            return false;
        }
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(table_tsv(columns, &rows)));
        true
    }

    /// Cmd/Ctrl+A on a many-select table: every row, in one `select` event. False for other tables.
    pub(super) fn ext_table_select_all(&mut self, id: &str, path: &KeyPath, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(node) = self.ext_table_node(id, path) else { return false };
        if !matches!(node.element, Element::Table { selection: Selection::Many, .. }) {
            return false;
        }
        let all = node.children.iter().filter_map(|r| r.key.clone()).collect();
        self.ext_table_select(id, path, all, window, cx);
        true
    }

    /// Make `rows` the selection of the table at `path`; one `select` event when that changes it.
    fn ext_table_select(&mut self, id: &str, path: &KeyPath, rows: BTreeSet<Key>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.ext_view_mut(id).and_then(|h| h.state.get_mut(path)) else { return };
        if s.selected == rows {
            return;
        }
        s.selected = rows;
        let rows = s.selected.iter().cloned().collect();
        self.send_ext_view_event(id, UiEvent::Select { path: path.clone(), rows }, window, cx);
        cx.notify();
    }

    /// A click on the row keyed `key` of a table: it takes the keyboard row; a plain click selects the row and makes it
    /// the anchor, Cmd/Ctrl+click toggles it, and in a many-select Shift+click selects from the anchor to it (with
    /// Cmd/Ctrl, adding to the selection).
    pub(super) fn ext_table_click(&mut self, id: &str, path: &KeyPath, key: Key, m: gpui::Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.ext_view(id) else { return };
        let before = h.cursor.get(path).copied().unwrap_or(0);
        // The row where the tree has it now: a render may have landed since the frame that was clicked.
        let Some(ix) = self.ext_table_node(id, path).and_then(|n| n.children.iter().position(|r| r.key.as_ref() == Some(&key))) else { return };
        self.ext_view_move_cursor(id, path, ix, cx);
        if let Some(f) = self.ext_view(id).and_then(|h| h.focus.get(path)).cloned() {
            window.focus(&f);
        }
        let Some(h) = self.ext_view(id) else { return };
        let Some(node) = self.ext_table_node(id, path) else { return };
        let Element::Table { selection, .. } = node.element else { return };
        let toggle = m.platform || m.control;
        match selection {
            Selection::None => {}
            Selection::Many if m.shift => {
                let anchor = h.anchor.get(path).and_then(|a| node.children.iter().position(|r| r.key.as_ref() == Some(a)));
                let from = anchor.unwrap_or(before).min(node.children.len() - 1);
                let (lo, hi) = (from.min(ix), from.max(ix));
                let mut rows: BTreeSet<Key> = node.children[lo..=hi].iter().filter_map(|r| r.key.clone()).collect();
                if toggle {
                    rows.extend(h.state.get(path).map(|s| s.selected.clone()).unwrap_or_default());
                }
                self.ext_table_select(id, path, rows, window, cx);
            }
            _ => {
                if !toggle && let Some(h) = self.ext_view_mut(id) {
                    h.anchor.insert(path.clone(), key.clone());
                }
                self.ext_view_select_row(id, path.clone(), key, toggle, window, cx);
            }
        }
    }

    /// The menu of a table's row actions for row `ix`, at `at` (a right click) or else under the row (Shift+F10). The
    /// row takes the keyboard row and, unless it is selected already, becomes the selection. False when the table has
    /// no row actions.
    pub(in crate::workbench) fn ext_table_row_menu(
        &mut self,
        id: &str,
        path: &KeyPath,
        ix: usize,
        at: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(h) = self.ext_view(id) else { return false };
        let Some(node) = self.ext_table_node(id, path) else { return false };
        let Element::Table { selection, row_actions, .. } = &node.element else { return false };
        let Some(row) = node.children.get(ix).and_then(|r| r.key.clone()) else { return false };
        if row_actions.is_empty() {
            return false;
        }
        let items: Vec<MenuItem> = row_actions.iter().map(|a| MenuItem::new(&a.label)).collect();
        let actions: Vec<Key> = row_actions.iter().map(|a| a.key.clone()).collect();
        let reselect = *selection != Selection::None && !h.state.get(path).is_some_and(|s| s.selected.contains(&row));
        self.ext_view_move_cursor(id, path, ix, cx);
        if let Some(f) = self.ext_view(id).and_then(|h| h.focus.get(path)).cloned() {
            window.focus(&f);
        }
        if reselect {
            if let Some(h) = self.ext_view_mut(id) {
                h.anchor.insert(path.clone(), row.clone());
            }
            self.ext_view_select_row(id, path.clone(), row.clone(), false, window, cx);
        }
        let at = at.unwrap_or_else(|| self.ext_table_row_anchor(id, path, ix, window));
        let commands = (0..items.len()).map(MenuCmd::ExtViewRowAction).collect();
        self.cfg.exts.views.row_menu = Some(RowMenu { view: id.to_string(), path: path.clone(), row, actions });
        let target = MenuTarget { path: String::new(), is_dir: false, tab: None };
        self.show_menu(items, commands, Vec::new(), target, at, window, cx);
        true
    }

    /// Under row `ix` of the table, as last drawn (else the middle of the window).
    fn ext_table_row_anchor(&self, id: &str, path: &KeyPath, ix: usize, window: &Window) -> Point<Pixels> {
        let under_row = self.ext_view(id).and_then(|h| h.scroll.get(path)).and_then(|s| {
            let s = s.0.borrow();
            let b = s.base_handle.bounds();
            (b.size.height > px(0.)).then(|| {
                let y = b.top() + s.base_handle.offset().y + px(layout::ROW_H) * (ix + 1) as f32;
                gpui::point(b.left() + px(theme::SPACE[4]), y.clamp(b.top(), b.bottom()))
            })
        });
        under_row.unwrap_or_else(|| {
            let size = window.viewport_size();
            gpui::point(size.width / 2., size.height / 2.)
        })
    }

    /// A row action was chosen: it is for every selected row when the row the menu was opened on is selected, else for
    /// that row. Nothing is sent if the table, the row or the action is gone meanwhile.
    pub(in crate::workbench) fn ext_table_row_action_from_menu(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(RowMenu { view, path, row, actions }) = self.cfg.exts.views.row_menu.take() else { return };
        let Some(action) = actions.get(ix).cloned() else { return };
        let Some(h) = self.ext_view(&view) else { return };
        let Some(node) = self.ext_table_node(&view, &path) else { return };
        let Element::Table { row_actions, .. } = &node.element else { return };
        if !row_actions.iter().any(|a| a.key == action) || !node.children.iter().any(|r| r.key.as_ref() == Some(&row)) {
            return;
        }
        let st = h.state.get(&path);
        let rows = if st.is_some_and(|s| s.selected.contains(&row)) { selected_rows(node, st).filter_map(|r| r.key.clone()).collect() } else { vec![row] };
        self.send_ext_view_event(&view, UiEvent::RowAction { path, action, rows }, window, cx);
    }
}

/// The table's own keys; the arrows, Space and Enter are the row container's.
pub fn ext_table_keys() -> [KeyBinding; 2] {
    let table = Some(EXT_TABLE);
    [KeyBinding::new("secondary-c", CopyTableRows, table), KeyBinding::new("secondary-a", SelectAllTableRows, table)]
}

#[cfg(test)]
#[path = "ext_ui_table_tests.rs"]
mod ext_ui_table_tests;
