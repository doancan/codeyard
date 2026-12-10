//! A terminal started in place of one from the previous session: what is saved of it (a fixed title). Nothing of the
//! old session is run again.

use super::*;

impl TerminalView {
    pub fn has_exited(&self) -> bool {
        self.exit.is_some()
    }

    /// Exit status reported by the process host, if available.
    pub(crate) fn exit_code(&self) -> Option<i32> {
        self.exit.flatten()
    }

    /// A terminal whose program could not be started.
    pub(crate) fn launch_failed(&self) -> bool {
        self.error.is_some()
    }

    /// Whether a shell runs in it (a task's output terminal has none).
    pub fn has_shell(&self) -> bool {
        self.has_shell
    }

    /// Whether it runs a one-off command for the app (a `git clone`) that a restart must not start again.
    pub fn is_transient(&self) -> bool {
        self.transient
    }

    /// Make it transient (see `is_transient`): it is left out of every saved session.
    pub fn mark_transient(&mut self) {
        self.transient = true;
    }

    /// The title, when it was set on purpose (a rename or a task) rather than by the shell.
    pub fn fixed_title(&self) -> Option<String> {
        self.title_locked.then(|| self.title.to_string())
    }
}
