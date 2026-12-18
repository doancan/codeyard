//! The Cargo features of a package: the rows *Rust: Select Features…* offers, the settings a choice becomes and the
//! status bar's count. Plain logic over `cargo metadata`; running Cargo and writing the file is the workbench's job.

use serde_json::{Value, json};

use crate::cargo_project::PackageFeatures;
use crate::i18n::{t, tn};
use crate::settings::Seg;

#[path = "rust_analyzer_features.rs"]
pub mod analyzer;

/// The Cargo features Run, Debug and the tasks build with: `rust.features` and `rust.noDefaultFeatures`. rust-analyzer and the
/// test lenses build with them too, unless the user's `rust-analyzer.cargo.features` says otherwise (see `analyzer`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub features: Vec<String>,
    pub no_default_features: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// The package's `default` feature set; unchecked means `--no-default-features`.
    DefaultFeatures,
    Feature(String),
}

/// One row of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    /// What turning the row on enables.
    pub detail: Option<String>,
    pub checked: bool,
}

fn enables(list: &[String]) -> Option<String> {
    (!list.is_empty()).then(|| crate::i18n::tf("enables: {}", &[&list.join(", ")]))
}

/// The default set, then the package's features by name; a configured feature the package does not declare stays listed
/// (it is what is set) so it can be seen and removed.
pub fn rows(package: &PackageFeatures, current: &Selection) -> Vec<Row> {
    let mut rows = vec![Row { kind: RowKind::DefaultFeatures, detail: enables(&package.default), checked: !current.no_default_features }];
    rows.extend(package.features.iter().map(|f| Row {
        kind: RowKind::Feature(f.name.clone()),
        detail: enables(&f.enables),
        checked: current.features.contains(&f.name),
    }));
    for stale in current.features.iter().filter(|name| !package.features.iter().any(|f| &f.name == *name)) {
        rows.push(Row { kind: RowKind::Feature(stale.clone()), detail: Some(t("not declared by this package").to_string()), checked: true });
    }
    rows
}

/// The selection the checked rows (by index) stand for.
pub fn selection(rows: &[Row], checked: &[usize]) -> Selection {
    let on = |index: usize| checked.contains(&index);
    Selection {
        features: rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| match &row.kind {
                RowKind::Feature(name) if on(i) => Some(name.clone()),
                _ => None,
            })
            .collect(),
        no_default_features: !rows.iter().enumerate().any(|(i, row)| row.kind == RowKind::DefaultFeatures && on(i)),
    }
}

/// Why no package could be chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoPackage {
    /// The workspace has no member (a virtual manifest without members).
    Empty,
    /// Several members and the active file belongs to none of them.
    Ambiguous,
}

/// The package the features are about: the one whose manifest is `manifest` (the active file's), else the only member.
pub fn pick_package<'a>(packages: &'a [PackageFeatures], manifest: Option<&str>) -> Result<&'a PackageFeatures, NoPackage> {
    if let Some(found) = manifest.and_then(|m| packages.iter().find(|p| p.manifest == m)) {
        return Ok(found);
    }
    match packages {
        [] => Err(NoPackage::Empty),
        [only] => Ok(only),
        _ => Err(NoPackage::Ambiguous),
    }
}

/// Where rust-analyzer's own feature list sits in `settings.jsonc` once the user (or an older *Apply Rust Setup*) wrote it.
const ANALYZER_FEATURES: [&str; 4] = ["lsp.servers", "rust", "settings", "rust-analyzer.cargo.features"];
const ANALYZER_NO_DEFAULT: [&str; 4] = ["lsp.servers", "rust", "settings", "rust-analyzer.cargo.noDefaultFeatures"];

/// Whether the settings carry rust-analyzer's own feature list, which then follows the picker's choice.
pub fn analyzer_follows(text: &str) -> bool {
    let segs: Vec<Seg> = ANALYZER_FEATURES.iter().map(|k| Seg::Key(k)).collect();
    crate::settings::value_range(text, &segs).is_some()
}

/// `settings.jsonc` with the selection written. rust-analyzer's `cargo.features` follows when the file already carries it,
/// so analysis and checks keep building what Run builds.
pub fn settings_change(text: &str, choice: &Selection) -> std::io::Result<String> {
    let features = json!(choice.features);
    let no_default = Value::Bool(choice.no_default_features);
    let mut new = crate::settings::set_value_in(text, "rust.features", &features)?;
    new = crate::settings::set_value_in(&new, "rust.noDefaultFeatures", &no_default)?;
    if analyzer_follows(&new) {
        new = crate::settings::set_path_in(&new, &ANALYZER_FEATURES, Some(&features))?;
        new = crate::settings::set_path_in(&new, &ANALYZER_NO_DEFAULT, Some(&no_default))?;
    }
    Ok(new)
}

