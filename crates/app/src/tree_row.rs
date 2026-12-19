//! Explorer: one row of the file tree (arrow, icons, name with its folders, trailing marks) and its mouse handling.

use std::sync::Arc;

use gpui::{AnyElement, Context, MouseButton, SharedString, div, prelude::*, px};

use super::{DraggedEntry, FileTree, ROW_GAP, ROW_H, ROW_PAD_L, ROW_PAD_R, TreeEvent, chain_folders};
use crate::ui::{self, Palette, c, icon, layout};

/// Width of a file's git letter.
const GIT_LETTER_W: f32 = 12.;

/// What every row drawn in one frame shares.
pub(super) struct RowFrame {
    pub(super) p: Palette,
    pub(super) focused: bool,
    /// The selected folder's hierarchy line: (column, first row, last row).
    pub(super) active: Option<(usize, usize, usize)>,
    /// The selected rows' paths: dragging a selected row drags them all.
    pub(super) marked_paths: Arc<Vec<String>>,
}

impl FileTree {
    /// Row `ix` of the visible rows.
    pub(super) fn row_element(&mut self, ix: usize, frame: &RowFrame, cx: &mut Context<Self>) -> AnyElement {
        let RowFrame { p, focused, active, ref marked_paths } = *frame;
        let row = &self.rows[ix].clone();
        let held_mark = self.nest_held_mark(row);
        let selected = self.marked.contains(&row.path);
        let bg = match (selected, focused) {
            // Selection while focused: a fill sliding toward the accent color (no border; a bright 1 px border felt harsh on every click).
            (true, true) => Some(crate::ui::focused_selection(&p)),
            (true, false) => Some(p.surface_hover),
            _ => None,
        };
        let expanded = self.row_expanded(row);
        let coverage = !row.is_dir && self.coverage_column();
        // Folder: arrow + folder icon. File: spacing the width of the arrow + icon by type. A theme without
        // folder icons puts the file's icon in the arrow's column instead, so every name in a level lines up.
        let folder_icons = crate::icon_theme::current().folder_icons();
        let lead = if row.nested_files() > 0 {
            // A file holding nested files: its arrow opens and closes them (the row itself opens the file).
            let path = row.path.clone();
            div()
                .id(("nest-toggle", ix))
                .flex_none()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.focus_handle);
                        this.toggle_nest(&path, cx);
                    }),
                )
                .child(icon(if expanded { "chevron-down" } else { "chevron-right" }, layout::ICON, p.text_muted))
                .into_any_element()
        } else if !row.is_dir {
            if folder_icons { div().w(px(layout::ICON)).flex_none().into_any_element() } else { crate::icon_theme::file_icon_el(&row.name, layout::ICON, &p) }
        } else if row.loading {
            ui::spinner(("tree-load", ix), layout::ICON, p.text_muted).into_any_element()
        } else {
            icon(if expanded { "chevron-down" } else { "chevron-right" }, layout::ICON, p.text_muted).into_any_element()
        };
        let indent = cx.global::<crate::settings::Settings>().tree_indent;
        let leading_icon = if !folder_icons && row.nested_files() == 0 {
            None
        } else if row.is_dir {
            Some(crate::icon_theme::folder_icon_el(row.name.rsplit('/').next().unwrap_or(&row.name), expanded, layout::ICON, &p))
        } else {
            Some(crate::icon_theme::file_icon_el(&row.name, layout::ICON, &p))
        };
        // The dropped item goes into the folder; if dropped on a file, into that file's folder.
        let drop_dir = if row.is_dir { row.path.clone() } else { row.path.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_string()) };
        let paths = if selected { marked_paths.clone() } else { Arc::new(vec![row.path.clone()]) };
        let name = if paths.len() > 1 { crate::i18n::tn("{} entry", "{} entries", paths.len(), &[]).into() } else { row.name.clone() };
        let drag = DraggedEntry { paths, name };
        div()
            .id(ix)
            .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
            .drag_over::<DraggedEntry>(move |s, _, _, _| s.bg(c(p.surface_active)))
            .on_drop(cx.listener({
                let drop_dir = drop_dir.clone();
                move |_, d: &DraggedEntry, _, cx| {
                    cx.emit(d.move_to(drop_dir.clone()));
                }
            }))
            .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| s.bg(c(p.surface_active)))
            .on_drop(cx.listener(move |_, d: &gpui::ExternalPaths, _, cx| {
                cx.emit(TreeEvent::DropFiles { paths: d.paths().to_vec(), to_dir: drop_dir.clone() });
            }))
            .relative()
            .child(crate::painted::probe(&self.painted, row.path.clone()))
            .w_full()
            .h(px(ROW_H))
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .pl(px(ROW_PAD_L + row.depth as f32 * indent))
            .pr(px(ROW_PAD_R))
            .whitespace_nowrap()
            .overflow_hidden()
            .when_some(bg, |d, bg| d.bg(c(bg)))
            .hover(|d| d.bg(c(p.surface_hover)))
            // Hierarchy lines: one vertical line per ancestor folder (below the arrow);
            // the selected folder's line is prominent.
            .children((0..if cx.global::<crate::settings::Settings>().tree_guides { row.depth } else { 0 }).map(|col| {
                let on = active.is_some_and(|(c0, a, b)| c0 == col && (a..=b).contains(&ix));
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(ROW_PAD_L + col as f32 * indent + layout::ICON / 2.))
                    .w(px(1.))
                    .bg(ui::ca(p.text_muted, if on { 0.6 } else { 0.16 }))
            }))
            .child(lead)
            .children(leading_icon)
            .child({
                let mark = self.git.get(&row.path).copied();
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when_some(mark, |d, m| d.text_color(c(m.color(&p))))
                    .when(mark == Some(crate::git::Mark::Deleted), |d| d.line_through())
                    // Beside the coverage column a cut name ends with an ellipsis, so it never runs into the number.
                    .when(coverage, |d| d.text_ellipsis())
                    .child(if self.filter.is_active() {
                        self.highlighted_name(&row.name, &p)
                    } else if row.chain {
                        // A compacted chain is several folders on one row: each name takes its own drops.
                        let folders = chain_folders(&row.path, &row.name);
                        let last = folders.len().saturating_sub(1);
                        // Dragging a name moves that folder (with what is inside it); a selection of
                        // several rows still moves as one from the row.
                        let own_drag = !(selected && marked_paths.len() > 1);
                        div()
                            .flex()
                            .children(folders.into_iter().enumerate().flat_map(|(i, (name, dir))| {
                                let into = dir.clone();
                                let selector = format!("tree-chain-folder:{dir}");
                                let folder = div()
                                    .id(SharedString::from(format!("chain-{ix}-{i}")))
                                    .debug_selector(move || selector)
                                    // Right-click on a name: the menu (new file, new folder…) acts on that folder.
                                    .on_mouse_down(MouseButton::Right, {
                                        let dir = dir.clone();
                                        cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            window.focus(&this.focus_handle);
                                            this.select(ix, cx);
                                            cx.emit(TreeEvent::ContextMenu { path: dir.clone(), is_dir: true, position: ev.position });
                                            cx.notify();
                                        })
                                    })
                                    .when(own_drag, |d| {
                                        let drag = DraggedEntry { paths: Arc::new(vec![dir.clone()]), name: name.clone().into() };
                                        d.on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                                    })
                                    .rounded(px(theme::radius::SM))
                                    .drag_over::<DraggedEntry>(move |s, _, _, _| s.bg(c(p.focus_ring)).text_color(c(p.text)))
                                    .on_drop(cx.listener(move |_, d: &DraggedEntry, _, cx| cx.emit(d.move_to(into.clone()))))
                                    .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| s.bg(c(p.focus_ring)).text_color(c(p.text)))
                                    .on_drop(cx.listener(move |_, d: &gpui::ExternalPaths, _, cx| {
                                        cx.emit(TreeEvent::DropFiles { paths: d.paths().to_vec(), to_dir: dir.clone() });
                                    }))
                                    .child(name)
                                    .into_any_element();
                                std::iter::once(folder).chain((i < last).then(|| div().child("/").into_any_element()))
                            }))
                            .into_any_element()
                    } else {
                        row.name.clone().into_any_element()
                    })
            })
            .when(row.nested_files() > 0, |d| {
                d.child(div().flex_none().text_size(px(crate::ui::text::XS.0)).text_color(c(p.text_muted)).child(format!("+{}", row.nested_files())))
            })
            .when_some(held_mark, |d, m| d.child(div().flex_none().mr(px(theme::SPACE[2])).size(px(7.)).rounded_full().bg(c(m.color(&p)))))
            .when(coverage, |d| d.child(self.coverage_cell(row, &p)))
            .map(|d| {
                // File: letter (M orange, N green, D red…), its place kept empty beside a coverage column so the letters
                // line up; folder: a dot meaning it contains changes.
                let path = row.path.clone();
                let letter = || div().debug_selector(move || format!("tree-git:{path}")).flex_none().w(px(GIT_LETTER_W)).text_size(px(crate::ui::text::XS.0));
                match (self.git.get(&row.path).copied(), row.is_dir) {
                    (Some(m), true) => d.child(div().flex_none().mr(px(theme::SPACE[2])).size(px(7.)).rounded_full().bg(c(m.color(&p)))),
                    (Some(m), false) => d.child(letter().text_color(c(m.color(&p))).child(m.letter())),
                    (None, _) if coverage => d.child(letter()),
                    (None, _) => d,
                }
            })
            .when_some(row.error.clone(), |d, e| d.child(div().ml_auto().text_color(c(p.danger)).child(e)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.root_selected = false;
                    window.focus(&this.focus_handle);
                    let toggle = if cfg!(target_os = "macos") { ev.modifiers.platform } else { ev.modifiers.control };
                    if toggle || ev.modifiers.shift {
                        this.select_with(ix, ev.modifiers.shift, toggle, cx);
                        return;
                    }
                    if this.marked.len() > 1 && this.rows.get(ix).is_some_and(|r| this.marked.contains(&r.path)) {
                        this.selected = Some(ix);
                        cx.notify();
                        return;
                    }
                    if ev.click_count >= 2 {
                        // Double click: make the preview permanent (don't re-open and close the folder).
                        if let Some(row) = this.rows.get(ix).filter(|r| !r.is_dir).cloned() {
                            cx.emit(TreeEvent::OpenFile { path: row.path, preview: false });
                        }
                    } else {
                        this.activate(ix, true, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.focus(&this.focus_handle);
                    if !this.rows.get(ix).is_some_and(|r| this.marked.contains(&r.path)) {
                        this.select(ix, cx);
                    } else {
                        this.selected = Some(ix);
                    }
                    let row = this.rows[ix].clone();
                    cx.emit(TreeEvent::ContextMenu { path: row.path, is_dir: row.is_dir, position: ev.position });
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}
