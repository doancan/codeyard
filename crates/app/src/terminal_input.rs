//! What the person sends to the program: keys and pastes.

use super::keys::{self, KeyAction, key_to_bytes};
use super::*;
use crate::terminal_keyboard::KeyboardRequest;

impl TerminalView {
    pub(super) fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Typing in the find bar: those keys bubble up here but are not for the shell.
        if self.find_has_focus(window, cx) {
            return;
        }
        let k = &ev.keystroke;
        // Any other key closes an open picture too, and still goes to the program.
        if self.close_picture(cx) && k.key == "escape" {
            cx.stop_propagation();
            return;
        }
        if self.cancels_composing(k) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        self.send_held(cx);
        let action = if ev.is_held { KeyAction::Repeat } else { KeyAction::Press };
        let bytes = self.key_bytes(k, action);
        let printable = bytes.as_deref().and_then(|data| std::str::from_utf8(data).ok());
        if crate::workbench::switching_terminal_input(window, printable, cx) {
            cx.stop_propagation();
            return;
        }
        // On Windows and Linux, Ctrl+C copies selected terminal text. Without a
        // selection it must still reach the program as the interrupt character.
        if !cfg!(target_os = "macos")
            && k.key == "c"
            && k.modifiers.control
            && !k.modifiers.shift
            && !k.modifiers.alt
            && !k.modifiers.platform
            && let Some(text) = self.selection_text()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.term.selection = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // The shell is gone: a key closes the tab, except those that read the output left behind (the copy above, paging).
        if self.exit.is_some() || self.error.is_some() {
            let reading = matches!(k.key.as_str(), "pageup" | "pagedown" | "home" | "end");
            if !k.modifiers.platform && !reading {
                cx.stop_propagation();
                cx.emit(TerminalEvent::CloseRequested);
            }
            return;
        }
        // A remote program cannot read the local image clipboard itself.
        // Preserve Ctrl+V for programs when there is no picture on the clipboard.
        if k.key == "v" && k.modifiers.control && !k.modifiers.shift && !k.modifiers.alt && !k.modifiers.platform && self.host.is_remote() {
            let pictures = self.clipboard_pictures(cx);
            if !pictures.is_empty() {
                cx.stop_propagation();
                self.paste_pictures(pictures, cx);
                return;
            }
        }
        let Some(bytes) = bytes else { return };
        // Ctrl+C with a selection inside the program copies it there (Claude Code), over SSH through OSC 52.
        if k.key == "c" && k.modifiers.control && !k.modifiers.alt && !k.modifiers.platform {
            self.program_mouse.note_copy_key();
        }
        if !self.keys_down.contains(&k.key) {
            self.keys_down.push(k.key.clone());
        }
        // Its text comes back from the input method (compose). One held down repeats here: the system would offer accents.
        if !ev.is_held && super::compose::is_text(k, &bytes) {
            return;
        }
        cx.stop_propagation();
        self.send_typed(bytes, k.key == "enter" && !k.modifiers.modified(), cx);
        if k.key == "pageup" && !k.modifiers.modified() {
            self.note_program_scroll();
        }
    }

    /// Send what the person typed; `enter`: with the Enter key.
    pub(super) fn send_typed(&mut self, bytes: Vec<u8>, enter: bool, cx: &mut Context<Self>) {
        self.term.selection = None;
        self.term.scroll_display(Scroll::Bottom);
        self.note_typed(enter);
        self.write(bytes);
        self.agent_answered(cx);
        cx.notify();
    }

    /// A key let go, told to a program that asked for it when it got the press.
    pub(super) fn on_key_up(&mut self, ev: &gpui::KeyUpEvent, _: &mut Window, _: &mut Context<Self>) {
        let Some(at) = self.keys_down.iter().position(|key| *key == ev.keystroke.key) else { return };
        self.keys_down.swap_remove(at);
        if let Some(bytes) = self.key_bytes(&ev.keystroke, KeyAction::Release) {
            self.write(bytes);
        }
    }

    /// What the program gets for a key.
    pub(super) fn key_bytes(&self, k: &gpui::Keystroke, action: KeyAction) -> Option<Vec<u8>> {
        let mode = *self.term.mode();
        let flags = self.keyboard.flags(mode.contains(TermMode::ALT_SCREEN));
        if flags != 0 {
            return keys::kitty_key(k, action, mode, flags);
        }
        if action == KeyAction::Release {
            return None;
        }
        // Without the protocol Shift+Enter is Enter everywhere. Coding agents take Alt+Enter as a new line; anything else could
        // take it for something else, so only they get it.
        if k.key == "enter" && k.modifiers.shift && !k.modifiers.control && !k.modifiers.platform && self.runs_agent_program() {
            return Some(b"\x1b\r".to_vec());
        }
        key_to_bytes(k, mode)
    }

    /// The program's request about the keyboard protocol.
    pub(super) fn on_keyboard_request(&mut self, request: KeyboardRequest) {
        let alternate = self.term.mode().contains(TermMode::ALT_SCREEN);
        if let Some(answer) = self.keyboard.apply(request, alternate) {
            self.events.send_event(TermEvent::PtyWrite(answer));
        }
    }

    pub(super) fn paste(&mut self, _: &TermPaste, window: &mut Window, cx: &mut Context<Self>) {
        if crate::workbench::switching_terminal_input(window, None, cx) {
            cx.stop_propagation();
            return;
        }
        let item = cx.read_from_clipboard();
        if self.paste_files(item.as_ref().and_then(|item| item.text()).as_deref(), cx) {
            return;
        }
        let Some(item) = item else { return };
        // Text wins: a spreadsheet or a document puts a picture of the selection on the clipboard beside its text. A picture alone
        // (a screenshot) is saved to a private temporary file and its path is pasted, which is how programs such as Claude Code
        // take an image in a terminal. Locally Ctrl+V is left to the program, which reads the clipboard itself.
        if item.text().is_none_or(|t| t.trim().is_empty())
            && let Some(image) = crate::terminal_image_paste::from_clipboard(item.clone())
        {
            self.paste_image(image, cx);
            return;
        }
        let Some(text) = item.text() else { return };
        let bracketed = self.term.mode().contains(TermMode::BRACKETED_PASTE);
        let settings = cx.global::<crate::settings::Settings>();
        let (policy, warn) = (settings.terminal_sanitize_paste, settings.terminal_warn_multiline);
        let p = crate::terminal_paste::prepare(&text, bracketed, policy);
        if crate::terminal_paste::needs_confirm(&p, bracketed, warn) {
            cx.emit(TerminalEvent::ConfirmPaste { data: p.data, lines: p.lines });
            return;
        }
        self.paste_confirmed(p.data);
    }

    /// Send a prepared paste.
    pub fn paste_confirmed(&mut self, data: Vec<u8>) {
        self.term.scroll_display(Scroll::Bottom);
        self.note_typed(false);
        self.write(data);
    }
}
