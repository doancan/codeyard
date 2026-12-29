//! Workbench: files that `codeyard` commands in this server's terminals want opened (`host::OpenEvent`). The server asks the
//! window its terminals belong to, wherever they are shown, and asks again after a reconnect or Reload Window; until it says
//! that nobody waits any more, the window remembers what became of each file. Like `codeyard FILE` on this computer
//! (`cli_open`), a file is opened as a tab whatever folder is open, and one that is waited for ends the wait when no tab shows it.
//! A file opens, and takes the keyboard, only for the terminal the user is in (`workbench_open_gate`); one of another terminal
//! waits for them to go there.

use super::*;

use host::OpenEvent;
use proto::{FileToOpen, OpenState};

use crate::cli_open::{WAIT_FOR_TAB, WAIT_POLL};

#[path = "workbench_open_gate.rs"]
mod gate;
use gate::{FILES_A_MINUTE, Gate, Turn};

#[derive(Default)]
pub(super) struct Opens {
    asked: Vec<Asked>,
    gate: Gate,
    events: Option<gpui::Task<()>>,
    /// Looks after `asked` while there is something in it.
    watch: Option<gpui::Task<()>>,
}

struct Asked {
    open: u64,
    /// The terminal.
    pty: u32,
    file: FileToOpen,
    stage: Stage,
    /// Where the user was when reading the file began. It takes the keyboard when it is read, which can be much later.
    user_at: Option<Place>,
    /// Its tab was there when its folder or connection went away: it comes back as the other tabs do.
    was_open: bool,
    /// Unsaved changes of a tab that went away with its folder or connection, and the hash of the file they were made to.
    unsaved: Option<(Vec<u8>, u64)>,
}

/// The window in front, and what has the keyboard in the project's window.
type Place = (Option<gpui::AnyWindowHandle>, Option<FocusHandle>);

#[derive(Clone, Copy, Debug)]
enum Stage {
    /// For its turn, the user to go to its terminal, a dialog that is up, or the tabs that come back after a reload.
    Waiting,
    Opening(std::time::Instant),
    Shown,
    /// This was answered, or will be when the server asks again.
    Over(OpenState),
}

impl Opens {
    /// The requests that are not over for the server.
    #[cfg(test)]
    pub(super) fn asked_for_test(&self) -> Vec<String> {
        self.asked.iter().map(|a| format!("{} {:?}", a.file.path, a.stage)).collect()
    }

    /// `path` is being opened for a command, which may name a file that does not exist yet.
    pub(super) fn is_opening(&self, path: &str) -> bool {
        self.asked.iter().any(|a| matches!(a.stage, Stage::Opening(_)) && a.file.path == path)
    }

    /// The tab of `path` is being opened again after a reload.
    pub(super) fn comes_back(&self, path: &str) -> bool {
        self.asked.iter().any(|a| a.was_open && matches!(a.stage, Stage::Opening(_)) && a.file.path == path)
    }

    pub(super) fn waits_for(&self, path: &str) -> bool {
        self.asked.iter().any(|a| a.file.wait && !matches!(a.stage, Stage::Over(_)) && a.file.path == path)
    }

    /// Reading `path` failed with the connection, not because of the file: it is tried again on the next one.
    pub(super) fn connection_lost(&mut self, path: &str) {
        for asked in self.asked.iter_mut().filter(|a| matches!(a.stage, Stage::Opening(_)) && a.file.path == path) {
            asked.stage = Stage::Waiting;
        }
    }
}

/// Checked again here: a server decides nothing about what this window shows as a file's name.
fn is_openable(path: &str) -> bool {
    path.starts_with('/') && !path.chars().any(char::is_control)
}

