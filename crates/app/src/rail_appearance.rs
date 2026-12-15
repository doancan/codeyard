//! Display preferences only. Connection names and paths remain the lookup keys.
use super::project_folders::{Decoration, Mark, Target, Tint, clean_name};
use super::*;

impl Tint {
    pub(super) fn color(self, p: &Palette) -> u32 {
        match self {
            Self::Default => p.text_muted,
            Self::Accent => p.accent,
            Self::Green => p.success,
            Self::Amber => p.warning,
            Self::Red => p.danger,
            Self::Blue => p.info,
        }
    }
}

impl Mark {
    pub(super) fn icon(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Code => "code",
            Self::Database => "database",
            Self::Terminal => "terminal",
            Self::Rocket => "rocket",
            Self::Book => "book-open",
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::workbench) enum Change {
    Rename(String),
    Tint(Tint),
    Mark(Mark),
    Reset,
}

impl Workbench {
    pub(in crate::workbench) fn customize_project(&mut self, _: &CustomizeProject, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.key_or_notice(cx) {
            self.choose_appearance(Target::Project(key), window, cx);
        }
    }
    pub(in crate::workbench) fn customize_host(&mut self, _: &CustomizeHost, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(host) = self.conn_alias() {
            self.choose_appearance(Target::Host(host), window, cx);
        } else {
            self.notify(NoticeSource::App, Notice::Info(t("This project is not on a connected SSH host.").into()));
            cx.notify();
        }
    }
    pub(super) fn choose_appearance(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.load_projects_state(cx);
        let current = cx.global::<ProjectsOpen>().folders.decoration(&target);
        let mut items = Vec::new();
        let mut picks = Vec::new();
        let mut add = |label: &str, detail: &str, selected: bool, change| {
            let label = if selected { format!("✓ {label}") } else { label.to_string() };
            items.push(PickItem { label: label.into(), detail: Some(detail.to_owned().into()), keys: None });
            picks.push(FolderPick::Appearance(target.clone(), change));
        };
        let (label, name) = match &target {
            Target::Host(alias) => (t("Rename…"), current.name.unwrap_or_else(|| alias.clone())),
            Target::Project(key) => {
                let name = current.name.unwrap_or_else(|| {
                    saved_names(self.projects_path(), false, cx)
                        .iter()
                        .find(|(saved, _)| saved == key)
                        .map_or_else(|| ui::file_name(&key.1).to_string(), |(_, name)| name.clone())
                });
                (t("Project display name"), name)
            }
        };
        add(label, &name, false, Change::Rename(name.clone()));
        for (color, label) in [
            (Tint::Default, t("Default")),
            (Tint::Accent, t("Accent")),
            (Tint::Blue, t("Blue")),
            (Tint::Green, t("Green")),
            (Tint::Amber, t("Amber")),
            (Tint::Red, t("Red")),
        ] {
            add(label, t("Color"), current.tint == color, Change::Tint(color));
        }
        if matches!(target, Target::Project(_)) {
            for (mark, label) in [
                (Mark::Folder, t("Folder")),
                (Mark::Code, t("Code")),
                (Mark::Database, t("Database")),
                (Mark::Terminal, t("Terminal")),
                (Mark::Rocket, t("Rocket")),
                (Mark::Book, t("Book")),
            ] {
                add(label, t("Icon"), current.mark == Some(mark), Change::Mark(mark));
            }
        }
        add(t("Reset"), t("Default"), false, Change::Reset);
        self.show_folder_picker(items, picks, t("Customize"), window, cx);
    }

    pub(super) fn change_appearance(&mut self, target: Target, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        if let Change::Rename(name) = change {
            let hint = match &target {
                Target::Host(_) => t("Host display name"),
                Target::Project(_) => t("Leave blank to use the default name"),
            };
            self.show_input(InputPurpose::RailLabel(target), t("Rename to"), hint, &name, window, cx);
            return;
        }
        self.edit_folders(cx, |folders| {
            let mut style = folders.decoration(&target);
            match change {
                Change::Tint(tint) => style.tint = tint,
                Change::Mark(mark) => style.mark = Some(mark),
                Change::Reset => style = Decoration::default(),
                Change::Rename(_) => return,
            }
            folders.decorate(target, style);
        });
    }

    pub(in crate::workbench) fn set_rail_label(&mut self, target: Target, name: String, cx: &mut Context<Self>) {
        self.edit_folders(cx, |folders| {
            let mut style = folders.decoration(&target);
            style.name = clean_name(&name);
            folders.decorate(target, style);
        });
    }
}

pub(super) struct HostSummary {
    pub label: String,
    pub description: String,
    pub latency: Option<String>,
    pub status: u32,
    pub tint: u32,
    pub stripe: u32,
}

/// Use the existing SSH heartbeat. No requests are made while rendering.
pub(super) fn host_summary(alias: &str, members: &[&Project], folders: &Folders, p: &Palette) -> HostSummary {
    let style = folders.decoration(&Target::Host(alias.to_string()));
    let label = style.name.unwrap_or_else(|| alias.to_string());
    let connected = members.iter().any(|m| m.link.is_none());
    let connecting = members.iter().any(|m| matches!(m.link, Some(Link::Connecting)));
    let mixed = connected && members.iter().any(|m| m.link.is_some());
    let (state, status) = if mixed {
        (t("Partially connected"), p.warning)
    } else if connected {
        (t("Connected"), p.success)
    } else if connecting {
        (t("Connecting…"), p.warning)
    } else {
        (t("Connection lost"), p.danger)
    };
    let latency = members.iter().filter(|m| m.link.is_none()).find_map(|m| m.round_trip).map(|duration| format!("{} ms", duration.as_millis().max(1)));
    let mut description = if label == alias { label.clone() } else { format!("{label} ({alias})") };
    description.push_str(&format!(" · {state}"));
    if let Some(ms) = &latency {
        description.push_str(&format!(" · {ms}"));
    }
    let tint = style.tint.color(p);
    let stripe = if style.tint == Tint::Default {
        // Keep each server's colour stable when groups move or the display name changes.
        let hash = alias.bytes().fold(0usize, |hash, byte| hash.wrapping_mul(31).wrapping_add(byte as usize));
        let colors = [p.accent, p.info, p.success, p.warning, ui::mix(p.accent, p.success, 0.5)];
        colors[hash % colors.len()]
    } else {
        tint
    };
    HostSummary { label, description, latency, status, tint, stripe }
}
