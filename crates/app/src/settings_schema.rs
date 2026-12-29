//! The schema of Codeyard's own settings files, for suggestions and hovers while editing them. It is made from the same
//! tables as the Settings page and the reference (`CATALOG`, `FILE_ONLY`), so a new setting is in it by itself. It is not used
//! to check a file: the settings reader does that, and it knows the older forms a value may have too.

use serde_json::{Map, Value, json};

use crate::settings::{Overrides, Settings};
use crate::settings_file_only::FILE_ONLY;
use crate::workbench::settings_ui::{Kind, current, platform_entries};

/// `project`: for a folder's file, which cannot set the keys that are only read from the user's own.
pub fn schema(project: bool) -> Value {
    let mut properties = Map::new();
    let defaults = Settings::default();
    for entry in platform_entries() {
        let mut value = match entry.kind {
            Kind::Bool => json!({ "type": "boolean" }),
            Kind::Choice(options) => json!({ "type": "string", "enum": options }),
            Kind::Number { min, max } => json!({ "type": "number", "minimum": min, "maximum": max }),
            Kind::Text => json!({ "type": "string" }),
        };
        value["description"] = crate::i18n::t(entry.about).into();
        let default = current(&defaults, entry.key);
        if !default.is_null() {
            value["default"] = default;
        }
        properties.insert(entry.key.into(), value);
    }
    for (key, format, _, about) in FILE_ONLY {
        let mut value = json!({ "description": crate::i18n::t(about) });
        if let Some(kind) = [("list", "array"), ("object", "object")].iter().find(|(word, _)| format.starts_with(word)).map(|(_, kind)| *kind) {
            value["type"] = kind.into();
        }
        properties.insert((*key).into(), value);
    }
    if project {
        properties.retain(|key, _| !crate::settings::is_user_only(key));
    }
    let per_language: Map<String, Value> = Overrides::KEYS.iter().filter_map(|key| Some(((*key).to_string(), properties.get(*key)?.clone()))).collect();
    let block = json!({ "type": "object", "properties": per_language });
    for id in crate::language_ids::all() {
        let mut block = block.clone();
        block["description"] = crate::i18n::tf("Settings for {} files only", &[&id]).into();
        properties.insert(format!("[{id}]"), block);
    }
    json!({ "type": "object", "properties": properties })
}

#[cfg(test)]
mod tests {
    use super::*;
    use schema::ide::{Format, complete, hover};
    use schema::validate::SchemaSet;

    fn set(project: bool) -> std::sync::Arc<SchemaSet> {
        SchemaSet::from_value(schema(project), "codeyard://settings", &schema::store::Store::new(None, false))
    }

    /// Hover texts of settings that are only set in the file follow the display language too.
    #[test]
    fn file_only_settings_are_explained_in_the_display_language() {
        let _tr = crate::i18n::LangGuard::set("tr");
        assert_eq!(schema(false)["properties"]["search.exclude"]["description"], "Dosyalarda Bul eşleşen yolları atlar.");
    }

    /// What is suggested at the `|` in the text.
    fn offered(set: &SchemaSet, text: &str) -> Vec<String> {
        let at = text.find('|').unwrap();
        complete(set, Format::Json, &text.replace('|', ""), at).map_or(Vec::new(), |c| c.items.into_iter().map(|i| i.label).collect())
    }

    #[test]
    fn a_language_block_offers_exactly_what_it_can_set() {
        let set = set(false);
        let mut keys = offered(&set, "{\n  // mine\n  \"[rust]\": { \"|\" }\n}");
        let mut want = Overrides::KEYS.map(str::to_string).to_vec();
        keys.sort_unstable();
        want.sort_unstable();
        assert_eq!(keys, want);
        assert_eq!(offered(&set, r#"{ "[rust]": { "editor.formatOnSaveMode": | } }"#), crate::save_format::FormatOnSaveMode::CHOICES);
    }

    #[test]
    fn languages_and_settings_are_offered_at_the_top_with_their_description() {
        let set = set(false);
        let keys = offered(&set, "{ \"|\" }");
        for key in ["[rust]", "[markdown]", "editor.tabSize", "editor.rulers", "theme", "ui.scale"] {
            assert!(keys.iter().any(|k| k == key), "{key}");
        }
        let text = r#"{ "[rust]": { "editor.tabSize": 4 } }"#;
        assert!(hover(&set, Format::Json, text, text.find("tabSize").unwrap()).is_some());
    }

    #[test]
    fn a_projects_file_is_not_offered_what_only_the_user_can_set() {
        let keys = offered(&set(true), "{ \"|\" }");
        assert!(!keys.iter().any(|k| k == "ui.scale") && keys.iter().any(|k| k == "editor.tabSize"));
    }
}
