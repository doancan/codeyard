//! The projects list drawn: its groups and rows, each with a short status pill inside its left edge while it needs a look,
//! its glyph in the same colour, and one slot at the right (the model and the commands are in `workbench_project_rail.rs`).

use std::rc::Rc;

use super::project_folders::{Folder, Folders, Row};
use super::rail_drag::{DropCtx, RailDrag, drag_source};
use super::rail_menu::{RailItem, more_menu, on_host_label, plus_menu, walk_items};
use super::*;
use crate::a11y_controls::{Control, button_on, control, press_on};

/// The list's width: room for a project name next to its status.
pub(super) const RAIL_W: f32 = 200.;
/// A row's height; rows touch (their pills are shorter, so pills never do).
const ROW_H: f32 = 28.;
/// A group header's height.
const GROUP_H: f32 = 24.;
/// The room at the list's left and right edges: a row and a header start this far in, so the focus ring has its place
/// outside them.
const GUTTER: f32 = theme::SPACE[4];
/// The narrowest a project's name gets: what tells it apart shrinks first.
const NAME_MIN: f32 = 64.;
/// The close button's target, a square (its icon is 12 px).
const CLOSE_HIT: f32 = 22.;
/// The focus ring: a line this wide, this far outside the item it is on.
const RING_W: f32 = 2.;
const RING_GAP: f32 = 2.;
/// What the ring reads at against the list and the rows it may touch (a part of the interface, WCAG 1.4.11).
const RING_CONTRAST: f64 = 3.;
/// The list's header: as high as the tab bar beside it.
const HEADER_H: f32 = 40.;
/// The surface of the list's controls for assistive technology.
const SURFACE: &str = "Projects";

/// The pill's (and the glyph's) colour: the connection while it is not up, else the status. Palette roles only, so it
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

/// The row's glyph: the connection while it is not up, else the status; while it runs, the turning sign, which draws the
/// window again only at its steps (`turn_rail_spinners`).
pub(super) fn row_glyph(status: Status, link: Option<&Link>) -> Option<RowSign> {
    match link {
        Some(Link::Connecting) => Some(RowSign::Icon("circle-dashed")),
        Some(Link::Lost(_)) => Some(RowSign::Icon("plug")),
        None if status == Status::Running => Some(RowSign::Running),
        None => status.glyph().map(RowSign::Icon),
    }
}

/// The running sign's size, in the 14 px slot of a row's sign.
const RUNNING_SIZE: f32 = 12.;

/// What a row shows before its name: an icon, or while it runs the turning activity sign (`ui::activity_spinner`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowSign {
    Icon(&'static str),
    Running,
}

/// What the one slot at the right of a row shows.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum RightSlot {
    Close,
    Muted,
    Twin(String),
    None,
}

/// The right slot, by priority: the close button under the pointer, the muted bell, what tells a twin apart.
pub(super) fn right_slot(project: &Project, hovered: bool) -> RightSlot {
    if hovered {
        return RightSlot::Close;
    }
    if project.muted() {
        return RightSlot::Muted;
    }
    match &project.twin {
        Some(twin) => RightSlot::Twin(twin.clone()),
        None => RightSlot::None,
    }
}

