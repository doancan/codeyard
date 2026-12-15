//! Shared view settings for Projects. Collapsing keeps the last density and expanded width.
use super::*;

pub(super) const ICON_WIDTH: f32 = 54.;
const LAYOUT_KEY: &str = "projects_layout";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::workbench) enum Density {
    Compact,
    #[default]
    Detailed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::workbench) struct Layout {
    pub density: Density,
    pub icons: bool,
}

impl Layout {
    pub(super) fn load(value: Option<&str>) -> Self {
        match value {
            Some("compact") => Self { density: Density::Compact, icons: false },
            Some("compact-icons") => Self { density: Density::Compact, icons: true },
            Some("icons") => Self { density: Density::Detailed, icons: true },
            _ => Self::default(),
        }
    }

    fn key(self) -> &'static str {
        match (self.density, self.icons) {
            (Density::Detailed, false) => "detailed",
            (Density::Detailed, true) => "icons",
            (Density::Compact, false) => "compact",
            (Density::Compact, true) => "compact-icons",
        }
    }

    pub(super) fn detailed(self) -> bool {
        !self.icons && self.density == Density::Detailed
    }
}

impl Workbench {
    pub(in crate::workbench) fn compact_project_list(&mut self, _: &CompactProjectList, _: &mut Window, cx: &mut Context<Self>) {
        self.set_project_layout(Layout { density: Density::Compact, icons: false }, cx);
    }

    pub(in crate::workbench) fn detailed_project_list(&mut self, _: &DetailedProjectList, _: &mut Window, cx: &mut Context<Self>) {
        self.set_project_layout(Layout::default(), cx);
    }

    pub(in crate::workbench) fn toggle_project_icons(&mut self, _: &ToggleProjectIcons, _: &mut Window, cx: &mut Context<Self>) {
        self.load_projects_state(cx);
        let mut layout = cx.global::<ProjectsOpen>().layout;
        layout.icons = !layout.icons;
        self.set_project_layout(layout, cx);
    }

    pub(super) fn set_project_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.load_projects_state(cx);
        if !Self::projects_open(cx) {
            self.flip_projects(cx);
        }
        cx.global_mut::<ProjectsOpen>().layout = layout;
        self.chrome.rail.hovered = None;
        if let Some(store) = &self.persist.state
            && let Err(error) = store.set(LAYOUT_KEY, layout.key())
        {
            self.notify(NoticeSource::App, Notice::Error(tf("Could not save: {}", &[&error]).into()));
        }
        cx.refresh_windows();
    }

    pub(super) fn saved_project_layout(&self) -> Layout {
        let value = self.persist.state.as_ref().and_then(|s| s.get(LAYOUT_KEY));
        Layout::load(value.as_deref())
    }
}
