//! Source Control's worktree inventory: branch and path, current checkout, and same-host navigation.

use std::sync::Arc;

use gpui::{Context, SharedString, div, prelude::*, px};

use super::{AccessFrame, AccessWorktree, AccessWorktrees, HistoryFrame, ScmEvent, ScmPanel};
use crate::git::{self, Worktree};
use crate::i18n::{t, tf};
use crate::ui::{self, c, icon, layout, palette, text};

#[derive(Default)]
pub(super) struct Worktrees {
    pub loaded: bool,
    current_path: Option<String>,
    entries: Vec<Worktree>,
    error: Option<String>,
    task: Option<gpui::Task<()>>,
    /// Linked checkouts with uncommitted changes, read apart from the list (a slow `git status` must not hold the list back).
    dirty: std::collections::HashSet<String>,
    dirty_task: Option<gpui::Task<()>>,
    /// When the other checkouts were last asked, so a poll every few seconds does not run a `git status` in each of them every time.
    dirty_asked: Option<std::time::Instant>,
}

/// Most checkouts asked for their state, and how long the answer stands before a poll asks again.
const DIRTY_CHECKS: usize = 8;
const DIRTY_STALE: std::time::Duration = std::time::Duration::from_secs(20);

impl Worktrees {
    #[cfg(test)]
    pub(super) fn dirty_paths_for_test(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.dirty.iter().cloned().collect();
        paths.sort();
        paths
    }

    #[cfg(test)]
    pub(super) fn dirty_checked_for_test(&self) -> bool {
        self.dirty_asked.is_some() && self.dirty_task.is_none()
    }

    pub(super) fn reset(&mut self) {
        self.dirty.clear();
        self.dirty_task = None;
        self.dirty_asked = None;
        self.task = None;
        self.loaded = false;
        self.current_path = None;
        self.entries.clear();
        self.error = None;
    }
}

impl ScmPanel {
    /// Called by the visible panel's git refresh, including when HEAD and refs did not change.
    pub fn refresh_worktrees(&mut self, cx: &mut Context<Self>) {
        if self.worktrees.task.is_some() || !self.sections.is_open("worktrees", true) {
            return;
        }
        let Some(root) = self.status.as_ref().map(|s| s.root.clone()) else { return };
        let first_load = !self.worktrees.loaded;
        self.worktrees.loaded = true;
        let host = self.host.clone();
        let source = host.clone();
        let dir = root.clone();
        let current_path = self.worktrees.current_path.clone();
        let task = cx.background_executor().spawn(async move {
            let entries = git::worktree_entries(source.as_ref(), &dir)?;
            // Status preserves the opened path, which can be a symlink on an SSH host. Git lists canonical paths.
            let current_path = match current_path {
                Some(path) => path,
                None => {
                    let path = git::git_ok(source.as_ref(), &dir, &["rev-parse", "--show-toplevel"])?;
                    path.strip_suffix('\n').unwrap_or(&path).to_string()
                }
            };
            Ok((entries, current_path))
        });
        self.worktrees.task = Some(cx.spawn(async move |this, cx| {
            let timeout = cx.background_executor().timer(std::time::Duration::from_secs(15));
            let result = match futures::future::select(task, timeout).await {
                futures::future::Either::Left((result, _)) => result,
                futures::future::Either::Right(_) => Err(t("Listing worktrees timed out. Refresh to try again.").into()),
            };
            this.update(cx, |this, cx| {
                if !Arc::ptr_eq(&this.host, &host) || this.status.as_ref().is_none_or(|s| s.root != root) {
                    return;
                }
                this.worktrees.task = None;
                let changed = match result {
                    Ok((entries, current_path)) => {
                        let changed = this.worktrees.entries != entries || this.worktrees.error.is_some();
                        this.worktrees.entries = entries;
                        this.worktrees.current_path = Some(current_path);
                        this.worktrees.error = None;
                        changed
                    }
                    Err(error) => {
                        let changed = this.worktrees.error.as_ref() != Some(&error);
                        this.worktrees.error = Some(error);
                        changed
                    }
                };
                if changed || first_load {
                    cx.notify();
                }
                // A new list or a first one is asked about at once; an unchanged one only when the last answer is old.
                this.refresh_worktree_dirty(changed || first_load, cx);
            })
            .ok();
        }));
    }