/// The row's tooltip: name · status · branch and changes · path and host · what the program said · the notification
/// state · a shortcut.
pub(super) fn tooltip_text(project: &Project, notify: &str, hint: Option<&str>) -> String {
    let mut lines: Vec<String> = vec![project.name.clone()];
    if let Some(tech) = project.technology {
        lines.push(tech.name.to_owned());
    }
    lines.push(match &project.link {
        Some(Link::Connecting) => t("Connecting…").to_string(),
        // "Connection lost: …" says it already (in the language it was said in); anything else (a connection that never came up)
        // gets the prefix.
        Some(Link::Lost(why)) if [tf("Connection lost: {}", &[&""]), "Connection lost: ".to_string()].iter().any(|said| why.starts_with(said.as_str())) => {
            why.clone()
        }
        Some(Link::Lost(why)) => tf("Not connected: {}", &[why]),
        None => project.status.label().to_string(),
    });
    if let Some(branch) = &project.branch {
        lines.push(match project.changes {
            0 => branch.clone(),
            n => format!("{branch} · {}", tf("{} changes", &[&n])),
        });
    }
    if !project.sync.is_empty() {
        lines.push(project.sync.clone());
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

/// What a screen reader says of a row: its name, what tells it apart (`hint`), the state of its connection while it is not up
/// (else its status), and whether it is the project on screen.
pub(super) fn row_label(project: &Project, hint: Option<&str>, current: bool) -> String {
    let state: String = match &project.link {
        Some(Link::Connecting) => t("Connecting…").to_string(),
        Some(Link::Lost(_)) => t("Connection lost").to_string(),
        None => project.status.label().to_string(),
    };
    let mut parts = vec![project.name.clone()];
    parts.extend(hint.map(str::to_string));
    parts.extend(project.technology.map(|tech| tech.name.to_string()));
    if let Some(branch) = &project.branch {
        parts.push(branch.clone());
        if project.changes > 0 {
            parts.push(tf("{} changes", &[&project.changes]));
        }
        if !project.sync.is_empty() {
            parts.push(project.sync.clone());
        }
    }
    parts.push(state);
    if current {
        parts.push(t("current project").to_string());
    }
    parts.join(", ")
}

/// What follows the name of a row: the host of a name another group has too, or (for one of two of a group with that name,
/// told apart by the right slot's twin hint) nothing more, so the parent folder is not said twice.
fn row_detail_shown(project: &Project, all: &[Project]) -> Option<String> {
    if project.twin.is_some() { host_detail(project, all) } else { row_detail(project, all) }
}

/// A group header's tooltip: its whole name (cut short in the list when it is long), then what a click does.
pub(super) fn header_tip(name: &str, folded: bool, renames: bool) -> String {
    let fold = if folded { t("Show the projects of this group") } else { t("Fold this group") };
    if renames { format!("{name}\n{fold} · {}", t("double-click to rename")) } else { format!("{name}\n{fold}") }
}

/// The focus ring's colour: the theme's own where it reads at `RING_CONTRAST` against the list and its hovered and current
/// rows, else that colour moved toward the text colour until it does.
pub(super) fn ring_color(p: &Palette) -> u32 {
    let reads = |ring: u32| [p.surface, p.surface_hover, p.surface_active].iter().all(|back| theme::themes::contrast(ring, *back) >= RING_CONTRAST);
    (0..=10).map(|step| ui::mix(p.focus_ring, p.text, step as f32 / 10.)).find(|ring| reads(*ring)).unwrap_or(p.text)
}

fn row_height(project: &Project, layout: rail_layout::Layout) -> f32 {
    if layout.icons {
        36.
    } else if !layout.detailed() {
        24.
    } else if project.branch.is_some() {
        44.
    } else {
        ROW_H
    }
}

/// This stripe sits in the gutter, outside the row's own status and focus indicators.
fn host_stripe(color: u32) -> gpui::Div {
    div().absolute().left(px(-4.)).top_0().bottom_0().w(px(2.)).bg(c(color))
}

/// Where line `at` of `lines` is drawn in the list, as the list lays them out: its top (from the list's top) and its height.
fn line_box(lines: &[Drawn], projects: &[Project], at: usize, layout: rail_layout::Layout) -> (f32, f32) {
    let mut top = theme::SPACE[2];
    for (ix, line) in lines.iter().enumerate() {
        let (margin, height) = match line {
            Drawn::Folder(_) | Drawn::Host(..) => (if ix == 0 { 0. } else { theme::SPACE[4] }, GROUP_H),
            Drawn::Hint(_) => (theme::SPACE[1], ROW_H - 4.),
            Drawn::Row(row) => (0., row_height(&projects[*row], layout)),
        };
        if ix == at {
            return (top + margin, height);
        }
        top += margin + height;
    }
    (top, 0.)
}

/// The focus ring around the line drawn at `top` with `height`: a 2 px line 2 px outside it, over the lines next to it.
fn focus_ring(top: f32, height: f32, p: &Palette) -> gpui::Div {
    let out = RING_W + RING_GAP;
    div()
        .debug_selector(|| "project-rail-ring".into())
        .absolute()
        .top(px(top - out))
        .h(px(height + 2. * out))
        .left(px(GUTTER - out))
        .right(px(GUTTER - out))
        .rounded(px(theme::radius::MD + out))
        .border_2()
        .border_color(c(ring_color(p)))
}

/// The colour of a row's status pill: none while idle or while its connection is being made (its glyph says that), else the
/// colour of what needs a look.
pub(super) fn status_pill(status: Status, link: Option<&Link>, p: &Palette) -> Option<u32> {
    match (link, status) {
        (Some(Link::Connecting), _) | (None, Status::Idle) => None,
        _ => Some(stripe_color(status, link, p)),
    }
}

/// The width and height of a status pill, inside a line `line_h` high (centred, short of its top and bottom).
const PILL_W: f32 = 3.;
const PILL_H: f32 = 14.;
/// How far a pill is inside its line's left edge.
const PILL_LEFT: f32 = 3.;

/// A status pill in `color`, at the left of a line `line_h` high, inside it.
fn pill(line_h: f32, color: u32) -> gpui::Div {
    let h = PILL_H.min(line_h - 2. * theme::SPACE[3]);
    div().absolute().left(px(PILL_LEFT)).top(px((line_h - h) / 2.)).w(px(PILL_W)).h(px(h)).rounded(px(theme::radius::SM / 2.)).bg(c(color))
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
    drawn_lines(&arrange(projects, folders), projects, folders, me)
}

/// What the list draws of `lines` (`arrange`'s for `projects` with `folders`): see `shown_lines`.
fn drawn_lines(lines: &[Line], projects: &[Project], folders: &Folders, me: gpui::WindowId) -> Vec<Drawn> {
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

/// What a group's header (a folder of the person's, or a host's) shares: its place and size, the chevron, and folded, a pill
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
        .when_some(urgent.filter(|_| is_folded).and_then(|q| status_pill(q.status, q.link.as_ref(), p)), |d, color| d.child(pill(GROUP_H, color)))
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
        // From what was read of every window (`rail_view_model`), not read again at every frame. Shared with the rows' tooltips,
        // which build their text only when they show.
        let (projects, folders, lines) = self.rail_view_model(window, cx);
        let projects: Rc<[Project]> = projects.into();
        let me = window.window_handle().window_id();
        let list = div().id("project-rail-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().py(px(theme::SPACE[2]));
        let mut list = self.rail_keys(list, cx);
        let lines = drawn_lines(&lines, &projects, &folders, me);
        let drops = DropCtx::new(folders.clone(), &projects);
        // The ring is on the cursor's item while the list has the keyboard (on this project when the cursor names none shown).
        let items = walk_items(&lines, &projects);
        let cursor = self.chrome.rail.cursor.clone().filter(|c| items.contains(c)).unwrap_or(RailItem::Project(me));
        // The screen reader's focus is on the cursor's item while the list has the keyboard; the ring only when keys were used.
        let focus = self.rail_has_keys(window).then(|| self.rail_focus(cx));
        let ring = self.rail_ring_shown(window, cx).then(|| cursor.clone());
        let ring_at = ring.as_ref().and_then(|item| items.iter().position(|i| i == item)).and_then(|walked| {
            // Its place among the lines drawn (the hints are not walked).
            lines.iter().enumerate().filter(|(_, l)| !matches!(l, Drawn::Hint(_))).nth(walked).map(|(at, _)| at)
        });
        let layout = cx.global::<ProjectsOpen>().layout;
        let ring_box = ring_at.map(|at| line_box(&lines, &projects, at, layout));
        let mut stripe = None;
        let mut rows = Vec::with_capacity(projects.len() + 5);
        // A running row's sign is drawn: the list draws again at its next step.
        let mut turning = false;
        for (at, line) in lines.into_iter().enumerate() {
            let (element, item, label, expanded) = match line {
                Drawn::Folder(id) => {
                    stripe = None;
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
                    rows.push(Self::drop_target(Self::rail_folder_hint(id, layout.icons, p), Row::Folder(id), true, &drops, p, cx).into_any_element());
                    continue;
                }
                Drawn::Host(host, _) => {
                    let members: Vec<&Project> = projects.iter().filter(|q| q.folder.is_none() && q.host == host).collect();
                    let folded = folders.host_folded(&host);
                    let summary = host.as_deref().map(|h| super::rail_appearance::host_summary(h, &members, &folders, p));
                    stripe = summary.as_ref().map(|s| s.stripe);
                    let label = summary.as_ref().map(|s| s.description.clone()).unwrap_or_else(|| t("This computer").to_string());
                    let group = Self::rail_group(&host, &members, summary, folded, at == 0, self.menu.is_none(), p, cx)
                        .when_some(stripe, |d, color| d.child(host_stripe(color).debug_selector(|| "rail-host-stripe".into())));
                    let header = Self::drop_target(group, Row::Host(host.clone()), false, &drops, p, cx);
                    (header, RailItem::Host(host), label, Some(!folded))
                }
                Drawn::Row(ix) => {
                    let q = &projects[ix];
                    turning |= row_glyph(q.status, q.link.as_ref()) == Some(RowSign::Running);
                    let ringed = ring.as_ref() == Some(&RailItem::Project(q.id));
                    let detail = row_detail_shown(q, &projects);
                    let hints: Vec<String> = detail.clone().into_iter().chain(q.twin.clone()).collect();
                    let mut row = self.rail_row(&projects, ix, detail, q.id == me, ringed, p, cx).when_some(stripe, |d, color| d.child(host_stripe(color)));
                    let label = row_label(q, (!hints.is_empty()).then(|| hints.join(", ")).as_deref(), q.id == me);
                    // A window without a folder has no place of its own to move to.
                    if let Some(key) = &q.key {
                        row = Self::drop_target(row, Row::Project(key.clone()), false, &drops, p, cx);
                        row = drag_source(row, RailDrag::new(Row::Project(key.clone()), RailItem::Project(q.id), q.name.clone()));
                    }
                    (row, RailItem::Project(q.id), label, None)
                }
            };
            let current = item == RailItem::Project(me);
            let focus = focus.clone().filter(|_| item == cursor);
            rows.push(self.rail_line(element, item, label, current, focus, expanded, cx));
        }
        if turning {
            self.turn_rail_spinners(cx);
        }
        list = list.relative().children(rows).children(ring_box.map(|(top, height)| focus_ring(top, height, p)));
        let drop_color = p.surface_active;
        let header = self.rail_header(p, cx);
        let sash = (!layout.icons).then(|| self.rail_sash(p, cx));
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
                .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| s.bg(c(drop_color)))
                .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                    cx.stop_propagation();
                    this.rail_drop_paths(paths.paths(), window, cx);
                }))
                .child(header)
                .child(list)
                .children(sash)
                .into_any_element(),
        )
    }

    /// Draws the window again at the running signs' next step (`ui::until_next_spinner_step`), once however many turn; nothing with reduced
    /// motion, where they stand still. Asked again by each drawing that shows one, so it stops with the last.
    fn turn_rail_spinners(&mut self, cx: &mut Context<Self>) {
        if self.chrome.rail.spin.is_some() || crate::system_prefs::reduce_motion(cx) {
            return;
        }
        let wait = ui::until_next_spinner_step(cx);
        self.chrome.rail.spin = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                this.chrome.rail.spin = None;
                cx.notify();
            })
            .ok();
        }));
    }

    /// The header actions form a vertical toolbar when only icons are visible.
    fn rail_header(&mut self, p: &Palette, cx: &mut Context<Self>) -> gpui::Div {
        let button =
            |id: &'static str, glyph: &'static str, label: &'static str| ui::icon_button(id, glyph, label, p).debug_selector(move || id.into()).relative();
        let state = cx.global::<ProjectsOpen>();
        let icons = state.layout.icons;
        let show_title = state.width() >= 192.;
        let (chevron, label) = if icons { ("chevron-left", t("Expand Projects")) } else { ("chevron-right", t("Collapse Projects")) };
        div()
            .debug_selector(|| "project-rail-header".into())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[1]))
            .when(icons, |d| d.flex_col().py(px(6.)).border_b_1().border_color(c(p.border)))
            .when(!icons, |d| d.h(px(HEADER_H)).px(px(theme::SPACE[2])).justify_between())
            .child(
                button("project-rail-collapse", chevron, label)
                    .child(button_on(cx, t(SURFACE), "collapse-projects".into(), label, |this, w, cx| this.toggle_project_icons(&ToggleProjectIcons, w, cx)))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_project_icons(&ToggleProjectIcons, w, cx))),
            )
            .when(show_title, |d| {
                d.child(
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
            })
            .child(
                button("project-rail-search", "search", t("Search projects…"))
                    .child(button_on(cx, t(SURFACE), "search-projects".into(), t("Search projects…"), |this, w, cx| {
                        this.search_projects(&SearchProjects, w, cx)
                    }))
                    .on_click(cx.listener(|this, _, w, cx| this.search_projects(&SearchProjects, w, cx))),
            )
            .child(
                button("project-rail-new-folder", "list-plus", t("New Group…"))
                    .child(button_on(cx, t(SURFACE), "new-folder".into(), t("New Group…"), |this, window, cx| {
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
        let menu = if plus {
            let recents = !self.recent_lines(window, cx).is_empty();
            plus_menu(self.host_alias().as_deref(), recents)
        } else {
            more_menu(cx.global::<ProjectsOpen>().layout)
        };
        self.show_rail_menu(menu, RailItem::Header, at, window, cx);
    }

    /// What every header and row of the list shares: a right click that opens its menu, and what assistive technology reads
    /// (`label`; the project on screen `current`, a group `expanded` or not; `focus` on the cursor's item while the list has the
    /// keyboard) with its "More Actions…".
    #[allow(clippy::too_many_arguments)]
    fn rail_line(
        &mut self,
        element: gpui::Stateful<gpui::Div>,
        item: RailItem,
        label: String,
        current: bool,
        focus: Option<gpui::FocusHandle>,
        expanded: Option<bool>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = item.control_key();
        let weak = cx.entity().downgrade();
        let (press, menu, right) = (item.clone(), item.clone(), item);
        let mut row =
            Control::new(t(SURFACE), key.clone(), if expanded.is_some() { accesskit::Role::Button } else { accesskit::Role::ListItem }, label.clone())
                .selected(current)
                .on_entity(weak.clone(), move |this, window, cx| match &press {
                    RailItem::Project(id) => this.switch_to_project(*id, window, cx),
                    RailItem::Folder(id) => this.edit_folders(cx, |f| f.toggle_folder(*id)),
                    RailItem::Host(host) => this.edit_folders(cx, |f| f.toggle_host(host.clone())),
                    RailItem::Header => {}
                });
        if let Some(open) = expanded {
            row = row.expanded(open);
        }
        if let Some(focus) = focus {
            row = row.focus(focus);
        }
        let more = Control::button(t(SURFACE), format!("{key}-more"), t("More Actions…"), |_, _| {})
            .description(label)
            .child_of(&key)
            .on_entity(weak, move |this, window, cx| this.open_rail_menu(menu.clone(), None, window, cx));
        element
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

    /// The header of the group of `host` (this computer or an SSH host), folded or not, with how many of its projects
    /// (`members`) wait for you (shown folded too), else how many it has.
    #[allow(clippy::too_many_arguments)]
    fn rail_group(
        host: &Option<String>,
        members: &[&Project],
        summary: Option<super::rail_appearance::HostSummary>,
        is_folded: bool,
        first: bool,
        tips: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let label = summary.as_ref().map_or_else(|| t("This computer").to_string(), |s| s.label.clone());
        let tip: SharedString = header_tip(summary.as_ref().map_or(&label, |s| &s.description), is_folded, false).into();
        let key = host.clone();
        let icons = cx.global::<ProjectsOpen>().layout.icons;
        let tint = summary.as_ref().map_or(p.text_muted, |s| s.tint);
        let latency = summary.as_ref().and_then(|s| s.latency.clone()).filter(|_| cx.global::<ProjectsOpen>().width() >= 195.);
        // By its host, so it keeps its place in the element tree (and its hover) when the groups are reordered.
        let id = match host {
            None => "rail-group-host".to_string(),
            Some(alias) => format!("rail-group-host-{alias}"),
        };
        let connected = host.as_deref().filter(|_| !icons && members.iter().any(|p| p.link.is_none()));
        let host_button = |alias: &str, key: &str, label: String, glyph: &'static str, command: super::rail_menu::RailCmd| {
            let item = RailItem::Host(Some(alias.to_owned()));
            let action = Control::button(t(SURFACE), format!("{key}-host-{alias}"), label.clone(), |_, _| {}).child_of(&item.control_key());
            let id = format!("rail-host-{key}-{alias}");
            let button = div()
                .id(gpui::ElementId::Name(id.clone().into()))
                .debug_selector(move || id.clone())
                .size(px(22.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(theme::radius::SM))
                .hover(|d| d.bg(c(p.surface_active)))
                .child(ui::icon(glyph, 14., p.text_muted))
                .when(tips, |d| d.tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(label.clone().into())).into()));
            press_on(button, action, cx, move |this, window, cx| {
                cx.stop_propagation();
                let projects = this.rail_projects(window, cx);
                this.rail_host_action(&item, &projects, command, window, cx);
            })
        };
        let terminal = connected
            .filter(|_| cx.global::<ProjectsOpen>().width() >= 240.)
            .map(|alias| host_button(alias, "terminal", t("New Terminal").into(), "terminal", super::rail_menu::RailCmd::HostTerminal));
        let add = connected.map(|alias| host_button(alias, "add", on_host_label(alias), "plus", super::rail_menu::RailCmd::OpenFolderOnHost));
        div()
            .id(gpui::ElementId::Name(id.clone().into()))
            .debug_selector(move || id.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(theme::SPACE[2]))
            .mx(px(GUTTER))
            .when(!icons, |d| d.pl(px(theme::SPACE[5])).pr(px(theme::SPACE[2])))
            .when(icons, |d| d.justify_center().gap(px(2.)))
            .map(|d| header_frame(d, first, is_folded, members, p))
            .when_some(summary, |d, s| {
                d.child(div().flex_none().size(px(7.)).rounded(px(4.)).bg(c(s.status)).when(icons, |dot| dot.absolute().right_0().top(px(1.))))
            })
            .child(ui::icon(if host.is_some() { "server" } else { "monitor" }, if icons { 14. } else { 11. }, tint))
            .when(!icons, |d| {
                d.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(c(tint)).child(label))
                    .when_some(latency, |d, ms| d.child(tabular(div().flex_none()).text_size(px(text::XXS.0)).child(ms)))
                    .child(header_count(members, p))
            })
            .children(terminal)
            .children(add)
            // None over an open menu (it opens from here).
            .when(tips, |d| d.tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.chrome.rail.cursor = Some(RailItem::Host(key.clone()));
                window.focus(&this.rail_focus(cx));
                this.toggle_group(key.clone(), cx);
            }))
    }

    /// The header of a folder of the person's with its open projects (`members`): a click folds it (and never switches), a double
    /// click renames it there.
    fn rail_folder(&self, folder: &Folder, members: &[&Project], first: bool, p: &Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let icons = cx.global::<ProjectsOpen>().layout.icons;
        let id = folder.id;
        let renaming = self.chrome.rail.renaming.as_ref().filter(|r| r.id == id).map(|r| r.field.clone());
        let tip: SharedString = header_tip(&folder.name, folder.folded, true).into();
        let name = div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap();
        div()
            .id(gpui::ElementId::Name(format!("rail-folder-{id}").into()))
            .debug_selector(|| format!("rail-folder-{id}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(theme::SPACE[2]))
            .mx(px(GUTTER))
            .when(!icons, |d| d.pl(px(theme::SPACE[5])).pr(px(theme::SPACE[2])))
            .when(icons, |d| d.justify_center().gap(px(2.)))
            .map(|d| header_frame(d, first, folder.folded, members, p))
            .child(ui::icon("list", if icons { 14. } else { 11. }, p.text_muted))
            .when(!icons, |d| {
                d.child(match renaming {
                    Some(field) => name.text_size(px(text::XS.0)).font_weight(gpui::FontWeight::NORMAL).text_color(c(p.text)).child(field),
                    None => name.child(folder.name.clone()),
                })
                .child(header_count(members, p))
            })
            // None over an open menu (it opens from here).
            .when(self.menu.is_none(), |d| d.tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into()))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                // A click in its name being edited is the field's.
                if this.chrome.rail.renaming.as_ref().is_some_and(|r| r.id == id) {
                    return;
                }
                this.chrome.rail.cursor = Some(RailItem::Folder(id));
                window.focus(&this.rail_focus(cx));
                if event.click_count() >= 2 {
                    // A double click renames it, folded or not as it was: the first click's fold is called off (or, a slow
                    // double click, undone).
                    if this.chrome.rail.fold_later.take().is_none() {
                        this.edit_folders(cx, |f| f.toggle_folder(id));
                    }
                    this.start_folder_rename(id, window, cx);
                } else {
                    this.fold_folder_later(id, cx);
                }
            }))
    }

    /// Where the projects of a folder would be while none of them is open.
    fn rail_folder_hint(id: u64, icons: bool, p: &Palette) -> gpui::Div {
        div()
            .debug_selector(move || format!("rail-folder-hint-{id}"))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .mx(px(GUTTER))
            .mt(px(theme::SPACE[1]))
            .px(px(theme::SPACE[3]))
            .h(px(ROW_H - 4.))
            .rounded(px(theme::radius::MD))
            .border_1()
            .border_dashed()
            .border_color(c(p.border))
            .min_w_0()
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .overflow_hidden()
            // Cut short on a narrow list (Turkish says it at length), never past the list's edge.
            .when(icons, |d| d.justify_center().child(ui::icon("plus", 12., p.text_muted)))
            .when(!icons, |d| d.child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(t("Drag projects here"))))
    }

    /// One project: its status pill, its glyph, its name and the right slot. Under the pointer or the keyboard's
    /// cursor the close button comes over the right slot, which keeps its room, so nothing in the row moves.
    #[allow(clippy::too_many_arguments)]
    fn rail_row(
        &self,
        projects: &Rc<[Project]>,
        ix: usize,
        detail: Option<String>,
        current: bool,
        ring: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let project = &projects[ix];
        let id = project.id;
        let status = project.status;
        let layout = cx.global::<ProjectsOpen>().layout;
        let height = row_height(project, layout);
        let pinned = cx.global::<ProjectsOpen>().folders.is_pinned(project.key.as_ref());
        let color = stripe_color(status, project.link.as_ref(), p);
        let glyph = row_glyph(status, project.link.as_ref()).map(|sign| match sign {
            RowSign::Icon(g) => ui::icon(g, 12., color).into_any_element(),
            RowSign::Running => {
                div().debug_selector(move || format!("rail-running-{}", id.as_u64())).child(ui::activity_spinner(RUNNING_SIZE, color, cx)).into_any_element()
            }
        });
        let decoration =
            project.key.as_ref().map(|key| cx.global::<ProjectsOpen>().folders.decoration(&project_folders::Target::Project(key.clone()))).unwrap_or_default();
        let custom = decoration.tint != project_folders::Tint::Default;
        let size = if layout.icons { 20. } else { 15. };
        let tint = if custom { decoration.tint.color(p) } else { p.accent };
        let identity = || {
            if let Some(mark) = decoration.mark {
                return ui::icon(mark.icon(), size, tint).into_any_element();
            }
            if let Some(tech) = project.technology.filter(|_| crate::icon_theme::current() != crate::icon_theme::IconTheme::None) {
                return div()
                    .debug_selector(move || format!("rail-tech-{}", id.as_u64()))
                    .child(crate::icon_theme::file_icon_el(tech.icon_file, size, p))
                    .into_any_element();
            }
            if layout.icons {
                let letter = project.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                return div()
                    .text_size(px(text::LG.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c(if custom { tint } else { p.text }))
                    .child(letter)
                    .into_any_element();
            }
            ui::icon("folder", 14., if custom { tint } else { p.text_muted }).into_any_element()
        };
        let badge = div().size(px(size)).flex_none().flex().items_center().justify_center();
        let badge = if layout.icons {
            badge.child(identity()).when_some(glyph, |d, sign| d.child(div().absolute().bottom_0().right_0().rounded(px(7.)).bg(c(p.surface)).child(sign)))
        } else {
            badge.child(glyph.unwrap_or_else(identity))
        };
        let closing = !layout.icons && right_slot(project, ring || self.chrome.rail.hovered == Some(id)) == RightSlot::Close;
        let slot = match right_slot(project, false) {
            RightSlot::Muted => Some(ui::icon("bell-off", 12., p.text_muted).into_any_element()),
            RightSlot::Twin(twin) => Some(
                div()
                    .min_w_0()
                    .max_w(px(56.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(text::XS.0))
                    .text_color(c(p.text_muted))
                    .child(twin)
                    .into_any_element(),
            ),
            RightSlot::Close | RightSlot::None => None,
        };
        let close = closing.then(|| {
            div()
                .id(gpui::ElementId::Name(format!("rail-close-{}", id.as_u64()).into()))
                .debug_selector(move || format!("rail-close-{}", id.as_u64()))
                .absolute()
                .right(px(theme::SPACE[3] - (CLOSE_HIT - 16.) / 2.))
                .top(px((height - CLOSE_HIT) / 2.))
                .size(px(CLOSE_HIT))
                .child(control(
                    Control::button(t(SURFACE), format!("row-{}-close", id.as_u64()), t("Close Project"), |_, _| {})
                        .description(project.name.clone())
                        .on_entity(cx.entity().downgrade(), move |this, window, cx| this.rail_close(id, window, cx)),
                ))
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
        });
        let tip_rows = projects.clone();
        div()
            .id(gpui::ElementId::Name(format!("rail-row-{}", id.as_u64()).into()))
            .debug_selector(|| format!("rail-row-{}", id.as_u64()))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .mx(px(GUTTER))
            .when(layout.icons, |d| d.justify_center())
            .when(!layout.icons, |d| d.pl(px(theme::SPACE[5])).pr(px(theme::SPACE[3])))
            .h(px(height))
            .rounded(px(theme::radius::MD))
            .cursor_pointer()
            .text_size(px(text::SM.0))
            .text_color(c(if current || status.needs_you() { p.text } else { p.text_muted }))
            // The project on screen: its highlight and a heavier name (bold is for one that waits for you).
            .font_weight(if status.needs_you() {
                gpui::FontWeight::BOLD
            } else if current {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::NORMAL
            })
            .when(current, |d| d.bg(c(p.surface_active)))
            .when(!current, |d| d.hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text))))
            .when_some(status_pill(status, project.link.as_ref(), p), |d, color| {
                d.child(pill(height, color).debug_selector(move || format!("rail-pill-{}", id.as_u64())))
            })
            .child(badge)
            .when(pinned, |d| d.child(div().when(layout.icons, |star| star.absolute().top_0().left_0()).flex_none().child(ui::icon("star", 10., p.warning))))
            .when(!layout.icons, |d| {
                d.child(
                    div()
                        .debug_selector(move || format!("rail-name-{}", id.as_u64()))
                        .flex_1()
                        .min_w(px(if pinned { NAME_MIN - 16. } else { NAME_MIN }))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(div().truncate().when(custom, |d| d.text_color(c(decoration.tint.color(p)))).child(project.name.clone()))
                        .when_some(project.branch.as_ref().filter(|_| layout.detailed()).cloned(), |d, branch| {
                            let changes = project.changes;
                            let sync = project.sync.clone();
                            let tip = branch.clone();
                            d.child(
                                div()
                                    .id(("rail-checkout", id.as_u64()))
                                    .debug_selector(move || format!("rail-checkout-{}", id.as_u64()))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .min_w_0()
                                    .h(px(17.))
                                    .text_size(px(text::XS.0))
                                    .font_weight(gpui::FontWeight::NORMAL)
                                    .text_color(c(p.text_muted))
                                    .child(ui::icon("git-branch", 11., p.text_muted))
                                    .child(div().min_w_0().truncate().child(branch))
                                    .when(changes > 0, |d| d.child(div().flex_none().text_color(c(p.warning)).child(format!("● {changes}"))))
                                    .when(!sync.is_empty(), |d| d.child(div().flex_none().child(sync)))
                                    .when(project.link.is_none(), |d| {
                                        d.hover(|d| d.text_color(c(p.accent)))
                                            .tooltip(move |_, cx| cx.new(|_| Tooltip(format!("{} · {}", tip, t("Checkout to…")).into())).into())
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                let projects = this.rail_projects(window, cx);
                                                this.rail_host_action(&RailItem::Project(id), &projects, super::rail_menu::RailCmd::Checkout, window, cx);
                                            }))
                                    }),
                            )
                        }),
                )
                // Shrinks before the name does, down to nothing on a narrow list (the tooltip says it too).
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
                // The right slot keeps its room whatever it shows, and the close button's under it.
                .child(
                    div()
                        .flex_shrink()
                        .min_w(px(CLOSE_HIT - (CLOSE_HIT - 16.) / 2.))
                        .h(px(16.))
                        .flex()
                        .items_center()
                        .justify_end()
                        .overflow_hidden()
                        .when(closing, |d| d.invisible())
                        .children(slot),
                )
                .children(close)
            })
            // Built when it shows, not at every frame; none over an open menu (the row's own opens from it).
            .when(self.menu.is_none(), |d| {
                d.tooltip(move |_, cx| {
                    let project = &tip_rows[ix];
                    let text = tooltip_text(project, &notify_state(project.mute, cx), shortcut_hint(cx).as_deref());
                    cx.new(|_| crate::workbench::Tooltip(text.into())).into()
                })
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

#[cfg(test)]
pub(super) fn row_tip_for_test(project: &Project, cx: &App) -> String {
    tooltip_text(project, &notify_state(project.mute, cx), shortcut_hint(cx).as_deref())
}
