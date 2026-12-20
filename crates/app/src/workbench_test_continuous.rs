//! Workbench: continuous test run (`test.toggleContinuousRun`). While it is on for the folder, saving a file runs its tests
//! (or its package's, see `continuous_run.rs`) once saves pause for `DEBOUNCE`; a run still going is stopped first. It is
//! turned on only after the folder is trusted and is never asked about on save: a folder that is not trusted runs nothing.
//! It lasts for the session.

use std::collections::BTreeSet;

use gpui::{AnyElement, Context, Entity, SharedString, Window, div, px};

use super::*;
use crate::continuous_run::{self, DEBOUNCE};

gpui::actions!(workbench, [ToggleContinuousRun]);

/// Same rhythm as the other status bar items.
const ICON: f32 = 16.;
const GAP: f32 = 5.;
const PAD: f32 = 8.;

#[derive(Default)]
pub(in super::super) struct ContinuousState {
    /// The folder it is on for (another folder means off).
    root: Option<String>,
    /// Files saved during the current wait (relative paths).
    saved: BTreeSet<String>,
    /// The wait; replacing it starts the wait again.
    wait: Option<gpui::Task<()>>,
    /// Reading the files of the last wait before their run (the next wait's reading replaces it).
    reading: Option<gpui::Task<()>>,
    /// Files of the last wait until their run ends: a later wait that stops the run (or its reading) takes them along, so
    /// a change is never left showing the results of the code before it.
    in_flight: BTreeSet<String>,
    /// Runs started by saves.
    runs: usize,
}

impl ContinuousState {
    /// A run ended by itself: its files were tested.
    pub(in super::super) fn run_finished(&mut self) {
        self.in_flight.clear();
    }
}

impl Workbench {
    /// Whether continuous run is on for the open folder.
    pub(super) fn continuous_run_on(&self, cx: &App) -> bool {
        let root = self.jobs.tests.continuous.root.as_deref();
        root.is_some() && root == self.root(cx).as_deref()
    }

    /// "Test: Toggle Continuous Run".
    pub(super) fn toggle_continuous_run(&mut self, _: &ToggleContinuousRun, window: &mut Window, cx: &mut Context<Self>) {
        if self.continuous_run_on(cx) {
            self.jobs.tests.continuous = ContinuousState::default();
            self.notify(NoticeSource::App, Notice::Info(crate::i18n::t("Continuous test run is off.").into()));
            cx.notify();
            return;
        }
        let Some(root) = self.root(cx) else {
            self.notify(NoticeSource::App, Notice::Info(crate::i18n::t("Open a folder to run its tests.").into()));
            cx.notify();
            return;
        };
        // Saving runs the project's code: the folder is trusted first (the question comes now, never on save).
        self.require_trust_for(Some(root.clone()), window, cx, move |this, _, cx| {
            this.jobs.tests.continuous = ContinuousState { root: Some(root.clone()), ..Default::default() };
            if this.jobs.tests.root.as_deref() != Some(root.as_str()) && !this.jobs.tests.scanning {
                this.refresh_tests(cx);
            }
            this.notify(NoticeSource::App, Notice::Info(crate::i18n::t("Continuous test run is on: saving a file runs its tests.").into()));
            cx.notify();
        });
    }

    /// `ed` was saved: its tests run once saves pause.
    pub(super) fn continuous_file_saved(&mut self, ed: &Entity<EditorView>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.continuous_run_on(cx) {
            return;
        }
        let e = ed.read(cx);
        let (Some(root), true) = (self.root(cx), e.uses_host(&self.remote.host)) else { return };
        let Some(rel) = crate::coverage::relative_to(&root, &e.path) else { return };
        self.jobs.tests.continuous.saved.insert(rel);
        self.continuous_wait(window, cx);
    }

