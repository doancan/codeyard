//! Starting a terminal's shell, or taking one back from the terminal daemon after a restart, and the loop that feeds the
//! shell's output into the view.

use std::sync::atomic::{AtomicU64, Ordering};

use alacritty_terminal::vte::ansi::{Handler as _, NamedPrivateMode};
use futures::channel::oneshot;

use super::*;

/// The most output one turn of the pump parses before the window gets to draw.
const TURN_BYTES: usize = 256 * 1024;
/// The first slice of a turn. Each one after it is twice as long, up to `MOST_SLICE`, while there is time.
const FIRST_SLICE: usize = 1024;
/// A slice cannot be interrupted, and output that was cheap so far says nothing about what follows.
const MOST_SLICE: usize = 8 * 1024;
/// The least time the window has between two turns.
const LEAST_PAUSE: std::time::Duration = std::time::Duration::from_millis(1);
/// The least time between two turns while output keeps coming (a little under a 60 Hz frame).
const FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(12);
/// No slice begins later than this in a turn. Text of `TURN_BYTES` takes less; three bytes that fill the screen, repeated, take
/// seconds.
const TURN_TIME: std::time::Duration = FRAME_INTERVAL;

/// One draw interval of PTY output. Keep the first chunk's allocation for the common single-read case.
/// An exit without a code means the host disconnected.
fn output_turn(first: PtyEvent, next: impl FnMut() -> Option<PtyEvent>) -> (Vec<u8>, Option<Option<i32>>) {
    let mut output = Vec::new();
    for event in std::iter::once(first).chain(std::iter::from_fn(next)).take(256) {
        match event {
            PtyEvent::Output(data) if output.is_empty() => output = data,
            PtyEvent::Output(data) => output.extend_from_slice(&data),
            PtyEvent::Exit(code) => return (output, Some(code)),
        }
        if output.len() >= TURN_BYTES {
            break;
        }
    }
    (output, None)
}

fn slice_after(slice: usize) -> usize {
    (slice * 2).min(MOST_SLICE)
}

/// Where a terminal's output comes from. Normally one shell on one connection for its whole life; when its window connects
/// again (Reload Window), the same view goes on with the same shell on the new connection.
#[derive(Default)]
pub(super) struct Source {
    /// Which connection the view listens to. The end of an earlier one says nothing about the shell.
    turn: u64,
    /// Ends when all output of the connection before has been shown.
    shown: Option<oneshot::Receiver<()>>,
    /// Bytes of the shell's output that arrived so far, over all its connections.
    seen: Arc<AtomicU64>,
    /// What the program had switched on when the connection was lost under it (`on_exit` switched it off).
    lost_modes: Option<TermMode>,
    /// The shell ended by itself while no connection was there to say how.
    pub(super) ended_unseen: bool,
    /// The connection came back while a new shell was being started: if that start was cut off, it is due again at once.
    connected_again: bool,
    /// A view restored without its shell: when it is taken back, all of its output is from before.
    fresh: bool,
}

/// How a connection's output follows what the view already shows.
#[derive(Clone, Copy)]
enum Seam {
    /// The first shell of a new view.
    Start,
    /// The shell taken back; its output starts here in all it has written.
    TakenBack(u64),
    /// Another shell: the one before ended with the session on the server.
    NewShell,
    /// Only the end of the shell is left.
    Ended,
}

/// One pump's place in the order of a view's connections.
pub(super) struct Turn {
    number: u64,
    before: Option<oneshot::Receiver<()>>,
    seam: Seam,
    seen: Arc<AtomicU64>,
    _shown: oneshot::Sender<()>,
}

impl Source {
    /// The next connection: its output is shown after everything the one before it brought.
    fn next(&mut self, seam: Seam) -> Turn {
        let (done, shown) = oneshot::channel();
        self.turn += 1;
        Turn { number: self.turn, before: self.shown.replace(shown), seam, seen: self.seen.clone(), _shown: done }
    }
}

/// Ends an unfinished sequence, the running command's mark, a synchronized update, the alternate screen, mouse and paste modes and a scroll region (which
/// moves the cursor: it is put back), and shows a plain cursor again.
const LEAVE_PROGRAM: &[u8] = b"\x18\x1b]133;D\x07\x1b[?2026l\x1b[?1049l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1005l\x1b[?1006l\x1b[?2004l\x1b[?1l\x1b>\x1b7\x1b[?6l\x1b[r\x1b8\x1b[?7h\x1b[?25h\x1b(B\x0f\x1b[0m";

