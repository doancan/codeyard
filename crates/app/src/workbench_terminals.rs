//! Workbench: opening, splitting and closing terminals; profiles, names and colours; the strip of terminal tabs.

use super::*;
use crate::terminal::Launch;
use crate::terminal_profiles::{COLORS, Profile};

#[cfg(test)]
#[path = "workbench_terminal_context_tests.rs"]
mod context_tests;

gpui::actions!(
    workbench,
    [
        KillAllTerminals,
        KillOtherTerminals,
        RenameTerminal,
        ChangeTerminalColor,
        ChangeTerminalIcon,
        NewTerminalWithProfile,
        SelectDefaultTerminalProfile,
        ConfigureTerminalSettings,
        FocusNextTerminal,
        FocusPreviousTerminal,
        MoveTerminalUp,
        MoveTerminalDown
    ]
);

/// Height of the terminal strip: a row with a little air above and below its tabs.
const STRIP_H: f32 = layout::ROW_H + 2. * theme::SPACE[1];
/// A terminal tab: its height (standing on the strip's bottom edge) and the widths it keeps between (never narrower: the
/// strip scrolls instead).
const TAB_H: f32 = layout::ROW_H;
const TAB_MIN_W: f32 = 100.;
const TAB_MAX_W: f32 = 200.;
/// Width of the fade over the strip's right edge while tabs continue past it.
const STRIP_FADE_W: f32 = 24.;
/// Height of the line between two flat tabs.
const DIVIDER_H: f32 = 14.;
/// Height of the +N button at the strip's end.
const STRIP_MORE_H: f32 = 24.;

/// Which tabs of the strip are out of sight, from where they were laid out.
#[derive(Clone, Debug, Default, PartialEq)]
struct StripOverflow {
    /// Tabs not wholly in view (a tab cut in half may have its dot in the cut half).
    hidden: Vec<usize>,
    /// Tabs continue past the right edge: the edge fades.
    more_right: bool,
}

/// Sub-pixel layout: a tab flush with an edge is in view.
const LAYOUT_SLACK: f32 = 0.5;

/// `viewport`: the strip's left and right edge; `offset`: how far it is scrolled (0 or less); `tabs`: each tab's left and
/// right edge as laid out, unscrolled; `fade`: the width of the fade over the right edge, drawn while tabs continue past
/// it (a tab under it counts as out of sight).
fn strip_overflow(viewport: (f32, f32), offset: f32, tabs: &[(f32, f32)], fade: f32) -> StripOverflow {
    let on_screen: Vec<(f32, f32)> = tabs.iter().map(|(left, right)| (left + offset, right + offset)).collect();
    let more_right = on_screen.iter().any(|(_, right)| *right > viewport.1 + LAYOUT_SLACK);
    let right_edge = if more_right { viewport.1 - fade } else { viewport.1 };
    let hidden = on_screen
        .iter()
        .enumerate()
        .filter(|(_, (left, right))| *left < viewport.0 - LAYOUT_SLACK || *right > right_edge + LAYOUT_SLACK)
        .map(|(i, _)| i)
        .collect();
    StripOverflow { hidden, more_right }
}

/// The scroll offset that brings `tab` (unscrolled left and right edge) wholly into the strip `view`, keeping the strip's
/// left padding and clear of a `fade` at the right; `max` is how far the strip can scroll. Unchanged when it is in view.
fn reveal_offset(view: (f32, f32), offset: f32, tab: (f32, f32), fade: f32, max: f32) -> f32 {
    let (left, right) = (tab.0 + offset, tab.1 + offset);
    let (start, end) = (view.0 + theme::SPACE[4], view.1 - fade);
    let wanted = if left < start - LAYOUT_SLACK {
        offset + (start - left)
    } else if right > end + LAYOUT_SLACK {
        offset - (right - end)
    } else {
        offset
    };
    wanted.clamp(-max, 0.)
}

/// `strip_overflow` of the strip as `scroll` last laid it out (`count` tabs; any not laid out yet are left out).
fn measured_strip_overflow(scroll: &gpui::ScrollHandle, count: usize) -> StripOverflow {
    let x = |p: gpui::Pixels| p / px(1.);
    let tabs: Vec<(f32, f32)> = (0..count).map_while(|i| scroll.bounds_for_item(i)).map(|b| (x(b.left()), x(b.right()))).collect();
    let view = scroll.bounds();
    strip_overflow((x(view.left()), x(view.right())), x(scroll.offset().x), &tabs, STRIP_FADE_W)
}

/// Frames a reveal may take to settle (the +N button appearing narrows the strip after the first one) before it gives up.
const REVEAL_FRAMES: u8 = 4;

/// Scroll tab `ix` of the laid-out strip into view (see `reveal_offset`): whether it moved (`None` while the tab is not
/// laid out yet).
fn reveal_strip_tab(scroll: &gpui::ScrollHandle, ix: usize, count: usize) -> Option<bool> {
    let x = |p: gpui::Pixels| p / px(1.);
    let tab = scroll.bounds_for_item(ix)?;
    let view = scroll.bounds();
    // The last tab goes to the very end, where no fade is drawn.
    let fade = if ix + 1 < count { STRIP_FADE_W } else { 0. };
    let mut offset = scroll.offset();
    let wanted = px(reveal_offset((x(view.left()), x(view.right())), x(offset.x), (x(tab.left()), x(tab.right())), fade, x(scroll.max_offset().width)));
    if wanted == offset.x {
        return Some(false);
    }
    offset.x = wanted;
    scroll.set_offset(offset);
    Some(true)
}

/// The edge the tab in front shares with the strip's bottom line: a little firmer than a plain border, since the tab's
/// fill is close to the strip's and the shape is drawn by this line (about 2:1 against the strip in the default themes).
fn strip_edge(p: &Palette) -> u32 {
    ui::mix(p.border, p.border_input, 0.35)
}

/// What a terminal's dot says, least urgent first: the +N button shows the most urgent among the tabs out of sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Urgency {
    Running,
    Done,
    Failed,
    Waiting,
}

impl Urgency {
    fn color(self, p: &Palette) -> u32 {
        match self {
            Urgency::Running => p.accent,
            Urgency::Done => p.success,
            Urgency::Failed => p.danger,
            Urgency::Waiting => p.warning,
        }
    }
}

/// The most urgent of `rows`.
fn most_urgent<'a>(rows: impl IntoIterator<Item = &'a TermRow>) -> Option<Urgency> {
    rows.into_iter().filter_map(TermRow::urgency).max()
}

/// A terminal tab being dragged to a new place in the strip.
#[derive(Clone)]
struct DraggedStripTab {
    term: Entity<TerminalView>,
    /// Its place in the list when the drag began.
    from: usize,
    title: SharedString,
}

impl Render for DraggedStripTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *palette(cx);
        div()
            .px(px(theme::SPACE[4]))
            .py(px(theme::SPACE[1]))
            .rounded(px(theme::radius::SM))
            .bg(c(p.bg))
            .border_1()
            .border_color(c(p.accent))
            .text_size(px(text::SM.0))
            .text_color(c(p.text))
            .child(self.title.clone())
    }
}

/// Where the index of the active terminal ends up when the entry at `from` moves to `to` (both within `len`).
fn index_after_move(active: usize, from: usize, to: usize) -> usize {
    match (active == from, from < to) {
        (true, _) => to,
        (false, true) if active > from && active <= to => active - 1,
        (false, false) if active >= to && active < from => active + 1,
        _ => active,
    }
}

/// Longest profile or shell name shown in the launch menu: a longer one would stretch the menu past the window.
const MENU_NAME_MAX: usize = 40;

/// `name` as one menu label, cut with an ellipsis when it is long.
fn menu_name(name: &str) -> String {
    if name.chars().count() <= MENU_NAME_MAX {
        return name.to_string();
    }
    let head: String = name.chars().take(MENU_NAME_MAX - 1).collect();
    format!("{head}…")
}

/// The launch menu's profile and shell entries (the default profile ticked) and what each starts: profiles first, then the
/// machine's shells that no profile already runs.
fn launch_menu_entries(profiles: &[Profile], shells: &[String], default: Option<&str>) -> (Vec<crate::menu::MenuItem>, Vec<Launch>) {
    use crate::menu::MenuItem;
    let mut items = Vec::new();
    let mut launches = Vec::new();
    for p in profiles {
        items.push(MenuItem::new(&menu_name(&p.name)).checked(default == Some(p.name.as_str())));
        launches.push(launch_of(p));
    }
    for sh in shells.iter().filter(|sh| !profiles.iter().any(|p| &p.path == *sh)) {
        items.push(MenuItem::new(&menu_name(crate::ui::file_name(sh))));
        launches.push(Launch { shell: Some(sh.clone()), ..Launch::default() });
    }
    (items, launches)
}

