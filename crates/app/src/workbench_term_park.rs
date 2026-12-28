//! Workbench: Reload Window and Remote: Reconnect keep the terminals' views. The shells run on in the window's session on the
//! server; the views leave the panel, the editor groups and their own windows, wait while the window attaches to its new
//! connection, and go back to their places when each shell is taken back with its token. So a terminal shows what it showed,
//! with its history, colours, modes and command marks. The views wait in memory only, and only for this window's own
//! session: a view goes back to the shell whose token it holds and to no other.

use gpui::{App, Context, Entity, Window};

use crate::terminal::TerminalView;
use crate::terminal_session::SavedPty;
use crate::workbench::{Bottom, Workbench};

/// The views of a reloading window's terminals.
pub(in crate::workbench) struct Parked {
    session: String,
    terms: Vec<Entity<TerminalView>>,
    /// The panel showed its terminals, and which two were side by side.
    panel_open: bool,
    split: Option<(Entity<TerminalView>, Entity<TerminalView>)>,
    /// The terminals of the panel, and those outside it, are back in their places.
    panel_placed: bool,
    moved_placed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::workbench) enum Places {
    Panel,
    Moved,
}

impl Workbench {
    /// Take the views of the terminals that can be taken back out of their places. What stays (a shell that is only
    /// starting, a task's output) is closed with the old connection.
    pub(in crate::workbench) fn park_terminals(&mut self, cx: &mut App) -> Parked {
        let mut terms = Vec::new();
        let kept = |t: &Entity<TerminalView>, cx: &App| t.read(cx).token().is_some();
        terms.extend(self.terminals.extract_if(.., |t| kept(t, cx)));
        for g in std::iter::once(&mut self.tabs.current).chain(self.tabs.groups.values_mut()) {
            terms.extend(g.terminals.extract_if(.., |t| kept(t, cx)));
        }
        let windows: Vec<_> = self.chrome.detached.extract_if(.., |d| kept(&d.term, cx)).collect();
        for d in windows {
            d.window.update(cx, |_, window, _| window.remove_window()).ok();
            terms.push(d.term);
        }
        // Listened to again when they are back.
        self.term_subs.retain(|(term, _)| !terms.iter().any(|t| t.downgrade() == *term));
        for t in &terms {
            t.update(cx, |t, _| t.park());
        }
        Parked {
            session: self.remote.host.session().unwrap_or_default(),
            terms,
            panel_open: self.chrome.panel_open && self.chrome.bottom == Bottom::Terminal,
            split: self.term_split.take(),
            panel_placed: false,
            moved_placed: false,
        }
    }

    /// The view that showed the terminal of `token` before the reload, if this window still is in that session.
    pub(in crate::workbench) fn unpark(&mut self, token: Option<&SavedPty>, cx: &App) -> Option<Entity<TerminalView>> {
        let token = token?;
        let session = self.remote.host.session();
        let parked = self.persist.parked.as_mut().filter(|p| Some(&p.session) == session.as_ref())?;
        let at = parked.terms.iter().position(|t| t.read(cx).token() == Some(token))?;
        Some(parked.terms.swap_remove(at))
    }

    /// The view of a saved terminal whose shell is gone, back where it was: one that had exited on its own stays as it ended,
    /// any other goes on with a new shell. An agent's terminal is brought back as an agent (`resume_saved_agent`).
    pub(in crate::workbench) fn unpark_without_shell(
        &mut self,
        token: Option<&SavedPty>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        let term = self.unpark(token, cx)?;
        if term.read(cx).saved(0).is_some_and(|saved| saved.agent.is_some()) {
            return None;
        }
        self.restart_lost_terminal(&term, cx);
        self.adopt_terminal(&term, window, cx);
        Some(term)
    }

    /// The server lost the window's session: every terminal whose shell went with it, wherever it is, gets a new one.
    pub(in crate::workbench) fn restart_lost_terminals(&mut self, cx: &mut Context<Self>) {
        let grouped = std::iter::once(&self.tabs.current).chain(self.tabs.groups.values()).flat_map(|g| g.terminals.iter());
        let terms: Vec<_> = self.terminals.iter().chain(grouped).chain(self.chrome.detached.iter().map(|d| &d.term)).cloned().collect();
        for term in &terms {
            self.restart_lost_terminal(term, cx);
        }
    }

    fn restart_lost_terminal(&self, term: &Entity<TerminalView>, cx: &mut Context<Self>) {
        // An agent this window runs is never started twice, nor replaced by a shell.
        if self.agent_ref_for(term).is_none() && term.read(cx).lost_its_shell() {
            let ((host, keep), fallback) = (self.terminal_host(), self.root(cx));
            term.update(cx, |t, cx| t.restart(host, fallback, keep, cx));
        }
    }

    /// The terminals of `places` are back. Once all are, views whose shells were not taken back are let go.
    pub(in crate::workbench) fn parked_placed(&mut self, places: Places) {
        let Some(parked) = self.persist.parked.as_mut() else { return };
        match places {
            Places::Panel => {
                parked.panel_placed = true;
                let shown = std::mem::take(&mut parked.panel_open);
                self.term_split = parked.split.take().filter(|(l, r)| self.terminals.contains(l) && self.terminals.contains(r));
                if shown && !self.terminals.is_empty() {
                    self.chrome.panel_open = true;
                    self.chrome.bottom = Bottom::Terminal;
                }
            }
            Places::Moved => parked.moved_placed = true,
        }
        if self.persist.parked.as_ref().is_some_and(|p| p.panel_placed && p.moved_placed) {
            self.persist.parked = None;
        }
    }
}
