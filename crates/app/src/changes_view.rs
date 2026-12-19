//! Source Control: Open All Changes. One page with the staged changes (HEAD ↔ index) and the changes (index ↔ working
//! tree) of every file, inline, with unchanged runs folded. Each block has a Stage or Unstage button; F7 / ⇧F7 move
//! between blocks across files and Enter stages or unstages the one F7 is on. A file's header folds it (Enter or Space
//! when it has the keyboard) and opens its own diff, where single lines are picked. The list is one `uniform_list`
//! over `list::Line`, so the page scrolls as one however many files it holds.

#[path = "changes_view_chrome.rs"]
mod chrome;
#[path = "changes_list.rs"]
pub(crate) mod list;
#[path = "changes_read.rs"]
mod read;
#[cfg(test)]
#[path = "changes_view_tests.rs"]
mod tests;

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, ScrollStrategy, SharedString, UniformListScrollHandle, Window, actions, div, prelude::*, px,
    uniform_list,
};
use host::Host;

use self::list::{Body, FileDiff, Flat, Line, Listed, Section, Skip, Target};
use crate::a11y_controls::{self, Control};
use crate::diff::RowStyle;
use crate::diff::cells;
use crate::diff_stage::{DiffEvent, Stager};
use crate::i18n::{t, tf, tn};
use crate::settings::Settings;
use crate::ui::{self, MONO_FONT, c, icon, palette, text};

actions!(changes, [StageChange, ScrollPageUp, ScrollPageDown, ScrollToTop, ScrollToBottom]);

/// The tree's name for the page's controls.
const SURFACE: &str = "changes";
/// Height of the page's own header (as the single-file diff's).
const HEADER_H: f32 = 30.;
/// Height of a button inside a file header, which is one line high.
const CHIP_H: f32 = 16.;
/// How many files one worker pass colors before the page shows them.
const SYNTAX_CHUNK: usize = 16;
/// Size of a file header's fold chevron.
const CHEVRON: f32 = 12.;

/// Where Page Up / Page Down / Home / End scroll the list.
#[derive(Clone, Copy)]
enum Scroll {
    PageUp,
    PageDown,
    Top,
    Bottom,
}

/// What the workbench does for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangesEvent {
    /// Open the file's own diff (`staged`: HEAD ↔ Staged).
    OpenDiff { path: String, staged: bool },
    /// Read every file again (for the files Source Control lists now) and rebuild the page.
    Reload,
}

pub struct ChangesView {
    host: Arc<dyn Host>,
    root: String,
    pub(crate) files: Vec<FileDiff>,
    flat: Flat,
    /// The files are being read.
    pub(crate) loading: bool,
    /// The block F7 is on (index into `flat.targets`).
    current: usize,
    /// The block under the pointer: (file, block).
    hover: Option<(usize, usize)>,
    /// A stage or unstage is running.
    pub(crate) busy: bool,
    /// The last operation's result: its message and whether it failed.
    pub(crate) outcome: Option<(SharedString, bool)>,
    scroll: UniformListScrollHandle,
    /// How far the code is scrolled to the right (px), and the longest line in characters.
    h_scroll: f32,
    longest: usize,
    /// Width of the list at the last paint.
    view_w: Rc<Cell<f32>>,
    focus_handle: FocusHandle,
}

impl EventEmitter<ChangesEvent> for ChangesView {}
impl EventEmitter<DiffEvent> for ChangesView {}