/// The modes a program sets that decide what is sent to it.
const INPUT_MODES: [(TermMode, NamedPrivateMode); 8] = [
    (TermMode::MOUSE_REPORT_CLICK, NamedPrivateMode::ReportMouseClicks),
    (TermMode::MOUSE_DRAG, NamedPrivateMode::ReportCellMouseMotion),
    (TermMode::MOUSE_MOTION, NamedPrivateMode::ReportAllMouseMotion),
    (TermMode::FOCUS_IN_OUT, NamedPrivateMode::ReportFocusInOut),
    (TermMode::UTF8_MOUSE, NamedPrivateMode::Utf8Mouse),
    (TermMode::SGR_MOUSE, NamedPrivateMode::SgrMouse),
    (TermMode::BRACKETED_PASTE, NamedPrivateMode::BracketedPaste),
    (TermMode::APP_CURSOR, NamedPrivateMode::CursorKeys),
];

impl TerminalView {
    /// A new shell on the terminal daemon (`host`), whose token is kept so a restart can take it back.
    pub fn kept(host: Arc<dyn Host>, cwd: Option<String>, launch: Launch, cx: &mut Context<Self>) -> Self {
        Self::start(host, cwd, launch, true, cx)
    }

    /// A new shell running `launch`; `keep`: it runs on the terminal daemon, so ask for its token once it is up.
    pub(super) fn start(host: Arc<dyn Host>, cwd: Option<String>, launch: Launch, keep: bool, cx: &mut Context<Self>) -> Self {
        let Launch { shell, args, env, color } = launch;
        let mut view = Self::blank(host, cwd.clone(), color, cx);
        view.launched = (shell, args);
        view.has_shell = true;
        view.launch(cwd.into_iter().collect(), env, keep, Seam::Start, cx);
        view
    }

    /// Whether the shell did not end on its own, so it is replaced when the session on the server is gone. An agent is not
    /// started again as a shell.
    pub(crate) fn lost_its_shell(&self) -> bool {
        self.has_shell && !self.transient && self.agent.is_none() && !self.starting && !self.source.ended_unseen && !matches!(self.exit, Some(Some(_)))
    }

    /// Whether the shell may run on the server without the view being connected to it, or was to be started when the
    /// connection went away: the next connection settles it.
    pub(crate) fn waits_for_its_shell(&self) -> bool {
        self.token.is_some() && self.pty.is_none() && !self.starting && self.exit.is_none() && self.error.is_none()
    }

    /// The connection is back: says so to a start that may have been cut off with the one before.
    pub(crate) fn connection_is_back(&mut self) {
        self.source.connected_again = self.starting;
    }

    /// The shell could not be reached on `host`, which proves nothing: keep the view for the next connection.
    pub(crate) fn wait_for_its_shell(&mut self, host: Arc<dyn Host>, cx: &mut Context<Self>) {
        self.host = host;
        if self.exit == Some(None) && !self.source.ended_unseen {
            self.exit = None;
        }
        cx.notify();
    }

    /// The session on the server ended and took the shell with it: the same view goes on with a new shell of the same kind on
    /// `host`, in the folder the last one was in, else the one it started in, else `fallback`. What it shows stays; nothing
    /// that ran before is run again.
    pub(crate) fn restart(&mut self, host: Arc<dyn Host>, fallback: Option<String>, keep: bool, cx: &mut Context<Self>) {
        let folders = [self.live_cwd(), self.cwd.clone(), fallback].into_iter().flatten().collect();
        self.host = host;
        self.pty = None;
        self.token = Some(crate::terminal_session::SavedPty::unstarted());
        self.exit = None;
        self.error = None;
        self.source.lost_modes = None;
        self.source.fresh = false;
        self.source.seen = Arc::default();
        self.launch(folders, Vec::new(), keep, Seam::NewShell, cx);
        cx.notify();
    }

