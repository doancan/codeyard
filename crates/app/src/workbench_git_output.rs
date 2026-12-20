//! The Output panel's channels: the app's log (language servers, containers, file operations) and the Git channel, the
//! git commands run on this window's host (`git_log`: command line, exit code, duration, end of the error output).
//! "Git: Show Output" and Source Control's "Show Git Output" open the Git channel.

use super::*;
use crate::a11y_controls::{Control, press_on};

#[cfg(test)]
#[path = "git_output_ui_tests.rs"]
mod ui_tests;

/// Which log the Output panel shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(in crate::workbench) enum OutputChannel {
    #[default]
    General,
    Git,
}

gpui::actions!(workbench, [ShowGitOutput]);

/// Lines drawn at most (the newest), as the general channel draws.
const SHOWN: usize = 400;

impl Workbench {
    /// "Git: Show Output": the Output panel, on the Git channel.
    pub(in crate::workbench) fn show_git_output(&mut self, _: &ShowGitOutput, _: &mut Window, cx: &mut Context<Self>) {
        self.chrome.panel_open = true;
        self.chrome.bottom = Bottom::Output;
        self.chrome.output_channel = OutputChannel::Git;
        cx.notify();
    }

    /// Redraws the window when a git command of its host is kept while the Git channel is in view. The task waits for
    /// the log's messages; it ends with the window.
    pub(in crate::workbench) fn watch_git_log(cx: &mut Context<Self>) {
        let mut changes = crate::git_log::watch();
        cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            while changes.next().await.is_some() {
                let shown = this.update(cx, |this, cx| {
                    if this.chrome.panel_open && this.chrome.bottom == Bottom::Output && this.chrome.output_channel == OutputChannel::Git {
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// The lines of the channel the Output panel shows, oldest first.
    pub(in crate::workbench) fn output_channel_lines(&self) -> Vec<String> {
        self.output_channel_tail(usize::MAX)
    }

    /// The channel's last `n` lines (the general log is not copied whole for a frame).
    pub(in crate::workbench) fn output_channel_tail(&self, n: usize) -> Vec<String> {
        let mut lines: Vec<String> = match self.chrome.output_channel {
            OutputChannel::General => self.lsp.output.iter().skip(self.lsp.output.len().saturating_sub(n)).cloned().collect(),
            // Every command is at least one line: the last `n` commands hold the last `n` lines.
            OutputChannel::Git => crate::git_log::lines(&crate::git_log::latest(&self.remote.host.label(), n)),
        };
        lines.drain(..lines.len().saturating_sub(n));
        lines
    }

    pub(in crate::workbench) fn output_channel_is_empty(&self) -> bool {
        match self.chrome.output_channel {
            OutputChannel::General => self.lsp.output.is_empty(),
            OutputChannel::Git => crate::git_log::is_empty(&self.remote.host.label()),
        }
    }

    /// What the channel in view says while it is empty.
    pub(in crate::workbench) fn output_empty_text(&self) -> &'static str {
        match self.chrome.output_channel {
            OutputChannel::General => crate::i18n::t("No output yet. Language server logs appear here."),
            OutputChannel::Git => crate::i18n::t("No git commands yet. The git commands the app runs appear here."),
        }
    }

    /// Clear Output: empties the channel in view (the Git channel: this host's commands).
    pub(in crate::workbench) fn clear_output(&mut self, cx: &mut Context<Self>) {
        match self.chrome.output_channel {
            OutputChannel::General => self.lsp.output.clear(),
            OutputChannel::Git => crate::git_log::clear(&self.remote.host.label()),
        }
        cx.notify();
    }

    /// Copy Output: the channel in view, a line each.
    pub(in crate::workbench) fn copy_output(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(self.output_channel_lines().join("\n")));
    }

    /// The Output panel: the channel switch, then the channel's last lines pinned to the bottom.
    pub(in crate::workbench) fn output_view(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let lines = self.output_channel_tail(SHOWN);
        let body = if lines.is_empty() {
            div().px(px(theme::SPACE[6])).py(px(theme::SPACE[3])).text_color(c(p.text_muted)).child(self.output_empty_text()).into_any_element()
        } else {
            let rows = lines
                .into_iter()
                .map(|l| div().px(px(theme::SPACE[4])).whitespace_nowrap().font_family(crate::ui::MONO_FONT).text_size(px(text::XS.0)).child(l));
            div().id("output").flex_1().min_h_0().overflow_y_scroll().children(rows).into_any_element()
        };
        div().size_full().flex().flex_col().child(self.output_channels(p, cx)).child(body).into_any_element()
    }

    /// The channel switch: a button per channel, the one in view pressed.
    fn output_channels(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let surface = crate::i18n::t("Output");
        let shown = self.chrome.output_channel;
        let button = |key: &'static str, channel: OutputChannel, label: &'static str| {
            let on = shown == channel;
            let el = div()
                .id(key)
                .h(px(22.))
                .flex_none()
                .flex()
                .items_center()
                .px(px(theme::SPACE[2]))
                .rounded(px(theme::radius::SM))
                .cursor_pointer()
                .text_size(px(text::XS.0))
                .when(on, |d| d.bg(c(p.surface_active)).text_color(c(p.text)))
                .when(!on, |d| d.text_color(c(p.text_muted)))
                .hover(|d| d.bg(c(p.surface_hover)))
                .child(label);
            let control = Control::new(surface, key, accesskit::Role::Button, label).toggled(on);
            press_on(el, control, cx, move |this: &mut Self, _, cx| {
                this.chrome.output_channel = channel;
                cx.notify();
            })
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[1]))
            .px(px(theme::SPACE[3]))
            .py(px(theme::SPACE[1]))
            .child(button("output-channel-general", OutputChannel::General, crate::i18n::t("General")))
            // "Git" is a name and stays as it is in every language.
            .child(button("output-channel-git", OutputChannel::Git, "Git"))
            .into_any_element()
    }
}