    /// (Re)starts the wait after which the saved files' tests run.
    fn continuous_wait(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.jobs.tests.continuous.wait = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            this.update_in(cx, |this, window, cx| this.continuous_run_due(window, cx)).ok();
        }));
    }

    /// The wait ended: the saved files are read again (a test added since the last search runs too), then their tests run.
    fn continuous_run_due(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut batch = std::mem::take(&mut self.jobs.tests.continuous.saved);
        let Some(root) = self.root(cx).filter(|_| self.continuous_run_on(cx)) else { return };
        // Trust can be taken back while it is on: then nothing runs and nothing is asked.
        if batch.is_empty() || !self.is_trusted_root(&root, cx) {
            return;
        }
        // The tests listed are another folder's (the search for this one has not ended): it ends first.
        if self.jobs.tests.root.as_deref() != Some(root.as_str()) {
            self.jobs.tests.continuous.saved = batch;
            if !self.jobs.tests.scanning {
                self.refresh_tests(cx);
            }
            if self.jobs.tests.scanning {
                self.continuous_wait(window, cx);
            }
            return;
        }
        let c = &mut self.jobs.tests.continuous;
        batch.extend(c.in_flight.iter().cloned());
        c.in_flight = batch.clone();
        let saved: Vec<String> = batch.into_iter().collect();
        let host = self.remote.host.clone();
        let manifests = self.jobs.tests.manifests.clone();
        let (r, candidates) = (root.clone(), saved.iter().filter(|rel| crate::testexp::is_candidate(rel)).cloned().collect::<Vec<_>>());
        let read = cx.background_executor().spawn(async move {
            let package_json = super::tests_glue::read_package_json(host.as_ref(), &r);
            candidates
                .into_iter()
                .map(|rel| {
                    let file = super::tests_glue::read_test_file(host.as_ref(), &r, &rel, package_json.as_deref(), &manifests);
                    (rel, file)
                })
                .collect::<Vec<_>>()
        });
        self.jobs.tests.continuous.reading = Some(cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |this, window, cx| {
                if !this.continuous_run_on(cx) || !this.is_trusted_root(&root, cx) {
                    return;
                }
                let t = &mut this.jobs.tests;
                if t.root.as_deref() != Some(root.as_str()) {
                    return;
                }
                for (rel, file) in read {
                    let at = t.files.iter().position(|f| f.rel == rel);
                    match (at, file) {
                        (Some(i), Some(file)) => t.files[i] = file,
                        (Some(i), None) => {
                            t.files.remove(i);
                        }
                        (None, Some(file)) => t.files.push(file),
                        (None, None) => {}
                    }
                }
                let family = super::tests_glue::shell_family(this.remote.host.as_ref());
                let jobs = continuous_run::jobs_for_saved(&t.files, &t.manifests, &saved, family);
                t.continuous.reading = None;
                if jobs.is_empty() {
                    t.continuous.in_flight.clear();
                    cx.notify();
                    return;
                }
                t.continuous.runs += 1;
                this.run_test_jobs_trusted(jobs, super::tests_glue::RunFor::Results, root, window, cx);
            })
            .ok();
        }));
    }

    /// The status bar item while it is on: a spinner during a run; a click shows the Testing view.
    pub(super) fn continuous_status_item(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.continuous_run_on(cx) {
            return None;
        }
        let running = self.jobs.tests.run.is_some();
        let runs = self.jobs.tests.continuous.runs;
        let name = crate::i18n::t("Continuous Test Run");
        let state = crate::i18n::tn("On: saving a file runs its tests ({} run so far)", "On: saving a file runs its tests ({} runs so far)", runs, &[]);
        let tip: SharedString = format!("{name}. {state}").into();
        let el = div()
            .id("sb-continuous-tests")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(GAP))
            .px(px(PAD))
            .min_w(px(28.))
            .h_full()
            .cursor_pointer()
            .hover(|d| d.bg(c(p.surface_hover)))
            .child(if running { ui::spinner("sb-continuous-busy", ICON, p.text_muted) } else { icon("eye", ICON, p.text_muted).into_any_element() })
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone())).into());
        let control = crate::a11y_controls::Control::button(crate::i18n::t("Status bar"), "continuous-tests", name, |_, _| {})
            .description(format!("{state}. {}", crate::i18n::t("Opens the Testing view")));
        Some(self.pressable(el, control, cx, |this, window, cx| this.show_testing(&ShowTesting, window, cx)).into_any_element())
    }

    #[cfg(test)]
    pub fn continuous_runs_for_test(&self) -> usize {
        self.jobs.tests.continuous.runs
    }

    #[cfg(test)]
    pub fn continuous_in_flight_for_test(&self) -> Vec<String> {
        self.jobs.tests.continuous.in_flight.iter().cloned().collect()
    }

    #[cfg(test)]
    pub fn continuous_on_for_test(&self, cx: &App) -> bool {
        self.continuous_run_on(cx)
    }
}

#[cfg(test)]
#[path = "workbench_test_continuous_tests.rs"]
mod tests;
