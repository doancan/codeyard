//! Number keys address the current terminal strip and the current window's ordered list of projects.
use super::*;
use gpui::KeyBinding;

#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = workbench, no_json)]
pub(super) struct FocusTerminalAt(usize);

#[derive(Clone, PartialEq, Debug, gpui::Action)]
#[action(namespace = workbench, no_json)]
pub(super) struct OpenProjectAt(usize);

pub(crate) fn numbered_keys() -> impl IntoIterator<Item = KeyBinding> {
    [
        KeyBinding::new("secondary-1", FocusTerminalAt(0), None),
        KeyBinding::new("secondary-2", FocusTerminalAt(1), None),
        KeyBinding::new("secondary-3", FocusTerminalAt(2), None),
        KeyBinding::new("secondary-4", FocusTerminalAt(3), None),
        KeyBinding::new("secondary-5", FocusTerminalAt(4), None),
        KeyBinding::new("secondary-6", FocusTerminalAt(5), None),
        KeyBinding::new("secondary-7", FocusTerminalAt(6), None),
        KeyBinding::new("secondary-8", FocusTerminalAt(7), None),
        KeyBinding::new("secondary-9", FocusTerminalAt(8), None),
        KeyBinding::new("secondary-shift-1", OpenProjectAt(0), None),
        KeyBinding::new("secondary-shift-2", OpenProjectAt(1), None),
        KeyBinding::new("secondary-shift-3", OpenProjectAt(2), None),
        KeyBinding::new("secondary-shift-4", OpenProjectAt(3), None),
        KeyBinding::new("secondary-shift-5", OpenProjectAt(4), None),
        KeyBinding::new("secondary-shift-6", OpenProjectAt(5), None),
        KeyBinding::new("secondary-shift-7", OpenProjectAt(6), None),
        KeyBinding::new("secondary-shift-8", OpenProjectAt(7), None),
        KeyBinding::new("secondary-shift-9", OpenProjectAt(8), None),
        // macOS may reserve some Shift combinations for screenshots. Avoid AltGr on other platforms.
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-1", OpenProjectAt(0), None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-2", OpenProjectAt(1), None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-3", OpenProjectAt(2), None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-4", OpenProjectAt(3), None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-5", OpenProjectAt(4), None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-6", OpenProjectAt(5), None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-7", OpenProjectAt(6), None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-8", OpenProjectAt(7), None),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-alt-9", OpenProjectAt(8), None),
    ]
}

impl Workbench {
    pub(super) fn focus_terminal_at(&mut self, &FocusTerminalAt(index): &FocusTerminalAt, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking() || self.run_in_main_window(window, cx, move |this, window, cx| this.focus_terminal_at(&FocusTerminalAt(index), window, cx)) {
            return;
        }
        if index < self.terminals.len() {
            self.chrome.panel_open = true;
            self.select_terminal(index, window, cx);
        } else {
            // Preserve the existing split-editor shortcuts when that terminal does not exist.
            match index {
                0 => self.focus_left_group(&FocusLeftGroup, window, cx),
                1 => self.focus_right_group(&FocusRightGroup, window, cx),
                _ => {}
            }
        }
    }

    pub(super) fn open_project_at(&mut self, &OpenProjectAt(index): &OpenProjectAt, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking() || self.run_in_main_window(window, cx, move |this, window, cx| this.open_project_at(&OpenProjectAt(index), window, cx)) {
            return;
        }
        if let Some(project) = self.rail_projects(window, cx).get(index) {
            self.switch_to_project(project.id, window, cx);
        }
    }
}
