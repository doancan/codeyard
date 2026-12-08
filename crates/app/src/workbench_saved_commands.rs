//! Saved terminal commands (`terminal.commands`): commands such as `claude`, `claude-t` or `codex` that a person starts again
//! and again. Each opens a terminal of its own that types it into the shell, so aliases and functions of the person's shell
//! work, and the terminal is named after it; on an SSH project it runs on the host. They are at the top of the New Terminal
//! menu and in *Terminal: Run Saved Command…*; *Terminal: Save Command…* adds one to the user's settings.

use super::*;

/// How many commands the menu holds; more would bury the rest of it.
pub(crate) const MAX_SAVED_COMMANDS: usize = 20;

/// `typed` as a command to keep, or why it cannot be one.
pub(super) fn saved_command(typed: &str, kept: &[String]) -> Result<String, &'static str> {
    let command = typed.trim();
    if command.is_empty() {
        return Err(crate::i18n::t("Type the command to keep, e.g. claude"));
    }
    if command.contains(['\n', '\r', '\0']) {
        return Err(crate::i18n::t("A saved command is one line."));
    }
    if kept.iter().any(|k| k == command) {
        return Err(crate::i18n::t("This command is already saved."));
    }
    if kept.len() >= MAX_SAVED_COMMANDS {
        return Err(crate::i18n::t("Remove a saved command first: the menu holds 20."));
    }
    Ok(command.to_string())
}

impl Workbench {
    pub(super) fn saved_commands(cx: &App) -> Vec<String> {
        cx.global::<Settings>().terminal_commands.clone()
    }

    /// Open a terminal in the project's folder that runs saved command `ix`.
    pub(super) fn run_saved_command(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = Self::saved_commands(cx).get(ix).cloned() else { return };
        let cwd = self.active_root(cx);
        let before = self.terminals.len();
        self.new_terminal_in(cwd, window, cx);
        if self.terminals.len() == before {
            return;
        }
        if let Some(term) = self.terminals.last().cloned() {
            term.update(cx, |t, _| {
                t.set_fixed_title(command.clone());
                t.send_lines(&command);
            });
        }
        self.persist_terminals(cx);
        cx.notify();
    }

    /// "Terminal: Run Saved Command…": a list of the saved commands, with a row to save a new one.
    pub(super) fn pick_saved_command(&mut self, _: &RunSavedCommand, window: &mut Window, cx: &mut Context<Self>) {
        let commands = Self::saved_commands(cx);
        if commands.is_empty() {
            return self.save_terminal_command(&SaveTerminalCommand, window, cx);
        }
        let mut items: Vec<PickItem> = commands.iter().map(|c| PickItem { label: c.clone().into(), detail: None, keys: None }).collect();
        items.push(PickItem { label: crate::i18n::t("Save a Command…").into(), detail: None, keys: None });
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Run a saved command"), "", None, cx));
        self.show_overlay(picker, OverlayKind::SavedCommand, window, cx);
    }

    /// "Terminal: Save Command…".
    pub(super) fn save_terminal_command(&mut self, _: &SaveTerminalCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.show_input(InputPurpose::SaveCommand, crate::i18n::t("Save"), crate::i18n::t("Command to keep, e.g. claude"), "", window, cx);
    }

    pub(super) fn finish_save_command(&mut self, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        let mut kept = Self::saved_commands(cx);
        match saved_command(&typed, &kept) {
            Ok(command) => {
                kept.push(command);
                self.write_setting("terminal.commands", serde_json::json!(kept), window, cx);
            }
            Err(why) => {
                self.notify(NoticeSource::Terminal, Notice::Info(why.into()));
                cx.notify();
            }
        }
    }

    /// "Terminal: Remove Saved Command…".
    pub(super) fn pick_command_to_forget(&mut self, _: &RemoveSavedCommand, window: &mut Window, cx: &mut Context<Self>) {
        let commands = Self::saved_commands(cx);
        if commands.is_empty() {
            self.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::t("No command is saved yet.").into()));
            return cx.notify();
        }
        let items: Vec<PickItem> = commands.iter().map(|c| PickItem { label: c.clone().into(), detail: None, keys: None }).collect();
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Remove a saved command"), "", None, cx));
        self.show_overlay(picker, OverlayKind::ForgetCommand, window, cx);
    }

    /// Take saved command `ix` off the list in the user's settings.
    pub(super) fn forget_saved_command(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut kept = Self::saved_commands(cx);
        if ix < kept.len() {
            kept.remove(ix);
            self.write_setting("terminal.commands", serde_json::json!(kept), window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn a_saved_command_opens_a_terminal_named_after_it(cx: &mut gpui::TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        cx.update(|_, cx| cx.global_mut::<Settings>().terminal_commands = vec!["claude".into(), "codex --yolo".into()]);
        wb.update_in(cx, |wb, window, cx| wb.run_saved_command(1, window, cx));
        wb.read_with(cx, |wb, cx| {
            assert_eq!(wb.terminals.len(), 1);
            assert_eq!(wb.terminals[0].read(cx).title.as_ref(), "codex --yolo");
            assert!(wb.chrome.panel_open);
        });
        // An index past the list (the setting changed meanwhile) opens nothing.
        wb.update_in(cx, |wb, window, cx| wb.run_saved_command(5, window, cx));
        assert_eq!(wb.read_with(cx, |wb, _| wb.terminals.len()), 1);
    }

    #[gpui::test]
    fn the_short_saved_command_list_keeps_the_palette_width(cx: &mut gpui::TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        cx.update(|_, cx| cx.global_mut::<Settings>().terminal_commands = vec!["agy".into()]);
        wb.update_in(cx, |wb, window, cx| wb.pick_saved_command(&RunSavedCommand, window, cx));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let layer = cx.debug_bounds("picker-layer").expect("the picker is drawn");
        assert_eq!(f32::from(layer.size.width), crate::ui::layout::PALETTE_W, "a list of short names is not a narrow strip");
    }

    #[test]
    fn a_command_is_kept_once_on_one_line() {
        let kept = vec!["claude".to_string()];
        assert_eq!(saved_command("  codex --yolo ", &kept), Ok("codex --yolo".into()));
        assert!(saved_command("claude", &kept).is_err());
        assert!(saved_command("   ", &kept).is_err());
        assert!(saved_command("a\nb", &kept).is_err());
        let full: Vec<String> = (0..MAX_SAVED_COMMANDS).map(|i| format!("c{i}")).collect();
        assert!(saved_command("new", &full).is_err());
    }
}
