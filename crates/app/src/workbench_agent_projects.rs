//! Agent mode's projects: adding a folder from the hub, closing a project, bringing a project's own window to the front, and giving back
//! the windows the mode made without showing them (docs/decisions/0001-agent-mode-keeps-project-windows.md).

use super::*;

/// The most projects agent mode lists (the limit an update restart already reopens).
pub(super) const MAX_PROJECTS: usize = 32;

pub(super) fn at_project_limit(listed: usize) -> bool {
    listed >= MAX_PROJECTS
}

/// Brings the windows `ids` to the front.
pub(super) fn reveal_windows(ids: &[gpui::WindowId], cx: &mut App) {
    for handle in cx.windows().into_iter().filter(|handle| ids.contains(&handle.window_id())) {
        handle.update(cx, |_, window, _| window.activate_window()).ok();
    }
}

impl Workbench {
    /// The "+" of the list: a folder of this computer, picked and added.
    pub(super) fn agent_mode_add_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked =
            cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some(t("Open").to_string().into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                for path in paths {
                    this.update_in(cx, |this, window, cx| this.agent_mode_add_path(&path.to_string_lossy(), window, cx)).ok();
                }
            }
        })
        .detach();
    }

    /// Adds the folder `path` as a project: shown if a window already holds it, else opened in a window nobody sees, with a terminal.
    pub(super) fn agent_mode_add_path(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.chrome.agent_mode.is_none() {
            return;
        }
        let Ok(dir) = std::fs::canonicalize(path)
            .map(|dir| dir.to_string_lossy().into_owned())
            .and_then(|dir| std::fs::metadata(&dir).and_then(|meta| if meta.is_dir() { Ok(dir) } else { Err(std::io::ErrorKind::NotADirectory.into()) }))
        else {
            self.notify(NoticeSource::App, Notice::Info(tf("{} is not a folder, or it no longer exists.", &[&tilde(path)]).into()));
            return;
        };
        let key = (None, dir.clone());
        let peers = self.agent_mode_peers(window, cx);
        if let Some(peer) = peers.iter().find(|peer| peer.key.as_ref() == Some(&key)) {
            self.agent_mode_select(peer, 0, window, cx);
            return;
        }
        if at_project_limit(peers.len()) {
            self.notify(NoticeSource::App, Notice::Info(tf("Agent mode lists up to {} projects; close one first.", &[&MAX_PROJECTS]).into()));
            return;
        }
        let Some(handle) = crate::open_workbench_window_shown(cx, false) else {
            self.notify(NoticeSource::App, Notice::Info(tf("A window for {} could not be opened.", &[&tilde(path)]).into()));
            return;
        };
        handle
            .update(cx, |wb, window, cx| {
                wb.open_path(&dir, window, cx);
                wb.new_terminal(&NewTerminal, window, cx);
            })
            .ok();
        if let Some(mode) = self.chrome.agent_mode.as_mut() {
            mode.hidden.push(handle.window_id());
        }
        if let Some(peer) = self.agent_mode_peers(window, cx).into_iter().find(|peer| peer.id == handle.window_id()) {
            self.agent_mode_select(&peer, 0, window, cx);
        }
        cx.notify();
    }

    /// Closes the project of window `id` the way closing its window does (unsaved changes are backed up or asked about, here, where
    /// the person is looking), and shows the project after it, else the one before. The hub's own window is not a project to close.
    pub(super) fn agent_mode_close_project(&mut self, id: gpui::WindowId, window: &mut Window, cx: &mut Context<Self>) {
        if id == window.window_handle().window_id() {
            return;
        }
        let Some(handle) = self.agent_mode_handle(id, cx) else { return };
        let Some((selected, scope)) = self.chrome.agent_mode.as_ref().map(|mode| (mode.selected, mode.scope)) else { return };
        let peers = self.agent_mode_peers(window, cx);
        let listed: Vec<gpui::WindowId> = peers.iter().filter(|peer| scope.includes(peer.host.is_some())).map(|peer| peer.id).collect();
        let at = listed.iter().position(|listed| *listed == id);
        let neighbour = at.and_then(|at| listed.get(at + 1).or_else(|| at.checked_sub(1).and_then(|before| listed.get(before)))).copied();
        let was_shown = shown_peer(&peers, selected, scope).map(|peer| peer.id) == Some(id);
        if handle.update(cx, |wb, window, cx| wb.hold_close_for_install(window, cx)).unwrap_or(true) {
            return;
        }
        if handle.update(cx, |wb, _, cx| wb.prepare_quit(cx)).unwrap_or(false) {
            return self.agent_mode_finish_close(id, neighbour.filter(|_| was_shown), window, cx);
        }
        let answer = crate::questions::close_window_unsaved().ask(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Some(0) {
                this.update_in(cx, |this, window, cx| this.agent_mode_finish_close(id, neighbour.filter(|_| was_shown), window, cx)).ok();
            }
        })
        .detach();
    }

    /// The window of project `id` goes; `show` (when it was the one shown) is the project that takes its place.
    pub(super) fn agent_mode_finish_close(&mut self, id: gpui::WindowId, show: Option<gpui::WindowId>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(peer) = show.and_then(|show| self.agent_mode_peers(window, cx).into_iter().find(|peer| peer.id == show)) {
            self.agent_mode_select(&peer, 0, window, cx);
        }
        if let Some(mode) = self.chrome.agent_mode.as_mut() {
            mode.hidden.retain(|hidden| *hidden != id);
        }
        if let Some(handle) = self.agent_mode_handle(id, cx) {
            handle.update(cx, |_, window, _| window.remove_window()).ok();
        }
        cx.notify();
    }

    /// The project's own window, in front (it stops being one the mode keeps out of the way).
    pub(super) fn agent_mode_open_own_window(&mut self, id: gpui::WindowId, cx: &mut Context<Self>) {
        if let Some(mode) = self.chrome.agent_mode.as_mut() {
            mode.hidden.retain(|hidden| *hidden != id);
        }
        reveal_windows(&[id], cx);
    }
}
