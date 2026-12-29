//! Workbench: Reload Window and Remote: Reconnect keep the terminals' views. The shells run on in the window's session on the
//! server; the views leave the panel, the editor groups and their own windows, wait while the window attaches to its new
//! connection, and go back to their places when each shell is taken back with its token. So a terminal shows what it showed,
//! with its history, colours, modes and command marks. The views wait in memory only, and only for this window's own
//! session: a view goes back to the shell whose token it holds and to no other.

use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Window};

use super::Fate;
use crate::terminal::TerminalView;
use crate::terminal_session::{SavedPty, SavedTerminal};
use crate::workbench::{Bottom, Workbench};

/// Taking a shell back got no answer though the connection is up: when it is asked for again.
const ASK_AGAIN_AFTER_SECS: [u64; 5] = [2, 5, 15, 30, 60];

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
    /// starting, a task's output) is closed with the old connection. Views that still wait from an attach before go along.
    pub(in crate::workbench) fn park_terminals(&mut self, cx: &mut App) -> Parked {
        let waiting = self.persist.parked.take();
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
        if let Some(waiting) = waiting.filter(|w| Some(&w.session) == self.remote.host.session().as_ref()) {
            terms.extend(waiting.terms.iter().cloned());
            return Parked { terms, panel_placed: false, moved_placed: false, ..waiting };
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

    /// The views wait for their shells to be taken back: what is saved names them all, the window does not have them yet.
    pub(in crate::workbench) fn terminals_on_their_way(&self) -> bool {
        self.persist.term_restoring && self.persist.parked.is_some()
    }

    /// The view that showed the terminal of `token` before the reload, if this window still is in that session.
    pub(in crate::workbench) fn unpark(&mut self, token: Option<&SavedPty>, cx: &App) -> Option<Entity<TerminalView>> {
        let token = token?;
        let session = self.remote.host.session();
        let parked = self.persist.parked.as_mut().filter(|p| Some(&p.session) == session.as_ref())?;
        let at = parked.terms.iter().position(|t| t.read(cx).token() == Some(token))?;
        Some(parked.terms.swap_remove(at))
    }

    /// The view of a saved terminal that was not taken back, and what became of its shell (`settle`): the view from before a
    /// reload, or after a start of the app a new one if the shell may still run. `None` when a new shell is to take its place.
    /// An agent's terminal is brought back as an agent (`resume_saved_agent`).
    pub(in crate::workbench) fn view_without_shell(
        &mut self,
        saved: &SavedTerminal,
        fate: Fate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        let parked = self.unpark(saved.token.as_ref(), cx);
        if saved.agent.is_some() || parked.as_ref().and_then(|t| t.read(cx).saved(0)).is_some_and(|saved| saved.agent.is_some()) {
            return None;
        }
        let may_run = matches!(fate, Fate::Unknown) && self.persist.restore_same_session && saved.token.is_some();
        let host = self.terminal_host().0;
        let term = parked.or_else(|| may_run.then(|| cx.new(|cx| TerminalView::waiting(host, saved, cx))))?;
        self.adopt_terminal(&term, window, cx);
        self.settle(&term, fate, self.persist.restore_asked_at, 1, cx);
        Some(term)
    }

    /// What became of the shell of `term`, asked for the `asked`th time on a connection that had
    /// come back `asked_at` times. A shell is
    /// replaced only when it is proven gone with its session; one that ended by itself stays ended.
    fn settle(&self, term: &Entity<TerminalView>, fate: Fate, asked_at: u64, asked: usize, cx: &mut Context<Self>) {
        let unstarted = term.read(cx).token().is_some_and(SavedPty::is_unstarted);
        let host = self.terminal_host().0;
        match fate {
            _ if !term.read(cx).lost_its_shell() => {}
            Fate::Unknown => {
                term.update(cx, |t, cx| t.wait_for_its_shell(host, cx));
                // The connection dropped and came back meanwhile: nobody will say so again. Or it is up and the server did not
                // answer in time.
                self.take_waiting_terminal(term, if self.remote.reconnects == asked_at { asked } else { 0 }, cx);
            }
            Fate::Ended(events) if !unstarted => term.update(cx, |t, cx| t.resume_ended(host, events, cx)),
            Fate::Ended(_) | Fate::Gone => self.restart_lost_terminal(term, cx),
        }
    }

    /// Every terminal of this window that runs a shell or waits for one, wherever it is.
    pub(in crate::workbench) fn all_terminals(&self) -> Vec<Entity<TerminalView>> {
        let grouped = std::iter::once(&self.tabs.current).chain(self.tabs.groups.values()).flat_map(|g| g.terminals.iter());
        self.terminals.iter().chain(grouped).chain(self.chrome.detached.iter().map(|d| &d.term)).cloned().collect()
    }

    /// The connection came back by itself. With the session gone, every shell went with it and gets a successor (one that
    /// could not be started is not tried again and again); else the terminals still waiting for their shells look for them.
    pub(in crate::workbench) fn terminals_reconnected(&mut self, resumed: bool, cx: &mut Context<Self>) {
        self.remote.reconnects += 1;
        for term in self.all_terminals() {
            if term.read(cx).launch_failed() {
                continue;
            }
            term.update(cx, |t, _| t.connection_is_back());
            if !resumed {
                self.restart_lost_terminal(&term, cx);
            } else if term.read(cx).waits_for_its_shell() {
                self.take_waiting_terminal(&term, 0, cx);
            }
        }
    }

    /// Look for the shell `term` waits for on this window's connection, which was `asked` for it before without an answer. After
    /// a few times (`ASK_AGAIN_AFTER_SECS`) only the next reconnect asks again.
    fn take_waiting_terminal(&self, term: &Entity<TerminalView>, asked: usize, cx: &mut Context<Self>) {
        let Some(token) = term.read(cx).token().cloned() else { return };
        if token.is_unstarted() {
            return self.restart_lost_terminal(term, cx);
        }
        let wait = match asked {
            0 => None,
            n if n > ASK_AGAIN_AFTER_SECS.len() => return,
            n => Some(Duration::from_secs(ASK_AGAIN_AFTER_SECS[n - 1])),
        };
        let (host, asked_at) = (self.terminal_host().0, self.remote.reconnects);
        let term = term.downgrade();
        // Not held while waiting: a connection the window leaves meanwhile says goodbye at once.
        let host = std::sync::Arc::downgrade(&host);
        cx.spawn(async move |this, cx| {
            if let Some(wait) = wait {
                cx.background_executor().timer(wait).await;
                // A reconnect asked meanwhile, or nothing waits any more.
                let due = this.read_with(cx, |this, cx| this.remote.reconnects == asked_at && term.upgrade().is_some_and(|t| t.read(cx).waits_for_its_shell()));
                if !due.unwrap_or(false) {
                    return;
                }
            }
            let Some(host) = host.upgrade() else { return };
            let (on, wanted) = (host.clone(), token.clone());
            let found = cx.background_executor().spawn(async move { super::take_back(on.as_ref(), &wanted) }).await;
            this.update(cx, |this, cx| {
                let Some(term) = term.upgrade() else { return };
                // Reloaded or settled meanwhile: whoever did that looked again.
                let waits = term.read(cx).waits_for_its_shell() && term.read(cx).token() == Some(&token);
                if !waits || !std::sync::Arc::ptr_eq(&this.terminal_host().0, &host) {
                    return;
                }
                match found {
                    Ok(back) => term.update(cx, |t, cx| t.resume(host, back, cx)),
                    Err(fate) => this.settle(&term, fate, asked_at, asked + 1, cx),
                }
            })
            .ok();
        })
        .detach();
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