impl Workbench {
    /// The window has a (new) host: take its requests. Before any terminal starts there, so all of them have the command.
    pub(super) fn listen_opens(&mut self, same_session: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !same_session {
            self.remote.opens = Opens::default();
        }
        self.reopen_asked(cx);
        // The terminals get new ids.
        self.remote.opens.gate = Gate::default();
        let Some(rx) = self.remote.host.open_requests() else { return };
        self.remote.opens.events = Some(cx.spawn_in(window, async move |this, cx| {
            use futures::StreamExt;
            let mut rx = ui::bridge(rx);
            while let Some(event) = rx.next().await {
                if this.update_in(cx, |this, window, cx| this.on_open_event(event, window, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    /// The tabs are about to go away with their folder or connection, not because the user closes them: what is waited for opens
    /// again, with the changes that were not saved. A backup may bring those back too, but only to the folder they were made in.
    pub(super) fn reopen_asked(&mut self, cx: &App) {
        for i in 0..self.remote.opens.asked.len() {
            let asked = &self.remote.opens.asked[i];
            if !matches!(asked.stage, Stage::Opening(_) | Stage::Shown) {
                continue;
            }
            // The tab may be on the connection before this one.
            let editor = self.all_editors().into_iter().find(|e| e.read(cx).path == asked.file.path && e.read(cx).on_same_machine(&self.remote.host));
            let unsaved = editor.as_ref().map(|e| e.read(cx)).filter(|e| e.is_dirty()).map(|e| (e.content_bytes(), e.disk_hash()));
            let asked = &mut self.remote.opens.asked[i];
            asked.was_open |= matches!(asked.stage, Stage::Shown);
            (asked.stage, asked.unsaved) = (Stage::Waiting, unsaved);
        }
    }

    /// The app quits: a command that waits must fail, so Git does not take the file as it is.
    pub(super) fn quit_opens(&self) {
        for asked in &self.remote.opens.asked {
            if !matches!(asked.stage, Stage::Over(_)) {
                self.remote.host.answer_open(asked.open, OpenState::Quit);
            }
        }
    }

    pub(super) fn on_open_event(&mut self, event: OpenEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            OpenEvent::Asked { open, pty, file } => {
                let known = self.remote.opens.asked.iter_mut().find(|a| a.open == open);
                match known.map(|a| {
                    a.pty = pty;
                    a.stage
                }) {
                    // Asked again: the server may not have heard the answer.
                    Some(Stage::Over(state)) => self.remote.host.answer_open(open, state),
                    Some(Stage::Shown) => self.remote.host.answer_open(open, OpenState::Opened),
                    Some(Stage::Waiting | Stage::Opening(_)) => {}
                    None => {
                        let stage = if is_openable(&file.path) { Stage::Waiting } else { Stage::Over(OpenState::NotOpened) };
                        self.remote.opens.asked.push(Asked { open, pty, file, stage, user_at: None, was_open: false, unsaved: None });
                        if let Stage::Over(state) = stage {
                            self.remote.host.answer_open(open, state);
                        }
                    }
                }
                self.step_opens(window, cx);
                self.watch_opens(window, cx);
            }
            OpenEvent::Ended { open } => self.forget_asked(|a| a.open == open, cx),
            OpenEvent::AllEnded => self.forget_asked(|_| true, cx),
        }
    }

    /// The commands ended. A file that is still being read for one must not come up any more; a tab of the user's comes back.
    fn forget_asked(&mut self, ended: impl Fn(&Asked) -> bool, cx: &mut Context<Self>) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.remote.opens.asked).into_iter().partition(ended);
        self.remote.opens.asked = kept;
        for asked in gone.iter().filter(|a| matches!(a.stage, Stage::Opening(_)) && !a.was_open) {
            self.stop_reading(&asked.file.path, cx);
        }
    }

    fn watch_opens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote.opens.watch.is_some() {
            return;
        }
        self.remote.opens.watch = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(WAIT_POLL).await;
                let goes_on = this.update_in(cx, |this, window, cx| {
                    this.step_opens(window, cx);
                    let goes_on = !this.remote.opens.asked.is_empty();
                    if !goes_on {
                        this.remote.opens.watch = None;
                    }
                    goes_on
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    /// See what became of the files, then open the next one. Also called as soon as a file was read: a tab the user closes at
    /// once was there.
    pub(super) fn step_opens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.look_at_asked(window, cx);
        if self.open_next_asked(window, cx) {
            // One that has a tab already is there at once.
            self.look_at_asked(window, cx);
        }
    }

    fn look_at_asked(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Saved tabs are being read: whether a file has one is not known yet.
        if self.persist.restores_running > 0 {
            return;
        }
        self.bring_back_changes(cx);
        // One view for images: the next file a command asks for takes its place, and nobody closed the one before.
        let asked = &self.remote.opens.asked;
        let took_the_view = asked
            .iter()
            .any(|a| matches!(a.stage, Stage::Opening(_)) && self.tab_groups().filter_map(|g| g.large.as_ref()).any(|v| v.read(cx).path == a.file.path));
        for i in 0..self.remote.opens.asked.len() {
            let asked = &self.remote.opens.asked[i];
            let shown = self.shows_file_of_host(&asked.file.path, cx);
            let next = match asked.stage {
                Stage::Waiting | Stage::Over(_) => continue,
                Stage::Shown if shown => continue,
                Stage::Shown => Stage::Over(OpenState::Closed),
                Stage::Opening(_) if shown && asked.file.wait => Stage::Shown,
                Stage::Opening(_) if shown => Stage::Over(OpenState::Opened),
                Stage::Opening(since) => match self.opening_of(&asked.file.path) {
                    _ if since.elapsed() > WAIT_FOR_TAB => {
                        self.stop_reading(&asked.file.path.clone(), cx);
                        Stage::Over(OpenState::NotOpened)
                    }
                    Progress::Reading => continue,
                    Progress::Failed => Stage::Over(OpenState::NotOpened),
                    // The user opened another file meanwhile, which takes the place of one still being read.
                    Progress::Displaced => {
                        self.remote.opens.gate.user_left(asked.pty);
                        Stage::Waiting
                    }
                },
            };
            let asked = &self.remote.opens.asked[i];
            let (open, pty) = (asked.open, asked.pty);
            let came_up = shown && matches!(asked.stage, Stage::Opening(_)) && !asked.was_open;
            self.remote.opens.asked[i].stage = next;
            if came_up {
                self.come_forward(window, cx);
            }
            if matches!(next, Stage::Over(OpenState::Closed)) && !took_the_view {
                self.remote.opens.gate.user_is_at(pty, std::time::Instant::now());
            }
            match next {
                Stage::Shown => self.remote.host.answer_open(open, OpenState::Opened),
                Stage::Over(state) => self.remote.host.answer_open(open, state),
                Stage::Waiting | Stage::Opening(_) => {}
            }
        }
    }

    /// As soon as a file has its tab, whether or not its turn has come: the user can type in it from then on.
    fn bring_back_changes(&mut self, cx: &mut Context<Self>) {
        for i in 0..self.remote.opens.asked.len() {
            let asked = &self.remote.opens.asked[i];
            let Some(editor) = asked.unsaved.as_ref().and_then(|_| self.editor_of_host(&asked.file.path, cx)) else { continue };
            let path = asked.file.path.clone();
            if let Some((bytes, base_hash)) = self.remote.opens.asked[i].unsaved.take() {
                // Also over what a backup brought back: that one is older.
                editor.update(cx, |e, cx| e.apply_backup(&bytes, base_hash, cx));
            }
            self.forget_changes(&path);
        }
    }

    /// Several commands may wait for `path`: its changes come back once.
    fn forget_changes(&mut self, path: &str) {
        self.remote.opens.asked.iter_mut().filter(|a| a.file.path == path).for_each(|a| a.unsaved = None);
    }

    /// A tab of `path` that a reload left in place (no folder is open, or changes could not be backed up) goes on with the new
    /// connection: with the old one it could not be saved.
    fn take_over_tab(&mut self, path: &str, cx: &mut Context<Self>) {
        let host = self.remote.host.clone();
        for editor in self.all_editors() {
            if editor.read(cx).path == path && editor.read(cx).on_same_machine(&host) && !editor.read(cx).uses_host(&host) {
                editor.update(cx, |e, _| e.move_to_host(host.clone()));
                self.attach_lsp(&editor, cx);
                self.forget_changes(path);
            }
        }
    }

    /// One at a time: a group reads one file at once. Whether one was begun.
    fn open_next_asked(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let busy = self.persist.restores_running > 0 || self.remote.opens.asked.iter().any(|a| matches!(a.stage, Stage::Opening(_)));
        if busy || !matches!(self.remote.conn, Conn::Connected { .. }) {
            return false;
        }
        if self.asks_something(window) {
            return false;
        }
        let Some(next) = self.next_to_open(window, cx) else { return false };
        let user_at = Some(user_place(window, cx));
        let asked = &mut self.remote.opens.asked[next];
        (asked.stage, asked.user_at) = (Stage::Opening(std::time::Instant::now()), user_at);
        let (file, was_open) = (asked.file.clone(), asked.was_open);
        if self.tabs.open_error.as_ref().is_some_and(|(path, _)| *path == file.path) {
            self.tabs.open_error = None;
        }
        self.take_over_tab(&file.path, cx);
        // Its tab outlived the connection: the user may be anywhere by now.
        if was_open && self.shows_file_of_host(&file.path, cx) {
            return true;
        }
        self.tabs.pending_reveal = file.goto.map(|(line, column)| (file.path.clone(), line, column.saturating_sub(1), 0.into()));
        self.open_file_on(self.remote.host.clone(), file.path, window, cx);
        true
    }

    /// Whether `path` was read for a command and the user has gone elsewhere, or is asked something, meanwhile: the file waits
    /// again instead of taking the keyboard there.
    pub(super) fn user_left_opening(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(i) = self.remote.opens.asked.iter().position(|a| matches!(a.stage, Stage::Opening(_)) && a.file.path == path) else { return false };
        let question = self.asks_something(window);
        let asked = &mut self.remote.opens.asked[i];
        // It comes back behind the tab in front, wherever the user is.
        if asked.was_open {
            if question {
                asked.stage = Stage::Waiting;
            }
            return question;
        }
        let asked = &self.remote.opens.asked[i];
        let stayed = asked.user_at.as_ref() == Some(&user_place(window, cx));
        let back = self.terminal_of_host(asked.pty, cx).is_some_and(|term| self.user_is_in(&term, window, cx));
        if (stayed || back) && !question {
            return false;
        }
        let asked = &mut self.remote.opens.asked[i];
        asked.stage = Stage::Waiting;
        self.remote.opens.gate.user_left(asked.pty);
        true
    }

    /// The command ended, or was told that its file is not shown.
    fn stop_reading(&mut self, path: &str, cx: &mut Context<Self>) {
        std::iter::once(&mut self.tabs.current)
            .chain(self.tabs.groups.values_mut())
            .filter(|g| g.opening.as_deref() == Some(path))
            .for_each(|g| g.opening = None);
        cx.notify();
    }

    /// The first file whose turn it is; the ones over the limit are refused on the way.
    fn next_to_open(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        for i in 0..self.remote.opens.asked.len() {
            let asked = &self.remote.opens.asked[i];
            let (open, pty) = (asked.open, asked.pty);
            if !matches!(asked.stage, Stage::Waiting) {
                continue;
            }
            if asked.was_open {
                // Not in place of a file the user has just clicked, which is still being read.
                if self.tabs.opening.is_some() {
                    continue;
                }
                return Some(i);
            }
            // A terminal that is still coming back after a restart has no view to go to yet.
            let Some(term) = self.terminal_of_host(pty, cx) else { continue };
            let now = std::time::Instant::now();
            if self.user_is_in(&term, window, cx) {
                self.remote.opens.gate.user_is_at(pty, now);
            }
            let name = file_name(&self.remote.opens.asked[i].file.path);
            let title = term.read(cx).title.to_string();
            match self.remote.opens.gate.turn(pty, now) {
                Turn::Open => {
                    term.update(cx, |t, _| t.mark_seen());
                    return Some(i);
                }
                Turn::Wait { tell } => {
                    if tell {
                        term.update(cx, |t, _| t.wait_for_user());
                        self.rail_attention(&term, Some(crate::i18n::tf("wants to open {}", &[&name])), cx);
                        let text = crate::i18n::tf("A command in the terminal “{0}” wants to open {1}. Go to that terminal to open it.", &[&title, &name]);
                        self.notify(NoticeSource::Terminal, Notice::Info(text.into()));
                        cx.notify();
                    }
                }
                Turn::Refuse { tell } => {
                    self.remote.opens.asked[i].stage = Stage::Over(OpenState::NotOpened);
                    self.remote.host.answer_open(open, OpenState::NotOpened);
                    if tell {
                        let text = crate::i18n::tf(
                            "The terminal “{0}” asks for many files: at most {1} a minute are opened, the others were held back.",
                            &[&title, &FILES_A_MINUTE.to_string()],
                        );
                        self.notify(NoticeSource::Terminal, Notice::Info(text.into()));
                        cx.notify();
                    }
                }
            }
        }
        None
    }

    fn terminal_of_host(&self, pty: u32, cx: &App) -> Option<Entity<TerminalView>> {
        let here = |t: &Entity<TerminalView>| t.read(cx).pty_handle().is_some_and(|(host, id)| id == pty && Arc::ptr_eq(&host, &self.remote.host));
        self.all_terminals().into_iter().find(here)
    }

    /// Whether `term` has the keyboard in the window in front. With another program in front, this project's own window counts:
    /// opening a file there takes nothing from that program.
    fn user_is_in(&self, term: &Entity<TerminalView>, window: &Window, cx: &mut Context<Self>) -> bool {
        let handle = term.focus_handle(cx);
        match cx.active_window().filter(|front| *front != window.window_handle()) {
            Some(front) => front.update(cx, |_, window, _| handle.is_focused(window)).unwrap_or(false),
            None => handle.is_focused(window),
        }
    }

    fn editor_of_host(&self, path: &str, cx: &App) -> Option<Entity<EditorView>> {
        self.all_editors().into_iter().find(|e| e.read(cx).path == path && e.read(cx).uses_host(&self.remote.host))
    }

    /// Whether a tab, a view or an editor window shows `path` of this window's host.
    pub(in crate::workbench) fn shows_file_of_host(&self, path: &str, cx: &App) -> bool {
        self.editor_of_host(path, cx).is_some() || self.tab_groups().any(|g| g.large.as_ref().is_some_and(|v| v.read(cx).path == path))
    }

    fn tab_groups(&self) -> impl Iterator<Item = &groups_glue::Group> {
        std::iter::once(&self.tabs.current).chain(self.tabs.groups.values())
    }

    fn opening_of(&self, path: &str) -> Progress {
        if self.tab_groups().any(|g| g.opening.as_deref() == Some(path)) {
            Progress::Reading
        } else if self.tab_groups().any(|g| g.open_error.as_ref().is_some_and(|(p, _)| p == path)) {
            Progress::Failed
        } else {
            Progress::Displaced
        }
    }

    /// A dialog, a picker or a menu waits for the user: opening a file would take the keyboard from it.
    fn asks_something(&self, window: &Window) -> bool {
        window.has_active_prompt()
            || self.overlay.is_some()
            || self.menu.is_some()
            || self.vcs.message_dialog.is_some()
            || self.cfg.exts.pending.is_some()
            || self.cfg.trust_ask.dialog.is_some()
            || self.update.dialog != update_glue::Dialog::Closed
    }

    /// The terminal is in a window of its own, in front: the file is shown in the project's window, which comes in front of it.
    /// Never in front of another project, another program or an answer the user is giving.
    fn come_forward(&self, window: &Window, cx: &mut Context<Self>) {
        let own = window.window_handle();
        let Some(front) = cx.active_window() else { return };
        if self.chrome.detached.iter().any(|d| *d.window == front) {
            let id = own.window_id();
            cx.defer(move |cx| project_rail::show_project(id, cx));
        }
    }
}

fn user_place(window: &Window, cx: &App) -> Place {
    (cx.active_window(), window.focused(cx))
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// Where a file is that was asked for and is not shown yet.
enum Progress {
    Reading,
    Failed,
    Displaced,
}