/// What a terminal's tab shows.
struct TermRow {
    label: String,
    mark: Option<String>,
    /// The glyph the user chose (`None`: the plain terminal glyph).
    icon: Option<String>,
    exited: bool,
    activity: crate::terminal::Activity,
    /// A long command finished while the terminal was out of sight.
    unseen: Option<crate::terminal::Finished>,
    cwd: Option<String>,
}

impl TermRow {
    /// `visible`: the terminal is on screen, so a finish it reports has been seen.
    fn of(t: &TerminalView, visible: bool) -> Self {
        let exited = t.has_exited();
        TermRow {
            label: if exited { crate::i18n::tf("{} (exited)", &[&t.title]) } else { t.title.to_string() },
            mark: t.color.clone(),
            icon: t.icon.clone(),
            exited,
            activity: if exited { crate::terminal::Activity::Idle } else { t.activity() },
            unseen: if visible { None } else { t.unseen_finish() },
            cwd: t.live_cwd().or_else(|| t.start_dir()),
        }
    }

    /// Beside the glyph: a dot while a command runs, for a finish not yet seen, a failed last command or a program asking
    /// for the user, the most urgent one (`urgency`).
    fn indicator(&self, p: &Palette) -> Option<AnyElement> {
        self.urgency().map(|u| div().size(px(7.)).flex_none().rounded_full().bg(c(u.color(p))).into_any_element())
    }

    /// What its dot says, from what the terminal reports rather than from the dot shown: an agent asking for the user is
    /// still the running command, and must not pass for merely running.
    fn urgency(&self) -> Option<Urgency> {
        use crate::terminal::{Activity, Finished};
        let unseen = self.unseen.map(|f| match f {
            Finished::Succeeded => Urgency::Done,
            Finished::Failed => Urgency::Failed,
            Finished::Attention => Urgency::Waiting,
        });
        let activity = match self.activity {
            Activity::Running(_) => Some(Urgency::Running),
            Activity::Failed(_) => Some(Urgency::Failed),
            Activity::Idle => None,
        };
        unseen.max(activity)
    }

    /// Its entry in the +N menu, which has no dots: the dot said in words.
    fn menu_label(&self) -> String {
        use crate::i18n::tf;
        let label = &self.label;
        match self.urgency() {
            None => label.clone(),
            Some(Urgency::Running) => tf("{} (running)", &[label]),
            Some(Urgency::Done) => tf("{} (finished)", &[label]),
            Some(Urgency::Failed) => tf("{} (failed)", &[label]),
            Some(Urgency::Waiting) => tf("{} (asks for you)", &[label]),
        }
    }

    fn tooltip(&self) -> String {
        use crate::terminal::Activity;
        let mut lines = vec![self.label.clone()];
        if let Some(cwd) = &self.cwd {
            lines.push(cwd.clone());
        }
        match &self.activity {
            Activity::Running(cmd) if !cmd.is_empty() => lines.push(crate::i18n::tf("Running: {}", &[cmd])),
            Activity::Running(_) => lines.push(crate::i18n::t("A command is running").into()),
            Activity::Failed(code) => lines.push(crate::i18n::tf("The last command exited with code {}", &[code])),
            Activity::Idle => {}
        }
        if self.exited {
            lines.push(crate::i18n::t("The shell has exited").into());
        }
        lines.join("\n")
    }
}

/// The window is in the background: flash its taskbar button until it is brought forward (Windows). Elsewhere GPUI has
/// no way to ask yet; the terminal tabs and the panel's Terminal tab still show it. Test windows have no platform window.
fn request_attention(window: &Window) {
    #[cfg(all(windows, not(test)))]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx};
        let Some(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).ok().map(|h| h.as_raw()) else { return };
        let info = FLASHWINFO {
            cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
            hwnd: HWND(h.hwnd.get() as *mut std::ffi::c_void),
            dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
            uCount: 0,
            dwTimeout: 0,
        };
        // SAFETY: the HWND is the live window GPUI holds while `window` is borrowed.
        let _ = unsafe { FlashWindowEx(&info) };
    }
    #[cfg(any(not(windows), test))]
    let _ = window;
}

/// A terminal's mark colour.
fn mark_color(role: Option<&str>, p: &Palette) -> u32 {
    match role {
        Some("accent") => p.accent,
        Some("success") => p.success,
        Some("warning") => p.warning,
        Some("danger") => p.danger,
        Some("info") => p.info,
        _ => p.text_muted,
    }
}

fn launch_of(profile: &Profile) -> Launch {
    Launch { shell: Some(profile.path.clone()), args: profile.args.clone(), env: profile.env.clone(), color: profile.color.clone() }
}

impl Workbench {
    /// Profiles for the machine the terminals run on (an SSH host's own operating system).
    fn terminal_profiles(&self, cx: &App) -> Vec<Profile> {
        let os = crate::terminal_profiles::os_key(&self.remote.host.info().os);
        cx.global::<Settings>().terminal_profiles.get(os).cloned().unwrap_or_default()
    }

    /// What a new terminal runs: the default profile, else `terminal.shell`, else the user's shell.
    pub(super) fn default_launch(&self, cx: &App) -> Launch {
        let settings = cx.global::<Settings>();
        if let Some(p) = settings.terminal_default_profile.as_deref().and_then(|name| self.terminal_profiles(cx).into_iter().find(|p| p.name == name)) {
            return launch_of(&p);
        }
        Launch { shell: self.shell.clone().or_else(|| settings.terminal_shell.clone()), ..Launch::default() }
    }
    pub(super) fn toggle_panel(&mut self, _: &TogglePanel, window: &mut Window, cx: &mut Context<Self>) {
        self.chrome.panel_open = !self.chrome.panel_open;
        if self.chrome.panel_open {
            if self.terminals.is_empty() {
                self.new_terminal(&NewTerminal, window, cx);
                return;
            }
            self.focus_terminal(window, cx);
        } else {
            window.focus(&self.focus_handle);
        }
        cx.notify();
    }

