//! The name a terminal shows: the one given by the person or a profile, else one made from what runs in it (`terminal_naming`).

use super::*;
use crate::terminal_naming::{Facts, name};

/// The window hears of a changed title at most this often.
pub(super) const TITLE_EVERY: std::time::Duration = std::time::Duration::from_millis(250);
/// Longest title taken from a program, in bytes.
const MAX_TITLE: usize = 1024;
/// A command names the terminal once it has run this long: the name does not flicker for short ones.
const NAMED_AFTER: std::time::Duration = std::time::Duration::from_secs(1);

/// Titles set by programs.
#[derive(Default)]
pub(super) struct ProgramTitles {
    /// By the shell, or by a program when nothing says where commands start.
    shell: Option<SharedString>,
    /// By the command that runs now; it goes with it.
    command: Option<SharedString>,
    /// The start of the command that will name the terminal if it still runs.
    waited_for: Option<std::time::Instant>,
}

impl TerminalView {
    /// A title from the program; `None`: back to none.
    pub(super) fn on_program_title(&mut self, title: Option<String>) {
        let running = matches!(self.activity(), Activity::Running(_));
        let slot = if running { &mut self.program_titles.command } else { &mut self.program_titles.shell };
        *slot = title.map(|title| crate::texttools::strip_unsafe(&title[..title.floor_char_boundary(MAX_TITLE)]).into());
    }

    /// Titles wait in the event queue until the output is reported: those from before a command starts or ends are taken now,
    /// while it is known whose they are. The command's own title is over with it.
    pub(super) fn settle_titles(&mut self) {
        let titles: Vec<Option<String>> = {
            let mut queue = self.events.0.borrow_mut();
            let taken = queue.extract_if(.., |ev| matches!(ev, TermEvent::Title(_) | TermEvent::ResetTitle));
            taken.map(|ev| if let TermEvent::Title(title) = ev { Some(title) } else { None }).collect()
        };
        for title in titles {
            self.on_program_title(title);
        }
        self.program_titles.command = None;
    }

    /// Name the terminal after what runs in it, unless it has a name of its own.
    pub(super) fn update_name(&mut self, cx: &mut Context<Self>) {
        if self.title_locked {
            return;
        }
        let running = matches!(self.activity(), Activity::Running(_));
        let long = running && self.marks.started.is_some_and(|started| started.elapsed() >= NAMED_AFTER);
        let folder = self.live_cwd().or_else(|| self.start_dir());
        // A short command changes nothing, whatever named the terminal at the prompt.
        if running && !long && self.program_titles.command.is_none() {
            return;
        }
        let title = if running { &self.program_titles.command } else { &self.program_titles.shell };
        let shown = name(&Facts {
            agent: self.agent_program().filter(|_| long || !running),
            title: title.as_ref().map(SharedString::as_ref),
            command: self.running_command().filter(|_| long),
            folder: folder.as_deref(),
            shell: self.launched.0.as_deref(),
        });
        self.set_title(shown.into(), cx);
    }

    /// A command started: it names the terminal if it is still running after a while.
    pub(super) fn name_after_a_while(&mut self, cx: &mut Context<Self>) {
        // One wait per command, however often the terminal's activity changes meanwhile.
        if self.program_titles.waited_for == self.marks.started {
            return;
        }
        self.program_titles.waited_for = self.marks.started;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NAMED_AFTER).await;
            this.update(cx, |t, cx| t.update_name(cx)).ok();
        })
        .detach();
    }

    /// Shows `title` as the name: nothing happens when it is the same, and the window is told at most every `TITLE_EVERY`
    /// (the first change at once, a quicker one after the pause).
    pub(super) fn set_title(&mut self, title: SharedString, cx: &mut Context<Self>) {
        let title: SharedString = if title.len() > MAX_TITLE { title[..title.floor_char_boundary(MAX_TITLE)].to_string().into() } else { title };
        if self.title == title {
            return;
        }
        self.title = title;
        if self.title_told.elapsed() >= TITLE_EVERY {
            self.title_told = std::time::Instant::now();
            cx.emit(TerminalEvent::TitleChanged);
        } else if !std::mem::replace(&mut self.title_waiting, true) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TITLE_EVERY).await;
                this.update(cx, |t, cx| {
                    t.title_waiting = false;
                    t.title_told = std::time::Instant::now();
                    cx.emit(TerminalEvent::TitleChanged);
                })
                .ok();
            })
            .detach();
        }
    }
}

#[cfg(test)]
#[path = "terminal_titles_tests.rs"]
mod tests;
