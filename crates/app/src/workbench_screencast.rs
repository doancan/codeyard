//! Workbench: *Help: Toggle Keystroke Display*. While it is on, the keys pressed in this window are shown in a small overlay
//! (screencast.rs), for presentations and recordings. The display is a runtime toggle of this window: it is off at every start.
//! Privacy comes first: nothing is shown while a hidden input has the keyboard, a terminal only ever gets shortcuts, and no key
//! is saved or logged.

use std::time::Duration;

use super::*;
use crate::screencast::Focus;

#[cfg(test)]
#[path = "workbench_screencast_tests.rs"]
mod tests;

gpui::actions!(workbench, [ToggleKeystrokeDisplay]);

impl Workbench {
    pub(in crate::workbench) fn toggle_keystroke_display(&mut self, _: &ToggleKeystrokeDisplay, _: &mut Window, cx: &mut Context<Self>) {
        if self.cast.is_on() {
            self.cast.listener = None;
            self.cast.overlay.update(cx, |overlay, cx| overlay.hide(cx));
            self.notify(NoticeSource::App, Notice::Info(crate::i18n::t("Keystroke display is off").into()));
        } else {
            let me = cx.weak_entity();
            // Before any shortcut acts, so the key is seen as pressed and the keyboard is where it was when it was pressed.
            self.cast.listener = Some(cx.intercept_keystrokes(move |event, window, cx| {
                me.update(cx, |workbench, cx| workbench.show_pressed_key(&event.keystroke, window, cx)).ok();
            }));
            self.notify(NoticeSource::App, Notice::Info(crate::i18n::t("Keystroke display is on").into()));
        }
        cx.notify();
    }

    fn show_pressed_key(&mut self, key: &gpui::Keystroke, window: &Window, cx: &mut Context<Self>) {
        if window.window_handle() != self.window_handle {
            return;
        }
        let settings = cx.global::<Settings>();
        let (mode, duration) = (settings.screencast_mode, Duration::from_millis(settings.screencast_duration.into()));
        if !crate::screencast::is_shown(mode, self.keyboard_focus(window, cx), key) {
            return;
        }
        let label = crate::commands::format_keystroke(key);
        self.cast.overlay.update(cx, |overlay, cx| overlay.show(label, duration, cx));
    }

    /// Where the keyboard is, for the privacy gate. Anything that may hold a secret counts, an open overlay before a terminal.
    fn keyboard_focus(&self, window: &Window, cx: &App) -> Focus {
        if self.overlay.as_ref().is_some_and(|o| o.kind.takes_secret() || o.picker.read(cx).masked()) {
            return Focus::Secret;
        }
        let in_terminal = self
            .terminals
            .iter()
            .chain(self.editor_terminals())
            .chain(self.agent_terminal().as_ref())
            .any(|terminal| terminal.focus_handle(cx).contains_focused(window, cx));
        if in_terminal { Focus::Terminal } else { Focus::Other }
    }

    #[cfg(test)]
    pub(crate) fn keystroke_display_on(&self) -> bool {
        self.cast.is_on()
    }

    #[cfg(test)]
    pub(crate) fn keystrokes_shown(&self, cx: &App) -> Vec<String> {
        self.cast.overlay.read(cx).labels()
    }
}