    /// Start `launched` in the first of `folders` that is there.
    fn launch(&mut self, folders: Vec<String>, env: Vec<(String, String)>, keep: bool, seam: Seam, cx: &mut Context<Self>) {
        let (shell, args) = self.launched.clone();
        let host = self.host.clone();
        self.starting = true;
        self.source.connected_again = false;
        let turn = self.source.next(seam);
        let again = folders.clone();
        // Only to end a shell that comes up after its view is gone; never keeps the connection open itself.
        let cleanup_host = Arc::downgrade(&host);
        let (cols, rows) = (self.size.cols as u16, self.size.rows as u16);
        let integration = cx.global::<crate::settings::Settings>().terminal_shell_integration;
        let env = self.with_picture_support(env, cx);
        let spawn = cx.background_executor().spawn(async move {
            let cwd = match folders.as_slice() {
                [] | [_] => folders.into_iter().next(),
                _ => folders.into_iter().find(|folder| host.stat(folder).is_ok()),
            };
            match (&args, env.is_empty(), integration) {
                (None, true, false) => host.pty_spawn(cols, rows, cwd, shell),
                _ => host.pty_spawn_ex(host::PtySpec { cols, rows, cwd, shell, args, env, integration }),
            }
        });
        cx.spawn(async move |this, cx| {
            let pty = match spawn.await {
                Ok(p) => p,
                Err(e) => {
                    this.update(cx, |t, cx| {
                        if t.source.turn != turn.number {
                            return;
                        }
                        t.starting = false;
                        let connection = matches!(e, host::HostError::Disconnected(_) | host::HostError::Uncertain(_));
                        if connection && matches!(turn.seam, Seam::NewShell) {
                            // Nothing is wrong with the shell: it is started on the next connection, without what was typed for this one.
                            t.pending_input.clear();
                            if t.source.connected_again {
                                t.launch(again, Vec::new(), keep, Seam::NewShell, cx);
                            }
                            return cx.notify();
                        }
                        t.error = Some(crate::i18n::tf("Could not start a shell: {}", &[&e]).into());
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            let id = pty.id;
            let ok = this.update(cx, |t, cx| {
                if t.closed.get() || t.source.turn != turn.number {
                    // Closed, or gone to a newer connection, while the shell was starting: the late shell must not keep running.
                    if let Some(host) = cleanup_host.upgrade() {
                        host.pty_kill(id);
                    }
                    return false;
                }
                t.pty = Some(id);
                if !keep {
                    // It gets no token of its own (`fetch_token`).
                    t.token = None;
                }
                t.starting = false;
                // Report it if the view got its size in the meantime.
                t.host.pty_resize(id, t.size.cols as u16, t.size.rows as u16);
                let pending = std::mem::take(&mut t.pending_input);
                if !pending.is_empty() {
                    t.host.pty_input(id, pending);
                }
                cx.notify();
                true
            });
            match ok {
                Ok(true) => {}
                Ok(false) => return,
                Err(_) => {
                    // The view is gone: end the late shell if its connection is still there.
                    if let Some(host) = cleanup_host.upgrade() {
                        host.pty_kill(id);
                    }
                    return;
                }
            }
            if keep {
                Self::fetch_token(this.clone(), id, turn.number, cx);
            }
            Self::pump(this, pty, turn, cx).await;
        })
        .detach();
    }

    /// Feeds `output` until it is used up or `time` is over, and says how much it was.
    fn feed_for(&mut self, output: &[u8], time: std::time::Duration) -> usize {
        let started = std::time::Instant::now();
        let (mut done, mut slice) = (0, FIRST_SLICE);
        while done < output.len() {
            let end = output.len().min(done + slice);
            self.feed(&output[done..end]);
            done = end;
            if started.elapsed() >= time {
                break;
            }
            slice = slice_after(slice);
        }
        done
    }

    /// Feed the terminal's events into the view until the shell exits or the view is gone.
    async fn pump(this: gpui::WeakEntity<Self>, pty: host::Pty, mut turn: Turn, cx: &mut gpui::AsyncApp) {
        if let Some(before) = turn.before.take() {
            before.await.ok();
        }
        this.update(cx, |t, _| match turn.seam {
            Seam::Start | Seam::Ended => {}
            Seam::TakenBack(from) => t.note_gap(from),
            Seam::NewShell => t.note_new_shell(),
        })
        .ok();
        // Output pump: wait, then parse whatever piled up in one go (no frame per chunk).
        use futures::StreamExt;
        // If the UI lags (e.g. `yes` output), pending output must not grow without bound: whatever exceeds 32 MB is dropped and a note
        // is left (the terminal's scrollback is only 2,000 lines anyway). The exit event is never dropped.
        let backlog = Arc::new(OutputBacklog::default());
        let gate = backlog.clone();
        let seen = turn.seen.clone();
        let mut events = crate::ui::bridge_with(pty.events, move |ev| match ev {
            PtyEvent::Output(d) => {
                seen.fetch_add(d.len() as u64, Ordering::Relaxed);
                gate.admit(d.len())
            }
            PtyEvent::Exit(_) => true,
        });
        // How long until a synchronized update that has not ended is applied anyway (`Terminal::release_expired_sync`).
        let mut sync_left: Option<std::time::Duration> = None;
        loop {
            let first = match sync_left {
                None => events.next().await,
                Some(left) => match futures::future::select(events.next(), cx.background_executor().timer(left)).await {
                    futures::future::Either::Left((ev, _)) => ev,
                    futures::future::Either::Right(_) => {
                        let Ok(rest) = this.update(cx, |t, cx| {
                            let rest = t.release_expired_sync();
                            cx.notify();
                            rest
                        }) else {
                            return;
                        };
                        sync_left = rest;
                        continue;
                    }
                },
            };
            let Some(first) = first else { break };
            // One turn takes what piled up, up to a byte budget: a flood is parsed in slices with the window drawn in between.
            let (output, exit) = output_turn(first, || events.try_recv().ok());
            let started = std::time::Instant::now();
            let mut rest = &output[..];
            loop {
                let alive = this
                    .update(cx, |t, cx| {
                        if !rest.is_empty() {
                            t.note_output();
                            let done = t.feed_for(rest, TURN_TIME);
                            backlog.consumed(done);
                            rest = &rest[done..];
                        }
                        if rest.is_empty() {
                            if let Some(code) = exit {
                                t.source_ended(turn.number, code, cx);
                            }
                            if backlog.take_dropped() {
                                t.feed(b"\x18\r\n\x1b[2m[output was dropped: the terminal could not keep up]\x1b[0m\r\n");
                                t.note_output_gap();
                            }
                        }
                        t.drain_events(cx);
                        cx.notify();
                        t.release_expired_sync()
                    })
                    .map(|left| sync_left = left)
                    .is_ok();
                if !alive || (rest.is_empty() && exit.is_some()) {
                    return;
                }
                // Drawing follows every turn. Output arriving faster than the display shows is gathered for the next turn, so a
                // busy program costs one frame per interval rather than one per chunk.
                // (Tests run on a clock that only moves when told to: a wait here would never end.)
                if !cfg!(test) {
                    let pause = if rest.is_empty() { FRAME_INTERVAL.saturating_sub(started.elapsed()) } else { LEAST_PAUSE };
                    cx.background_executor().timer(pause.max(LEAST_PAUSE)).await;
                }
                if rest.is_empty() {
                    break;
                }
            }
        }
        this.update(cx, |t, cx| t.source_ended(turn.number, None, cx)).ok();
    }

    /// The events of connection `turn` ended. A shell that exited has exited; a connection that ended while the view waits for
    /// (or has) a newer one means nothing.
    fn source_ended(&mut self, turn: u64, code: Option<i32>, cx: &mut Context<Self>) {
        let parked = self.pty.is_none() && !self.starting;
        if turn == self.source.turn || (parked && code.is_some()) {
            self.source.ended_unseen |= code.is_none() && self.pty.is_some_and(|pty| self.host.pty_ended_unseen(pty));
            if turn == self.source.turn && self.source.ended_unseen {
                self.leave_program();
                let notice = crate::i18n::t("The shell ended while the connection was away: its exit code is not known, and output may be missing");
                self.feed(format!("\r\n\x1b[2m[{notice}]\x1b[0m\r\n").as_bytes());
            }
            self.on_exit(code, cx);
        }
    }

    /// The window lets go of this terminal's connection and will look for its shell on a newer one to the same session: the
    /// view keeps what it shows, and what is still on its way on the old connection is shown.
    pub(crate) fn park(&mut self) {
        self.source.turn += 1;
        if let Some(pty) = self.pty.take()
            && self.token.as_ref().is_some_and(crate::terminal_session::SavedPty::is_unstarted)
        {
            // Too new to have a token: nothing could take this shell back, another takes its place.
            self.host.pty_kill(pty);
        }
        self.starting = false;
        self.pending_input.clear();
    }

    /// The shell ended by itself while the connection was away, in a session that is still there: show the rest of its output
    /// and its end (`events`); without an exit among them, say that it is not known.
    pub(crate) fn resume_ended(&mut self, host: Arc<dyn Host>, events: Vec<PtyEvent>, cx: &mut Context<Self>) {
        self.host = host;
        self.exit = None;
        self.source.lost_modes = None;
        self.source.ended_unseen = !events.iter().any(|e| matches!(e, PtyEvent::Exit(Some(_))));
        let (last, rest) = std::sync::mpsc::channel();
        for event in events {
            // The receiver is right here.
            let _ = last.send(event);
        }
        let turn = self.source.next(Seam::Ended);
        let id = self.token.as_ref().map_or(0, |t| t.pty);
        cx.spawn(async move |this, cx| Self::pump(this, host::Pty { id, events: rest }, turn, cx).await).detach();
        cx.notify();
    }

    /// Go on with the shell taken back on `host`: the same screen, history and modes, then its output from where the last
    /// connection left off. What is missing in between is said.
    pub(crate) fn resume(&mut self, host: Arc<dyn Host>, back: host::TakenBack, cx: &mut Context<Self>) {
        let host::TakenBack { pty, from, dropped } = back;
        self.host = host;
        if std::mem::take(&mut self.source.fresh) {
            self.note_reattached(from, dropped);
        }
        self.pty = Some(pty.id);
        self.exit = None;
        self.restore_lost_modes();
        self.host.pty_resize(pty.id, self.size.cols as u16, self.size.rows as u16);
        let turn = self.source.next(Seam::TakenBack(from));
        cx.spawn(async move |this, cx| Self::pump(this, pty, turn, cx).await).detach();
        cx.notify();
    }

    /// The connection was lost under the program: nothing reads the mouse for now (`on_exit`). Not fed as output, which may
    /// have stopped in the middle of a sequence that goes on once the shell is taken back.
    pub(super) fn suspend_modes(&mut self) {
        let modes = *self.term.mode();
        self.source.lost_modes = Some(modes);
        for (flag, mode) in INPUT_MODES {
            if modes.contains(flag) {
                self.term.unset_private_mode(mode.into());
            }
        }
        self.term.unset_keypad_application_mode();
    }

    /// The program that lost its connection is back: what it had switched on is on again.
    fn restore_lost_modes(&mut self) {
        let Some(modes) = self.source.lost_modes.take() else { return };
        for (flag, mode) in INPUT_MODES {
            if modes.contains(flag) {
                self.term.set_private_mode(mode.into());
            }
        }
        if modes.contains(TermMode::APP_KEYPAD) {
            self.term.set_keypad_application_mode();
        }
    }

    /// The next output starts at `from` in all the shell has written: what never arrived before it is lost. The sequence it
    /// may have been cut in is ended first (`CAN`), so the rest of it is not shown as text.
    fn note_gap(&mut self, from: u64) {
        let lost = from.saturating_sub(self.source.seen.fetch_max(from, Ordering::Relaxed));
        if lost > 0 {
            // With it, perhaps, the end of a command and the start of others.
            self.marks.doubt();
            let notice = crate::i18n::tf("{} bytes of output were lost while no window was attached", &[&lost]);
            self.feed(format!("\x18\r\n\x1b[2m[{notice}]\x1b[0m\r\n").as_bytes());
            self.note_output_gap();
        }
    }

    #[cfg(test)]
    pub(super) fn lose_output_for_test(&mut self, bytes: u64) {
        let seen = self.source.seen.load(Ordering::Relaxed);
        self.note_gap(seen + bytes);
    }

    /// Leave what the ended program had set: a sequence it was cut in, the alternate screen, modes, a scroll region, colours.
    fn leave_program(&mut self) {
        // The command that ran did not finish: it ends without a result, and nobody is told that it is done.
        self.marks.started = None;
        self.feed(LEAVE_PROGRAM);
    }

    /// Say that another shell follows.
    fn note_new_shell(&mut self) {
        self.leave_program();
        let notice = crate::i18n::t("The session on the server had ended: this is a new shell");
        self.feed(format!("\r\n\x1b[2m[{notice}]\x1b[0m\r\n").as_bytes());
    }

    /// Ask the daemon for the token of terminal `id` (off the UI thread) and keep it on the view.
    fn fetch_token(this: gpui::WeakEntity<Self>, id: u32, turn: u64, cx: &mut gpui::AsyncApp) {
        let Ok(host) = this.read_with(cx, |t, _| t.host.clone()) else { return };
        cx.spawn(async move |cx| {
            // Without its token a terminal cannot be taken back after a restart: a busy connection gets a few more tries.
            for wait in [0, 1, 3, 10] {
                if wait > 0 {
                    cx.background_executor().timer(std::time::Duration::from_secs(wait)).await;
                }
                let host = host.clone();
                let kept = async move { host.pty_token(id).ok().zip(host.pty_saved_id(id)) };
                if let Some(((instance, secret), pty)) = cx.background_executor().spawn(kept).await {
                    this.update(cx, |t, cx| {
                        if t.source.turn != turn {
                            // Another shell since.
                            return;
                        }
                        t.token = Some(crate::terminal_session::SavedPty { pty, instance, secret });
                        cx.emit(TerminalEvent::Kept);
                    })
                    .ok();
                    return;
                }
                if this.read_with(cx, |t, _| t.has_exited() || t.source.turn != turn).unwrap_or(true) {
                    return;
                }
            }
        })
        .detach();
    }

    /// A terminal taken back from the terminal daemon: `pty` already receives its events (output buffered while no
    /// window was attached comes first). A dimmed line says it was reconnected, and how much output was lost meanwhile.
    pub fn reattached(host: Arc<dyn Host>, back: host::TakenBack, saved: &crate::terminal_session::SavedTerminal, cx: &mut Context<Self>) -> Self {
        let host::TakenBack { pty, dropped, from } = back;
        let mut view = Self::saved_view(host, saved, cx);
        view.pty = Some(pty.id);
        view.note_reattached(from, dropped);
        view.host.pty_resize(pty.id, view.size.cols as u16, view.size.rows as u16);
        let turn = view.source.next(Seam::TakenBack(from));
        cx.spawn(async move |this, cx| Self::pump(this, pty, turn, cx).await).detach();
        view
    }

    /// A saved terminal whose shell could not be asked for: it shows its saved text and waits for the next connection.
    pub(crate) fn waiting(host: Arc<dyn Host>, saved: &crate::terminal_session::SavedTerminal, cx: &mut Context<Self>) -> Self {
        let mut view = Self::saved_view(host, saved, cx);
        view.source.fresh = true;
        if let Some(history) = &saved.history {
            view.append(format!("{history}\n").as_bytes(), cx);
        }
        view
    }

    /// The view of a saved terminal, not connected to its shell yet.
    fn saved_view(host: Arc<dyn Host>, saved: &crate::terminal_session::SavedTerminal, cx: &mut Context<Self>) -> Self {
        let mut view = Self::blank(host, saved.cwd.clone(), saved.color.clone(), cx);
        view.launched = (saved.shell.clone(), saved.args.clone());
        view.has_shell = true;
        view.token = saved.token.clone();
        view.agent = saved.agent.clone();
        view.icon = saved.icon.clone().filter(|i| crate::terminal_profiles::ICONS.contains(&i.as_str()));
        if let Some(title) = &saved.title {
            view.set_fixed_title(title.clone());
        }
        view
    }

    /// Say that the shell of an earlier window was taken back; its output so far, up to `from`, was that window's.
    fn note_reattached(&mut self, from: u64, dropped: u64) {
        let mut notice = crate::i18n::t("Reconnected to terminal session").to_string();
        if dropped > 0 {
            notice.push_str(&format!(" ({})", crate::i18n::tf("{} bytes of output were lost while no window was attached", &[&dropped])));
        }
        self.feed(format!("\x1b[2m{notice}\x1b[0m\r\n").as_bytes());
        // Also when nothing was lost: this view has not seen what came before `from`, which may be the start of a picture.
        if from > 0 || dropped > 0 {
            self.note_output_gap();
        }
        self.source.seen.store(from, Ordering::Relaxed);
    }

    /// The token to take this terminal back after a restart, when the terminal daemon keeps it.
    pub fn token(&self) -> Option<&crate::terminal_session::SavedPty> {
        self.token.as_ref()
    }

    /// Everything the terminal shows and remembers of its output: modes, cursor, title, command marks and every cell of the
    /// history and the screen with its colours.
    #[cfg(test)]
    pub fn state_for_test(&self) -> String {
        use alacritty_terminal::grid::Dimensions as _;
        use alacritty_terminal::index::{Column, Line};
        let grid = self.term.grid();
        let mut out = format!("{:?} {:?} {}\n{:?} {}\n", self.term.mode(), grid.cursor.point, self.title, self.marks.list, self.marks.shift);
        for line in -(grid.history_size() as i32)..grid.screen_lines() as i32 {
            let row = &grid[Line(line)];
            let text: String = (0..grid.columns()).map(|c| row[Column(c)].c).collect();
            let looks: Vec<String> =
                (0..text.trim_end().chars().count()).map(|c| format!("{:?}/{:?}/{:?}", row[Column(c)].fg, row[Column(c)].bg, row[Column(c)].flags)).collect();
            out.push_str(&format!("{} {looks:?}\n", text.trim_end()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sequence of three bytes can write the whole screen, so a turn is limited in time too.
    #[gpui::test]
    fn output_that_takes_long_is_left_for_the_next_turn(cx: &mut gpui::TestAppContext) {
        crate::qa_workbench_tests::globals(cx);
        let mut view = || cx.new(|cx| TerminalView::output_only(Arc::new(host::local()), "t".into(), cx));
        let (whole, sliced) = (view(), view());
        let output = "\x1b#8\x1b[31mred ğ\x1b]0;title\x07\r\n\x1b[1;1H".repeat(500);
        whole.update(cx, |t, _| t.feed(output.as_bytes()));
        sliced.update(cx, |t, _| {
            let mut rest = output.as_bytes();
            let mut turns = 0;
            while !rest.is_empty() {
                let done = t.feed_for(rest, std::time::Duration::ZERO);
                assert!((1..=FIRST_SLICE).contains(&done), "{done}");
                rest = &rest[done..];
                turns += 1;
            }
            assert_eq!(turns, output.len().div_ceil(FIRST_SLICE));
            assert_eq!(t.feed_for(output.as_bytes(), std::time::Duration::MAX), output.len(), "all of it while there is time");
        });
        whole.update(cx, |t, _| t.feed(output.as_bytes()));
        assert_eq!(whole.read_with(cx, |t, _| t.state_for_test()), sliced.read_with(cx, |t, _| t.state_for_test()));
    }

    #[test]
    fn slices_grow_to_a_limit() {
        let slices: Vec<usize> = std::iter::successors(Some(FIRST_SLICE), |&slice| Some(slice_after(slice))).take(6).collect();
        assert_eq!(slices, [1024, 2048, 4096, 8192, 8192, 8192]);
    }

    #[test]
    fn output_turn_reuses_the_first_chunk_and_keeps_the_exit_in_order() {
        let data = b"one".to_vec();
        let ptr = data.as_ptr();
        let (out, exit) = output_turn(PtyEvent::Output(data), || None);
        assert_eq!(out.as_ptr(), ptr);
        assert_eq!(exit, None);
        let mut more = [PtyEvent::Output(b"two".to_vec()), PtyEvent::Exit(Some(7))].into_iter();
        assert_eq!(output_turn(PtyEvent::Output(out), || more.next()), (b"onetwo".to_vec(), Some(Some(7))));
        assert_eq!(output_turn(PtyEvent::Exit(None), || None), (vec![], Some(None)));
    }

    #[test]
    fn output_turn_leaves_the_next_event_queued_at_either_limit() {
        for (size, count) in [(1, 256), (TURN_BYTES / 4, 4)] {
            let mut events = std::iter::repeat_n(PtyEvent::Output(vec![1; size]), count).chain([PtyEvent::Exit(Some(0))]);
            let (out, exit) = output_turn(events.next().unwrap(), || events.next());
            assert_eq!(out.len(), size * count);
            assert_eq!(exit, None);
            assert_eq!(events.next(), Some(PtyEvent::Exit(Some(0))));
        }
    }
}
