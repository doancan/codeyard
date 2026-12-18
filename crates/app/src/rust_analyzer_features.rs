//! What rust-analyzer builds with: `rust.features` and `rust.noDefaultFeatures` as its own `cargo.features` and
//! `cargo.noDefaultFeatures`, unless the user's `lsp.servers.rust.settings` sets them. Pure; the workbench reads the
//! workspace members (`cargo metadata`) and hands them in. Also the code lenses the client leaves to its own gutter marks.

use serde_json::{Value, json};

use crate::cargo_project::{BuildOptions, PackageFeatures};
use crate::lsp::expand_dotted;
use crate::rust_toolchain::hints::set_if_missing;

const FEATURES: [&str; 3] = ["rust-analyzer", "cargo", "features"];
const NO_DEFAULT_FEATURES: [&str; 3] = ["rust-analyzer", "cargo", "noDefaultFeatures"];
const RUN_LENS: [&str; 4] = ["rust-analyzer", "lens", "run", "enable"];
const DEBUG_LENS: [&str; 4] = ["rust-analyzer", "lens", "debug", "enable"];
const IMPLEMENTATIONS_LENS: [&str; 4] = ["rust-analyzer", "lens", "implementations", "enable"];

/// The user's features that some member declares, each once, in the user's order. rust-analyzer cannot resolve a list with an
/// undeclared name (it reports the workspace as failed to load), and takes plain names in a workspace of several packages.
fn declared(members: &[PackageFeatures], wanted: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in wanted {
        if !out.contains(name) && members.iter().any(|m| m.features.iter().any(|f| &f.name == name)) {
            out.push(name.clone());
        }
    }
    out
}

/// Whether `build` asks for more than Cargo's defaults, so the server needs to be told (and the workspace read to filter by).
pub fn has_selection(build: &BuildOptions) -> bool {
    !build.features.is_empty() || build.no_default_features
}

/// `base` (the server's settings as the user wrote them) with the Cargo features of `build` added to the keys it does not
/// set itself, each key on its own. Nothing is added without `members` (not read yet, or the folder is not trusted), nor for
/// Cargo's defaults.
fn analyzer_settings(base: &Value, build: &BuildOptions, members: Option<&[PackageFeatures]>) -> Value {
    let Some(members) = members.filter(|_| has_selection(build)) else { return base.clone() };
    let features = declared(members, &build.features);
    let written = expand_dotted(base);
    let mut tree = written.clone();
    if !features.is_empty() {
        set_if_missing(&mut tree, &FEATURES, json!(features));
    }
    if build.no_default_features {
        set_if_missing(&mut tree, &NO_DEFAULT_FEATURES, json!(true));
    }
    if tree == written { base.clone() } else { tree }
}

