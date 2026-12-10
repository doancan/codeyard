//! The projects list drawn: its groups and rows, each with a full-height status stripe at the rail's edge, its glyph in the
//! same colour, and one slot at the right (the model and the commands are in `workbench_project_rail.rs`).

use std::rc::Rc;
use std::time::Duration;

use super::project_folders::{Folder, Folders, Row};
use super::rail_drag::{DropCtx, RailDrag, drag_source};
use super::rail_menu::{RailItem, more_menu, plus_menu, walk_items};
use super::*;
use crate::a11y_controls::{Control, button_on, control};

/// The list's width: room for a project name next to its status.
pub(super) const RAIL_W: f32 = 200.;
/// A row's height; rows touch, so their stripes make one gutter.
const ROW_H: f32 = 28.;
/// A group header's height.
const GROUP_H: f32 = 24.;
/// The list's header: as high as the tab bar beside it.
const HEADER_H: f32 = 40.;
/// The surface of the list's controls for assistive technology.
const SURFACE: &str = "Projects";

/// The stripe's (and the glyph's) colour: the connection while it is not up, else the status. Palette roles only, so it
/// reads on every theme.
pub(super) fn stripe_color(status: Status, link: Option<&Link>, p: &Palette) -> u32 {
    match link {
        Some(Link::Connecting) => p.text_muted,
        Some(Link::Lost(_)) => p.danger,
        None => match status {
            Status::Idle => p.text_muted,
            Status::Running => p.info,
            Status::Attention | Status::Limit => p.warning,
            Status::Failed => p.danger,
            Status::Done => p.success,
        },
    }
}

/// The row's glyph: the connection while it is not up, else the status. Always a still icon: the stripe already says it
/// runs, and an animation would redraw the window at every frame for as long as an agent works.
pub(super) fn row_glyph(status: Status, link: Option<&Link>) -> Option<&'static str> {
    match link {
        Some(Link::Connecting) => Some("loader"),
        Some(Link::Lost(_)) => Some("plug"),
        None => status.glyph(),
    }
}

/// What the one slot at the right of a row shows.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum RightSlot {
    Close,
    Muted,
    Elapsed(Duration),
    Twin(String),
    None,
}

/// The right slot, by priority: the close button under the pointer, the muted bell, the time of what runs or waits, what tells
/// a twin apart.
pub(super) fn right_slot(project: &Project, hovered: bool) -> RightSlot {
    if hovered {
        return RightSlot::Close;
    }
    if project.muted() {
        return RightSlot::Muted;
    }
    if let Some(elapsed) = project.elapsed.filter(|_| matches!(project.status, Status::Running | Status::Attention)) {
        return RightSlot::Elapsed(elapsed);
    }
    match &project.twin {
        Some(twin) => RightSlot::Twin(twin.clone()),
        None => RightSlot::None,
    }
}

/// `3:12`, `1:04:09`.
pub(super) fn clock(d: Duration) -> String {
    let s = d.as_secs();
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// The row's tooltip: name · status and time · branch and changes · path and host · what the program said · the notification
/// state · a shortcut.
pub(super) fn tooltip_text(project: &Project, notify: &str, hint: Option<&str>) -> String {
    let mut lines: Vec<String> = vec![project.name.clone()];
    lines.push(match &project.link {
        Some(Link::Connecting) => t("Connecting…").to_string(),
        Some(Link::Lost(why)) => tf("Not connected: {}", &[why]),
        None => match project.elapsed.filter(|_| matches!(project.status, Status::Running | Status::Attention)) {
            Some(elapsed) => format!("{} · {}", project.status.label(), clock(elapsed)),
            None => project.status.label().to_string(),
        },
    });
    if let Some(branch) = &project.branch {
        lines.push(match project.changes {
            0 => branch.clone(),
            n => format!("{branch} · {}", tf("{} changes", &[&n])),
        });
    }
    if let Some((_, path)) = &project.key {
        lines.push(match &project.host {
            Some(host) => format!("{} · {host}", tilde(path)),
            None => tilde(path),
        });
    }
    lines.extend(project.osc_message.clone());
    lines.push(notify.to_string());
    lines.extend(hint.map(str::to_string));
    lines.join("\n")
}

/// What the project's calls for the person do out of sight: its own *Notify When Waiting*, else the setting.
fn notify_state(mute: Mute, cx: &App) -> String {
    use super::rail_notify::NotifyMode;
    let mode = match mute {
        Mute::Off => return t("Notifications muted for this project").to_string(),
        Mute::On => NotifyMode::Always,
        Mute::Default => cx.global::<crate::settings::Settings>().terminal_system_notifications,
    };
    match mode {
        NotifyMode::Off => t("Notifications: off"),
        NotifyMode::WhenInactive => t("Notifications: while Codeyard is in the background"),
        NotifyMode::Always => t("Notifications: whenever the project is out of sight"),
    }
    .to_string()
}

/// The keys to the next project that needs you, if bound.
fn shortcut_hint(cx: &App) -> Option<String> {
    let keys = crate::commands::Command::action("", NextProjectNeedingMe).shortcut(cx)?;
    Some(tf("{}: next project that needs you", &[&keys]))
}

/// A line drawn in the list.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Drawn {
    Folder(u64),
    /// Where a folder's projects would be while none of them is open.
    Hint(u64),
    /// A host's group, whose first project is `projects[ix]`.
    Host(Option<String>, usize),
    Row(usize),
}

