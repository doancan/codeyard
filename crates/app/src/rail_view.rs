//! The projects list drawn: its groups and rows (the model and the commands are in `workbench_project_rail.rs`).

use super::*;

/// The list's width: room for a project name next to its status.
pub(super) const RAIL_W: f32 = 200.;

impl Workbench {
    /// The projects list at the right of the window, or nothing when it is closed.
    pub(in crate::workbench) fn project_rail(&mut self, window: &mut Window, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The tick runs closed too: the notices, banners and the Dock count say a project needs you.
        self.start_rail_tick(window, cx);
        self.load_projects_state(cx);
        if self.chrome.zen.is_some() || !Self::projects_open(cx) {
            return None;
        }
        let projects = self.rail_projects(window, cx);
        let me = window.window_handle().window_id();
        let mut list = div().id("project-rail-list").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().py(px(theme::SPACE[2]));
        let mut host: Option<Option<String>> = None;
        let folded = cx.global::<ProjectsOpen>().folded.clone();
        for (ix, project) in projects.iter().enumerate() {
            if host.as_ref() != Some(&project.host) {
                host = Some(project.host.clone());
                let in_group = projects.iter().filter(|q| q.host == project.host).count();
                let waiting = projects.iter().filter(|q| q.host == project.host && q.status.needs_you()).count();
                let is_folded = folded.contains(&project.host);
                let label: SharedString = match &project.host {
                    None => t("This computer").into(),
                    Some(h) => h.clone().into(),
                };
                let key = project.host.clone();
                let tip: SharedString = if is_folded { t("Show the projects of this group") } else { t("Fold this group") }.into();
                list = list.child(
                    div()
                        .id(gpui::ElementId::Name(format!("rail-group-{ix}").into()))
                        .flex()
                        .items_center()
                        .gap(px(theme::SPACE[2]))
                        .mx(px(theme::SPACE[2]))
                        .px(px(theme::SPACE[2]))
                        .mt(px(if ix == 0 { 0. } else { theme::SPACE[4] }))
                        .h(px(22.))
                        .rounded(px(theme::radius::SM))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(p.surface_hover)))
                        .text_size(px(text::BADGE.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(c(p.text_muted))
                        .child(ui::icon(if is_folded { "chevron-right" } else { "chevron-down" }, 11., p.text_muted))
                        .child(ui::icon(if project.host.is_some() { "server" } else { "folder" }, 11., p.text_muted))
                        .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(label))
                        // Waiting projects show on the group even folded; otherwise the number of its projects.
                        .map(|d| {
                            if waiting > 0 {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .text_color(c(p.text))
                                        .child(ui::icon("bell", 10., p.text))
                                        .child(waiting.to_string()),
                                )
                            } else {
                                d.child(in_group.to_string())
                            }
                        })
                        .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into())
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_group(key.clone(), cx))),
                );
            }
            if !folded.contains(&project.host) {
                list = list.child(self.rail_row(project, project.id == me, &projects, p, cx));
            }
        }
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

    fn rail_row(&self, project: &Project, current: bool, all: &[Project], p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let id = project.id;
        // Two projects of the same group with the same name: the parent folder tells them apart.
        let twin = all.iter().any(|q| q.id != id && q.host == project.host && q.name == project.name);
        let parent = twin
            .then(|| project.key.as_ref().and_then(|(_, path)| std::path::Path::new(path).parent()).map(|d| ui::file_name(&d.to_string_lossy()).to_string()))
            .flatten();
        let mut tip = format!("{} — {}", project.name, project.status.label());
        if let Some(host) = &project.host {
            tip.push_str(&format!(" · {host}"));
        }
        if let Some(branch) = &project.branch {
            tip.push_str(&format!("\n{branch}"));
            if project.changes > 0 {
                tip.push_str(&format!(" · {}", tf("{} changes", &[&project.changes])));
            }
        }
        if project.terminals > 0 {
            tip.push_str(&format!("\n{}", crate::i18n::tn("{} terminal", "{} terminals", project.terminals, &[])));
        }
        if !project.last_line.is_empty() {
            tip.push_str(&format!("\n{}", project.last_line));
        }
        match &project.link {
            Some(Link::Connecting) => tip.push_str(&format!("\n{}", t("Connecting…"))),
            Some(Link::Lost(why)) => tip.push_str(&format!("\n{}", tf("Not connected: {}", &[why]))),
            None => {}
        }
        let tip: SharedString = tip.into();
        let status = project.status;
        let tone = if status.needs_you() { p.text } else { p.text_muted };
        // The connection, when it is not up, says more than the terminals of a project that cannot be reached.
        let glyph = match &project.link {
            Some(Link::Connecting) => Some("loader"),
            Some(Link::Lost(_)) => Some("plug"),
            None => status.glyph(),
        };
        let badge = div().size(px(14.)).flex_none().flex().items_center().justify_center().children(glyph.map(|g| ui::icon(g, 12., tone)));
        let group: SharedString = format!("rail-row-{}", id.as_u64()).into();
        div()
            .id(gpui::ElementId::Name(group.clone()))
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .mx(px(theme::SPACE[2]))
            .px(px(theme::SPACE[3]))
            .h(px(28.))
            .rounded(px(theme::radius::MD))
            .cursor_pointer()
            .text_size(px(text::SM.0))
            .text_color(c(if current || status.needs_you() { p.text } else { p.text_muted }))
            .when(status.needs_you(), |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
            .when(current, |d| d.bg(c(p.surface_active)))
            .when(!current, |d| d.hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text))))
            // The current project: a bar at the edge too, so it is not told by the background alone.
            .when(current, |d| d.child(div().absolute().left(px(0.)).top(px(4.)).h(px(20.)).w(px(3.)).rounded_full().bg(c(p.text))))
            .child(badge)
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(project.name.clone()))
            .when_some(parent, |d, parent| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px(56.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(text::XS.0))
                        .text_color(c(p.text_muted))
                        .child(parent),
                )
            })
            .child(
                div()
                    .id(gpui::ElementId::Name(format!("rail-close-{}", id.as_u64()).into()))
                    .flex_none()
                    .invisible()
                    .group_hover(group, |d| d.visible())
                    .rounded(px(theme::radius::SM))
                    .hover(|d| d.bg(c(p.surface_active)))
                    .child(ui::icon("x", 12., p.text_muted))
                    .tooltip(|_, cx| cx.new(|_| crate::workbench::Tooltip(t("Close Project").into())).into())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.rail_close(id, window, cx);
                    })),
            )
            .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into())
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
