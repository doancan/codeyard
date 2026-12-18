//! *Rust: Select Features…* end to end: the real `cargo metadata` of a project, the picker, the settings file and the
//! status bar.

use serde_json::json;

use super::tests::fixture;
use crate::qa_integration_tests::wait_ticking;

const MANIFEST: &str = "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\ndefault = [\"cli\"]\ncli = []\ntls = [\"cli\"]\n";

/// The picker lists the default set and the package's features, Tab checks one, Enter writes `rust.features` (and keeps the
/// default set on), and the status bar then says how many features are on.
#[gpui::test]
fn the_feature_picker_writes_the_checked_features(cx: &mut gpui::TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = fixture(cx, "features", json!({}), json!({})) else { return };
    if std::process::Command::new("cargo").arg("--version").output().is_err() {
        return;
    }
    std::fs::write(f.root.join("Cargo.toml"), MANIFEST).unwrap();

    f.run("Rust: Select Features…");
    let wb = f.wb.clone();
    wait_ticking(f.cx, "the list", |cx| wb.read_with(cx, |wb, cx| wb.overlay_labels(cx)).is_some());
    assert_eq!(f.wb.read_with(f.cx, |wb, cx| wb.overlay_labels(cx)).unwrap(), ["Default features", "cli", "tls"]);
    assert_eq!(f.wb.read_with(f.cx, |wb, cx| wb.overlay_details(cx)).unwrap(), ["enables: cli", "", "enables: cli"]);
    f.cx.simulate_keystrokes("down down tab enter");
    f.cx.run_until_parked();

    let build = f.cx.update(|_, cx| cx.global::<crate::settings::Settings>().rust_build.clone());
    assert_eq!((build.features, build.no_default_features), (vec!["tls".to_string()], false));
    let written = std::fs::read_to_string(f.root.parent().unwrap().join("config/settings.jsonc")).unwrap();
    assert!(written.contains("rust.features"), "{written}");
    assert!(!written.contains("rust-analyzer.cargo.features"), "no analyzer setup was applied, so none appears: {written}");

    // Once features are on, the status bar says how many.
    let label = f.cx.update(|_, cx| crate::rust_toolchain::features::status_label(&super::features::current_selection(cx)));
    assert_eq!(label.as_deref(), Some("1 feature"));
}

/// A project without a manifest says so instead of showing an empty list.
#[gpui::test]
fn a_folder_that_is_not_a_cargo_project_gets_a_notice(cx: &mut gpui::TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let Some(mut f) = fixture(cx, "features-none", json!({}), json!({})) else { return };
    if std::process::Command::new("cargo").arg("--version").output().is_err() {
        return;
    }
    std::fs::remove_file(f.root.join("Cargo.toml")).unwrap();
    f.run("Rust: Select Features…");
    let wb = f.wb.clone();
    wait_ticking(f.cx, "the failure", |cx| crate::qa_integration_tests::notice(&wb, cx).starts_with("Could not read the Cargo features"));
    assert!(f.wb.read_with(f.cx, |wb, cx| wb.overlay_labels(cx)).is_none());
}
