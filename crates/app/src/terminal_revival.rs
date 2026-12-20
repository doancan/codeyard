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

    /// The program the shell was launched with (`None`: the host's default shell).
    pub fn shell(&self) -> Option<&str> {
        self.launched.0.as_deref()
    }

    /// How the shell reads what is typed into it.
    pub fn shell_family(&self) -> crate::task_run::Family {
        crate::task_run::Family::of(self.shell(), self.host.info().os == "windows")
    }

    /// Whether it runs a one-off command for the app (a `git clone`) that a restart must not start again.
    pub fn is_transient(&self) -> bool {
        self.transient
    }

    /// Make it transient (see `is_transient`): it is left out of every saved session.
    pub fn mark_transient(&mut self) {
        self.transient = true;
    }

    /// Forget the program it runs and its arguments: an agent's hold its account's settings, so it is saved without them
    /// (a restart starts a shell in its place, or finds the agent by what `saved_agent` names).
    pub(crate) fn forget_program(&mut self) {
        self.launched = (None, None);
    }

    /// The agent it was saved with (taken back after a restart), saved again while nothing else claims it.
    pub(crate) fn saved_agent(&self) -> Option<&crate::terminal_session::AgentRef> {
        self.agent.as_ref()
    }

    pub(crate) fn set_saved_agent(&mut self, agent: Option<crate::terminal_session::AgentRef>) {
        self.agent = agent;
    }

    /// The title, when it was set on purpose (a rename or a task) rather than by the shell.
    pub fn fixed_title(&self) -> Option<String> {
        self.title_locked.then(|| self.title.to_string())
    }
}
