//! The terminals' recent commands and folders (*Terminal: Run Recent Command…*, *Terminal: Go to Recent Directory…*). The lists belong to the workspace (its host and folder) and are kept in the
//! state store while `terminal.history.persist` is on, read again before each change so that two windows of one workspace
//! add to the same lists; with it off they last for the session. A pick is typed at the prompt and never run: the person
//! reads it and presses Enter.

use gpui::WeakEntity;

use super::*;
use crate::terminal_fixes::Fix;
use crate::terminal_history::{Entry, RecentHistory};

/// Where a workspace's recent commands and folders are kept.
pub(super) fn history_key(workspace: i64) -> String {
    format!("terminal-history:{workspace}")
}

#[derive(Default)]
pub(super) struct TermHistoryState {
    /// The lists of this session while `terminal.history.persist` is off, with the workspace they belong to.
    session: Option<(Option<i64>, RecentHistory)>,
}

/// What a terminal pick list offers, and the terminal it types into.
pub(super) enum TerminalPick {
    /// Commands to type.
    Commands(WeakEntity<TerminalView>, Vec<String>),
    /// `cd` lines to type, one per folder.
    Dirs(WeakEntity<TerminalView>, Vec<String>),
    /// Quick fixes for the terminal's last failed command (workbench_term_fixes.rs).
    Fixes(WeakEntity<TerminalView>, Vec<Fix>),
}

impl Workbench {
    /// The terminal a terminal command is about: the focused one, else the panel's active one, else the one in front of
    /// the editor area.
    pub(super) fn history_target(&self, window: &Window, cx: &App) -> Option<Entity<TerminalView>> {
        let focused = self.terminals.iter().chain(self.front_editor_terminal().as_ref()).find(|t| t.focus_handle(cx).contains_focused(window, cx)).cloned();
        focused.or_else(|| self.active_terminal()).or_else(|| self.front_editor_terminal())
    }

    /// The saved lists of this workspace (empty when none are saved, or saving is off).
    fn saved_history(&self, cx: &App) -> Option<RecentHistory> {
        let (Some(ws), Some(state)) = (self.persist.workspace_id, &self.persist.state) else { return None };
        cx.global::<Settings>().terminal_history_persist.then(|| state.get(&history_key(ws)).map(|t| RecentHistory::from_json(&t)).unwrap_or_default())
    }

    /// The lists as they are now: saved, or this session's.
    fn recent_history(&self, cx: &App) -> RecentHistory {
        self.saved_history(cx).unwrap_or_else(|| match &self.persist.term_history.session {
            Some((ws, history)) if *ws == self.persist.workspace_id => history.clone(),
            _ => RecentHistory::default(),
        })
    }

    /// A terminal saw a command run or its shell change folder.
    pub(super) fn terminal_recorded(&mut self, entry: Entry, cx: &mut Context<Self>) {
        if let Some(mut saved) = self.saved_history(cx) {
            if saved.record(entry)
                && let (Some(ws), Some(state)) = (self.persist.workspace_id, &self.persist.state)
                && let Err(e) = state.set(&history_key(ws), &saved.to_json())
            {
                self.notify(NoticeSource::Terminal, Notice::Warning(crate::i18n::tf("Could not save the recent terminal commands: {}", &[&e]).into()));
                cx.notify();
            }
            return;
        }
        let ws = self.persist.workspace_id;
        let session = &mut self.persist.term_history.session;
        if session.as_ref().is_none_or(|(at, _)| *at != ws) {
            *session = Some((ws, RecentHistory::default()));
        }
        if let Some((_, history)) = session {
            history.record(entry);
        }
    }

    /// Part of *Terminal: Clear Saved Terminal History*: the recent commands and folders go too.
    pub(super) fn clear_recent_terminal_history(&mut self) {
        self.persist.term_history.session = None;
        if let (Some(ws), Some(state)) = (self.persist.workspace_id, &self.persist.state)
            && let Err(e) = state.remove(&history_key(ws))
        {
            self.notify(NoticeSource::Terminal, Notice::Warning(crate::i18n::tf("Could not clear the recent terminal commands: {}", &[&e]).into()));
        }
    }

