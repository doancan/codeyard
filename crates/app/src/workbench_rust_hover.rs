//! Workbench: *Rust: Hover Actions…* lists what rust-analyzer offers under the hover at the cursor (Run, Debug,
//! implementations, Go to a type), so the actions the popup shows as links can be chosen from the keyboard.

use gpui::{Context, Window};

use super::super::*;
use super::{Choice, RustCommand, show_info};
use crate::i18n::t;
use crate::lsp::{ClientCommand, HoverAction};
use crate::picker::{PickItem, Picker, Source as PickSource};

gpui::actions!(workbench, [RustHoverActions]);

impl Workbench {
    pub(in super::super) fn rust_hover_actions(&mut self, _: &RustHoverActions, window: &mut Window, cx: &mut Context<Self>) {
        self.rust_command(RustCommand::HoverActions, window, cx);
    }

    /// The server's answer to the hover at the cursor: its actions in a list.
    pub(super) fn offer_hover_actions(&mut self, hover: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) {
        let actions = crate::lsp::parse_hover_actions(hover);
        if actions.is_empty() {
            return show_info(self, t("Nothing to show for the item at the cursor").into(), cx);
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let (items, commands): (Vec<PickItem>, Vec<ClientCommand>) =
            actions.into_iter().map(|HoverAction { title, command }| (PickItem { label: title.into(), detail: None, keys: None }, command)).unzip();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], t("Hover actions"), "", None, cx));
        self.show_overlay(picker, OverlayKind::RustChoice(Choice::HoverActions(commands)), window, cx);
    }

    /// The list's answer: what the link of the same name does.
    pub(super) fn chose_hover_action(&mut self, commands: Vec<ClientCommand>, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = commands.into_iter().nth(index) else { return };
        let Some(path) = self.active_editor().map(|ed| ed.read(cx).path.clone()) else { return };
        match command {
            ClientCommand::Run(runnable) => self.run_server_runnable(path, runnable, window, cx),
            ClientCommand::Debug(runnable) => self.debug_server_runnable(path, runnable, window, cx),
            ClientCommand::Locations(locs) => self.show_locations(locs, "references", window, cx),
            ClientCommand::Goto((path, (line, col))) => self.open_location(path, line, col, window, cx),
        }
    }
}
