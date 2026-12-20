//! The projects list by the pointer: a project or a folder dragged to a new place (`project_folders::Folders::drop_spot` says
//! where it may land: a 2px `accent` line where it goes between rows, a `selection` fill with an `accent` border on a folder or
//! group it goes into, nothing where it may not go), and the list's left edge dragged to its width (a double click sets it back).

use std::rc::Rc;

use super::project_folders::{Folders, ProjectKey, Row, Spot};
use super::rail_menu::RailItem;
use super::*;

/// The narrowest and widest the list is dragged to.
pub(super) const MIN_W: f32 = 160.;
pub(super) const MAX_W: f32 = 360.;

pub(super) fn clamp_width(w: f32) -> f32 {
    w.clamp(MIN_W, MAX_W)
}

/// A header or row of the list being dragged: what it is to the folders, what the cursor is on once it lands, and its name for
/// the ghost under the pointer.
#[derive(Clone)]
pub(super) struct RailDrag {
    pub(super) row: Row,
    item: RailItem,
    name: SharedString,
}

impl RailDrag {
    pub(super) fn new(row: Row, item: RailItem, name: impl Into<SharedString>) -> Self {
        Self { row, item, name: name.into() }
    }
}

impl Render for RailDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *palette(cx);
        div()
            .px(px(theme::SPACE[4]))
            .py(px(theme::SPACE[1]))
            .rounded(px(theme::radius::MD))
            .bg(c(p.surface_raised))
            .opacity(0.85)
            .border_1()
            .border_color(c(p.border))
            .text_size(px(text::SM.0))
            .text_color(c(p.text))
            .whitespace_nowrap()
            .child(self.name.clone())
    }
}

/// What every drop target of one frame of the list reads: the folders and the open projects' keys as drawn.
#[derive(Clone)]
pub(super) struct DropCtx {
    folders: Rc<Folders>,
    open: Rc<[ProjectKey]>,
}

impl DropCtx {
    pub(super) fn new(folders: Folders, projects: &[Project]) -> Self {
        let mut by_opening: Vec<&Project> = projects.iter().collect();
        by_opening.sort_by_key(|p| p.opened);
        Self { folders: Rc::new(folders), open: by_opening.into_iter().filter_map(|p| p.key.clone()).collect() }
    }

    /// Where a drag lands on `target`; on a folder's hint row only into the folder.
    fn spot(&self, drag: &RailDrag, target: &Row, hint: bool) -> Option<Spot> {
        self.folders.drop_spot(&drag.row, target, &self.open).filter(|s| !hint || *s == Spot::Into)
    }
}

/// The name of the group a drop target's marks show with (one per target drawn).
fn drop_group(target: &Row, hint: bool) -> SharedString {
    let name = match target {
        Row::Folder(id) => format!("rail-drop-folder-{id}"),
        Row::Host(host) => format!("rail-drop-host-{}", host.as_deref().unwrap_or("")),
        Row::Project((host, path)) => format!("rail-drop-project-{}-{path}", host.as_deref().unwrap_or("")),
    };
    if hint { format!("{name}-hint").into() } else { name.into() }
}

/// `e` dragged as `drag`.
pub(super) fn drag_source(e: gpui::Stateful<gpui::Div>, drag: RailDrag) -> gpui::Stateful<gpui::Div> {
    e.on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
}