    /// Ctrl+`: open a terminal if there is none; focus it if there is; close the panel if it is focused.
    pub(super) fn toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.terminals.get(self.active_terminal).is_some_and(|t| t.focus_handle(cx).is_focused(window));
        if focused {
            self.chrome.panel_open = false;
            if let Some(ed) = self.active_editor() {
                window.focus(&ed.focus_handle(cx));
            } else {
                window.focus(&self.focus_handle);
            }
            cx.notify();
        } else if self.terminals.is_empty() {
            self.new_terminal(&NewTerminal, window, cx);
        } else {
            self.chrome.panel_open = true;
            self.focus_terminal(window, cx);
        }
    }

    pub(super) fn new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        // Asked for while the window's terminals are being restored (`--terminal`, or quickly by hand): it opens once they
        // are back, on the window's session; opening it now would make the restore give up and run it outside the session.
        let restore_ahead = self.persist.pending_restore.is_some() && cx.global::<Settings>().restore_session;
        if self.persist.panel_restoring || restore_ahead {
            self.persist.terminal_wanted = true;
            self.chrome.panel_open = true;
            self.chrome.bottom = Bottom::Terminal;
            return cx.notify();
        }
        let cwd = self.active_root(cx);
        self.new_terminal_in(cwd, window, cx);
    }

    /// New terminal in the given folder.
    pub(super) fn new_terminal_in(&mut self, cwd: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let launch = self.default_launch(cx);
        self.new_terminal_launch(cwd, launch, window, cx);
    }

    /// New terminal in the given folder running `launch`.
    pub(super) fn new_terminal_launch(&mut self, cwd: Option<String>, launch: Launch, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.terminals.is_empty() && !self.chrome.panel_max;
        let Some(term) = self.spawn_terminal(cwd, launch, window, cx) else { return };
        self.terminals.push(term);
        // The window's first terminal opens full size; the panel keeps its own size from the second one on.
        if first && cx.global::<Settings>().panel_first_terminal_maximized {
            self.chrome.panel_max = true;
        }
        // Saved right away: a crash or a killed app must not lose a terminal opened since the last save.
        self.persist_terminals(cx);
        self.active_terminal = self.terminals.len() - 1;
        self.chrome.panel_open = true;
        self.focus_terminal(window, cx);
    }

    /// Start a shell running `launch` in `cwd`, listened to by this workbench; the caller gives it a place. `None` (and a
    /// notice) when as many terminals as allowed are open.
    pub(super) fn spawn_terminal(&mut self, cwd: Option<String>, launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<TerminalView>> {
        let (host, keep) = self.terminal_host();
        self.spawn_terminal_on(host, keep, cwd, launch, window, cx)
    }

    /// `spawn_terminal` on `host`; `keep`: it runs on a daemon session and asks for the token to take it back after a restart.
    pub(super) fn spawn_terminal_on(
        &mut self,
        host: Arc<dyn Host>,
        keep: bool,
        cwd: Option<String>,
        launch: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TerminalView>> {
        if self.terminal_cap_reached(cx) {
            return None;
        }
        Some(self.start_terminal_on(host, keep, cwd, launch, window, cx))
    }

    /// `spawn_terminal_on` without the limit (an agent that takes the place of its own ended terminal).
    pub(super) fn start_terminal_on(
        &mut self,
        host: Arc<dyn Host>,
        keep: bool,
        cwd: Option<String>,
        launch: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        // On the terminal daemon when the window has a session there (it outlives the app), else on the folder's host.
        let term = if keep { cx.new(|cx| TerminalView::kept(host, cwd, launch, cx)) } else { cx.new(|cx| TerminalView::new_with(host, cwd, launch, cx)) };
        self.adopt_terminal(&term, window, cx);
        term
    }

    /// The number of processes is limited: after eight terminals (wherever they are shown) no new one is opened (`true`,
    /// with a notice).
    pub(super) fn terminal_cap_reached(&mut self, cx: &mut Context<Self>) -> bool {
        if self.terminals.len() + self.chrome.detached.len() + self.editor_terminal_count() < MAX_TERMINALS {
            return false;
        }
        self.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::tf("Close a terminal first: at most {} can be open.", &[&MAX_TERMINALS]).into()));
        cx.notify();
        true
    }

    /// Listen to a terminal of this window (closing, titles, links, paste questions, its menu, its saved token).
    pub(super) fn adopt_terminal(&mut self, term: &Entity<TerminalView>, window: &mut Window, cx: &mut Context<Self>) {
        let weak = term.downgrade();
        // A closed terminal's subscription goes with it, so a window that opens and closes terminals all day keeps none.
        self.term_subs.retain(|(w, _)| w.upgrade().is_some());
        self.term_subs.push((
            weak.clone(),
            cx.subscribe_in(term, window, move |this, source, event: &TerminalEvent, window, cx| match event {
                TerminalEvent::CloseRequested => {
                    // The shell has exited: nothing runs any more, close without asking.
                    match this.terminals.iter().position(|t| t.downgrade() == weak) {
                        Some(ix) => this.close_terminal(ix, window, cx),
                        None => this.close_editor_terminal(source, cx),
                    }
                }
                TerminalEvent::TitleChanged => cx.notify(),
                TerminalEvent::Exited => {
                    super::project_rail::review_soon(cx);
                    cx.notify();
                }
                TerminalEvent::ActivityChanged => this.terminal_activity_changed(source, window, cx),
                TerminalEvent::Attention(message) => this.terminal_wants_attention(source, message.clone(), window, cx),
                TerminalEvent::LongCommandFinished { command, code } => this.long_command_finished(source, command, *code, window, cx),
                TerminalEvent::Kept => {
                    this.persist_terminals(cx);
                    // A terminal in the editor area or a detached window has its token saved with those, not with the panel's.
                    this.persist_moved_terminals(cx);
                }
                TerminalEvent::ImagePasteFailed(error) => {
                    this.notify(NoticeSource::Terminal, Notice::Error(crate::i18n::tf("Could not paste: {}", &[error]).into()));
                    cx.notify();
                }
                TerminalEvent::ConfirmPaste { data, lines } => {
                    let (term, data) = (source.clone(), data.clone());
                    let title = crate::i18n::tn("Paste {} line into the terminal?", "Paste {} lines into the terminal?", *lines, &[]);
                    let detail = crate::i18n::t("The shell may run each line as soon as it arrives.");
                    this.confirm(window, &title, detail, crate::i18n::t("Paste"), cx, move |_, cx| term.update(cx, |t, _| t.paste_confirmed(data)));
                }
                TerminalEvent::OpenLink(link) => this.open_link(link.clone(), window, cx),
                TerminalEvent::ContextMenu(position) => {
                    // The menu acts on the panel's active terminal: a terminal elsewhere has none.
                    let Some(ix) = this.terminals.iter().position(|t| t.downgrade() == weak) else { return };
                    if ix != this.active_terminal {
                        this.select_terminal(ix, window, cx);
                    }
                    this.open_terminal_menu(*position, window, cx);
                }
            }),
        ));
    }

    /// Split the active terminal: a new terminal in the folder its shell is in now goes next to it.
    pub(super) fn split_terminal(&mut self, _: &SplitTerminal, window: &mut Window, cx: &mut Context<Self>) {
        let prev = self.terminals.get(self.active_terminal).cloned();
        let start = prev.as_ref().and_then(|t| t.read(cx).start_dir()).or_else(|| self.roots.primary.read(cx).root().map(str::to_string));
        // The folder the shell last reported (shell integration), else the one its process is in.
        let said = prev.as_ref().and_then(|t| t.read(cx).live_cwd());
        let handle = prev.as_ref().and_then(|t| t.read(cx).pty_handle());
        // What a shell reports is not always a folder of this terminal's machine (a shell inside `ssh` names the other
        // machine's): it is used only where the machine has such a folder.
        let ask = cx.background_executor().spawn(async move {
            let exists =
                |dir: &str| handle.as_ref().is_none_or(|(host, _)| host.stat(dir).is_ok_and(|m| matches!(m.kind, proto::Kind::Dir | proto::Kind::Symlink)));
            said.filter(|dir| exists(dir)).or_else(|| handle.and_then(|(host, id)| host.pty_status(id).cwd))
        });
        cx.spawn_in(window, async move |this, cx| {
            let cwd = ask.await.or(start);
            this.update_in(cx, |this, window, cx| {
                let before = this.terminals.len();
                this.new_terminal_in(cwd, window, cx);
                if this.terminals.len() > before {
                    this.term_split = prev.zip(this.terminals.last().cloned());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn kill_terminal(&mut self, _: &KillTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.terminals.get(self.active_terminal).cloned() {
            self.request_close(vec![t], window, cx);
        }
    }

    pub(super) fn kill_all_terminals(&mut self, _: &KillAllTerminals, window: &mut Window, cx: &mut Context<Self>) {
        let all = self.terminals.clone();
        self.request_close(all, window, cx);
    }

    /// Close terminals, asking first when a program other than the shell runs in one (`terminal.confirmOnClose`).
    pub(super) fn request_close(&mut self, terms: Vec<Entity<TerminalView>>, window: &mut Window, cx: &mut Context<Self>) {
        let mode = cx.global::<Settings>().terminal_confirm_close.clone();
        let handles: Vec<_> = terms.iter().filter(|t| !t.read(cx).has_exited()).filter_map(|t| t.read(cx).pty_handle()).collect();
        let check = cx.background_executor().spawn(async move {
            if mode == "never" {
                return (mode, Vec::new());
            }
            let busy: Vec<String> = handles
                .into_iter()
                .filter_map(|(host, id)| {
                    let s = host.pty_status(id);
                    (s.busy == Some(true)).then(|| s.name.unwrap_or_else(|| crate::i18n::t("a program").into()))
                })
                .collect();
            (mode, busy)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (mode, busy) = check.await;
            this.update_in(cx, |this, window, cx| {
                let close = move |this: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>| {
                    for t in &terms {
                        if let Some(ix) = this.terminals.iter().position(|x| x == t) {
                            this.close_terminal(ix, window, cx);
                        }
                    }
                };
                if busy.is_empty() && mode != "always" {
                    return close(this, window, cx);
                }
                let answer = crate::questions::close_terminals(&busy).ask(window, cx);
                cx.spawn_in(window, async move |this, cx| {
                    if answer.await == Some(0) {
                        this.update_in(cx, |this, window, cx| close(this, window, cx)).ok();
                    }
                })
                .detach();
            })
            .ok();
        })
        .detach();
    }

    /// "Terminal: New Terminal with Profile…": the profiles, then the machine's other shells.
    pub(super) fn new_terminal_with_profile(&mut self, _: &NewTerminalWithProfile, window: &mut Window, cx: &mut Context<Self>) {
        let profiles = self.terminal_profiles(cx);
        let host = self.remote.host.clone();
        let context = super::types::InputContext::Workspace { host: host.clone(), root: self.root(cx) };
        let shells = cx.background_executor().spawn(async move { host.list_shells() });
        cx.spawn_in(window, async move |this, cx| {
            let shells = shells.await;
            this.update_in(cx, |this, window, cx| {
                if !context.matches(this, cx) {
                    return;
                }
                let mut items: Vec<PickItem> =
                    profiles.iter().map(|p| PickItem { label: p.name.clone().into(), detail: Some(p.path.clone().into()), keys: None }).collect();
                let mut launches: Vec<Launch> = profiles.iter().map(launch_of).collect();
                for sh in shells.into_iter().filter(|sh| !profiles.iter().any(|p| &p.path == sh)) {
                    items.push(PickItem { label: crate::ui::file_name(&sh).to_string().into(), detail: Some(sh.clone().into()), keys: None });
                    launches.push(Launch { shell: Some(sh), ..Launch::default() });
                }
                if launches.is_empty() {
                    this.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::t("No profiles or shells were found on this machine.").into()));
                    return cx.notify();
                }
                if this.overlay.is_some() {
                    this.close_overlay(window, cx);
                }
                let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Open a terminal with…"), "", None, cx));
                this.show_overlay(picker, OverlayKind::TerminalLaunch { context, launches }, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// "Terminal: Select Default Profile…".
    pub(super) fn select_default_terminal_profile(&mut self, _: &SelectDefaultTerminalProfile, window: &mut Window, cx: &mut Context<Self>) {
        let names: Vec<String> = self.terminal_profiles(cx).into_iter().map(|p| p.name).collect();
        if names.is_empty() {
            self.notify(
                NoticeSource::Terminal,
                Notice::Info(crate::i18n::t("No terminal profiles yet: add them under terminal.profiles in settings.jsonc.").into()),
            );
            return cx.notify();
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let current = cx.global::<Settings>().terminal_default_profile.clone();
        let items = names
            .iter()
            .map(|n| PickItem { label: n.clone().into(), detail: (current.as_ref() == Some(n)).then(|| crate::i18n::t("default").into()), keys: None })
            .collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Default terminal profile"), "", None, cx));
        let context = super::types::InputContext::Workspace { host: self.remote.host.clone(), root: self.root(cx) };
        self.show_overlay(picker, OverlayKind::TerminalDefaultProfile { context, names }, window, cx);
    }

    /// "Terminal: Rename…".
    pub(super) fn rename_terminal(&mut self, _: &RenameTerminal, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.terminals.get(self.active_terminal) else { return };
        let title = t.read(cx).title.to_string();
        let terminal = t.entity_id();
        self.show_input(InputPurpose::RenameTerminal { terminal }, crate::i18n::t("Rename"), crate::i18n::t("terminal name"), &title, window, cx);
    }

    pub(super) fn finish_rename_terminal(&mut self, terminal: gpui::EntityId, name: String, cx: &mut Context<Self>) {
        let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
        if let (Some(t), false) = (self.terminals.iter().find(|t| t.entity_id() == terminal), name.trim().is_empty()) {
            t.update(cx, |t, cx| {
                t.set_fixed_title(name.trim().to_string());
                cx.notify();
            });
        }
        self.persist_terminals(cx);
    }

    /// "Terminal: Change Color…".
    pub(super) fn change_terminal_color(&mut self, _: &ChangeTerminalColor, window: &mut Window, cx: &mut Context<Self>) {
        let Some(terminal) = self.terminals.get(self.active_terminal).map(|t| t.entity_id()) else { return };
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let items = COLORS.iter().map(|c| PickItem { label: (*c).into(), detail: None, keys: None }).collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Terminal colour"), "", None, cx));
        self.show_overlay(picker, OverlayKind::TerminalColor { terminal }, window, cx);
    }

    /// "Terminal: Change Icon…".
    pub(super) fn change_terminal_icon(&mut self, _: &ChangeTerminalIcon, window: &mut Window, cx: &mut Context<Self>) {
        let Some(terminal) = self.terminals.get(self.active_terminal).map(|t| t.entity_id()) else { return };
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let items = crate::terminal_profiles::ICONS.iter().map(|i| PickItem { label: (*i).into(), detail: None, keys: None }).collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Terminal icon"), "", None, cx));
        self.show_overlay(picker, OverlayKind::TerminalIcon { terminal }, window, cx);
    }

    pub(super) fn set_terminal_icon(&mut self, terminal: gpui::EntityId, icon: &str, cx: &mut Context<Self>) {
        if let Some(t) = self.terminals.iter().find(|t| t.entity_id() == terminal) {
            t.update(cx, |t, _| t.icon = (icon != crate::terminal_profiles::ICONS[0]).then(|| icon.to_string()));
            self.persist_terminals(cx);
            cx.notify();
        }
    }

    pub(super) fn set_terminal_color(&mut self, terminal: gpui::EntityId, color: &str, cx: &mut Context<Self>) {
        if let Some(t) = self.terminals.iter().find(|t| t.entity_id() == terminal) {
            t.update(cx, |t, _| t.color = (color != "muted").then(|| color.to_string()));
            cx.notify();
        }
    }

    /// Each terminal's tab content, with whether it is one of the split pair (its glyph is then the split glyph). A terminal
    /// on screen (the active one or beside it) has been seen.
    fn strip_rows(&self, cx: &App) -> Vec<(TermRow, bool)> {
        let shown = self.shown_split();
        let pair = self.term_split.clone().filter(|(l, r)| self.terminals.contains(l) && self.terminals.contains(r));
        self.terminals
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let paired = pair.as_ref().is_some_and(|(l, r)| l == t || r == t);
                let on_screen = i == self.active_terminal || shown.as_ref().is_some_and(|(l, r)| l == t || r == t);
                (TermRow::of(t.read(cx), on_screen), paired)
            })
            .collect()
    }

    /// The strip of terminal tabs over the terminals (when there are several), one strip over both halves of a split.
    /// Tabs keep a readable width: the strip scrolls sideways instead, its right edge fades while tabs continue past it,
    /// and a +N button lists every terminal while some are out of sight.
    pub(super) fn terminal_strip(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.terminals.len() < 2 {
            return None;
        }
        let rows = self.strip_rows(cx);
        let scroll = self.chrome.term_strip.clone();
        // Where the tabs were laid out last frame; the probe below redraws when this frame's layout says otherwise.
        let overflow = measured_strip_overflow(&scroll, rows.len());
        let urgent = most_urgent(overflow.hidden.iter().filter_map(|&i| rows.get(i).map(|(row, _)| row)));
        let last = rows.len() - 1;
        let tabs: Vec<AnyElement> = rows.iter().enumerate().map(|(i, (row, paired))| self.terminal_tab(i, row, *paired, p, cx)).collect();
        let probe = {
            let (scroll, drawn, count, me) = (scroll.clone(), overflow.clone(), rows.len(), cx.entity().downgrade());
            let reveal = self.chrome.term_strip_reveal.clone();
            gpui::canvas(
                move |_, _, cx| {
                    // After the tabs are laid out (GPUI's own reveal would leave the tab under the fade); the tabs were
                    // placed with the old offset, so the next frame shows the new one. The reveal stays pending until a
                    // frame needs nothing more: the +N button it brings narrows the strip a frame later.
                    let changed = measured_strip_overflow(&scroll, count) != drawn;
                    let moved = match reveal.get() {
                        Some((ix, frames)) => match reveal_strip_tab(&scroll, ix, count) {
                            None => false,
                            Some(moved) => {
                                let settled = !moved && !changed;
                                reveal.set((!settled && frames > 1).then_some((ix, frames - 1)));
                                moved
                            }
                        },
                        None => false,
                    };
                    if moved || changed {
                        cx.defer(move |cx| {
                            me.update(cx, |_, cx| cx.notify()).ok();
                        });
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full()
        };
        let surface = p.surface;
        Some(
            div()
                .debug_selector(|| "terminal-strip".into())
                .relative()
                .h(px(STRIP_H))
                .flex_none()
                .flex()
                .items_end()
                .bg(c(p.surface))
                // The strip's bottom edge, drawn first: the tab in front covers it and joins the terminal below.
                .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(c(strip_edge(p))))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(
                            // Only the tabs are children here: the scroll handle's items are the terminals, in order.
                            div()
                                .id("terminal-strip")
                                .size_full()
                                .flex()
                                .items_end()
                                .gap(px(theme::SPACE[1]))
                                .pl(px(theme::SPACE[4]))
                                .pr(px(theme::SPACE[2]))
                                .overflow_x_scroll()
                                .track_scroll(&scroll)
                                // Dropped past the last tab: to the end.
                                .on_drop(cx.listener(move |this, d: &DraggedStripTab, _, cx| this.move_terminal(&d.term, last, cx)))
                                .children(tabs),
                        )
                        // The fade stops above the strip's bottom edge, which runs on under it.
                        .when(overflow.more_right, |d| {
                            d.child(div().absolute().top_0().bottom(px(1.)).right_0().w(px(STRIP_FADE_W)).bg(gpui::linear_gradient(
                                90.,
                                gpui::linear_color_stop(ui::ca(surface, 0.), 0.),
                                gpui::linear_color_stop(c(surface), 1.),
                            )))
                        }),
                )
                .when(!overflow.hidden.is_empty(), |d| d.child(self.strip_more_button(overflow.hidden.len(), urgent, p, cx)))
                .child(probe)
                .into_any_element(),
        )
    }

    /// One tab of the strip: glyph, dot, name and close. It drags to a new place (the line on its edge shows where it
    /// lands); a double click renames it, a middle click closes it and a right click opens the terminal menu.
    fn terminal_tab(&self, i: usize, row: &TermRow, paired: bool, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let active = i == self.active_terminal;
        // A thin line between two flat tabs; none beside the tab in front, whose own border separates it.
        let divider = !active && i + 1 < self.terminals.len() && i + 1 != self.active_terminal;
        let term = self.terminals[i].clone();
        let group: SharedString = format!("term-tab-{i}").into();
        let (fg, glyph_color) = match (row.exited, active) {
            (true, _) => (p.text_muted, p.text_muted),
            (false, true) => (p.text, row.mark.as_deref().map_or(p.text, |m| mark_color(Some(m), p))),
            (false, false) => (p.text_muted, row.mark.as_deref().map_or(p.text_muted, |m| mark_color(Some(m), p))),
        };
        let tip: SharedString = row.tooltip().into();
        let accent = p.accent;
        let dragged = DraggedStripTab { term: term.clone(), from: i, title: row.label.clone().into() };
        // Where a dragged tab lands: the tab, half the gap on each side and the strip's band above it (the first tab also
        // the strip's left padding), so a drop near a tab never falls through to the strip, which sends it to the end. Its
        // line sits between two tabs (where the divider is) and takes no room; the insets count from inside the tab's
        // 1 px border.
        let edge = -(1. + theme::SPACE[1] / 2.);
        let drop_target = div()
            .id(("term-drop", i))
            .absolute()
            .top(px(-(STRIP_H - TAB_H) - 1.))
            .bottom_0()
            .left(px(if i == 0 { edge - theme::SPACE[4] } else { edge }))
            .right(px(edge))
            // From the left it lands after this tab, from the right before it.
            .drag_over::<DraggedStripTab>(move |s, d, _, _| match d.from.cmp(&i) {
                std::cmp::Ordering::Less => s.border_r_2().border_color(c(accent)),
                std::cmp::Ordering::Greater => s.border_l_2().border_color(c(accent)),
                std::cmp::Ordering::Equal => s,
            })
            .on_drop(cx.listener(move |this, d: &DraggedStripTab, _, cx| this.move_terminal(&d.term, i, cx)));
        div()
            .id(("term-tab", i))
            .debug_selector(move || format!("term-tab-{i}"))
            .group(group.clone())
            .relative()
            .on_drag(dragged, |d, _, _, cx| cx.new(|_| d.clone()))
            .child(crate::a11y_controls::control(
                crate::a11y_controls::Control::new(
                    crate::i18n::t("Terminals"),
                    format!("term:{}", term.entity_id()),
                    accesskit::Role::Tab,
                    row.label.to_string(),
                )
                .description(tip.to_string())
                .selected(active)
                .on_entity(cx.entity().downgrade(), move |this, window, cx| this.select_terminal(i, window, cx)),
            ))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .h(px(TAB_H))
            .min_w(px(TAB_MIN_W))
            .max_w(px(TAB_MAX_W))
            .pl(px(theme::SPACE[4]))
            .pr(px(theme::SPACE[2]))
            // A folder tab: the one in front takes the terminal's background with a border on three sides and none at the
            // bottom, so tab and terminal read as one surface; the others stay flat on the strip. Same border widths on
            // every tab, so bringing one to the front moves nothing.
            .rounded_t(px(theme::radius::MD))
            .border_t_1()
            .border_l_1()
            .border_r_1()
            .border_color(ui::ca(strip_edge(p), if active { 1. } else { 0. }))
            .cursor_pointer()
            .text_size(px(text::SM.0))
            .text_color(c(fg))
            .when(!active, |d| d.hover(|d| d.bg(c(p.surface_hover))))
            .when(active, |d| d.bg(c(p.bg)).font_weight(gpui::FontWeight::MEDIUM))
            .when(divider, |d| d.child(div().absolute().right(px(edge)).top(px((TAB_H - DIVIDER_H) / 2. - 1.)).h(px(DIVIDER_H)).w(px(1.)).bg(c(p.border))))
            .child(icon(if paired { "tb-split" } else { row.icon.as_deref().unwrap_or("terminal") }, layout::ICON, glyph_color))
            .children(row.indicator(p))
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().when(row.exited, |d| d.italic()).child(row.label.clone()))
            .child(
                // Always laid out, shown on the tab in front and the one under the pointer: showing it moves nothing.
                div()
                    .id(("term-close", i))
                    .relative()
                    .child(crate::a11y_controls::control(
                        crate::a11y_controls::Control::button(
                            crate::i18n::t("Terminals"),
                            format!("kill:{}", term.entity_id()),
                            crate::i18n::t("Kill Terminal"),
                            |_, _| {},
                        )
                        .description(row.label.to_string())
                        .on_entity(cx.entity().downgrade(), {
                            let term = term.clone();
                            move |this, window, cx| this.request_close(vec![term.clone()], window, cx)
                        }),
                    ))
                    .size(px(20.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(theme::radius::SM))
                    .opacity(0.)
                    .when(active, |d| d.opacity(1.))
                    .group_hover(group, |s| s.opacity(1.))
                    .hover(|d| d.bg(c(p.surface_hover)))
                    .child(icon("tb-close", 14., p.text_muted))
                    .tooltip(|_, cx| cx.new(|_| Tooltip(crate::i18n::t("Kill Terminal").into())).into())
                    .on_click(cx.listener({
                        let term = term.clone();
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.request_close(vec![term.clone()], window, cx);
                        }
                    })),
            )
            .child(drop_target)
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    this.select_terminal(i, window, cx);
                    this.open_terminal_menu(ev.position, window, cx);
                }),
            )
            .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.request_close(vec![term.clone()], window, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    if ev.click_count == 2 {
                        this.select_terminal(i, window, cx);
                        this.rename_terminal(&RenameTerminal, window, cx);
                    }
                }),
            )
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                if ev.click_count() < 2 {
                    this.select_terminal(i, window, cx);
                }
            }))
            .into_any_element()
    }

    /// "+N" at the end of the strip while `hidden` tabs are out of sight; its dot is the most urgent of theirs.
    fn strip_more_button(&self, hidden: usize, urgent: Option<Urgency>, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let name = crate::i18n::tn("{} more terminal", "{} more terminals", hidden, &[]);
        let tip: SharedString = name.clone().into();
        div()
            .id("term-more")
            .debug_selector(|| "term-more".into())
            .relative()
            .flex_none()
            .h(px(STRIP_MORE_H))
            // Centred on the tabs' text, which stand on the strip's bottom edge.
            .mb(px((TAB_H - STRIP_MORE_H) / 2.))
            .mr(px(theme::SPACE[3]))
            .px(px(theme::SPACE[3]))
            .flex()
            .items_center()
            .gap(px(theme::SPACE[2]))
            .rounded(px(theme::radius::SM))
            .cursor_pointer()
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text)))
            .active(|d| d.bg(c(p.surface_active)))
            .child(self.ctl(crate::i18n::t("Terminals"), "term-more", name, cx, |this, window, cx| this.open_terminal_strip_menu(window, cx)))
            .children(urgent.map(|u| div().size(px(7.)).flex_none().rounded_full().bg(c(u.color(p)))))
            .child(format!("+{hidden}"))
            // Not over its own menu.
            .when(self.menu.is_none(), |d| d.tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into()))
            .on_click(cx.listener(|this, _, window, cx| this.open_terminal_strip_menu(window, cx)))
    }

    /// The +N button's menu: every terminal in strip order, the one in front ticked, each one's dot said in words.
    pub(super) fn open_terminal_strip_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::menu::MenuItem;
        let at = crate::a11y_controls::bounds_of(cx, window, "Terminals", "term-more").map(|b| b.bottom_right());
        let items = self.strip_rows(cx).iter().enumerate().map(|(i, (row, _))| MenuItem::new(&row.menu_label()).checked(i == self.active_terminal)).collect();
        let commands = self.terminals.iter().map(|t| MenuCmd::SelectTerminal(t.entity_id())).collect();
        let target = MenuTarget { path: String::new(), is_dir: false, tab: None };
        self.show_menu(items, commands, Vec::new(), target, at.unwrap_or_default(), window, cx);
        if let Some(state) = &self.menu {
            state.menu.update(cx, |menu, _| menu.set_anchor(gpui::Corner::TopRight));
        }
    }

    /// A terminal chosen from the +N menu (by identity: the list may have changed while the menu was open).
    pub(super) fn select_terminal_by_id(&mut self, id: gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.terminals.iter().position(|t| t.entity_id() == id) {
            self.select_terminal(ix, window, cx);
        }
    }

    /// Scroll the tab in front into view when another terminal comes to the front or it moves; otherwise the strip stays
    /// where the user scrolled it. Called on every draw, since many paths change the terminal in front.
    pub(super) fn reveal_active_terminal_tab(&mut self) {
        let now = self.terminals.get(self.active_terminal).map(|t| (t.entity_id(), self.active_terminal));
        if now != self.chrome.term_strip_revealed {
            self.chrome.term_strip_revealed = now;
            self.chrome.term_strip_reveal.set(now.map(|(_, ix)| (ix, REVEAL_FRAMES)));
        }
    }

    /// Make terminal `ix` the active one and focus it. What was on screen before, and what is now, counts as seen.
    pub(super) fn select_terminal(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.terminals.len() {
            return;
        }
        self.mark_visible_terminals_seen(cx);
        self.active_terminal = ix;
        self.chrome.bottom = Bottom::Terminal;
        self.focus_terminal(window, cx);
    }

    /// The terminals on screen (the active one and its split partner) have been looked at.
    fn mark_visible_terminals_seen(&mut self, cx: &mut Context<Self>) {
        let visible: Vec<_> = match self.shown_split() {
            Some((l, r)) => vec![l, r],
            None => self.terminals.get(self.active_terminal).cloned().into_iter().collect(),
        };
        for t in visible {
            t.update(cx, |t, _| t.mark_seen());
        }
    }

    /// "Terminal: Focus Next Terminal" / "Focus Previous Terminal": round the list.
    pub(super) fn focus_next_terminal(&mut self, _: &FocusNextTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_terminal(1, window, cx);
    }

    pub(super) fn focus_previous_terminal(&mut self, _: &FocusPreviousTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_terminal(-1, window, cx);
    }

    pub(super) fn move_terminal_up(&mut self, _: &MoveTerminalUp, _: &mut Window, cx: &mut Context<Self>) {
        self.shift_active_terminal(-1, cx);
    }

    pub(super) fn move_terminal_down(&mut self, _: &MoveTerminalDown, _: &mut Window, cx: &mut Context<Self>) {
        self.shift_active_terminal(1, cx);
    }

    fn shift_active_terminal(&mut self, step: isize, cx: &mut Context<Self>) {
        let to = self.active_terminal as isize + step;
        if let Some(term) = self.terminals.get(self.active_terminal).cloned()
            && (0..self.terminals.len() as isize).contains(&to)
        {
            self.move_terminal(&term, to as usize, cx);
        }
    }

    /// Put `term` at place `to` of the list. The active terminal stays the active one; the split pair, which holds
    /// terminals rather than places, is untouched. The order is saved.
    pub(super) fn move_terminal(&mut self, term: &Entity<TerminalView>, to: usize, cx: &mut Context<Self>) {
        let Some(from) = self.terminals.iter().position(|t| t == term) else { return };
        if from == to || to >= self.terminals.len() {
            return;
        }
        let moved = self.terminals.remove(from);
        self.terminals.insert(to, moved);
        self.active_terminal = index_after_move(self.active_terminal, from, to);
        self.persist_terminals(cx);
        cx.notify();
    }

    fn cycle_terminal(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.terminals.len();
        if n == 0 {
            return;
        }
        let ix = (self.active_terminal as isize + step).rem_euclid(n as isize) as usize;
        self.chrome.panel_open = true;
        self.select_terminal(ix, window, cx);
    }

    /// "Terminal: Kill Other Terminals": every terminal but the active one (asking first if programs run in them).
    pub(super) fn kill_other_terminals(&mut self, _: &KillOtherTerminals, window: &mut Window, cx: &mut Context<Self>) {
        let keep = self.terminals.get(self.active_terminal).cloned();
        let others: Vec<_> = self.terminals.iter().filter(|t| Some(*t) != keep.as_ref()).cloned().collect();
        if !others.is_empty() {
            self.request_close(others, window, cx);
        }
    }

    /// "Terminal: Configure Terminal Settings": the settings page, filtered to the terminal.
    pub(super) fn configure_terminal_settings(&mut self, _: &ConfigureTerminalSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_page(&OpenSettingsPage, window, cx);
        if let Some(Page::Settings(page)) = self.tabs.page.clone() {
            page.update(cx, |page, cx| page.set_query("terminal.", cx));
        }
    }

    /// The menu beside the New Terminal button: start one with a profile or another shell, split, tasks and settings.
    pub(super) fn open_terminal_launch_menu(&mut self, position: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let profiles = self.terminal_profiles(cx);
        let default = cx.global::<Settings>().terminal_default_profile.clone();
        let host = self.remote.host.clone();
        let context = super::types::InputContext::Workspace { host: host.clone(), root: self.root(cx) };
        let shells = cx.background_executor().spawn(async move { host.list_shells() });
        cx.spawn_in(window, async move |this, cx| {
            let shells = shells.await;
            this.update_in(cx, |this, window, cx| {
                if !context.matches(this, cx) {
                    return;
                }
                use crate::menu::MenuItem;
                let (profile_items, launches) = launch_menu_entries(&profiles, &shells, default.as_deref());
                // Saved commands first: what is started most (claude, codex…), one click away.
                let saved = Self::saved_commands(cx);
                let mut items: Vec<MenuItem> = saved.iter().map(|c| MenuItem::new(c)).collect();
                let mut commands: Vec<MenuCmd> = (0..saved.len()).map(MenuCmd::SavedCommand).collect();
                items.push(MenuItem::new(crate::i18n::t("Save a Command…")));
                commands.push(MenuCmd::SaveCommand);
                // Then the agents (Claude Code, Codex, Antigravity) on the project's account.
                let (agent_items, agent_commands) = this.agent_menu_entries(cx);
                items.extend(agent_items.into_iter().enumerate().map(|(i, item)| if i == 0 { item.separator() } else { item }));
                commands.extend(agent_commands);
                items.extend(profile_items.into_iter().enumerate().map(|(i, item)| if i == 0 { item.separator() } else { item }));
                commands.extend((0..launches.len()).map(MenuCmd::TerminalLaunch));
                let mut actions: Vec<Box<dyn gpui::Action>> = Vec::new();
                let key = |a: &dyn gpui::Action| Command { label: String::new(), run: Run::Action(a.boxed_clone()) }.shortcut(cx);
                let fixed: Vec<(&str, Box<dyn gpui::Action>, bool)> = vec![
                    (crate::i18n::t("New Terminal"), Box::new(NewTerminal), !launches.is_empty()),
                    (crate::i18n::t("Split Terminal"), Box::new(SplitTerminal), false),
                    (crate::i18n::t("New Terminal with Profile…"), Box::new(NewTerminalWithProfile), false),
                    (crate::i18n::t("Run Task…"), Box::new(RunTask), true),
                    (crate::i18n::t("Configure Tasks…"), Box::new(ConfigureTasks), false),
                    (crate::i18n::t("Select Default Profile…"), Box::new(SelectDefaultTerminalProfile), true),
                    (crate::i18n::t("Configure Terminal Settings"), Box::new(ConfigureTerminalSettings), false),
                ];
                for (label, action, sep) in fixed {
                    let item = MenuItem::new(label).shortcut(key(action.as_ref()));
                    items.push(if sep { item.separator() } else { item });
                    commands.push(MenuCmd::Dispatch(actions.len()));
                    actions.push(action);
                }
                this.term_launches = launches;
                let target = MenuTarget { path: String::new(), is_dir: false, tab: None };
                this.show_menu(items, commands, actions, target, position, window, cx);
                if let Some(state) = &mut this.menu {
                    state.context = Some(context);
                    state.menu.update(cx, |menu, _| menu.set_anchor(gpui::Corner::TopRight));
                }
            })
            .ok();
        })
        .detach();
    }

    /// An entry of the launch menu was chosen.
    pub(super) fn launch_from_menu(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(launch) = self.term_launches.get(ix).cloned() {
            let cwd = self.active_root(cx);
            self.new_terminal_launch(cwd, launch, window, cx);
        }
    }

    pub(super) fn close_terminal(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let term = self.terminals.remove(ix);
        term.read(cx).kill();
        self.task_terminal_closed(&term, cx);
        self.agent_terminal_closed(&term);
        self.persist_terminals(cx);
        if self.term_split.as_ref().is_some_and(|(l, r)| *l == term || *r == term) {
            self.term_split = None;
        }
        // Closing a terminal before the active one moves the active one up a place.
        if ix < self.active_terminal {
            self.active_terminal -= 1;
        }
        if self.terminals.is_empty() {
            self.chrome.panel_open = false;
            match self.active_editor() {
                Some(ed) => window.focus(&ed.focus_handle(cx)),
                None => window.focus(&self.focus_handle),
            }
        } else {
            self.active_terminal = self.active_terminal.min(self.terminals.len() - 1);
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }

    /// Connection changed: the terminals belong to the old machine, close them.
    pub(super) fn close_all_terminals(&mut self, cx: &mut Context<Self>) {
        self.close_agent_terminal(cx);
        self.stop_all_task_runs(cx);
        self.close_detached_terminals(cx);
        self.close_editor_terminals(cx);
        self.term_split = None;
        for t in self.terminals.drain(..) {
            t.read(cx).kill();
        }
        // The folder or connection is left on purpose: its terminal daemon session ends now too.
        self.persist.term_daemon = None;
        self.chrome.panel_open = false;
    }

    pub(crate) fn focus_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.chrome.bottom = Bottom::Terminal;
        if let Some(t) = self.terminals.get(self.active_terminal) {
            window.focus(&t.focus_handle(cx));
        }
        self.mark_visible_terminals_seen(cx);
        cx.notify();
    }

    /// Whether terminal `t` is on screen now: the panel shows the terminals and it is the active one or beside it, or it is in
    /// front of the focused editor group.
    fn terminal_on_screen(&self, t: &Entity<TerminalView>) -> bool {
        let panel = self.chrome.panel_open
            && self.chrome.bottom == Bottom::Terminal
            && (self.terminals.get(self.active_terminal) == Some(t) || self.shown_split().is_some_and(|(l, r)| &l == t || &r == t));
        panel || self.front_editor_terminal().as_ref() == Some(t)
    }

    /// The Terminal tab's badge: terminals out of sight whose program asked for the user.
    pub(crate) fn terminals_asking(&self, cx: &App) -> usize {
        self.terminals.iter().filter(|t| !self.terminal_on_screen(t) && t.read(cx).unseen_finish() == Some(crate::terminal::Finished::Attention)).count()
    }

    /// A command started or ended. One that ended on screen in the active window was watched: its finish is seen.
    fn terminal_activity_changed(&mut self, t: &Entity<TerminalView>, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && self.terminal_on_screen(t) {
            t.update(cx, |t, _| t.mark_seen());
        }
        super::project_rail::review_soon(cx);
        cx.notify();
    }

    /// A long command ended. Nothing to say when its terminal is on screen in the active window; otherwise a notice (when
    /// it is out of sight) and the taskbar (when the window is in the background). The list's dot comes from the terminal.
    fn long_command_finished(&mut self, t: &Entity<TerminalView>, command: &str, code: Option<i32>, window: &mut Window, cx: &mut Context<Self>) {
        let active = window.is_window_active();
        let on_screen = self.terminal_on_screen(t);
        if active && on_screen {
            return;
        }
        if !on_screen {
            let what = match code {
                Some(code) if code != 0 && command.is_empty() => crate::i18n::tf("A command failed with code {}", &[&code]),
                Some(code) if code != 0 => crate::i18n::tf("Failed with code {}: {}", &[&code, &command]),
                _ if command.is_empty() => crate::i18n::t("A command finished").to_string(),
                _ => crate::i18n::tf("Finished: {}", &[&command]),
            };
            let title = t.read(cx).title.to_string();
            self.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::tf("{}: {}", &[&title, &what]).into()));
        }
        if !active {
            request_attention(window);
        }
        cx.notify();
    }

    /// The bell or a notification (Claude Code, Codex waiting for an answer). Seen at once when its terminal is on screen
    /// in the active window; otherwise the list, the tab and the project are flagged and, unless `terminal.notifications` is
    /// off, a message shows as a notice and an inactive window asks for the user from the taskbar.
    fn terminal_wants_attention(&mut self, t: &Entity<TerminalView>, message: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let active = window.is_window_active();
        // A terminal in a window of its own is looked at while that window is the active one.
        let detached_seen = self.chrome.detached.iter().any(|d| d.term == *t && d.window.is_active(cx) == Some(true));
        if (active && self.terminal_on_screen(t)) || detached_seen {
            t.update(cx, |t, _| t.mark_seen());
            return cx.notify();
        }
        self.rail_attention(t, message.clone(), cx);
        if !cx.global::<Settings>().terminal_notifications {
            return cx.notify();
        }
        if let Some(message) = message.filter(|_| !self.terminal_on_screen(t)) {
            let title = t.read(cx).title.to_string();
            self.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::tf("{}: {}", &[&title, &message]).into()));
        }
        if !active {
            request_attention(window);
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn set_shell(&mut self, shell: &str) {
        self.shell = Some(shell.to_string());
    }

    /// The strip's tabs out of sight, as last laid out.
    #[cfg(test)]
    pub fn strip_hidden_for_test(&self) -> Vec<usize> {
        measured_strip_overflow(&self.chrome.term_strip, self.terminals.len()).hidden
    }

    #[cfg(test)]
    pub fn terminal_count(&self) -> usize {
        self.terminals.len()
    }

    /// The split pair, when the active terminal is one of the two.
    pub(super) fn shown_split(&self) -> Option<(Entity<TerminalView>, Entity<TerminalView>)> {
        let active = self.terminals.get(self.active_terminal)?;
        self.term_split.clone().filter(|(l, r)| (l == active || r == active) && self.terminals.contains(l) && self.terminals.contains(r))
    }

    #[cfg(test)]
    pub fn terminals_for_test(&self) -> Vec<Entity<TerminalView>> {
        self.terminals.clone()
    }

    #[cfg(test)]
    pub fn close_terminal_for_test(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_terminal(ix, window, cx);
    }

    #[cfg(test)]
    pub fn select_terminal_for_test(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.select_terminal(ix, window, cx);
    }

    /// The labels of the New Terminal button's menu, as it would open now.
    #[cfg(test)]
    pub fn launch_menu_for_test(&self, shells: &[String], cx: &App) -> Vec<(String, Option<bool>)> {
        let default = cx.global::<Settings>().terminal_default_profile.clone();
        let (items, _) = launch_menu_entries(&self.terminal_profiles(cx), shells, default.as_deref());
        items.into_iter().map(|i| (i.label.to_string(), i.checked)).collect()
    }

    /// The terminal shown beside the active one.
    #[cfg(test)]
    pub fn split_partner(&self) -> Option<Entity<TerminalView>> {
        let active = self.terminals.get(self.active_terminal)?;
        self.shown_split().map(|(l, r)| if &l == active { r } else { l })
    }

    /// Right click in a terminal: the terminal has focus, so the clipboard and find actions go to it.
    fn open_terminal_menu(&mut self, position: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        use crate::terminal::{TermCopy, TermFind, TermPaste, TermReset, TermSelectAll};
        let entries: Vec<(&str, Box<dyn gpui::Action>, bool)> = vec![
            (crate::i18n::t("Copy"), Box::new(TermCopy), false),
            (crate::i18n::t("Paste"), Box::new(TermPaste), false),
            (crate::i18n::t("Select All"), Box::new(TermSelectAll), false),
            (crate::i18n::t("Find"), Box::new(TermFind), true),
            (crate::i18n::t("Copy Last Command Output"), Box::new(crate::terminal::TermCopyLastOutput), false),
            (crate::i18n::t("Clear Terminal"), Box::new(ClearTerminal), true),
            (crate::i18n::t("Reset Terminal"), Box::new(TermReset), false),
            (crate::i18n::t("New Terminal"), Box::new(NewTerminal), true),
            (crate::i18n::t("Split Terminal"), Box::new(SplitTerminal), false),
            (crate::i18n::t("Move Terminal into Editor Area"), Box::new(MoveTerminalIntoEditorArea), false),
            (crate::i18n::t("Move Terminal Left"), Box::new(MoveTerminalUp), false),
            (crate::i18n::t("Move Terminal Right"), Box::new(MoveTerminalDown), false),
            (crate::i18n::t("Rename…"), Box::new(RenameTerminal), true),
            (crate::i18n::t("Change Color…"), Box::new(ChangeTerminalColor), false),
            (crate::i18n::t("Change Icon…"), Box::new(ChangeTerminalIcon), false),
            (crate::i18n::t("Kill Terminal"), Box::new(KillTerminal), true),
            (crate::i18n::t("Kill All Terminals"), Box::new(KillAllTerminals), false),
            (crate::i18n::t("Configure Terminal Settings"), Box::new(ConfigureTerminalSettings), true),
        ];
        self.show_action_menu(entries, position, window, cx);
    }

    pub fn active_terminal(&self) -> Option<Entity<TerminalView>> {
        self.terminals.get(self.active_terminal).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str, path: &str) -> Profile {
        Profile { name: name.into(), path: path.into(), args: None, env: Vec::new(), color: None }
    }

    #[test]
    fn the_launch_menu_lists_profiles_then_the_other_shells() {
        let profiles = [profile("Work", "/bin/zsh"), profile("Plain", "/bin/sh")];
        let shells = ["/bin/bash".to_string(), "/bin/zsh".to_string(), "/opt/homebrew/bin/fish".to_string()];
        let (items, launches) = launch_menu_entries(&profiles, &shells, Some("Plain"));
        let labels: Vec<(&str, Option<bool>)> = items.iter().map(|i| (i.label.as_ref(), i.checked)).collect();
        assert_eq!(labels, [("Work", Some(false)), ("Plain", Some(true)), ("bash", None), ("fish", None)], "zsh already has a profile");
        assert_eq!(launches.len(), labels.len());
        assert_eq!(launches[2].shell.as_deref(), Some("/bin/bash"));
        assert_eq!(launches[0], launch_of(&profiles[0]));
    }

    #[test]
    fn the_active_terminal_keeps_its_identity_when_the_list_is_reordered() {
        // (active, from, to) -> the index of the same terminal afterwards, checked against a real reorder.
        for len in 1..6 {
            for (from, to) in (0..len).flat_map(|f| (0..len).map(move |t| (f, t))) {
                for active in 0..len {
                    let mut ids: Vec<usize> = (0..len).collect();
                    let moved = ids.remove(from);
                    ids.insert(to, moved);
                    assert_eq!(ids[index_after_move(active, from, to)], active, "len {len}: {from}->{to}, active {active}");
                }
            }
        }
    }

    #[test]
    fn the_strip_counts_the_tabs_out_of_sight() {
        // Three 100 px tabs from x = 8 with 2 px between them, in a strip 0..250 wide.
        let tabs = [(8., 108.), (110., 210.), (212., 312.)];
        assert_eq!(strip_overflow((0., 250.), 0., &tabs, 0.), StripOverflow { hidden: vec![2], more_right: true }, "the third is cut at the right");
        assert_eq!(strip_overflow((0., 400.), 0., &tabs, 0.), StripOverflow::default(), "all fit");
        // Scrolled to the end: the first is gone to the left, nothing is left at the right.
        assert_eq!(strip_overflow((0., 250.), -70., &tabs, 0.), StripOverflow { hidden: vec![0], more_right: false });
        // Partly in view still counts as out of sight: its dot may be in the part that is cut.
        assert_eq!(strip_overflow((0., 250.), -30., &tabs, 0.), StripOverflow { hidden: vec![0, 2], more_right: true });
        assert_eq!(strip_overflow((0., 250.), -120., &tabs, 0.), StripOverflow { hidden: vec![0, 1], more_right: false });
    }

    #[test]
    fn a_tab_under_the_fade_is_out_of_sight() {
        let tabs = [(8., 108.), (110., 210.), (212., 312.)];
        // The second tab ends 30 px before the edge, inside the 40 px fade drawn while the third continues past it.
        assert_eq!(strip_overflow((0., 240.), 0., &tabs, 40.), StripOverflow { hidden: vec![1, 2], more_right: true });
        // Nothing continues past the edge: no fade, the last tab is in view.
        assert_eq!(strip_overflow((0., 320.), 0., &tabs, 40.), StripOverflow::default());
    }

    #[test]
    fn revealing_a_tab_scrolls_it_clear_of_the_edges_and_the_fade() {
        // A strip 0..250 whose content can scroll 70 px; tabs as laid out unscrolled.
        let reveal = |offset, tab, fade| reveal_offset((0., 250.), offset, tab, fade, 70.);
        assert_eq!(reveal(0., (110., 210.), 24.), 0., "already in view, clear of the fade");
        assert_eq!(reveal(0., (212., 312.), 0.), -62., "the last tab: to the edge, no fade after it");
        assert_eq!(reveal(0., (150., 240.), 24.), -14., "out from under the fade");
        assert_eq!(reveal(-70., (8., 108.), 24.), 0., "back to the start, padding kept");
        assert_eq!(reveal(0., (300., 400.), 24.), -70., "never past the end");
    }

    #[test]
    fn the_more_button_takes_the_most_urgent_dot_of_the_hidden_tabs() {
        use crate::terminal::{Activity, Finished};
        let row = |activity, unseen| TermRow { label: "zsh".into(), mark: None, icon: None, exited: false, activity, unseen, cwd: None };
        let running = row(Activity::Running("make".into()), None);
        let done = row(Activity::Idle, Some(Finished::Succeeded));
        let failed = row(Activity::Failed(1), None);
        let failed_out_of_sight = row(Activity::Idle, Some(Finished::Failed));
        // An agent asking for the user is still the running command: waiting must not hide behind "running".
        let waiting = row(Activity::Running("claude".into()), Some(Finished::Attention));
        let idle = row(Activity::Idle, None);
        assert_eq!(most_urgent([&idle]), None);
        assert_eq!(most_urgent([&idle, &running]), Some(Urgency::Running));
        assert_eq!(most_urgent([&running, &done]), Some(Urgency::Done));
        assert_eq!(most_urgent([&done, &failed, &running]), Some(Urgency::Failed));
        assert_eq!(most_urgent([&failed_out_of_sight]), Some(Urgency::Failed));
        assert_eq!(most_urgent([&failed, &waiting, &done]), Some(Urgency::Waiting));
        assert_eq!(most_urgent(std::iter::empty::<&TermRow>()), None);
    }

    #[test]
    fn the_overflow_menu_says_what_each_terminal_is_doing() {
        use crate::terminal::{Activity, Finished};
        let _en = crate::i18n::LangGuard::set("en");
        let row = |activity, unseen| TermRow { label: "claude".into(), mark: None, icon: None, exited: false, activity, unseen, cwd: None };
        assert_eq!(row(Activity::Idle, None).menu_label(), "claude");
        assert_eq!(row(Activity::Running("claude".into()), Some(Finished::Attention)).menu_label(), "claude (asks for you)");
        assert_eq!(row(Activity::Failed(2), None).menu_label(), "claude (failed)");
        assert_eq!(row(Activity::Idle, Some(Finished::Succeeded)).menu_label(), "claude (finished)");
        assert_eq!(row(Activity::Running("make".into()), None).menu_label(), "claude (running)");
    }

    #[test]
    fn a_long_profile_name_is_cut_for_the_menu() {
        assert_eq!(menu_name("zsh"), "zsh");
        let long = "x".repeat(100);
        let cut = menu_name(&long);
        assert_eq!(cut.chars().count(), MENU_NAME_MAX);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn a_row_shows_what_its_terminal_is_doing() {
        use crate::terminal::{Activity, Finished};
        let row = |activity, unseen| TermRow { label: "zsh".into(), mark: None, icon: None, exited: false, activity, unseen, cwd: Some("/srv/app".into()) };
        let p = theme::DARK;
        assert!(row(Activity::Idle, None).indicator(&p).is_none(), "nothing to say");
        assert!(row(Activity::Running("$ make".into()), None).indicator(&p).is_some());
        assert!(row(Activity::Idle, Some(Finished::Succeeded)).indicator(&p).is_some());
        assert!(row(Activity::Failed(2), None).indicator(&p).is_some());
        assert_eq!(
            row(Activity::Running("claude".into()), Some(Finished::Attention)).urgency(),
            Some(Urgency::Waiting),
            "an agent asking for the user shows the waiting dot, not the running one"
        );
        assert_eq!(row(Activity::Running("$ make".into()), None).tooltip(), "zsh\n/srv/app\nRunning: $ make");
        assert_eq!(row(Activity::Failed(2), None).tooltip(), "zsh\n/srv/app\nThe last command exited with code 2");
        let gone = TermRow { exited: true, ..row(Activity::Idle, None) };
        assert_eq!(gone.tooltip(), "zsh\n/srv/app\nThe shell has exited", "a closed shell says so, not only by its colour");
    }
}

#[cfg(all(test, unix))]
use super::term_daemon_glue::saved_terminals_key;
#[cfg(all(test, unix))]
#[path = "workbench_terminal_restore_tests.rs"]
mod restore_tests;

#[cfg(test)]
mod first_terminal_tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn the_first_terminal_opens_maximized_and_later_ones_keep_the_size(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
        assert!(wb.read_with(cx, |wb, _| wb.chrome.panel_max), "the window's first terminal fills the editor area");
        wb.update_in(cx, |wb, window, cx| wb.toggle_maximized_panel(window, cx));
        assert!(!wb.read_with(cx, |wb, _| wb.chrome.panel_max));
        wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
        assert!(!wb.read_with(cx, |wb, _| wb.chrome.panel_max), "a second terminal does not maximize again");
    }

    #[gpui::test]
    fn the_setting_turns_it_off(cx: &mut TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        cx.update(|_, cx| cx.global_mut::<Settings>().panel_first_terminal_maximized = false);
        wb.update_in(cx, |wb, window, cx| wb.new_terminal(&NewTerminal, window, cx));
        assert!(!wb.read_with(cx, |wb, _| wb.chrome.panel_max));
    }
}