    /// Which other checkouts have uncommitted changes (tracked files): a `git status` in each, in the background, for at most
    /// `DIRTY_CHECKS` of them and not on every poll. The open checkout is not asked: Source Control's own status says (`is_dirty`).
    pub(super) fn refresh_worktree_dirty(&mut self, force: bool, cx: &mut Context<Self>) {
        let w = &mut self.worktrees;
        let stale = w.dirty_asked.is_none_or(|at| at.elapsed() >= DIRTY_STALE);
        if w.dirty_task.is_some() || w.error.is_some() || !(force || stale) || !self.sections.is_open("worktrees", true) {
            return;
        }
        let current = w.current_path.clone();
        let paths: Vec<String> = w
            .entries
            .iter()
            .filter(|e| !e.bare && e.prunable.is_none() && Some(&e.path) != current.as_ref())
            .take(DIRTY_CHECKS)
            .map(|e| e.path.clone())
            .collect();
        w.dirty_asked = Some(std::time::Instant::now());
        let host = self.host.clone();
        let root = self.status.as_ref().map(|s| s.root.clone());
        let asked = host.clone();
        let task = cx.background_executor().spawn(async move {
            let status = |path: &str| git::git_ok(asked.as_ref(), path, &["--no-optional-locks", "status", "--porcelain", "--untracked-files=no"]);
            paths.into_iter().filter_map(|path| status(&path).ok().map(|out| (path, !out.trim().is_empty()))).collect::<Vec<_>>()
        });
        self.worktrees.dirty_task = Some(cx.spawn(async move |this, cx| {
            let timeout = cx.background_executor().timer(std::time::Duration::from_secs(30));
            // Past the timeout the marks stay as they were; the next poll asks again.
            let answer = match futures::future::select(task, timeout).await {
                futures::future::Either::Left((dirty, _)) => Some(dirty),
                futures::future::Either::Right(_) => None,
            };
            this.update(cx, |this, cx| {
                this.worktrees.dirty_task = None;
                if !Arc::ptr_eq(&this.host, &host) || this.status.as_ref().map(|s| s.root.clone()) != root {
                    return;
                }
                let Some(dirty) = answer else { return };
                // A checkout that did not answer keeps its mark.
                let mut marked = this.worktrees.dirty.clone();
                marked.retain(|path| this.worktrees.entries.iter().any(|e| e.path == *path));
                for (path, is_dirty) in dirty {
                    if is_dirty {
                        marked.insert(path)
                    } else {
                        marked.remove(&path)
                    };
                }
                if marked != this.worktrees.dirty {
                    this.worktrees.dirty = marked;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Whether the checkout at `path` has uncommitted changes: the open one by what Source Control shows, the others by the last check.
    fn is_dirty(&self, path: &str) -> bool {
        if self.worktrees.current_path.as_deref() == Some(path) {
            return self.status.as_ref().is_some_and(|s| !s.changes.is_empty());
        }
        self.worktrees.dirty.contains(path)
    }

    /// The section as assistive technology reads it: open or not, its rows, or why there are none.
    pub(super) fn a11y_worktrees(&self) -> AccessWorktrees {
        let w = &self.worktrees;
        let note = match &w.error {
            Some(error) => Some((tf("Could not list worktrees: {}", &[&error.lines().next().unwrap_or(error)]), true)),
            None if w.entries.is_empty() => Some((if w.task.is_some() { t("Loading…") } else { t("No worktrees found.") }.to_string(), false)),
            None => None,
        };
        let rows = w
            .entries
            .iter()
            .map(|entry| {
                let current = w.current_path.as_deref() == Some(entry.path.as_str());
                let available = !entry.bare && entry.prunable.is_none() && w.error.is_none();
                let title = entry.branch.clone().unwrap_or_else(|| if entry.bare { t("Bare repository") } else { t("detached HEAD") }.to_string());
                let mut detail = vec![entry.path.clone()];
                if current {
                    detail.push(t("Current").to_string());
                } else if !available {
                    detail.push(t("Unavailable").to_string());
                }
                detail.extend(entry.locked.as_ref().map(|reason| tf("Worktree locked: {}", &[reason])));
                detail.extend(entry.prunable.clone());
                if available && self.is_dirty(&entry.path) {
                    detail.push(t("Uncommitted changes").to_string());
                }
                AccessWorktree { path: entry.path.clone(), title, detail: detail.join(", "), current, available }
            })
            .collect();
        AccessWorktrees { open: self.sections.is_open("worktrees", true), rows, note }
    }

    pub(super) fn a11y_toggle_worktrees(&mut self, cx: &mut Context<Self>) {
        self.toggle_worktrees(cx);
    }

    /// A worktree row from the tree: opened as a click opens it (only an available checkout other than this one).
    pub(crate) fn a11y_open_worktree(&self, path: &str, cx: &mut Context<Self>) {
        self.open_worktree(path, cx);
    }

    /// The Add and Refresh buttons from the tree, as a click on them.
    pub(crate) fn a11y_worktree_button(&mut self, which: &str, cx: &mut Context<Self>) {
        match which {
            "worktree-add" => cx.emit(ScmEvent::AddWorktree),
            "worktree-refresh" => {
                self.sections.set_open("worktrees", true);
                self.emit_sections(cx);
                self.refresh_worktrees(cx);
                cx.notify();
            }
            _ => {}
        }
    }

    fn toggle_worktrees(&mut self, cx: &mut Context<Self>) {
        self.sections.toggle("worktrees", true);
        self.refresh_worktrees(cx);
        self.emit_sections(cx);
        cx.notify();
    }

    pub(crate) fn open_worktree(&self, path: &str, cx: &mut Context<Self>) {
        let Some(st) = &self.status else { return };
        if self.worktrees.error.is_none()
            && self.worktrees.current_path.as_deref() != Some(path)
            && self.worktrees.entries.iter().any(|entry| entry.path == path && !entry.bare && entry.prunable.is_none())
        {
            cx.emit(ScmEvent::OpenWorktree { root: st.root.clone(), path: path.into() });
        }
    }

    pub(super) fn worktree_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = *palette(cx);
        let open = self.sections.is_open("worktrees", true);
        let probe = |part: HistoryFrame| crate::painted::probe(&self.a11y_frames, AccessFrame::History(part));
        let header = crate::sections::header(
            "scm-worktree-header",
            t("Worktrees"),
            Some(self.worktrees.entries.len()),
            open,
            crate::sections::Top::Rule,
            &p,
            crate::ui::keyboard_focus(cx),
        )
        .relative()
        .child(probe(HistoryFrame::Header("worktrees")))
        .debug_selector(|| "scm-worktree-header".into())
        .on_click(cx.listener(|this, _, _, cx| this.toggle_worktrees(cx)))
        .child(
            ui::icon_button("scm-worktree-add", "plus", t("Add worktree"), &p)
                .relative()
                .child(probe(HistoryFrame::Button("worktree-add")))
                .map(|d| crate::sections::tabbable(d, &p, crate::ui::keyboard_focus(cx)))
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(ScmEvent::AddWorktree);
                })),
        )
        .child(
            ui::icon_button("scm-worktree-refresh", "refresh-cw", t("Refresh"), &p)
                .relative()
                .child(probe(HistoryFrame::Button("worktree-refresh")))
                .debug_selector(|| "scm-worktree-refresh".into())
                .map(|d| crate::sections::tabbable(d, &p, crate::ui::keyboard_focus(cx)))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.sections.set_open("worktrees", true);
                    this.emit_sections(cx);
                    this.refresh_worktrees(cx);
                    // The button asks for fresh marks too, not the ones that are not yet stale.
                    this.refresh_worktree_dirty(true, cx);
                    cx.notify();
                })),
        );
        div().flex().flex_col().min_h_0().relative().child(probe(HistoryFrame::Section("worktrees"))).child(header).when(open, |d| {
            let mut body = div()
                .id("scm-worktrees")
                .debug_selector(|| "scm-worktrees".into())
                .min_h(px(layout::ROW_H))
                .max_h(px(layout::ROW_H * 8.))
                .overflow_y_scroll()
                .relative()
                .child(probe(HistoryFrame::List("worktrees")));
            if let Some(error) = &self.worktrees.error {
                body = body.child(
                    div()
                        .debug_selector(|| "scm-worktree-error".into())
                        .px(px(theme::SPACE[6]))
                        .py(px(theme::SPACE[3]))
                        .text_size(px(text::XS.0))
                        .text_color(c(p.danger))
                        .child(tf("Could not list worktrees: {}", &[&error.lines().next().unwrap_or(error)])),
                );
            } else if self.worktrees.entries.is_empty() {
                body = body.child(div().px(px(theme::SPACE[6])).py(px(theme::SPACE[3])).text_color(c(p.text_muted)).child(if self.worktrees.task.is_some() {
                    t("Loading…")
                } else {
                    t("No worktrees found.")
                }));
            }
            body = body.children(self.worktrees.entries.iter().enumerate().map(|(i, entry)| self.worktree_row(i, entry, &p, cx)));
            d.child(body)
        })
    }