/// The status bar's words: how many features are on, and that the defaults are off. `None` for Cargo's defaults.
pub fn status_label(features: &[String], no_default_features: bool) -> Option<String> {
    let mut parts = Vec::new();
    if !features.is_empty() {
        parts.push(tn("{} feature", "{} features", features.len(), &[]));
    }
    if no_default_features {
        parts.push(t("no default features").to_string());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cargo_project::Feature;

    fn package() -> PackageFeatures {
        let feature = |name: &str, enables: &[&str]| Feature { name: name.into(), enables: enables.iter().map(|s| s.to_string()).collect() };
        PackageFeatures {
            name: "app".into(),
            manifest: "/w/app/Cargo.toml".into(),
            default: vec!["cli".into()],
            features: vec![feature("cli", &[]), feature("tls", &["dep:rustls", "net"]), feature("ğüş", &[])],
        }
    }

    fn selected(features: &[&str], no_default: bool) -> Selection {
        Selection { features: features.iter().map(|s| s.to_string()).collect(), no_default_features: no_default }
    }

    #[test]
    fn rows_start_with_the_default_set_and_check_what_is_configured() {
        let rows = rows(&package(), &selected(&["tls"], false));
        let shape: Vec<(RowKind, bool)> = rows.iter().map(|r| (r.kind.clone(), r.checked)).collect();
        assert_eq!(
            shape,
            [
                (RowKind::DefaultFeatures, true),
                (RowKind::Feature("cli".into()), false),
                (RowKind::Feature("tls".into()), true),
                (RowKind::Feature("ğüş".into()), false),
            ]
        );
        assert_eq!(rows[0].detail.as_deref(), Some("enables: cli"));
        assert_eq!(rows[2].detail.as_deref(), Some("enables: dep:rustls, net"));
        assert_eq!(rows[1].detail, None);
        assert!(!super::rows(&package(), &selected(&[], true))[0].checked, "--no-default-features unchecks the default row");
    }

    #[test]
    fn a_configured_feature_the_package_lacks_stays_listed_and_checked() {
        let rows = rows(&package(), &selected(&["gone"], false));
        let last = rows.last().unwrap();
        assert_eq!((&last.kind, last.checked), (&RowKind::Feature("gone".into()), true));
        assert_eq!(last.detail.as_deref(), Some("not declared by this package"));
    }

    #[test]
    fn the_checked_rows_become_the_selection() {
        let rows = rows(&package(), &selected(&[], false));
        assert_eq!(selection(&rows, &[0, 2, 3]), selected(&["tls", "ğüş"], false));
        assert_eq!(selection(&rows, &[2]), selected(&["tls"], true), "no default row checked: defaults are off");
        assert_eq!(selection(&rows, &[]), selected(&[], true));
        assert_eq!(selection(&rows, &[0, 99]), selected(&[], false), "an index past the rows is ignored");
    }

    #[test]
    fn the_package_is_the_active_files_or_the_only_one() {
        let mut other = package();
        other.manifest = "/w/lib/Cargo.toml".into();
        other.name = "lib".into();
        let both = [package(), other.clone()];
        assert_eq!(pick_package(&both, Some("/w/lib/Cargo.toml")).unwrap().name, "lib");
        assert_eq!(pick_package(&both, Some("/elsewhere/Cargo.toml")), Err(NoPackage::Ambiguous));
        assert_eq!(pick_package(&both, None), Err(NoPackage::Ambiguous));
        assert_eq!(pick_package(&[other], None).unwrap().name, "lib");
        assert_eq!(pick_package(&[], None), Err(NoPackage::Empty));
    }

    #[test]
    fn the_selection_is_written_and_follows_rust_analyzer_only_when_it_is_set_up() {
        let plain = "{\n  // keep\n  \"editor.fontSize\": 14\n}\n";
        let new = settings_change(plain, &selected(&["tls"], true)).unwrap();
        assert!(new.contains("// keep"), "comments stay: {new}");
        assert_eq!(crate::settings::parse_layers(&new, &[]).unwrap().0.rust_build.features, ["tls"]);
        assert!(!new.contains("rust-analyzer.cargo"), "no analyzer setting appears by itself: {new}");

        let set_up = "{ \"lsp.servers\": { \"rust\": { \"settings\": { \"rust-analyzer.cargo.features\": [\"old\"] } } } }";
        let new = settings_change(set_up, &selected(&["tls"], true)).unwrap();
        let (parsed, warnings) = crate::settings::parse_layers(&new, &[]).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(parsed.rust_build.features, ["tls"]);
        assert!(parsed.rust_build.no_default_features);
        assert!(new.contains("rust-analyzer.cargo.noDefaultFeatures"), "{new}");
        assert!(!new.contains("old"), "{new}");
    }

    #[test]
    fn the_analyzer_follows_only_when_its_feature_list_is_in_the_settings() {
        assert!(!analyzer_follows("{ \"editor.fontSize\": 14 }"));
        assert!(analyzer_follows("{ \"lsp.servers\": { \"rust\": { \"settings\": { \"rust-analyzer.cargo.features\": [] } } } }"));
    }

    #[test]
    fn the_status_label_counts_features_and_mentions_missing_defaults() {
        assert_eq!(status_label(&selected(&[], false).features, false), None);
        assert_eq!(status_label(&selected(&["a"], false).features, false).as_deref(), Some("1 feature"));
        assert_eq!(status_label(&selected(&["a", "b"], true).features, true).as_deref(), Some("2 features · no default features"));
        assert_eq!(status_label(&selected(&[], true).features, true).as_deref(), Some("no default features"));
    }
}