    /// The terminal to type a pick into, or why there is none (a notice).
    fn pick_target(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<Entity<TerminalView>> {
        let Some(term) = self.history_target(window, cx) else {
            self.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::t("Open a terminal first.").into()));
            cx.notify();
            return None;
        };
        if !term.read(cx).at_prompt() {
            self.notify_not_at_prompt(cx);
            return None;
        }
        Some(term)
    }

    pub(super) fn show_terminal_pick(&mut self, items: Vec<PickItem>, title: &str, pick: TerminalPick, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], title, "", None, cx));
        self.show_overlay(picker, OverlayKind::TerminalPick(pick), window, cx);
    }

    /// *Terminal: Run Recent Command…*: the workspace's recent commands, newest first; the pick is typed, not run.
    pub(super) fn pick_recent_command(&mut self, _: &RunRecentCommand, window: &mut Window, cx: &mut Context<Self>) {
        let Some(term) = self.pick_target(window, cx) else { return };
        let commands = self.recent_history(cx).commands().to_vec();
        if commands.is_empty() {
            self.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::t("No recent commands yet: shell integration records the commands you run.").into()));
            return cx.notify();
        }
        let items = commands.iter().map(|c| PickItem { label: c.clone().into(), detail: None, keys: None }).collect();
        self.show_terminal_pick(items, crate::i18n::t("Type a recent command"), TerminalPick::Commands(term.downgrade(), commands), window, cx);
    }

    /// *Terminal: Go to Recent Directory…*: the folders the shells were in, newest first; a pick types its `cd`.
    pub(super) fn pick_recent_directory(&mut self, _: &GoToRecentDirectory, window: &mut Window, cx: &mut Context<Self>) {
        let Some(term) = self.pick_target(window, cx) else { return };
        let shell = crate::terminal_history::ShellKind::of(term.read(cx).shell(), self.remote.host.info().os == "windows");
        let (dirs, lines): (Vec<String>, Vec<String>) =
            self.recent_history(cx).dirs().iter().filter_map(|d| Some((d.clone(), crate::terminal_history::cd_command(d, shell)?))).unzip();
        if dirs.is_empty() {
            self.notify(
                NoticeSource::Terminal,
                Notice::Info(crate::i18n::t("No recent folders yet: shell integration records the folders your shell is in.").into()),
            );
            return cx.notify();
        }
        let items = dirs.into_iter().map(|d| PickItem { label: d.into(), detail: None, keys: None }).collect();
        self.show_terminal_pick(items, crate::i18n::t("Go to a recent folder"), TerminalPick::Dirs(term.downgrade(), lines), window, cx);
    }

    pub(super) fn on_terminal_pick_event(&mut self, event: &PickerEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PickerEvent::Confirm(Pick::Item { index, .. }) => {
                let index = *index;
                let Some(Overlay { kind: OverlayKind::TerminalPick(pick), .. }) = self.close_overlay(window, cx) else { return };
                let (term, text) = match pick {
                    TerminalPick::Commands(term, list) | TerminalPick::Dirs(term, list) => (term, list.get(index).cloned()),
                    TerminalPick::Fixes(term, fixes) => return self.chose_quick_fix(term, fixes, index, window, cx),
                };
                if let (Some(term), Some(text)) = (term.upgrade(), text) {
                    self.type_at_terminal_prompt(&term, &text, window, cx);
                }
            }
            PickerEvent::Dismiss => {
                self.close_overlay(window, cx);
            }
            _ => {}
        }
    }

    /// Type `text` at `term`'s prompt and put the keyboard there, for the person to read it and press Enter.
    pub(super) fn type_at_terminal_prompt(&mut self, term: &Entity<TerminalView>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !term.update(cx, |t, _| t.type_at_prompt(text)) {
            return self.notify_not_at_prompt(cx);
        }
        window.focus(&term.focus_handle(cx));
        cx.notify();
    }

    /// Text is typed only at a shell prompt (`TerminalView::at_prompt`).
    fn notify_not_at_prompt(&mut self, cx: &mut Context<Self>) {
        self.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::t("This terminal is not at a shell prompt: wait for the prompt.").into()));
        cx.notify();
    }
}

#[cfg(test)]
#[path = "workbench_term_history_tests.rs"]
mod tests;
