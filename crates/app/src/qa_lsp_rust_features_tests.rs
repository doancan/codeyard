//! rust-analyzer follows `rust.features` and `rust.noDefaultFeatures` unless the user's server settings set the keys, read by
//! the scriptable fake server: what it is asked for at start, after a change, and what a folder's manifest declares.

use std::path::Path;

use gpui::TestAppContext;
use serde_json::{Value, json};

use crate::qa_integration_tests::wait_ticking;
use crate::qa_lsp_settings_tests::{dir, open_project, reload, settle, write_settings};
use crate::qa_workbench_tests::setup_with_config;
use crate::test_lsp::FakeServer;

const FEATURES: &str = "rust-analyzer.cargo.features";
const NO_DEFAULT: &str = "rust-analyzer.cargo.noDefaultFeatures";

/// A `workspace/configuration` request for the two Cargo keys.
fn ask(id: u64) -> Value {
    json!({ "id": id, "method": "workspace/configuration", "params": { "items": [{ "section": FEATURES }, { "section": NO_DEFAULT }] } })
}

/// The server's questions: at start (900) and after each change of its settings (901).
fn scenario() -> Value {
    json!({ "on_open": [ask(900)], "after": { "workspace/didChangeConfiguration": [ask(901)] } })
}

fn answers(fake: &FakeServer, id: u64) -> Vec<Value> {
    fake.replies().into_iter().filter(|r| r["id"] == id).map(|r| r["result"].clone()).collect()
}

fn manifest(project: &Path, features: &str) {
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(project.join("Cargo.toml"), format!("[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[features]\n{features}")).unwrap();
}

fn cargo_present() -> bool {
    std::process::Command::new("cargo").arg("--version").output().is_ok()
}

/// The server starts with the features the package declares (not the ones it lacks) and with the defaults off.
#[gpui::test]
fn qa_rust_analyzer_starts_with_the_declared_rust_features(cx: &mut TestAppContext) {
    if !cargo_present() {
        return;
    }
    let d = dir("rf-start");
    let Some(fake) = FakeServer::new(&d.join("server"), &scenario()) else { return };
    let (cfg, project) = (d.join("config"), d.join("project"));
    std::fs::create_dir_all(&cfg).unwrap();
    manifest(&project, "alpha = []\nbeta = []\n\"ğüş\" = []\n");
    write_settings(&cfg, &fake, json!({}), json!({ "rust.features": ["alpha", "ghost", "ğüş"], "rust.noDefaultFeatures": true }));
    let (wb, cx) = setup_with_config(cx, &cfg);
    open_project(&wb, cx, &project);
    wait_ticking(cx, "the first answer", |_| !answers(&fake, 900).is_empty());
    assert_eq!(answers(&fake, 900)[0], json!([["alpha", "ğüş"], true]));
    assert_eq!(fake.starts(), 1);
}

/// A user's own keys win, each on its own; with none, a change of `rust.features` reaches the running server without a restart.
#[gpui::test]
fn qa_rust_analyzer_follows_a_change_of_rust_features_without_restarting(cx: &mut TestAppContext) {
    if !cargo_present() {
        return;
    }
    let d = dir("rf-change");
    let Some(fake) = FakeServer::new(&d.join("server"), &scenario()) else { return };
    let (cfg, project) = (d.join("config"), d.join("project"));
    std::fs::create_dir_all(&cfg).unwrap();
    manifest(&project, "alpha = []\nbeta = []\n");
    write_settings(&cfg, &fake, json!({}), json!({ "rust.features": ["alpha"] }));
    let (wb, cx) = setup_with_config(cx, &cfg);
    open_project(&wb, cx, &project);
    wait_ticking(cx, "the first answer", |_| !answers(&fake, 900).is_empty());
    assert_eq!(answers(&fake, 900)[0], json!([["alpha"], null]));

    write_settings(&cfg, &fake, json!({}), json!({ "rust.features": ["beta"], "rust.noDefaultFeatures": true }));
    reload(&wb, cx);
    // The members are also read again when the watcher reports the manifest, which may ask the server once more with the
    // settings of the moment: wait for the newest answer, not the first.
    wait_ticking(cx, "the second answer", |_| answers(&fake, 901).last() == Some(&json!([["beta"], true])));

    // A key the user wrote stays theirs; the other one still follows.
    write_settings(&cfg, &fake, json!({ "settings": { FEATURES: ["mine"] } }), json!({ "rust.features": ["beta"], "rust.noDefaultFeatures": true }));
    reload(&wb, cx);
    wait_ticking(cx, "the answer with the user's key", |_| answers(&fake, 901).last() == Some(&json!([["mine"], true])));
    settle(cx);
    assert_eq!(fake.starts(), 1, "never restarted");
}

/// A feature the manifest gains later reaches a server that was started without it, once the manifest is read again.
#[gpui::test]
fn qa_rust_analyzer_gets_a_feature_once_the_manifest_declares_it(cx: &mut TestAppContext) {
    if !cargo_present() {
        return;
    }
    let d = dir("rf-late");
    let Some(fake) = FakeServer::new(&d.join("server"), &scenario()) else { return };
    let (cfg, project) = (d.join("config"), d.join("project"));
    std::fs::create_dir_all(&cfg).unwrap();
    manifest(&project, "alpha = []\n");
    write_settings(&cfg, &fake, json!({}), json!({ "rust.features": ["beta"] }));
    let (wb, cx) = setup_with_config(cx, &cfg);
    open_project(&wb, cx, &project);
    wait_ticking(cx, "the first answer", |_| !answers(&fake, 900).is_empty());
    assert_eq!(answers(&fake, 900)[0], json!([null, null]), "no member declares `beta`: the server keeps its own");

    manifest(&project, "alpha = []\nbeta = []\n");
    let manifest_path = crate::ui::local_path(&project.join("Cargo.toml"));
    wb.update_in(cx, |wb, window, cx| wb.open_file_in_root(manifest_path.clone(), window, cx));
    wait_ticking(cx, "Cargo.toml", |cx| wb.read_with(cx, |wb, cx| wb.active_path(cx)).as_deref() == Some(manifest_path.as_str()));
    let ed = wb.read_with(cx, |wb, _| wb.active_editor_entity()).unwrap();
    ed.update(cx, |e, cx| {
        let end = e.text().len();
        e.insert_at_for_test(end, "\n", cx);
        e.save_now(cx);
    });
    wait_ticking(cx, "the manifest read", |_| answers(&fake, 901).last() == Some(&json!([["beta"], null])));
    assert_eq!(fake.starts(), 1);
}
