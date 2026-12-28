//! Workbench: Reload Window and Remote: Reconnect keep the terminals' views. The shells run on in the window's session on the
//! server; the views leave the panel, the editor groups and their own windows, wait while the window attaches to its new
//! connection, and go back to their places when each shell is taken back with its token. So a terminal shows what it showed,
//! with its history, colours, modes and command marks. The views wait in memory only, and only for this window's own
//! session: a view goes back to the shell whose token it holds and to no other.

use gpui::{App, Entity};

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
