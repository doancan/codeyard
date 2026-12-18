//! Workbench: what the update state looks like outside the update dialog's buttons: the About rows, the status bar item, and the
//! About and Release Notes dialogs. What the update dialog says and does is decided in `workbench_update.rs`.

use super::*;
use crate::i18n::{t, tf};
use crate::update::{Progress, Release};
use crate::update_install::InstallKind;

/// The rows of the About dialog; the remote ones only for a connected remote agent.
pub(super) fn about_rows(remote: Option<(String, u32)>) -> Vec<(SharedString, SharedString)> {
    let mut rows = vec![
        (t("Version").into(), env!("CARGO_PKG_VERSION").into()),
        (t("Platform").into(), platform_label(std::env::consts::OS, std::env::consts::ARCH).into()),
        (t("Client protocol").into(), proto::VERSION.to_string().into()),
    ];
    if let Some((host, protocol)) = remote {
        rows.push((t("Remote connection").into(), host.into()));
        rows.push((t("Remote agent protocol").into(), protocol.to_string().into()));
    }
    rows
}

/// The platform the way people name it ("macOS · Apple silicon"), from `std::env::consts`; a name this does not know is shown as it is.
fn platform_label(os: &str, arch: &str) -> String {
    let os_name = match os {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        other => other,
    };
    let chip = match (os, arch) {
        ("macos", "aarch64") => "Apple silicon",
        ("macos", "x86_64") => "Intel",
        (_, "x86_64") => "x64",
        (_, "aarch64") => "ARM64",
        (_, other) => other,
    };
    format!("{os_name} · {chip}")
}

pub(super) fn progress_fraction(p: &Progress) -> Option<f32> {
    p.total.filter(|t| *t > 0).map(|t| (p.done as f64 / t as f64).clamp(0., 1.) as f32)
}

impl Workbench {
    /// Whether this build can download and install `release` by itself.
    pub(super) fn can_install(&self, release: &Release) -> bool {
        !matches!(self.update.kind, InstallKind::Manual(_)) && release.asset.is_some()
    }

    /// The remote host's name and agent protocol, while a remote agent is connected.
    pub(super) fn connected_remote(&self) -> Option<(String, u32)> {
        (matches!(self.remote.conn, Conn::Connected { .. }) && self.remote.host.is_remote())
            .then(|| (self.remote.host.label(), self.remote.host.info().version))
    }

    /// What the status bar button and the gear button show while an update is on offer, on its way or waiting for a restart: a
    /// button or badge in this tone, this text as its tooltip, and a first entry in the Manage menu.
    pub(in super::super) fn update_status_item(&self) -> Option<StatusItem> {
        let version = self.update.state.version()?.to_string();
        let (icon, tone, label, tip) = match &self.update.state {
            UpdateState::Available(release) => {
                let tip = if self.can_install(release) {
                    tf("Install Codeyard {} and restart now.", &[&version])
                } else {
                    tf("Codeyard {} is available. Click for details.", &[&version])
                };
                ("arrow-down", Tone::Accent, tf("Update to {}", &[&version]), tip)
            }
            UpdateState::Downloading { progress, .. } => {
                let label = match progress_fraction(progress) {
                    Some(f) => tf("Updating… {}%", &[&((f * 100.).floor() as u32)]),
                    None => t("Updating…").to_string(),
                };
                ("loader", Tone::Accent, label, tf("Downloading Codeyard {}. Click for details.", &[&version]))
            }
            UpdateState::Installing { .. } => {
                ("loader", Tone::Accent, t("Installing…").to_string(), tf("Installing Codeyard {}. Click for details.", &[&version]))
            }
            UpdateState::Ready { .. } => {
                ("refresh-cw", Tone::Success, t("Restart to update").to_string(), tf("Codeyard {} is installed. Click for details.", &[&version]))
            }
            UpdateState::Error(_) => ("alert", Tone::Danger, t("Update failed").to_string(), t("The update failed. Click for details.").to_string()),
            _ => return None,
        };
        Some(StatusItem { icon, tone, label: label.into(), tip: tip.into() })
    }

    /// About and Release Notes: a dialog of its own while no other one is up (an open one stays and gets the keyboard).
    pub(in super::super) fn open_info_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        if self.update.dialog == Dialog::Closed {
            self.update.return_focus = window.focused(cx);
            self.update.dialog = dialog;
            cx.notify();
        }
        self.focus_update_primary(window, cx);
    }

    /// Help: Release Notes: the running version's notes in the What's New dialog. `false`: this build has none (offline).
    pub(in super::super) fn show_release_notes_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let version = self.update.backend.version().to_string();
        let Some(notes) = crate::whats_new::notes_for(&version) else { return false };
        if self.update.dialog == Dialog::Closed {
            self.show_notes(&notes, &version);
            self.update.previous = None;
        }
        self.open_info_dialog(Dialog::WhatsNew, window, cx);
        true
    }

    pub(super) fn show_notes(&mut self, notes: &str, version: &str) {
        (self.update.notes, self.update.notes_text) = render_notes(notes, &release_url(Some(version)));
        self.update.notes_scroll.set_offset(gpui::point(px(0.), px(0.)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_lists_the_client_and_only_a_connected_remote_agent() {
        let rows = about_rows(Some(("ssh://example".into(), 37)));
        let has = |label: &str, value: &str| rows.iter().any(|(l, v)| l == label && v == value);
        assert!(has("Version", env!("CARGO_PKG_VERSION")));
        assert!(has("Client protocol", &proto::VERSION.to_string()));
        assert!(has("Remote connection", "ssh://example") && has("Remote agent protocol", "37"));
        assert!(!about_rows(None).iter().any(|(label, _)| label.starts_with("Remote")));
    }

    #[test]
    fn the_platform_reads_like_a_name_not_like_a_target_triple() {
        assert_eq!(platform_label("macos", "aarch64"), "macOS · Apple silicon");
        assert_eq!(platform_label("macos", "x86_64"), "macOS · Intel");
        assert_eq!(platform_label("windows", "aarch64"), "Windows · ARM64");
        assert_eq!(platform_label("linux", "x86_64"), "Linux · x64");
        assert_eq!(platform_label("freebsd", "riscv64"), "freebsd · riscv64", "an unknown platform stays as it is");
    }

    #[test]
    fn progress_is_a_fraction_only_when_the_total_is_known() {
        assert_eq!(progress_fraction(&Progress { done: 5, total: Some(10) }), Some(0.5));
        assert_eq!(progress_fraction(&Progress { done: 5, total: None }), None);
        assert_eq!(progress_fraction(&Progress { done: 5, total: Some(0) }), None, "no division by zero");
        assert_eq!(progress_fraction(&Progress { done: 12, total: Some(10) }), Some(1.), "a server that sends more than it said");
    }
}