    fn worktree_row(&self, index: usize, entry: &Worktree, p: &ui::Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let current = self.worktrees.current_path.as_deref() == Some(entry.path.as_str());
        let available = !entry.bare && entry.prunable.is_none() && self.worktrees.error.is_none();
        let title = entry.branch.as_deref().unwrap_or_else(|| if entry.bare { t("Bare repository") } else { t("detached HEAD") });
        let badge = if current {
            Some(t("Current"))
        } else if !available {
            Some(t("Unavailable"))
        } else {
            None
        };
        let dirty = available && self.is_dirty(&entry.path);
        let path = entry.path.clone();
        let menu_path = path.clone();
        let label = path.escape_debug().to_string();
        let tip: SharedString = [
            title.to_string(),
            label.clone(),
            entry.head.clone().unwrap_or_default(),
            entry.locked.as_ref().map(|reason| tf("Worktree locked: {}", &[reason])).unwrap_or_default(),
            entry.prunable.clone().unwrap_or_default(),
            if available && !current { t("Open worktree in this window").into() } else { String::new() },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .into();
        div()
            .id(SharedString::from(format!("scm-worktree-{}", entry.path)))
            .debug_selector(move || format!("scm-worktree-row-{index}"))
            .relative()
            .child(crate::painted::probe(&self.a11y_frames, AccessFrame::History(HistoryFrame::Worktree(entry.path.clone()))))
            .w_full()
            .h(px(layout::ROW_H * 2.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .px(px(theme::SPACE[6]))
            .border_2()
            .border_color(gpui::transparent_black())
            .when(current, |d| d.bg(c(p.surface_active)))
            .when(available, |d| d.tab_index(0).cursor_pointer().active(|d| d.bg(c(p.surface_active))))
            .when(available && !current, |d| d.hover(|d| d.bg(c(p.surface_hover))))
            .when(available && ui::keyboard_focus(cx), |d| d.focus(|d| d.border_color(c(ui::list_ring(p)))))
            .child(icon(if entry.locked.is_some() { "lock" } else { "git-branch" }, 14., p.text_muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(theme::SPACE[3]))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(text::SM.0)).text_color(c(p.text)).child(title.to_string()))
                            // Uncommitted changes in that checkout: a dot, so a row is not removed or left unseen by mistake.
                            .when(dirty, |d| {
                                d.child(
                                    div()
                                        .id(("w-dirty", index))
                                        .flex_none()
                                        .size(px(7.))
                                        .rounded_full()
                                        .bg(c(p.warning))
                                        .tooltip(|_, cx| cx.new(|_| crate::workbench::Tooltip(t("Uncommitted changes").into())).into()),
                                )
                            })
                            .children(badge.map(|b| div().flex_none().text_size(px(text::XXS.0)).text_color(c(p.text_muted)).child(b))),
                    )
                    // The folder's own name is what tells checkouts apart: it stays whole, and the path before it gives way.
                    .child({
                        let (parent, leaf) =
                            label.rsplit_once('/').map_or((String::new(), label.clone()), |(parent, leaf)| (format!("{parent}/"), leaf.to_string()));
                        div()
                            .debug_selector(move || format!("scm-worktree-path-{index}"))
                            .flex()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(text::XS.0))
                            .text_color(c(p.text_muted))
                            .child(div().min_w_0().flex_shrink().overflow_hidden().text_ellipsis().child(parent))
                            .child(div().flex_none().child(leaf))
                    }),
            )
            .when(!self.menu_open, |d| d.tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(tip.clone())).into()))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    if this.status.is_none() {
                        return;
                    }
                    cx.stop_propagation();
                    cx.emit(ScmEvent::WorktreeMenu(super::WorktreeMenu {
                        path: menu_path.clone(),
                        position: ev.position,
                        can_open: available && !current,
                        can_remove: available && !current && index > 0,
                    }));
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open_worktree(&path, cx);
            }))
    }
}

#[cfg(test)]
#[path = "scm_worktree_tests.rs"]
mod tests;