/// `settings` as the server gets them: the Cargo features of `build` (see `analyzer_settings`) and the Run, Debug and
/// implementations code lenses off, unless the user's settings set those keys. The editor announces that it can carry out
/// `runSingle`, `debugSingle` and `showReferences` (for the actions under a hover), and a server that knows that sends a lens
/// for each test, and an "N implementations" lens above every trait, struct and enum ("0 implementations" on most); the
/// gutter marks already offer Run and Debug, so those lenses would show everything twice.
pub fn server_settings(base: &Value, build: &BuildOptions, members: Option<&[PackageFeatures]>) -> Value {
    let mut tree = expand_dotted(&analyzer_settings(base, build, members));
    set_if_missing(&mut tree, &RUN_LENS, json!(false));
    set_if_missing(&mut tree, &DEBUG_LENS, json!(false));
    set_if_missing(&mut tree, &IMPLEMENTATIONS_LENS, json!(false));
    tree
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cargo_project::Feature;
    use serde_json::json;

    fn member(name: &str, features: &[&str]) -> PackageFeatures {
        PackageFeatures {
            name: name.into(),
            manifest: format!("/w/{name}/Cargo.toml"),
            default: Vec::new(),
            features: features.iter().map(|f| Feature { name: (*f).into(), enables: Vec::new() }).collect(),
        }
    }

    fn build(features: &[&str], no_default_features: bool) -> BuildOptions {
        BuildOptions { features: features.iter().map(|f| f.to_string()).collect(), no_default_features, ..BuildOptions::default() }
    }

    #[test]
    fn a_single_package_gets_the_features_it_declares() {
        let members = [member("app", &["tls", "cli"])];
        let got = analyzer_settings(&Value::Null, &build(&["tls"], false), Some(&members));
        assert_eq!(got, json!({ "rust-analyzer": { "cargo": { "features": ["tls"] } } }));
    }

    /// The server takes plain names in a workspace of several packages (tested with rust-analyzer 0.3.3113: a `member/feature`
    /// is analysed but dropped from its runnables, so the test lenses would run without it); Cargo applies a plain name to
    /// every member that declares it.
    #[test]
    fn several_packages_get_each_declared_name_once() {
        let members = [member("a", &["fa", "shared"]), member("b", &["fb", "shared"])];
        let got = analyzer_settings(&Value::Null, &build(&["shared", "fb", "fa"], false), Some(&members));
        assert_eq!(got, json!({ "rust-analyzer": { "cargo": { "features": ["shared", "fb", "fa"] } } }));
    }

    #[test]
    fn a_feature_no_package_declares_is_left_out() {
        let members = [member("a", &["fa"]), member("b", &["fb"])];
        let got = analyzer_settings(&Value::Null, &build(&["fa", "gone"], false), Some(&members));
        assert_eq!(got, json!({ "rust-analyzer": { "cargo": { "features": ["fa"] } } }));
        // Only undeclared names: the server keeps its own, a list it cannot resolve would stop its analysis.
        assert_eq!(analyzer_settings(&Value::Null, &build(&["gone"], false), Some(&members)), Value::Null);
    }

    #[test]
    fn a_feature_name_may_be_turkish() {
        let members = [member("app", &["ğüş"])];
        let got = analyzer_settings(&Value::Null, &build(&["ğüş"], false), Some(&members));
        assert_eq!(got["rust-analyzer"]["cargo"]["features"], json!(["ğüş"]));
    }

    #[test]
    fn missing_default_features_are_sent_alone_or_with_the_features() {
        let members = [member("app", &["tls"])];
        let got = analyzer_settings(&Value::Null, &build(&[], true), Some(&members));
        assert_eq!(got, json!({ "rust-analyzer": { "cargo": { "noDefaultFeatures": true } } }));
        let got = analyzer_settings(&Value::Null, &build(&["tls"], true), Some(&members));
        assert_eq!(got, json!({ "rust-analyzer": { "cargo": { "features": ["tls"], "noDefaultFeatures": true } } }));
    }

    #[test]
    fn nothing_is_sent_for_cargos_defaults_or_unknown_members() {
        let members = [member("app", &["tls"])];
        let base = json!({ "rust-analyzer": { "check": { "command": "clippy" } } });
        assert_eq!(analyzer_settings(&base, &build(&[], false), Some(&members)), base);
        assert_eq!(analyzer_settings(&Value::Null, &build(&[], false), Some(&members)), Value::Null);
        assert_eq!(analyzer_settings(&base, &build(&["tls"], true), None), base, "an untrusted folder or a failed read: no members");
        assert_eq!(analyzer_settings(&Value::Null, &build(&["tls"], false), None), Value::Null);
    }

    #[test]
    fn what_the_user_set_stays_whether_written_nested_or_dotted() {
        let members = [member("app", &["tls"])];
        let wanted = build(&["tls"], true);
        let nested = json!({ "rust-analyzer": { "cargo": { "features": ["x"], "noDefaultFeatures": false } } });
        assert_eq!(analyzer_settings(&nested, &wanted, Some(&members)), nested);
        let dotted = json!({ "rust-analyzer.cargo.features": [], "rust-analyzer.cargo.noDefaultFeatures": false });
        assert_eq!(analyzer_settings(&dotted, &wanted, Some(&members)), dotted);
    }

    #[test]
    fn each_key_is_decided_on_its_own() {
        let members = [member("app", &["tls"])];
        let wanted = build(&["tls"], true);
        let got = analyzer_settings(&json!({ "rust-analyzer.cargo.features": ["x"] }), &wanted, Some(&members));
        assert_eq!(got, json!({ "rust-analyzer": { "cargo": { "features": ["x"], "noDefaultFeatures": true } } }));
        let got = analyzer_settings(&json!({ "rust-analyzer": { "cargo": { "noDefaultFeatures": false } } }), &wanted, Some(&members));
        assert_eq!(got, json!({ "rust-analyzer": { "cargo": { "noDefaultFeatures": false, "features": ["tls"] } } }));
    }

    #[test]
    fn the_settings_file_as_the_user_wrote_it_is_read_the_same_way() {
        let text = r#"{ "lsp.servers": { "rust": { "settings": { "rust-analyzer.cargo.features": ["mine"], "rust-analyzer.check.command": "clippy" } } },
                        "rust.features": ["tls"], "rust.noDefaultFeatures": true }"#;
        let (settings, warnings) = crate::settings::parse_layers(text, &[]).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let configured = crate::lsp::server_for("rust", &settings.lsp_servers).unwrap().settings;
        let got = analyzer_settings(&configured, &settings.rust_build, Some(&[member("app", &["tls"])]));
        assert_eq!(got["rust-analyzer"]["cargo"]["features"], json!(["mine"]));
        assert_eq!(got["rust-analyzer"]["cargo"]["noDefaultFeatures"], json!(true));
        assert_eq!(got["rust-analyzer"]["check"]["command"], json!("clippy"), "the other settings stay");
    }

    #[test]
    fn the_run_and_debug_lenses_are_off_unless_the_user_set_them() {
        let none = build(&[], false);
        let off = json!({ "rust-analyzer": { "lens": { "run": { "enable": false }, "debug": { "enable": false }, "implementations": { "enable": false } } } });
        assert_eq!(server_settings(&Value::Null, &none, None), off);
        let kept = server_settings(&json!({ "rust-analyzer": { "check": { "command": "clippy" } } }), &none, None);
        assert_eq!(kept["rust-analyzer"]["check"]["command"], json!("clippy"));
        assert_eq!(kept["rust-analyzer"]["lens"], off["rust-analyzer"]["lens"]);
        // Each key is the user's when written, nested or dotted; the other stays off.
        let nested = server_settings(&json!({ "rust-analyzer": { "lens": { "run": { "enable": true } } } }), &none, None);
        assert_eq!(nested["rust-analyzer"]["lens"], json!({ "run": { "enable": true }, "debug": { "enable": false }, "implementations": { "enable": false } }));
        let dotted = server_settings(&json!({ "rust-analyzer.lens.debug.enable": true, "rust-analyzer.lens.enable": false }), &none, None);
        assert_eq!(
            dotted["rust-analyzer"]["lens"],
            json!({ "debug": { "enable": true }, "enable": false, "run": { "enable": false }, "implementations": { "enable": false } })
        );
        let implementations = server_settings(&json!({ "rust-analyzer.lens.implementations.enable": true }), &none, None);
        assert_eq!(implementations["rust-analyzer"]["lens"]["implementations"], json!({ "enable": true }));
    }

    #[test]
    fn the_lenses_stay_off_next_to_the_cargo_features() {
        let members = [member("app", &["tls"])];
        let got = server_settings(&Value::Null, &build(&["tls"], false), Some(&members));
        assert_eq!(got["rust-analyzer"]["cargo"]["features"], json!(["tls"]));
        assert_eq!(got["rust-analyzer"]["lens"]["run"]["enable"], json!(false));
    }
}