/// What the list draws of `arrange`'s lines: a folded group hides its projects but the current one (`me`), which stays
/// visible alone; an unfolded folder with no open project shows its hint.
pub(super) fn shown_lines(projects: &[Project], folders: &Folders, me: gpui::WindowId) -> Vec<Drawn> {
    let lines = arrange(projects, folders);
    let mut out = Vec::with_capacity(lines.len() + 1);
    let mut folded = false;
    for (at, line) in lines.iter().enumerate() {
        match line {
            Line::Folder(id) => {
                folded = folders.folder(*id).is_some_and(|f| f.folded);
                out.push(Drawn::Folder(*id));
                if !folded && !matches!(lines.get(at + 1), Some(Line::Project(_))) {
                    out.push(Drawn::Hint(*id));
                }
            }
            Line::Host(host) => {
                folded = folders.host_folded(host);
                let ix = lines[at..].iter().find_map(|l| if let Line::Project(ix) = l { Some(*ix) } else { None }).unwrap_or(0);
                out.push(Drawn::Host(host.clone(), ix));
            }
            Line::Project(ix) if !folded || projects[*ix].id == me => out.push(Drawn::Row(*ix)),
            Line::Project(_) => {}
        }
    }
    out
}

/// What a group's header (a folder of the person's, or a host's) shares: its place and size, the chevron, and folded, a stripe
/// in the colour of its most urgent project, so a folded group still says one of its projects needs you.
fn header_frame(d: gpui::Stateful<gpui::Div>, first: bool, is_folded: bool, members: &[&Project], p: &Palette) -> gpui::Stateful<gpui::Div> {
    let urgent = members.iter().filter(|q| q.status != Status::Idle || q.link.is_some()).min_by_key(|q| q.status);
    d.relative()
        .mt(px(if first { 0. } else { theme::SPACE[4] }))
        .h(px(GROUP_H))
        .rounded(px(theme::radius::SM))
        .cursor_pointer()
        .hover(|d| d.bg(c(p.surface_hover)))
        .text_size(px(text::XXS.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(c(p.text_muted))
        .when_some(urgent.filter(|_| is_folded), |d, q| {
            d.child(div().absolute().left(px(-theme::SPACE[2])).top_0().bottom_0().w(px(3.)).bg(c(stripe_color(q.status, q.link.as_ref(), p))))
        })
        .child(ui::icon(if is_folded { "chevron-right" } else { "chevron-down" }, 11., p.text_muted))
}

/// A header's count: how many of its projects wait for you, else how many it shows.
fn header_count(members: &[&Project], p: &Palette) -> impl IntoElement {
    let waiting = members.iter().filter(|q| q.status.needs_you()).count();
    tabular(div().flex_none().flex().items_center().gap(px(3.))).map(|d| {
        if waiting > 0 { d.text_color(c(p.text)).child(ui::icon("bell", 10., p.text)).child(waiting.to_string()) } else { d.child(members.len().to_string()) }
    })
}

/// Digits of one width, so a running time does not shift as it counts.
fn tabular<E: Styled>(mut e: E) -> E {
    static TNUM: std::sync::LazyLock<gpui::FontFeatures> = std::sync::LazyLock::new(|| gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])));
    e.text_style().get_or_insert_with(Default::default).font_features = Some(TNUM.clone());
    e
}

