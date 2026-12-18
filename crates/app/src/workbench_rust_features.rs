//! Workbench: *Rust: Select Features…* lists the Cargo features of the active file's package, as `cargo metadata` reports
//! them, and writes the choice to `rust.features` and `rust.noDefaultFeatures` (and to rust-analyzer's `cargo.features`
//! when *Apply Rust Setup* put it in the settings file). The status bar shows how many features are on.

use gpui::{AnyElement, Context, Window, div, px};

use super::super::notifications_glue::errors::Verb;
use super::super::notifications_glue::model::{Action, Notification, Severity};
use super::super::*;
use crate::i18n::{t, tf};
use crate::picker::{PickItem, Picker, Source as PickSource};
use crate::rust_toolchain::features::{self, NoPackage, Row, RowKind, Selection};

gpui::actions!(workbench, [RustSelectFeatures]);

/// How long `cargo metadata` may take before the picker says Cargo did not answer.
const METADATA_LIMIT: std::time::Duration = std::time::Duration::from_secs(15);

/// The active file's manifest, absolute, when the file is in a Cargo package of `root`.
fn manifest_of(host: &dyn Host, root: &str, file: Option<&str>) -> Option<String> {
    let rel = file?.strip_prefix(&format!("{}/", root.trim_end_matches('/')))?;
    crate::cargo_project::context_on_host(host, root, rel).map(|c| ui::join(root, &c.manifest))
}

fn list_features(host: &dyn Host, root: &str, file: Option<&str>, current: &Selection) -> Result<Vec<Row>, String> {
    let packages = crate::cargo_project::parse_features(&crate::cargo_project::read_metadata(host, root)?)?;
    let manifest = manifest_of(host, root, file);
    match features::pick_package(&packages, manifest.as_deref()) {
        Ok(package) => Ok(features::rows(package, current)),
        Err(NoPackage::Empty) => Err(t("This Cargo workspace has no package").to_string()),
        Err(NoPackage::Ambiguous) => Err(t("Open a file of the Cargo package first: this workspace has several").to_string()),
    }
}

pub(super) fn current_selection(cx: &gpui::App) -> Selection {
    let build = &cx.global::<Settings>().rust_build;
    Selection { features: build.features.clone(), no_default_features: build.no_default_features }
}

impl Workbench {
    pub(in super::super) fn rust_select_features(&mut self, _: &RustSelectFeatures, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.active_root(cx) else {
            self.notify(NoticeSource::Language, Notice::Info(t("Open a folder first").into()));
            cx.notify();
            return;
        };
        // Cargo reads the folder's configuration and may fetch its pinned toolchain: only in a folder the user trusts.
        self.require_trust_for(Some(root.clone()), window, cx, move |this, window, cx| this.read_rust_features(root, window, cx));
    }

    fn read_rust_features(&mut self, root: String, window: &mut Window, cx: &mut Context<Self>) {
        self.notify(NoticeSource::Language, Notice::Info(t("Reading the Cargo features…").into()));
        cx.notify();
        let host = self.remote.host.clone();
        let file = self.active_editor().map(|ed| ed.read(cx).path.clone());
        let current = current_selection(cx);
        let listing = cx.background_executor().spawn(async move {
            crate::rust_toolchain::probe::within(METADATA_LIMIT, move || list_features(host.as_ref(), &root, file.as_deref(), &current))
                .unwrap_or_else(|| Err(t("Cargo did not answer within 15 seconds").to_string()))
        });
        cx.spawn_in(window, async move |this, cx| {
            let listing = listing.await;
            this.update_in(cx, |this, window, cx| match listing {
                Err(why) => {
                    this.notify(NoticeSource::Language, Notice::Error(tf("Could not read the Cargo features: {}", &[&why]).into()));
                    cx.notify();
                }
                Ok(rows) => {
                    this.dismiss_notice();
                    this.show_rust_features(rows, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_rust_features(&mut self, rows: Vec<Row>, window: &mut Window, cx: &mut Context<Self>) {
        let items = rows
            .iter()
            .map(|row| PickItem {
                label: match &row.kind {
                    RowKind::DefaultFeatures => t("Default features").into(),
                    RowKind::Feature(name) => name.clone().into(),
                },
                detail: row.detail.clone().map(Into::into),
                keys: None,
            })
            .collect();
        let checked: Vec<usize> = rows.iter().enumerate().filter(|(_, row)| row.checked).map(|(i, _)| i).collect();
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let picker = cx
            .new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], t("Cargo features to build with"), "", None, cx).with_many_selection(checked));
        self.show_overlay(picker, OverlayKind::RustChoice(super::Choice::Features(rows)), window, cx);
    }

    pub(super) fn chose_rust_features(&mut self, rows: Vec<Row>, checked: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let Some((spath, _)) = self.config_paths() else { return };
        let choice = features::selection(&rows, checked);
        let result = settings::ensure_file(&spath, settings::TEMPLATE)
            .and_then(|_| std::fs::read_to_string(&spath))
            .and_then(|text| Ok((features::analyzer_follows(&text), features::settings_change(&text, &choice)?)))
            .and_then(|(follows, new)| crate::fsutil::write_atomic(&spath, new).map(|()| follows));
        match result {
            Ok(analyzer_follows) => {
                self.settings_file_written(&spath);
                self.dismiss_notice();
                self.reload_config(window, cx);
                let shown = features::status_label(&choice.features, choice.no_default_features).unwrap_or_else(|| t("Cargo's default features").to_string());
                let mut message = tf("Cargo features: {}", &[&shown]);
                if analyzer_follows {
                    self.notify(NoticeSource::Settings, Notice::Info(message.into()));
                } else {
                    // Run, Debug and the tasks use the choice; rust-analyzer's runnables (the test lenses) do not read `rust.features`.
                    message = format!("{message}. {}", t("rust-analyzer and the test lenses still use their own features"));
                    self.notify_with(
                        Notification::new(Severity::Info, NoticeSource::Settings, message)
                            .action(Action { label: crate::i18n::tr("Apply Rust Setup"), command: "Preferences: Apply Rust Setup…" }),
                    );
                }
            }
            Err(e) => self.report_settings_file_failed(&spath, &e, Verb::Write, None),
        }
        cx.notify();
    }

    /// The status bar item: how many Cargo features are on. It is there only when features or the missing defaults are set.
    pub(in super::super) fn rust_features_item(&self, p: &Palette, width: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let build = &cx.global::<Settings>().rust_build;
        let label = features::status_label(&build.features, build.no_default_features)?;
        let tip = tf("Cargo features: {}", &[&label]);
        let hint = t("Click to choose the features.");
        let shown: gpui::SharedString = tip.clone().into();
        let tooltip: gpui::SharedString = format!("{tip}. {hint}").into();
        let el = div()
            .id("sb-rust-features")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .px(px(8.))
            .min_w(px(28.))
            .h_full()
            .cursor_pointer()
            .hover(|d| d.bg(c(p.surface_hover)))
            .child(icon("sliders", 16., p.text_muted))
            .when(width >= 1100., |d| d.child(div().max_w(px(220.)).truncate().child(shown)))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(tooltip.clone())).into());
        let control = crate::a11y_controls::Control::button(t("Status bar"), "rust-features", tip, |_, _| {}).description(t("Opens the Cargo feature picker"));
        Some(self.pressable(el, control, cx, |this, window, cx| this.rust_select_features(&RustSelectFeatures, window, cx)).into_any_element())
    }
}
