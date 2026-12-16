//! A project selection precedes native keyboard ownership. Keep that interval local to the window group.
use super::*;
use gpui::{AnyWindowHandle, EntityId, WindowId};
use std::collections::HashMap;

#[derive(Default)]
struct Switches {
    serial: u64,
    pending: HashMap<u64, Pending>,
}
impl gpui::Global for Switches {}

struct Pending {
    serial: u64,
    source: AnyWindowHandle,
    target: WindowId,
    hide_source: bool,
    urgent: Option<EntityId>,
    typing: Option<EntityId>,
    text: String,
}

fn pending(id: WindowId, cx: &App) -> Option<&Pending> {
    cx.try_global::<Switches>()?.pending.get(&rail_groups::group_of(id, cx))
}

pub(super) fn step_origin(id: WindowId, cx: &App) -> WindowId {
    pending(id, cx).map(|s| s.target).filter(|target| Workbench::rail_handle(*target, cx).is_some()).unwrap_or(id)
}

/// Only printable keystrokes can follow a switch. Bound paste, Enter, escape sequences and control keys
/// must never be replayed. Terminal protocol replies and background tasks do not pass through here.
pub(crate) fn switching_terminal_input(window: &Window, text: Option<&str>, cx: &mut App) -> bool {
    let id = window.window_handle().window_id();
    let group = rail_groups::group_of(id, cx);
    let Some(s) = cx.try_global::<Switches>().and_then(|state| state.pending.get(&group)) else { return false };
    if Workbench::rail_handle(s.target, cx).is_none() {
        cx.global_mut::<Switches>().pending.remove(&group);
        return false;
    }
    // Events from a superseded intermediate window must not reach any shell.
    if (s.source.window_id() == id || s.target == id)
        && s.typing.is_some()
        && let Some(text) = text.filter(|text| !text.chars().any(char::is_control))
        && let Some(s) = cx.global_mut::<Switches>().pending.get_mut(&group)
    {
        s.text.push_str(text);
    }
    true
}

fn hide(handle: AnyWindowHandle, cx: &mut App) {
    // The source may already have closed as part of handing its group over.
    handle.update(cx, |_, window, _| window.hide_window()).ok();
}

pub(super) fn cancel_switch(window: &mut Window, cx: &mut App) {
    let me = window.window_handle().window_id();
    let group = rail_groups::group_of(me, cx);
    if pending(me, cx).is_some_and(|s| s.source.window_id() == me)
        && let Some(old) = cx.global_mut::<Switches>().pending.remove(&group)
    {
        window.activate_window();
        if old.hide_source
            && let Some(target) = Workbench::rail_handle(old.target, cx)
        {
            hide(target.into(), cx);
        }
        window.refresh();
    }
}

impl Workbench {
    fn typing_terminal(&self, window: &Window, cx: &App) -> Option<Entity<TerminalView>> {
        self.terminals.iter().chain(self.editor_terminals()).find(|t| self.terminal_on_screen(t) && t.focus_handle(cx).is_focused(window)).cloned()
    }

    /// A covered window may receive no frames at all. Request activation now and keep the
    /// source visible until the native activation is acknowledged.
    pub(crate) fn begin_project_switch(&mut self, source: AnyWindowHandle, frame: Option<[f64; 5]>, window: &mut Window, cx: &mut Context<Self>) {
        let target = window.window_handle().window_id();
        let group = rail_groups::group_of(target, cx);
        let urgent = self.rail_project(target, cx).urgent_terminal;
        let typing = self.typing_terminal(window, cx).map(|term| term.entity_id());
        let switches = cx.default_global::<Switches>();
        switches.serial = switches.serial.wrapping_add(1);
        let serial = switches.serial;
        let next = Pending { serial, source, target, hide_source: frame.is_some(), urgent, typing, text: String::new() };
        if let Some(old) = switches.pending.insert(group, next)
            && old.hide_source
        {
            // A→B→C can be dispatched by either A or B before B's activation observer runs.
            for id in [old.source.window_id(), old.target] {
                if id != target
                    && id != source.window_id()
                    && let Some(handle) = Self::rail_handle(id, cx)
                {
                    hide(handle.into(), cx);
                }
            }
        }
        if let Some(frame) = frame {
            window.place_window_at(frame);
        }
        window.refresh();
        // An already active target will not get another activation callback.
        if window.is_window_active() && cx.active_window() == Some(window.window_handle()) {
            // The source is still borrowed by the caller until the current update ends.
            cx.defer_in(window, move |this, window, cx| {
                if pending(target, cx).is_some_and(|s| s.serial == serial) && window.is_window_active() {
                    this.project_activated(window, cx);
                }
            });
        }
        window.activate_window();

        // A closed target or a refused activation must not leave the old terminal blocked. A timeout
        // cannot transfer text or steal focus from another app.
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            cx.update(|cx| {
                let switches = cx.default_global::<Switches>();
                if switches.pending.get(&group).is_some_and(|s| s.serial == serial) {
                    switches.pending.remove(&group);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::workbench) fn project_activated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = window.window_handle().window_id();
        let group = rail_groups::group_of(id, cx);
        if pending(id, cx).is_some_and(|s| s.target != id) {
            return;
        }
        set_shown(id, cx);
        let Some(s) = cx.default_global::<Switches>().pending.remove(&group) else { return };
        if s.hide_source {
            hide(s.source, cx);
        }
        // A second group may already own the keyboard. Finish the layout, but never
        // replay input into a background terminal or bring its detached window forward.
        if cx.active_window().is_some_and(|active| active.window_id() != id) {
            return;
        }
        let typing = self.typing_terminal(window, cx);
        if typing.as_ref().map(|term| term.entity_id()) != s.typing {
            return;
        }
        if let Some(urgent) = s.urgent {
            self.reveal_waiting_terminal(urgent, window, cx);
        }
        if !s.text.is_empty()
            && let Some(term) = typing
            && term.focus_handle(cx).is_focused(window)
            && self.terminal_on_screen(&term)
            && s.urgent.is_none_or(|id| id == term.entity_id())
        {
            term.update(cx, |term, cx| {
                term.send(&s.text);
                cx.notify();
            });
        }
    }

    fn reveal_waiting_terminal(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.terminals.iter().position(|term| term.entity_id() == id) {
            self.chrome.panel_open = true;
            self.select_terminal(ix, window, cx);
            return;
        }
        let editor_terminal = self.editor_terminals().find(|term| term.entity_id() == id).cloned();
        if let Some(term) = editor_terminal {
            if let Some(key) = self.tabs.groups.iter().find(|(_, group)| group.terminals.contains(&term)).and_then(|(id, _)| self.tabs.key(*id)) {
                self.focus_group_key(key, window, cx);
            }
            if self.tabs.terminals.contains(&term) {
                self.show_editor_terminal(term, window, cx);
            }
        } else if let Some(detached) = self.chrome.detached.iter().find(|d| d.term.entity_id() == id) {
            let focus = detached.term.focus_handle(cx);
            detached
                .window
                .update(cx, |_, window, _| {
                    window.focus(&focus);
                    window.activate_window();
                })
                .ok();
        }
    }
}