impl Workbench {
    /// The projects list at the right of the window, or nothing when it is closed.
    pub(in crate::workbench) fn project_rail(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The tick runs closed too: the notices, banners and the Dock count say a project needs you.
        self.start_rail_tick(window, cx);
        self.load_projects_state(cx);
        if self.chrome.zen.is_some() || !Self::projects_open(cx) {
            return None;
        }
        // Shared with the rows' tooltips, which build their text only when they show.
        let projects: Rc<[Project]> = self.rail_projects(window, cx).into();
        let me = window.window_handle().window_id();
        let list = div().id("project-rail-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().py(px(theme::SPACE[2]));
        let mut list = self.rail_keys(list, cx);
        let folders = cx.global::<ProjectsOpen>().folders.clone();
        let lines = shown_lines(&projects, &folders, me);
        let drops = DropCtx::new(folders.clone(), &projects);
        // The ring is on the cursor's item while the list has the keyboard (on this project when the cursor names none shown).
        let items = walk_items(&lines, &projects);
        let focused = self.chrome.rail.focus.as_ref().is_some_and(|f| f.is_focused(window));
        let cursor = self.chrome.rail.cursor.clone().filter(|c| items.contains(c)).unwrap_or(RailItem::Project(me));
        let ring = focused.then_some(cursor);
        let mut rows = Vec::with_capacity(projects.len() + 4);
        for (at, line) in lines.into_iter().enumerate() {
            let (element, item, label, expanded) = match line {
                Drawn::Folder(id) => {
                    let Some(folder) = folders.folder(id) else { continue };
                    let members: Vec<&Project> = projects.iter().filter(|q| q.folder == Some(id)).collect();
                    let mut header = Self::drop_target(self.rail_folder(folder, &members, at == 0, p, cx), Row::Folder(id), false, &drops, p, cx);
                    // A folder whose name is being edited is not dragged: a drag in the field selects its text.
                    if self.chrome.rail.renaming.as_ref().is_none_or(|r| r.id != id) {
                        header = drag_source(header, RailDrag::new(Row::Folder(id), RailItem::Folder(id), folder.name.clone()));
                    }
                    (header, RailItem::Folder(id), folder.name.clone(), Some(!folder.folded))
                }
                Drawn::Hint(id) => {
                    rows.push(Self::drop_target(Self::rail_folder_hint(id, p), Row::Folder(id), true, &drops, p, cx).into_any_element());
                    continue;
                }
                Drawn::Host(host, ix) => {
                    let members: Vec<&Project> = projects.iter().filter(|q| q.folder.is_none() && q.host == host).collect();
                    let folded = folders.host_folded(&host);
                    let label = host.clone().unwrap_or_else(|| t("This computer").to_string());
                    let header =
                        Self::drop_target(Self::rail_group(ix, &host, &members, folded, at == 0, p, cx), Row::Host(host.clone()), false, &drops, p, cx);
                    (header, RailItem::Host(host), label, Some(!folded))
                }
                Drawn::Row(ix) => {
                    let q = &projects[ix];
                    let ringed = ring.as_ref() == Some(&RailItem::Project(q.id));
                    let mut row = self.rail_row(&projects, ix, q.id == me, ringed, p, cx);
                    // A window without a folder has no place of its own to move to.
                    if let Some(key) = &q.key {
                        row = Self::drop_target(row, Row::Project(key.clone()), false, &drops, p, cx);
                        row = drag_source(row, RailDrag::new(Row::Project(key.clone()), RailItem::Project(q.id), q.name.clone()));
                    }
                    (row, RailItem::Project(q.id), format!("{}, {}", q.name, q.status.label()), None)
                }
            };
            let ringed = ring.as_ref() == Some(&item);
            rows.push(self.rail_line(element, item, label, ringed, expanded, cx));
        }
        list = list.children(rows);
        let header = self.rail_header(p, cx);
        let sash = self.rail_sash(p, cx);
        Some(
            div()
                .id("project-rail")
                .debug_selector(|| "project-rail".into())
                .relative()
                .flex_none()
                .w(px(cx.global::<ProjectsOpen>().width()))
                .h_full()
                .flex()
                .flex_col()
                .bg(c(p.surface))
                .border_l_1()
                .border_color(c(p.border))
                .child(header)
                .child(list)
                .child(sash)
                .into_any_element(),
        )
    }

    /// The list's header: its name, New Folder, "+" (open a folder, connect to a host, clone a repository) and "…" (the
    /// notifications, reopen the last projects, fold or unfold every group).
    fn rail_header(&mut self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let button =
            |id: &'static str, glyph: &'static str, label: &'static str| ui::icon_button(id, glyph, label, p).debug_selector(move || id.into()).relative();
        div()
            .debug_selector(|| "project-rail-header".into())
            .flex_none()
            .h(px(HEADER_H))
            .flex()
            .items_center()
            .gap(px(theme::SPACE[1]))
            .pl(px(theme::SPACE[4]))
            .pr(px(theme::SPACE[2]))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(text::XS.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c(p.text_muted))
                    .child(t("Projects")),
            )
            .child(
                button("project-rail-new-folder", "folder-plus", t("New Folder…"))
                    .child(button_on(cx, t(SURFACE), "new-folder".into(), t("New Folder…"), |this, window, cx| {
                        this.new_project_folder(&NewProjectFolder, window, cx)
                    }))
                    .on_click(cx.listener(|this, _, window, cx| this.new_project_folder(&NewProjectFolder, window, cx))),
            )
            .child(
                button("project-rail-add", "plus", t("Add Project…"))
                    .child(button_on(cx, t(SURFACE), "add".into(), t("Add Project…"), |this, window, cx| this.open_header_menu(true, window, cx)))
                    .on_click(cx.listener(|this, _, window, cx| this.open_header_menu(true, window, cx))),
            )
            .child(
                button("project-rail-more", "ellipsis", t("More Actions…"))
                    .child(button_on(cx, t(SURFACE), "more".into(), t("More Actions…"), |this, window, cx| this.open_header_menu(false, window, cx)))
                    .on_click(cx.listener(|this, _, window, cx| this.open_header_menu(false, window, cx))),
            )
    }