impl Focusable for ChangesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ChangesView {
    /// The page of `files` in the repository at `root`, read on a worker through `host`.
    pub fn new(host: Arc<dyn Host>, root: String, mut files: Vec<Listed>, cx: &mut Context<Self>) -> Self {
        // Kept in (section, path) order: a reloaded file and its syntax colours find their entry by binary search.
        files.sort_by(|a, b| (a.section, &a.path).cmp(&(b.section, &b.path)));
        let (h, r) = (host.clone(), root.clone());
        let budget = list::Budget::new(list::MAX_FILES, list::MAX_BYTES);
        let task = cx.background_executor().spawn(async move { list::load(h.as_ref(), &r, files, budget) });
        cx.spawn(async move |this, cx| {
            let files = task.await;
            this.update(cx, |this, cx| {
                this.files = files;
                this.loading = false;
                this.rebuild();
                this.color_files(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        ChangesView {
            host,
            root,
            files: Vec::new(),
            flat: Flat::default(),
            loading: true,
            current: 0,
            hover: None,
            busy: false,
            outcome: None,
            scroll: UniformListScrollHandle::new(),
            h_scroll: 0.,
            longest: 0,
            view_w: Default::default(),
            focus_handle: cx.focus_handle(),
        }
    }

    /// Syntax colors for the shown files on a worker, a few files at a time from the top, so the page is readable
    /// while the rest are colored.
    fn color_files(&mut self, cx: &mut Context<Self>) {
        let mut jobs = list::syntax_jobs(&self.files);
        cx.spawn(async move |this, cx| {
            while !jobs.is_empty() {
                let chunk: Vec<_> = jobs.drain(..jobs.len().min(SYNTAX_CHUNK)).collect();
                let done = cx.background_executor().spawn(async move { chunk.into_iter().map(list::SyntaxJob::run).collect() }).await;
                let applied = this.update(cx, |this, cx| {
                    list::apply_syntax(&mut this.files, done);
                    cx.notify();
                });
                if applied.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn title(&self) -> String {
        t("All Changes").to_string()
    }

    /// The list again after the files, a fold or a file's state changed. F7 stays on the nearest block.
    fn rebuild(&mut self) {
        self.flat = list::flatten(&self.files);
        self.current = self.current.min(self.flat.targets.len().saturating_sub(1));
        self.longest = self.files.iter().filter_map(FileDiff::text).map(|t| t.model.longest).max().unwrap_or(0);
    }

    /// Scroll the list without moving F7: the keyboard's way to reach a file header that is not on screen.
    fn scroll_page(&mut self, by: Scroll, cx: &mut Context<Self>) {
        let handle = self.scroll.0.borrow().base_handle.clone();
        let (offset, bottom, page) = (handle.offset(), -handle.max_offset().height, handle.bounds().size.height);
        let y = match by {
            Scroll::PageUp => offset.y + page,
            Scroll::PageDown => offset.y - page,
            Scroll::Top => px(0.),
            Scroll::Bottom => bottom,
        };
        handle.set_offset(gpui::point(offset.x, y.clamp(bottom, px(0.))));
        cx.notify();
    }

    /// How far down the list is scrolled (px).
    #[cfg(test)]
    pub(crate) fn scroll_top(&self) -> f32 {
        -f32::from(self.scroll.0.borrow().base_handle.offset().y)
    }

    /// The block F7 is on.
    pub(crate) fn current_target(&self) -> Option<Target> {
        self.flat.targets.get(self.current).copied()
    }

    fn scroll_to_current(&self) {
        if let Some(target) = self.current_target() {
            // Strict: the line above the block may be in view while the block itself is not.
            self.scroll.scroll_to_item_strict(list::scroll_line(&target), ScrollStrategy::Top);
        }
    }

    fn jump(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.flat.targets.len();
        if n == 0 {
            return;
        }
        self.current = if forward { (self.current + 1) % n } else { (self.current + n - 1) % n };
        self.scroll_to_current();
        // Enter now stages this block, whichever header had the keyboard.
        window.focus(&self.focus_handle);
        cx.notify();
    }

    fn next_change(&mut self, _: &crate::diff::NextChange, window: &mut Window, cx: &mut Context<Self>) {
        self.jump(true, window, cx);
    }

    fn prev_change(&mut self, _: &crate::diff::PrevChange, window: &mut Window, cx: &mut Context<Self>) {
        self.jump(false, window, cx);
    }

    /// Enter on the page: stage or unstage the block F7 is on. A header or a button with the keyboard takes Enter as
    /// its own press instead.
    fn stage_change(&mut self, _: &StageChange, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            cx.propagate();
            return;
        }
        if let Some(t) = self.current_target() {
            self.apply_block(t.file, t.block, cx);
        }
    }

    fn toggle_file(&mut self, file: usize, cx: &mut Context<Self>) {
        let anchor = self.current_target().map(|t| self.target_key(&t));
        let Some(f) = self.files.get_mut(file).filter(|f| f.text().is_some()) else { return };
        f.collapsed = !f.collapsed;
        self.rebuild();
        if let Some(anchor) = anchor {
            self.reanchor(anchor);
        }
        cx.notify();
    }

    fn expand_fold(&mut self, file: usize, start: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.files.get_mut(file) else { return };
        if f.expanded.insert(start) {
            f.lay_out();
            self.rebuild();
            // The fold that had the keyboard is gone, and its keys with it: the page takes them, so F7 and Tab go on.
            if !self.focus_handle.is_focused(window) {
                window.focus(&self.focus_handle);
            }
            cx.notify();
        }
    }

    fn open_diff(&mut self, file: usize, cx: &mut Context<Self>) {
        if let Some(f) = self.files.get(file) {
            cx.emit(ChangesEvent::OpenDiff { path: f.path.clone(), staged: f.section.staged() });
        }
    }

    /// Stage (Changes) or unstage (Staged Changes) block `block` of file `file`, then read that file again in both sections.
    pub(crate) fn apply_block(&mut self, file: usize, block: usize, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(f) = self.files.get(file) else { return };
        let Some(text) = f.text() else { return };
        let Some(rows) = text.model.blocks.get(block).cloned() else { return };
        let stager = Stager { host: self.host.clone(), root: self.root.clone(), staged: f.section.staged() };
        let (path, old, new) = (f.path.clone(), text.model.old_text.clone(), text.model.new_text.clone());
        self.busy = true;
        self.outcome = None;
        if let Some(i) = self.flat.targets.iter().position(|t| t.file == file && t.block == block) {
            self.current = i;
        }
        let task = cx.background_executor().spawn(async move {
            let result = crate::diff_stage::write(&stager, &path, &old, &new, &rows.collect());
            let reloaded = list::reload(stager.host.as_ref(), &stager.root, &path);
            (path, stager.staged, result, reloaded)
        });
        cx.spawn(async move |this, cx| {
            let (path, unstage, result, reloaded) = task.await;
            this.update(cx, |this, cx| {
                this.busy = false;
                let wrote = matches!(result, Ok(t) if t.lines > 0);
                this.outcome = Some(match result {
                    Ok(t) if t.lines == 0 && unstage => (t_str("Nothing to unstage in these lines"), false),
                    Ok(t) if t.lines == 0 => (t_str("Nothing to stage in these lines"), false),
                    Ok(t) if unstage => (tn("Unstaged {} line", "Unstaged {} lines", t.lines, &[]).into(), false),
                    Ok(t) => (tn("Staged {} line", "Staged {} lines", t.lines, &[]).into(), false),
                    Err(e) => (e.into(), true),
                });
                this.replace_file(&path, reloaded);
                if wrote {
                    cx.emit(DiffEvent::Changed);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A file read again: its entry in each section is replaced, added in path order or removed. A staged rename and a
    /// conflict keep their header: a stage reads the file by its one path, which tells nothing about either.
    fn replace_file(&mut self, path: &str, reloaded: Vec<(Section, Option<(crate::git::Mark, Body)>)>) {
        let anchor = self.current_target().map(|t| self.target_key(&t));
        for (section, now) in reloaded {
            let key = |f: &FileDiff| (f.section, f.path.as_str()).cmp(&(section, path));
            match (self.files.binary_search_by(key), now) {
                (Ok(i), _) if matches!(self.files[i].skip(), Some(Skip::Renamed | Skip::Conflict)) => {}
                (Ok(i), None) => {
                    self.files.remove(i);
                }
                (Ok(i), Some((mark, body))) => {
                    self.files[i].mark = mark;
                    self.files[i].body = body;
                    self.files[i].lay_out();
                }
                (Err(i), Some((mark, body))) => self.files.insert(i, FileDiff::new(section, path.to_string(), mark, body)),
                (Err(_), None) => {}
            }
        }
        self.hover = None;
        self.rebuild();
        if let Some(anchor) = anchor {
            self.reanchor(anchor);
            // The stage was asked for at F7's change: the page follows it to the change that is next.
            self.scroll_to_current();
        }
    }

    /// Where a target sits in page order: its section, its file's path and its block.
    fn target_key(&self, t: &Target) -> (Section, String, usize) {
        let f = &self.files[t.file];
        (f.section, f.path.clone(), t.block)
    }

    /// F7 back on the block it was on after files were added above it, removed or folded, else on the block after it:
    /// a stage adds the file to Staged Changes, and the index of every later block moves. The page does not scroll.
    fn reanchor(&mut self, anchor: (Section, String, usize)) {
        let found = self.flat.targets.iter().position(|t| {
            let f = &self.files[t.file];
            (f.section, f.path.as_str(), t.block) >= (anchor.0, anchor.1.as_str(), anchor.2)
        });
        self.current = found.unwrap_or(self.flat.targets.len().saturating_sub(1));
    }
}

fn t_str(key: &'static str) -> SharedString {
    t(key).into()
}

/// Sizes and colors of one frame, and which block shows its button.
#[derive(Clone)]
struct Frame {
    st: RowStyle,
    /// The block F7 is on, while the page has the keyboard: (file, block).
    current: Option<(usize, usize)>,
    /// The code font, for a fold's scope.
    mono: SharedString,
}

impl ChangesView {
    fn line(&self, i: usize, fr: Frame, cx: &mut Context<Self>) -> gpui::AnyElement {
        match self.flat.lines.get(i).copied() {
            Some(Line::Section(section, n)) => self.section_line(section, n, fr.st),
            Some(Line::File(file)) => self.file_header(file, fr.st, cx),
            Some(Line::Row { file, ix, block }) => self.row(i, file, ix, block, &fr, cx),
            Some(Line::Fold { file, start, len }) => self.fold(file, start, len, &fr, cx),
            Some(Line::More(n)) => self.more_line(i, n, fr.st),
            Some(Line::Gap) | Some(Line::Empty) | None => div().h(px(fr.st.line_h)).into_any_element(),
        }
    }

    fn section_line(&self, section: Section, files: usize, st: RowStyle) -> gpui::AnyElement {
        let p = st.p;
        let heard = tn("{0}, {1} file", "{0}, {1} files", files, &[&section.title()]);
        div()
            .h(px(st.line_h))
            .w_full()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .px(px(theme::SPACE[6]))
            .relative()
            .font_family(ui::UI_FONT)
            .text_size(px(text::XS.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(c(p.text_muted))
            .child(crate::i18n::heading(section.title()))
            .child(div().font_weight(gpui::FontWeight::NORMAL).child(files.to_string()))
            .child(a11y_controls::said(SURFACE, format!("section-{section:?}"), accesskit::Role::Heading, heard))
            .into_any_element()
    }

    fn more_line(&self, line: usize, n: usize, st: RowStyle) -> gpui::AnyElement {
        let p = st.p;
        let message = tn(
            "{} more file is not shown here: open its diff from its header",
            "{} more files are not shown here: open each one's diff from its header",
            n,
            &[],
        );
        div()
            .h(px(st.line_h))
            .w_full()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .px(px(theme::SPACE[6]))
            .relative()
            .font_family(ui::UI_FONT)
            .text_size(px(text::XS.0))
            .text_color(c(p.text))
            .child(icon("info", 13., p.info))
            .child(div().truncate().child(message.clone()))
            .child(a11y_controls::said(SURFACE, format!("more-{line}"), accesskit::Role::Status, message))
            .into_any_element()
    }

    /// A file's header: fold chevron, status letter, path, +/− counts or why it shows no lines, and "Open Diff".
    fn file_header(&self, file: usize, st: RowStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = st.p;
        let f = &self.files[file];
        let foldable = f.text().is_some();
        let open = foldable && !f.collapsed;
        let (dir, name) = match f.path.rsplit_once('/') {
            Some((dir, name)) => (Some(format!("{dir}/")), name.to_string()),
            None => (None, f.path.clone()),
        };
        let mark = f.mark;
        let label = format!("{}, {}, {}", f.path, mark.describe(), f.section.title());
        let summary = match (f.text(), f.skip()) {
            (Some(text), _) => tf("{0} added, {1} removed", &[&text.model.stats.0, &text.model.stats.1]),
            (None, Some(skip)) => skip.reason().to_string(),
            (None, None) => String::new(),
        };
        let open_diff = a11y_controls::press_on(
            crate::sections::tabbable(div().id(SharedString::from(format!("changes-open-{file}"))), &p, crate::ui::keyboard_focus(cx))
                .flex_none()
                .h(px(CHIP_H.min(st.line_h - 2.)))
                .flex()
                .items_center()
                .px(px(theme::SPACE[3]))
                .rounded(px(theme::radius::SM))
                .text_color(c(p.text_muted))
                .cursor_pointer()
                .hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text)))
                .child(t("Open Diff"))
                .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(t("Open this file's own diff, where single lines are picked").into())).into()),
            Control::button(SURFACE, format!("open-{file}"), tf("Open Diff of {}", &[&f.path]), |_, _| {}),
            cx,
            move |this, _, cx| {
                // The header around the button folds on a click: this one only opens the diff.
                cx.stop_propagation();
                this.open_diff(file, cx)
            },
        );
        let control = Control::button(SURFACE, format!("file-{file}"), label, |_, _| {}).description(summary.clone());
        let control = if foldable { control.expanded(open) } else { control };
        let row = crate::sections::tabbable(div().id(SharedString::from(format!("changes-file-{file}"))), &p, crate::ui::keyboard_focus(cx))
            .w_full()
            .h(px(st.line_h))
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .pl(px(theme::SPACE[4]))
            .pr(px(theme::SPACE[3]))
            .bg(c(p.surface))
            .font_family(ui::UI_FONT)
            .text_size(px(text::XS.0))
            .text_color(c(p.text_muted))
            .when(foldable, |d| d.cursor_pointer().hover(|d| d.bg(c(p.surface_hover))))
            // A header-only file has nothing to fold: no chevron, the same room for it so the names line up.
            .map(|d| match foldable {
                true => d.child(icon(if open { "chevron-down" } else { "chevron-right" }, CHEVRON, p.text_muted)),
                false => d.child(div().flex_none().w(px(CHEVRON))),
            })
            .child(div().flex_none().w(px(10.)).text_color(c(mark.color(&p))).font_weight(gpui::FontWeight::SEMIBOLD).child(mark.letter()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(div().flex_none().text_color(c(p.text)).child(name))
                    .children(dir.map(|dir| div().min_w_0().truncate().pl(px(theme::SPACE[3])).child(dir))),
            )
            .children(f.text().map(|text| {
                let (added, removed) = text.model.stats;
                div()
                    .flex_none()
                    .flex()
                    .gap(px(theme::SPACE[2]))
                    .child(div().text_color(c(p.success)).child(format!("+{added}")))
                    .child(div().text_color(c(p.danger)).child(format!("−{removed}")))
            }))
            .children(f.skip().map(|skip| div().flex_none().text_color(c(p.text_muted)).child(skip.reason())))
            .child(open_diff);
        a11y_controls::press_on(row, control, cx, move |this, _, cx| this.toggle_file(file, cx)).into_any_element()
    }

    fn row(&self, line: usize, file: usize, ix: usize, block: Option<usize>, fr: &Frame, cx: &mut Context<Self>) -> gpui::AnyElement {
        let st = fr.st;
        let p = st.p;
        let Some(text) = self.files[file].text() else { return div().into_any_element() };
        let current = block.is_some_and(|b| fr.current == Some((file, b)));
        let first =
            block.is_some() && !matches!(self.flat.lines.get(line.wrapping_sub(1)), Some(Line::Row { file: f, block: b, .. }) if *f == file && *b == block);
        let inner = cells::inline_line(&text.model, (&text.syn.0, &text.syn.1), ix, false, (SURFACE, format!("r{file}-{ix}")), st);
        let active = block.is_some_and(|b| current || self.hover == Some((file, b))) && !self.busy;
        div()
            .id(SharedString::from(format!("changes-row-{file}-{ix}")))
            .w_full()
            .flex()
            .relative()
            .child(div().w(px(crate::diff::PICK_W)).h(px(st.line_h)).flex_none().when(current, |d| d.border_l_2().border_color(c(p.accent))))
            .child(inner.flex_1().min_w_0())
            .when_some(block.filter(|_| first), |d, b| d.child(self.block_button(file, b, active, st, cx)))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let at = block.map(|b| (file, b));
                if *hovered && this.hover != at {
                    this.hover = at;
                    cx.notify();
                } else if !*hovered && this.hover == at && at.is_some() {
                    this.hover = None;
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// Over the first line of a block: its Stage / Unstage button while it is active, and always its control in the tree.
    fn block_button(&self, file: usize, block: usize, shown: bool, st: RowStyle, cx: &mut Context<Self>) -> gpui::AnyElement {
        let f = &self.files[file];
        let (glyph, label) = if f.section.staged() { ("minus", t("Unstage Change")) } else { ("plus", t("Stage Change")) };
        let blocks = f.text().map_or(0, |t| t.model.blocks.len());
        let heard = tf("{0}, change {1} of {2}, {3}", &[&label, &(block + 1), &blocks, &f.path]);
        let control = a11y_controls::control(
            Control::button(SURFACE, format!("block-{file}-{block}"), heard, |_, _| {})
                .on_entity(cx.entity().downgrade(), move |this: &mut Self, _, cx| this.apply_block(file, block, cx)),
        );
        if !shown {
            return div().absolute().top_0().left_0().size_full().child(control).into_any_element();
        }
        cells::change_button(SharedString::from(format!("changes-block-{file}-{block}")), glyph, label, st)
            .child(control)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.apply_block(file, block, cx);
            }))
            .into_any_element()
    }

    fn fold(&self, file: usize, start: usize, len: usize, fr: &Frame, cx: &mut Context<Self>) -> gpui::AnyElement {
        let st = fr.st;
        let scope = self.files[file].text().and_then(|t| t.model.fold_scope(start, len));
        let label = tn("{} unchanged line", "{} unchanged lines", len, &[]);
        let id = SharedString::from(format!("changes-fold-{file}-{start}"));
        let el = crate::sections::tabbable(cells::fold_line(id, len, scope, fr.mono.clone(), st.line_h, st.p), &st.p, crate::ui::keyboard_focus(cx));
        a11y_controls::press_on(
            el,
            Control::button(SURFACE, format!("fold-{file}-{start}"), label, |_, _| {}).description(t("Show these lines")),
            cx,
            move |this, window, cx| this.expand_fold(file, start, window, cx),
        )
        .into_any_element()
    }
}

impl Render for ChangesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *palette(cx);
        let settings = cx.global::<Settings>();
        let (font_size, line_h) = (settings.editor_font_size, settings.editor_line_height);
        let mono: SharedString = settings.editor_font_family.clone().map_or(MONO_FONT.into(), Into::into);
        let digits = self.digits() as f32;
        let num_w = digits * font_size * 0.62 + theme::SPACE[5];
        let font_id = window.text_system().resolve_font(&gpui::font(mono.clone()));
        let char_w = window.text_system().advance(font_id, px(font_size), 'm').map_or(font_size * 0.6, |s| f32::from(s.width));
        let code_w = (self.view_w.get() - crate::diff::PICK_W - 2. * num_w - font_size).max(0.);
        let h_max = crate::diff::h_scroll_max(self.longest, char_w, code_w);
        self.h_scroll = self.h_scroll.clamp(0., h_max);
        let focused = self.focus_handle.contains_focused(window, cx);
        let st = RowStyle { p, line_h, num_w, font_size, focused, h_scroll: self.h_scroll };
        let current = self.current_target().filter(|_| focused).map(|t| (t.file, t.block));
        let fr = Frame { st, current, mono: mono.clone() };
        let lines = self.flat.lines.len();
        let list = uniform_list(
            "changes-lines",
            lines,
            cx.processor(move |this, range: Range<usize>, _, cx| range.map(|i| this.line(i, fr.clone(), cx)).collect::<Vec<_>>()),
        );
        let empty = !self.loading && self.flat.lines == [Line::Empty];
        div()
            .key_context("ChangesView")
            .track_focus(&self.focus_handle)
            .tab_group()
            .on_key_down(|event: &gpui::KeyDownEvent, window, cx| {
                // Tab and Shift+Tab move between the headers and their buttons.
                let m = event.keystroke.modifiers;
                if event.keystroke.key == "tab" && !m.control && !m.alt && !m.platform && !m.function {
                    if m.shift {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }
            })
            .on_action(cx.listener(Self::next_change))
            .on_action(cx.listener(Self::prev_change))
            .on_action(cx.listener(Self::stage_change))
            .on_action(cx.listener(|this, _: &ScrollPageUp, _, cx| this.scroll_page(Scroll::PageUp, cx)))
            .on_action(cx.listener(|this, _: &ScrollPageDown, _, cx| this.scroll_page(Scroll::PageDown, cx)))
            .on_action(cx.listener(|this, _: &ScrollToTop, _, cx| this.scroll_page(Scroll::Top, cx)))
            .on_action(cx.listener(|this, _: &ScrollToBottom, _, cx| this.scroll_page(Scroll::Bottom, cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(c(p.bg))
            .child(self.header(p, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .font_family(mono)
                    .text_size(px(font_size))
                    .line_height(px(line_h))
                    .on_scroll_wheel(cx.listener(move |this, ev: &gpui::ScrollWheelEvent, _, cx| {
                        let d = ev.delta.pixel_delta(px(line_h));
                        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
                        // Only a mostly sideways move scrolls sideways: a vertical swipe carries a little x too.
                        let dx = if ev.modifiers.shift && dx == 0. {
                            dy
                        } else if dx.abs() > dy.abs() {
                            dx
                        } else {
                            0.
                        };
                        if dx != 0. {
                            this.h_scroll = (this.h_scroll - dx).clamp(0., h_max);
                            cx.notify();
                        }
                    }))
                    .child({
                        let view_w = self.view_w.clone();
                        gpui::canvas(move |bounds, _, _| view_w.set(f32::from(bounds.size.width)), |_, _, _, _| {}).absolute().size_full()
                    })
                    .when(self.loading, |d| d.child(self.state_message(None, t("Reading the changes…"), p)))
                    .when(empty, |d| d.child(self.state_message(Some("circle-check"), t("No changes"), p)))
                    .when(!self.loading && !empty, |d| {
                        d.child(list.track_scroll(self.scroll.clone()).size_full().map(|mut l| {
                            // A sideways swipe scrolls the code, not the list.
                            l.style().restrict_scroll_to_axis = Some(true);
                            l
                        }))
                    }),
            )
    }
}
