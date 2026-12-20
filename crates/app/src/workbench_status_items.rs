//! Workbench: the status bar's context menu, which hides and shows its entries (`workbench.statusBar.hidden`).

use super::*;
use crate::status_items::{menu_rows, toggled};

/// The setting the hidden entries are remembered in.
const HIDDEN_KEY: &str = "workbench.statusBar.hidden";

/// Show or hide one status bar entry, by its id (a row of the status bar's context menu).
#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = workbench, no_json)]
pub struct ToggleStatusBarItem {
    pub id: String,
}

impl Workbench {
    /// Right-click on the status bar: one checked row per entry that can be hidden, then "Show All Items".
    pub(super) fn open_status_bar_menu(&mut self, position: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let hidden = cx.global::<Settings>().status_bar_hidden.clone();
        let rows = menu_rows(&hidden, &self.extension_status_entries());
        let show_all = crate::i18n::t("Show All Items");
        let mut entries: Vec<(&str, Box<dyn gpui::Action>, bool)> =
            rows.iter().map(|(id, label, _)| (label.as_str(), Box::new(ToggleStatusBarItem { id: id.clone() }) as Box<dyn gpui::Action>, false)).collect();
        entries.push((show_all, Box::new(ShowAllStatusBarItems), true));
        let checks: Vec<Option<bool>> = rows.iter().map(|(.., shown)| Some(*shown)).chain([None]).collect();
        self.show_action_menu_checked(entries, move |i| checks[i], position, window, cx);
        // The bar is at the bottom of the window: the menu grows upward from the pointer.
        if let Some(state) = &self.menu {
            state.menu.update(cx, |menu, _| menu.set_anchor(gpui::Corner::BottomLeft));
        }
    }

    /// "View: Choose Status Bar Items…": the same menu from the keyboard, above the bar's left end.
    pub(super) fn choose_status_bar_items(&mut self, _: &ChooseStatusBarItems, window: &mut Window, cx: &mut Context<Self>) {
        let status_bar = self.chrome.zen.is_none() && cx.global::<Settings>().status_bar;
        let bottom = window.viewport_size().height - px(if status_bar { layout::STATUSBAR_H } else { 0. });
        self.open_status_bar_menu(gpui::point(px(theme::SPACE[2]), bottom), window, cx);
    }

    pub(super) fn toggle_status_bar_item(&mut self, action: &ToggleStatusBarItem, window: &mut Window, cx: &mut Context<Self>) {
        let hidden = toggled(&cx.global::<Settings>().status_bar_hidden, &action.id);
        self.write_hidden_status_items(hidden, window, cx);
    }

    /// "View: Show All Status Bar Items".
    pub(super) fn show_all_status_bar_items(&mut self, _: &ShowAllStatusBarItems, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.global::<Settings>().status_bar_hidden.is_empty() {
            self.write_hidden_status_items(Vec::new(), window, cx);
        }
    }

    /// Writes the list to the settings file (its comments kept); none hidden removes the setting's value.
    fn write_hidden_status_items(&mut self, hidden: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let value = if hidden.is_empty() { serde_json::Value::Null } else { serde_json::json!(hidden) };
        self.write_setting(HIDDEN_KEY, value, window, cx);
    }
}