    /// The header's "+" menu (`plus`) or its "…" menu, under its button.
    fn open_header_menu(&mut self, plus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let key = if plus { "add" } else { "more" };
        let at = crate::a11y_controls::bounds_of(cx, window, SURFACE, key).map_or_else(|| gpui::point(px(0.), px(0.)), |b| b.bottom_left());
        self.show_rail_menu(if plus { plus_menu() } else { more_menu() }, RailItem::Header, at, window, cx);
    }

    /// What every header and row of the list shares: the focus ring while the cursor is on it, a right click that opens its
    /// menu, and what assistive technology reads (`label`; a group `expanded` or not) with its "More Actions…".
    fn rail_line(
        &mut self,
        element: gpui::Stateful<gpui::Div>,
        item: RailItem,
        label: String,
        ring: bool,
        expanded: Option<bool>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = *palette(cx);
        let key = item.control_key();
        let weak = cx.entity().downgrade();
        let (press, menu, right) = (item.clone(), item.clone(), item);
        let mut row =
            Control::new(t(SURFACE), key.clone(), if expanded.is_some() { accesskit::Role::Button } else { accesskit::Role::ListItem }, label.clone())
                .selected(ring)
                .on_entity(weak.clone(), move |this, window, cx| match &press {
                    RailItem::Project(id) => this.switch_to_project(*id, window, cx),
                    RailItem::Folder(id) => this.edit_folders(cx, |f| f.toggle_folder(*id)),
                    RailItem::Host(host) => this.edit_folders(cx, |f| f.toggle_host(host.clone())),
                    RailItem::Header => {}
                });
        if let Some(open) = expanded {
            row = row.expanded(open);
        }
        let more = Control::button(t(SURFACE), format!("{key}-more"), t("More Actions…"), |_, _| {})
            .description(label)
            .child_of(&key)
            .on_entity(weak, move |this, window, cx| this.open_rail_menu(menu.clone(), None, window, cx));
        element
            .when(ring, |d| d.child(div().absolute().top_0().left_0().size_full().rounded(px(theme::radius::MD)).border_2().border_color(c(p.focus_ring))))
            .child(control(row))
            .child(control(more))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.chrome.rail.cursor = Some(right.clone());
                    this.open_rail_menu(right.clone(), Some(event.position), window, cx);
                }),
            )
            .into_any_element()
    }

    /// The header of the group of `host` (this computer or an SSH host) that starts at `projects[ix]`, folded or not, with
    /// how many of its projects (`members`) wait for you (shown folded too), else how many it has.
    fn rail_group(
        ix: usize,
        host: &Option<String>,
        members: &[&Project],
        is_folded: bool,
        first: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let label: SharedString = match host {
            None => t("This computer").into(),
            Some(h) => h.clone().into(),
        };
        let key = host.clone();
        let tip: SharedString = if is_folded { t("Show the projects of this group") } else { t("Fold this group") }.into();
        div()
            .id(gpui::ElementId::Name(format!("rail-group-{ix}").into()))
            .debug_selector(|| format!("rail-group-{ix}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(theme::SPACE[2]))
            .mx(px(theme::SPACE[2]))
            .px(px(theme::SPACE[2]))
            .map(|d| header_frame(d, first, is_folded, members, p))
            .child(ui::icon(if host.is_some() { "server" } else { "monitor" }, 11., p.text_muted))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
            .child(header_count(members, p))
            .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.chrome.rail.cursor = Some(RailItem::Host(key.clone()));
                window.focus(&this.rail_focus(cx));
                this.toggle_group(key.clone(), cx);
            }))
    }

    /// The header of a folder of the person's with its open projects (`members`): a click folds it (and never switches), a double
    /// click renames it there.
    fn rail_folder(&self, folder: &Folder, members: &[&Project], first: bool, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let id = folder.id;
        let renaming = self.chrome.rail.renaming.as_ref().filter(|r| r.id == id).map(|r| r.field.clone());
        let tip: SharedString =
            format!("{} · {}", if folder.folded { t("Show the projects of this folder") } else { t("Fold this folder") }, t("double-click to rename")).into();
        let name = div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap();
        div()
            .id(gpui::ElementId::Name(format!("rail-folder-{id}").into()))
            .debug_selector(|| format!("rail-folder-{id}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(theme::SPACE[2]))
            .mx(px(theme::SPACE[2]))
            .px(px(theme::SPACE[2]))
            .map(|d| header_frame(d, first, folder.folded, members, p))
            .child(ui::icon("folder", 11., p.text_muted))
            .child(match renaming {
                Some(field) => name.text_size(px(text::XS.0)).font_weight(gpui::FontWeight::NORMAL).text_color(c(p.text)).child(field),
                None => name.child(folder.name.clone()),
            })
            .child(header_count(members, p))
            .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into())
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                // A click in its name being edited is the field's.
                if this.chrome.rail.renaming.as_ref().is_some_and(|r| r.id == id) {
                    return;
                }
                this.chrome.rail.cursor = Some(RailItem::Folder(id));
                window.focus(&this.rail_focus(cx));
                // The first click of a double click has folded it already: a double click leaves the fold as it was.
                this.edit_folders(cx, |f| f.toggle_folder(id));
                if event.click_count() == 2 {
                    this.start_folder_rename(id, window, cx);
                }
            }))
    }

    /// Where the projects of a folder would be while none of them is open.
    fn rail_folder_hint(id: u64, p: &Palette) -> gpui::Div {
        div()
            .debug_selector(move || format!("rail-folder-hint-{id}"))
            .flex()
            .flex_none()
            .items_center()
            .mx(px(theme::SPACE[2]))
            .mt(px(theme::SPACE[1]))
            .px(px(theme::SPACE[3]))
            .h(px(ROW_H - 4.))
            .rounded(px(theme::radius::MD))
            .border_1()
            .border_dashed()
            .border_color(c(p.border))
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(t("Drag projects here"))
    }

    /// One project: the stripe at the rail's edge, its glyph, its name and the right slot.
    fn rail_row(&self, projects: &Rc<[Project]>, ix: usize, current: bool, ring: bool, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let project = &projects[ix];
        let id = project.id;
        let status = project.status;
        let color = stripe_color(status, project.link.as_ref(), p);
        let glyph = row_glyph(status, project.link.as_ref()).map(|g| ui::icon(g, 12., color));
        let badge = div().size(px(14.)).flex_none().flex().items_center().justify_center().children(glyph);
        // Under the pointer, or under the keyboard's cursor.
        let slot = match right_slot(project, ring || self.chrome.rail.hovered == Some(id)) {
            RightSlot::Close => Some(
                div()
                    .id(gpui::ElementId::Name(format!("rail-close-{}", id.as_u64()).into()))
                    .relative()
                    .child(control(
                        Control::button(t(SURFACE), format!("row-{}-close", id.as_u64()), t("Close Project"), |_, _| {})
                            .description(project.name.clone())
                            .on_entity(cx.entity().downgrade(), move |this, window, cx| this.rail_close(id, window, cx)),
                    ))
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::radius::SM))
                    .hover(|d| d.bg(c(p.surface_active)))
                    .child(ui::icon("x", 12., p.text_muted))
                    .tooltip(|_, cx| cx.new(|_| crate::workbench::Tooltip(t("Close Project").into())).into())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.rail_close(id, window, cx);
                    }))
                    .into_any_element(),
            ),
            RightSlot::Muted => Some(ui::icon("bell-off", 12., p.text_muted).into_any_element()),
            RightSlot::Elapsed(elapsed) => Some(tabular(div().text_size(px(text::XS.0)).text_color(c(p.text_muted))).child(clock(elapsed)).into_any_element()),
            RightSlot::Twin(twin) => Some(
                div()
                    .max_w(px(56.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(text::XS.0))
                    .text_color(c(p.text_muted))
                    .child(twin)
                    .into_any_element(),
            ),
            RightSlot::None => None,
        };
        // After the name: the host of a name another group has too. Two of one group are told apart by the right slot's twin hint
        // (branch or parent folder), so the parent folder is not said twice.
        let detail = if project.twin.is_some() { host_detail(project, projects) } else { row_detail(project, projects) };
        let tip_rows = projects.clone();
        div()
            .id(gpui::ElementId::Name(format!("rail-row-{}", id.as_u64()).into()))
            .debug_selector(|| format!("rail-row-{}", id.as_u64()))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .mx(px(theme::SPACE[2]))
            .px(px(theme::SPACE[3]))
            .h(px(ROW_H))
            .rounded(px(theme::radius::MD))
            .cursor_pointer()
            .text_size(px(text::SM.0))
            .text_color(c(if current || status.needs_you() { p.text } else { p.text_muted }))
            .when(status.needs_you(), |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
            .when(current, |d| d.bg(c(p.surface_active)))
            .when(!current, |d| d.hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text))))
            // The status stripe at the rail's edge, the full height of the row; wider for the current project, so it is not
            // told by the background alone.
            .child(div().absolute().left(px(-theme::SPACE[2])).top_0().bottom_0().w(px(if current { 5. } else { 3. })).bg(c(color)))
            .child(badge)
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(project.name.clone()))
            // Shrinks before the name and the right slot do, so the elapsed time and the close button never lose their place.
            .when_some(detail, |d, detail| {
                d.child(
                    div()
                        .flex_shrink()
                        .min_w_0()
                        .max_w(px(72.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(text::XS.0))
                        .text_color(c(p.text_muted))
                        .child(detail),
                )
            })
            .child(div().flex_none().min_w(px(16.)).h(px(16.)).flex().items_center().justify_end().children(slot))
            // Built when it shows, not at every frame.
            .tooltip(move |_, cx| {
                let project = &tip_rows[ix];
                let text = tooltip_text(project, &notify_state(project.mute, cx), shortcut_hint(cx).as_deref());
                cx.new(|_| crate::workbench::Tooltip(text.into())).into()
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let rail = &mut this.chrome.rail;
                let now = match *hovered {
                    true => Some(id),
                    false if rail.hovered == Some(id) => None,
                    false => return,
                };
                if rail.hovered != now {
                    rail.hovered = now;
                    cx.notify();
                }
            }))
            // On the click, not the press, so a drag never switches.
            .on_click(cx.listener(move |this, _, window, cx| {
                if id != window.window_handle().window_id() {
                    this.switch_to_project(id, window, cx);
                }
            }))
    }
}
