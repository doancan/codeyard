//! What the terminal does on its own account, outside the shell's output: getting out of a mode a program left on.

use super::*;

impl TerminalView {
    /// Get out of a mode a program left on: a dropped SSH connection or a killed program (Claude Code, tmux, vim) cannot
    /// switch off the mouse reporting, the alternate screen or the application keys it had turned on, and the terminal
    /// then types `^[[<0;12;5M` at every click. Text and history stay; the shell is not told anything.
    pub(super) fn reset(&mut self, _: &TermReset, _: &mut Window, cx: &mut Context<Self>) {
        self.reset_modes();
        cx.notify();
    }

    pub(super) fn reset_modes(&mut self) {
        // Mouse reporting (X10, button, any-motion, focus, UTF-8, SGR, urxvt), alternate screen, application cursor keys
        // and keypad, bracketed paste (the shell turns it on again at its next prompt), shown cursor, default colours and attributes.
        self.feed(b"\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1005l\x1b[?1006l\x1b[?1015l\x1b[?2004l\x1b[?1049l\x1b[?1l\x1b>\x1b[?25h\x1b[0m");
        self.keyboard = Default::default();
        self.follow_theme(false);
        self.status.clear(None);
        self.wheel = Default::default();
        self.selecting = false;
        self.term.scroll_display(Scroll::Bottom);
    }
}
