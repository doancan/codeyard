//! What the person sends to the program: keys and pastes.

use super::*;

impl TerminalView {
    pub(super) fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Typing in the find bar: those keys bubble up here but are not for the shell.
        if self.find_has_focus(window, cx) {
            return;
        }
        let k = &ev.keystroke;
        let bytes = key_to_bytes(k, *self.term.mode());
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
            && let Some(text) = self.term.selection_to_string().filter(|s| !s.is_empty())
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
        // Preserve Ctrl+V for programs when there is no image on the clipboard.
        if k.key == "v"
            && k.modifiers.control
            && !k.modifiers.shift
            && !k.modifiers.alt
            && !k.modifiers.platform
            && self.host.is_remote()
            && let Some(image) =
                cx.read_from_clipboard().filter(|item| item.text().is_none_or(|t| t.trim().is_empty())).and_then(crate::terminal_image_paste::from_clipboard)
        {
            cx.stop_propagation();
            self.paste_image(image, cx);
            return;
        }
        let Some(bytes) = bytes else { return };
        // Ctrl+C with a selection inside the program copies it there (Claude Code), over SSH through OSC 52.
        if k.key == "c" && k.modifiers.control && !k.modifiers.alt && !k.modifiers.platform {
            self.program_mouse.note_copy_key();
        }
        cx.stop_propagation();
        self.term.selection = None;
        self.term.scroll_display(Scroll::Bottom);
        self.write(bytes);
        cx.notify();
    }

    pub(super) fn paste_image(&mut self, image: gpui::Image, cx: &mut Context<Self>) {
        if self.closed.get() || self.exit.is_some() || self.error.is_some() || (self.pty.is_none() && !self.starting) {
            return;
        }
        let host = self.host.clone();
        let pty = self.pty;
        let task = cx.background_executor().spawn(async move { crate::terminal_image_paste::save_remote_image(host.as_ref(), image) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                // None -> Some is a normal startup transition. A different
                // existing PTY, or a closed/failed terminal, cannot accept this paste.
                if this.closed.get()
                    || this.exit.is_some()
                    || this.error.is_some()
                    || (pty.is_some() && this.pty != pty)
                    || (this.pty.is_none() && !this.starting)
                {
                    return;
                }
                match result {
                    Ok(path) => {
                        let bracketed = this.term.mode().contains(TermMode::BRACKETED_PASTE);
                        let data = crate::terminal_paste::prepare(&path, bracketed, crate::terminal_paste::Sanitize::Auto).data;
                        this.paste_confirmed(data);
                    }
                    Err(error) => cx.emit(TerminalEvent::ImagePasteFailed(error)),
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn paste(&mut self, _: &TermPaste, window: &mut Window, cx: &mut Context<Self>) {
        if crate::workbench::switching_terminal_input(window, None, cx) {
            cx.stop_propagation();
            return;
        }
        let Some(item) = cx.read_from_clipboard() else { return };
        // Text wins: a spreadsheet or a document puts a picture of the selection on the clipboard beside its text. A picture alone
        // (a screenshot) is saved to a private temporary file and its path is pasted, which is how programs such as Claude Code
        // take an image in a terminal. Locally Ctrl+V is left to the program, which reads the clipboard itself.
        if (self.host.is_remote() || cfg!(unix))
            && item.text().is_none_or(|t| t.trim().is_empty())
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
        self.write(data);
    }
}