impl Workbench {
    /// `e` as the place a header or row dropped on `target` lands (`hint`: a folder's hint row, which only takes projects).
    /// What shows where it lands is drawn over it (a line at its top or bottom, a border around it), so nothing in it moves.
    pub(super) fn drop_target<E: InteractiveElement + ParentElement + Styled>(
        e: E,
        target: Row,
        hint: bool,
        ctx: &DropCtx,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> E {
        let (accent, selection) = (c(p.accent), c(p.selection));
        // Cover half the gap on each side, so dropping between two rows works too.
        if matches!(target, Row::Project(_)) {
            let zone = |edge: Spot| {
                let (check, on, target) = (ctx.clone(), target.clone(), target.clone());
                let gap = px(-super::rail_view::ROW_SPACE / 2.);
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .map(|d| if edge == Spot::Before { d.top(gap).bottom(gpui::relative(0.5)) } else { d.top(gpui::relative(0.5)).bottom(gap) })
                    .can_drop(move |d, _, _| d.downcast_ref::<RailDrag>().is_some_and(|d| check.spot(d, &on, false).is_some()))
                    .drag_over::<RailDrag>(move |s, _, _, _| if edge == Spot::Before { s.border_t_2() } else { s.border_b_2() }.border_color(accent))
                    .on_drop(cx.listener(move |this, d: &RailDrag, window, cx| this.rail_drop(d, &target, Some(edge), window, cx)))
            };
            return e.child(zone(Spot::Before)).child(zone(Spot::After));
        }
        let group = drop_group(&target, hint);
        // Shown while a drag that lands at `spot` is over the target (each mark tests its own spot).
        let mark = |spot: Spot, d: gpui::Div| {
            let (ctx, target) = (ctx.clone(), target.clone());
            d.absolute().can_drop(move |d, _, _| d.downcast_ref::<RailDrag>().is_some_and(|d| ctx.spot(d, &target, hint) == Some(spot)))
        };
        let line = |spot: Spot| {
            mark(spot, div().left_0().right_0().h(px(2.)).map(|d| if spot == Spot::Before { d.top_0() } else { d.bottom_0() }))
                .group_drag_over::<RailDrag>(group.clone(), move |s| s.bg(accent))
        };
        let border = mark(Spot::Into, div().top_0().left_0().size_full().rounded(px(theme::radius::MD)).border_1().border_color(gpui::transparent_black()))
            .group_drag_over::<RailDrag>(group.clone(), move |s| s.border_color(accent));
        let (style_ctx, style_target) = (ctx.clone(), target.clone());
        let (test_ctx, test_target) = (ctx.clone(), target.clone());
        e.group(group.clone())
            .child(line(Spot::Before))
            .child(line(Spot::After))
            .child(border)
            .drag_over::<RailDrag>(move |s, d, _, _| match style_ctx.spot(d, &style_target, hint) {
                Some(Spot::Into) => s.bg(selection),
                _ => s,
            })
            .can_drop(move |d, _, _| d.downcast_ref::<RailDrag>().is_some_and(|d| test_ctx.spot(d, &test_target, hint).is_some()))
            .on_drop(cx.listener(move |this, d: &RailDrag, window, cx| this.rail_drop(d, &target, None, window, cx)))
    }

    /// `drag` let go on `target`: it moves there, and the list's cursor goes with it.
    fn rail_drop(&mut self, drag: &RailDrag, target: &Row, edge: Option<Spot>, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_keys(window, cx);
        if self.edit_folders(cx, |f| f.drop_at(&drag.row, target, &open, edge)) {
            self.chrome.rail.cursor = Some(drag.item.clone());
            self.rail_scroll_to_cursor(window, cx);
        }
        cx.notify();
    }

    /// The list's left edge: it drags the list's width.
    pub(super) fn rail_sash(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div()
            .id("project-rail-sash")
            .debug_selector(|| "project-rail-sash".into())
            .absolute()
            .occlude()
            .left(px(-layout::SASH / 2.))
            .top_0()
            .bottom_0()
            .w(px(layout::SASH))
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .child(crate::ui_sash::highlight(p.accent, self.chrome.rail.resizing))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    // A double click sets the width back to the default.
                    if event.click_count >= 2 {
                        return this.reset_rail_width(cx);
                    }
                    this.chrome.rail.resizing = true;
                    cx.notify();
                }),
            )
    }

    /// The list's width back to the default, in every window and for the next start.
    fn reset_rail_width(&mut self, cx: &mut Context<Self>) {
        self.chrome.rail.resizing = false;
        self.load_projects_state(cx);
        cx.global_mut::<ProjectsOpen>().width = 0.;
        if let Some(s) = &self.persist.state {
            if let Err(e) = s.set(WIDTH_KEY, "0") {
                self.persist_failed(crate::workbench::notifications_glue::failures::Area::Layout, &e);
            }
        }
        cx.refresh_windows();
    }

    /// The pointer at `x` while the list's edge is dragged: the list reaches from there to the window's right edge (`total`).
    pub(in crate::workbench) fn rail_resize_to(&mut self, x: f32, total: f32, cx: &mut Context<Self>) {
        if !self.chrome.rail.resizing {
            return;
        }
        self.load_projects_state(cx);
        cx.global_mut::<ProjectsOpen>().width = clamp_width(total - x);
        cx.notify();
    }

    /// The list's edge let go: its width is kept for every window and the next start.
    pub(in crate::workbench) fn finish_rail_resize(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.chrome.rail.resizing) {
            return;
        }
        let width = cx.try_global::<ProjectsOpen>().map_or(rail_view::RAIL_W, ProjectsOpen::width);
        if let Some(s) = &self.persist.state {
            if let Err(e) = s.set(WIDTH_KEY, &format!("{width:.0}")) {
                self.persist_failed(crate::workbench::notifications_glue::failures::Area::Layout, &e);
            }
        }
        cx.notify();
    }
}
