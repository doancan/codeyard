//! Settings that can differ per file: the ones an extra folder sets for its own files and the ones a language block
//! (`"[rust]": { … }`) sets for the files of that language. Both hold the same keys ([`Overrides`]).

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::Reader;

/// The value of each setting where it is set; `None`: not set here, what is below applies.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overrides {
    pub tab_size: Option<usize>,
    pub insert_spaces: Option<bool>,
    pub format_on_save: Option<bool>,
    pub format_on_save_mode: Option<crate::save_format::FormatOnSaveMode>,
    pub code_actions_on_save: Option<Vec<String>>,
    pub format_on_paste: Option<bool>,
    pub format_on_type: Option<bool>,
    pub trim_trailing_whitespace: Option<bool>,
    pub insert_final_newline: Option<bool>,
    pub trim_final_newlines: Option<bool>,
    pub rulers: Option<Vec<usize>>,
}

impl Overrides {
    pub const KEYS: [&'static str; 11] = [
        "editor.tabSize",
        "editor.insertSpaces",
        "editor.formatOnSave",
        "editor.formatOnSaveMode",
        "editor.codeActionsOnSave",
        "editor.formatOnPaste",
        "editor.formatOnType",
        "files.trimTrailingWhitespace",
        "files.insertFinalNewline",
        "files.trimFinalNewlines",
        "editor.rulers",
    ];

    /// A value of the wrong type is left out, with a warning.
    pub(super) fn read(r: &mut Reader<'_>) -> Self {
        use crate::save_format::FormatOnSaveMode;
        Overrides {
            tab_size: r.number("editor.tabSize", 1., 16.).map(|v| v as usize),
            insert_spaces: r.bool("editor.insertSpaces"),
            format_on_save: r.bool("editor.formatOnSave"),
            format_on_save_mode: r.choice("editor.formatOnSaveMode", &FormatOnSaveMode::CHOICES).and_then(|v| FormatOnSaveMode::parse(&v)),
            code_actions_on_save: r.code_actions("editor.codeActionsOnSave"),
            format_on_paste: r.bool("editor.formatOnPaste"),
            format_on_type: r.bool("editor.formatOnType"),
            trim_trailing_whitespace: r.bool("files.trimTrailingWhitespace"),
            insert_final_newline: r.bool("files.insertFinalNewline"),
            trim_final_newlines: r.bool("files.trimFinalNewlines"),
            rulers: r.numbers("editor.rulers", 1., 500.),
        }
    }

    /// These values, and `below` where there is none.
    #[must_use]
    pub fn or(self, below: Self) -> Self {
        Overrides {
            tab_size: self.tab_size.or(below.tab_size),
            insert_spaces: self.insert_spaces.or(below.insert_spaces),
            format_on_save: self.format_on_save.or(below.format_on_save),
            format_on_save_mode: self.format_on_save_mode.or(below.format_on_save_mode),
            code_actions_on_save: self.code_actions_on_save.or(below.code_actions_on_save),
            format_on_paste: self.format_on_paste.or(below.format_on_paste),
            format_on_type: self.format_on_type.or(below.format_on_type),
            trim_trailing_whitespace: self.trim_trailing_whitespace.or(below.trim_trailing_whitespace),
            insert_final_newline: self.insert_final_newline.or(below.insert_final_newline),
            trim_final_newlines: self.trim_final_newlines.or(below.trim_final_newlines),
            rulers: self.rulers.or(below.rulers),
        }
    }
}

/// Language id → what the language blocks set for it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Languages(BTreeMap<String, Overrides>);

impl Languages {
    pub fn get(&self, language: &str) -> Option<&Overrides> {
        self.0.get(language)
    }

    /// `layer`'s values over these, setting by setting.
    pub fn put_over(&mut self, layer: Languages) {
        for (language, over) in layer.0 {
            let below = self.0.remove(&language).unwrap_or_default();
            self.0.insert(language, over.or(below));
        }
    }
}

/// The languages a settings key names: `[rust]` or `[javascript][typescript]`; `None` for any other key.
pub fn block_languages(key: &str) -> Option<Vec<&str>> {
    let ids: Vec<&str> = key.strip_prefix('[')?.strip_suffix(']')?.split("][").collect();
    ids.iter().all(|id| !id.trim().is_empty() && !id.contains(['[', ']'])).then_some(ids)
}

/// The warnings about the language blocks of a settings file that is not read as a layer (an added folder's).
pub fn language_warnings(name: &str, text: &str, warn: bool) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(&theme::themes::strip_jsonc(text)) {
        take_languages(&mut obj, name, warn, &mut warnings);
    }
    warnings
}

/// Takes the language blocks out of a settings object. `name`: the file, for the warnings; `warn`: also about languages
/// and settings that are not known here (not in files other programs share). Only [`Overrides::KEYS`] are read, so a key
/// kept from a project (`RESTRICTED_KEYS`, `USER_ONLY_KEYS`) has no effect in a block either.
pub(super) fn take_languages(obj: &mut Map<String, Value>, name: &str, warn: bool, warnings: &mut Vec<String>) -> Languages {
    let mut blocks: Vec<(String, Value)> = Vec::new();
    obj.retain(|key, value| {
        let block = block_languages(key).is_some();
        if block {
            blocks.push((key.clone(), value.take()));
        }
        !block
    });
    // A block for one language says more than one it shares, wherever they are in the file.
    blocks.sort_by_key(|(key, _)| std::cmp::Reverse(block_languages(key).map_or(0, |ids| ids.len())));
    let mut languages = Languages::default();
    for (key, value) in blocks {
        let block = match value {
            Value::Object(block) => block,
            Value::Null => continue,
            _ => {
                warnings.push(format!("{name}: {}", crate::i18n::tf("{}: expected an object", &[&key])));
                continue;
            }
        };
        if warn {
            for unknown in block.keys().filter(|k| !Overrides::KEYS.contains(&k.as_str())) {
                warnings.push(format!("{name}: {}", crate::i18n::tf("{0}: “{1}” cannot be set for one language", &[&key, unknown])));
            }
        }
        let mut wrong = Vec::new();
        let over = Overrides::read(&mut Reader { obj: &block, warnings: &mut wrong });
        warnings.extend(wrong.iter().map(|w| format!("{name}: {key}: {}", w.strip_prefix("settings.jsonc: ").unwrap_or(w))));
        for id in block_languages(&key).unwrap_or_default() {
            if warn && !crate::language_ids::is_known(id) {
                warnings.push(format!("{name}: {}", crate::i18n::tf("unknown language {}", &[&format!("\"[{id}]\"")])));
            }
            languages.put_over(Languages(BTreeMap::from([(id.to_string(), over.clone())])));
        }
    }
    languages
}

#[cfg(test)]
#[path = "settings_overrides_tests.rs"]
mod tests;
