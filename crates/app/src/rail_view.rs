//! The projects list drawn: its groups and rows, each with a full-height status stripe at the rail's edge, its glyph in the
//! same colour, and one slot at the right (the model and the commands are in `workbench_project_rail.rs`).

use std::rc::Rc;
use std::time::Duration;

use super::*;

/// The list's width: room for a project name next to its status.
pub(super) const RAIL_W: f32 = 200.;
/// A row's height; rows touch, so their stripes make one gutter.
const ROW_H: f32 = 28.;
/// A group header's height.
const GROUP_H: f32 = 24.;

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
    if project.muted {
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

/// What the project's calls for the person do out of sight.
fn notify_state(muted: bool, cx: &App) -> String {
    use super::rail_notify::NotifyMode;
    if muted {
        return t("Notifications muted for this project").to_string();
    }
    match cx.global::<crate::settings::Settings>().terminal_system_notifications {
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
        let mut list = div().id("project-rail-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().py(px(theme::SPACE[2]));
        let mut host: Option<&Option<String>> = None;
        let folded = cx.global::<ProjectsOpen>().folded.clone();
        let mut rows = Vec::with_capacity(projects.len() + 4);
        for (ix, project) in projects.iter().enumerate() {
            if host != Some(&project.host) {
                host = Some(&project.host);
                rows.push(Self::rail_group(ix, &projects, folded.contains(&project.host), p, cx).into_any_element());
            }
            if !folded.contains(&project.host) {
                rows.push(self.rail_row(&projects, ix, project.id == me, p, cx).into_any_element());
            }
        }
        list = list.children(rows);
        let plus = div()
            .id("project-rail-open")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .mx(px(theme::SPACE[2]))
            .mb(px(theme::SPACE[2]))
            .px(px(theme::SPACE[3]))
            .h(px(28.))
            .rounded(px(theme::radius::MD))
            .cursor_pointer()
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text)))
            .child(ui::icon("plus", 14., p.text_muted))
            .child(t("Open Folder…"))
            .on_click(cx.listener(|this, _, window, cx| this.rail_open_folder(window, cx)));
        let ssh = div()
            .id("project-rail-ssh")
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .mx(px(theme::SPACE[2]))
            .mb(px(theme::SPACE[3]))
            .px(px(theme::SPACE[3]))
            .h(px(28.))
            .rounded(px(theme::radius::MD))
            .cursor_pointer()
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text)))
            .child(ui::icon("server", 14., p.text_muted))
            .child(t("Connect to SSH Host…"))
            .on_click(cx.listener(|_, _, window, cx| window.dispatch_action(Box::new(SwitchProject), cx)));
        Some(
            div()
                .id("project-rail")
                .debug_selector(|| "project-rail".into())
                .flex_none()
                .w(px(RAIL_W))
                .h_full()
                .flex()
                .flex_col()
                .bg(c(p.surface))
                .border_l_1()
                .border_color(c(p.border))
                .child(
                    div()
                        .flex_none()
                        .mx(px(theme::SPACE[2]))
                        .px(px(theme::SPACE[2]))
                        .pt(px(theme::SPACE[4]))
                        .pb(px(theme::SPACE[2]))
                        .text_size(px(text::XS.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(c(p.text_muted))
                        .child(t("Projects")),
                )
                .child(list)
                .child(plus)
                .child(ssh)
                .into_any_element(),
        )
    }

    /// The header of the group that starts at `projects[ix]`: this computer or an SSH host, folded or not, with how many of its
    /// projects wait for you (shown folded too), else how many it has.
    fn rail_group(ix: usize, projects: &[Project], is_folded: bool, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let host = &projects[ix].host;
        let in_group = projects.iter().filter(|q| q.host == *host).count();
        let waiting = projects.iter().filter(|q| q.host == *host && q.status.needs_you()).count();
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
            .mt(px(if ix == 0 { 0. } else { theme::SPACE[4] }))
            .h(px(GROUP_H))
            .rounded(px(theme::radius::SM))
            .cursor_pointer()
            .hover(|d| d.bg(c(p.surface_hover)))
            .text_size(px(text::XXS.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(c(p.text_muted))
            .child(ui::icon(if is_folded { "chevron-right" } else { "chevron-down" }, 11., p.text_muted))
            .child(ui::icon(if host.is_some() { "server" } else { "monitor" }, 11., p.text_muted))
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
            .child(tabular(div().flex_none().flex().items_center().gap(px(3.))).map(|d| {
                if waiting > 0 {
                    d.text_color(c(p.text)).child(ui::icon("bell", 10., p.text)).child(waiting.to_string())
                } else {
                    d.child(in_group.to_string())
                }
            }))
            .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into())
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(key.clone(), cx)))
    }

    /// One project: the stripe at the rail's edge, its glyph, its name and the right slot.
    fn rail_row(&self, projects: &Rc<[Project]>, ix: usize, current: bool, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let project = &projects[ix];
        let id = project.id;
        let status = project.status;
        let color = stripe_color(status, project.link.as_ref(), p);
        let glyph = row_glyph(status, project.link.as_ref()).map(|g| ui::icon(g, 12., color));
        let badge = div().size(px(14.)).flex_none().flex().items_center().justify_center().children(glyph);
        let slot = match right_slot(project, self.chrome.rail.hovered == Some(id)) {
            RightSlot::Close => Some(
                div()
                    .id(gpui::ElementId::Name(format!("rail-close-{}", id.as_u64()).into()))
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
                let text = tooltip_text(project, &notify_state(project.muted, cx), shortcut_hint(cx).as_deref());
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
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if id != window.window_handle().window_id() {
                        this.switch_to_project(id, window, cx);
                    }
                }),
            )
    }
}
