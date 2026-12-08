//! Settings: typed reads of one settings object, each with its warning when the value has the wrong shape.

use serde_json::{Map, Value};

use super::{UI_SCALE_ERROR, parse_ui_scale};

pub(super) struct Reader<'a> {
    pub(super) obj: &'a Map<String, Value>,
    pub(super) warnings: &'a mut Vec<String>,
}

impl Reader<'_> {
    pub(super) fn warn(&mut self, w: String) {
        self.warnings.push(format!("settings.jsonc: {w}"));
    }

    pub(super) fn get(&self, key: &str) -> Option<&Value> {
        self.obj.get(key).filter(|v| !v.is_null())
    }

    pub(super) fn string(&mut self, key: &str) -> Option<String> {
        match self.get(key)? {
            Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
            Value::String(_) => None,
            _ => {
                self.warn(crate::i18n::tf("{}: expected text", &[&key]));
                None
            }
        }
    }

    pub(super) fn bool(&mut self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Value::Bool(b) => Some(*b),
            _ => {
                self.warn(crate::i18n::tf("{}: expected true or false", &[&key]));
                None
            }
        }
    }

    /// A boolean, or one of the words other editors also write for the same setting (`git.autofetch`: "all").
    pub(super) fn bool_or(&mut self, key: &str, words: &[(&str, bool)]) -> Option<bool> {
        match self.get(key)? {
            Value::Bool(b) => return Some(*b),
            Value::String(w) => {
                if let Some((_, v)) = words.iter().find(|(word, _)| word == w) {
                    return Some(*v);
                }
            }
            _ => {}
        }
        self.warn(crate::i18n::tf("{}: expected true or false", &[&key]));
        None
    }

    /// `editor.quickSuggestions`: true or false, or an object with a mode per context (`other`, `comments`, `strings`).
    /// Only code (`other`) is what the setting here is about; a missing one counts as on.
    pub(super) fn quick_suggestions(&mut self, key: &str) -> Option<bool> {
        match self.get(key)? {
            Value::Bool(b) => return Some(*b),
            Value::Object(o) => match o.get("other") {
                None => return Some(true),
                Some(Value::Bool(b)) => return Some(*b),
                Some(Value::String(mode)) if matches!(mode.as_str(), "on" | "inline") => return Some(true),
                Some(Value::String(mode)) if mode == "off" => return Some(false),
                Some(_) => {}
            },
            _ => {}
        }
        self.warn(crate::i18n::tf("{}: expected true or false", &[&key]));
        None
    }

    pub(super) fn number(&mut self, key: &str, min: f64, max: f64) -> Option<f64> {
        match self.get(key)?.as_f64() {
            Some(n) if (min..=max).contains(&n) => Some(n),
            Some(n) => {
                self.warn(crate::i18n::tf("{}: {} is out of range ({}–{})", &[&key, &n, &min, &max]));
                None
            }
            None => {
                self.warn(crate::i18n::tf("{}: expected a number", &[&key]));
                None
            }
        }
    }

    /// An interface scale (`parse_ui_scale`); anything else warns with `UI_SCALE_ERROR`.
    pub(super) fn scale(&mut self, key: &str) -> Option<f32> {
        let scale = parse_ui_scale(self.get(key)?);
        if scale.is_none() {
            self.warn(format!("{key}: {}", crate::i18n::t(UI_SCALE_ERROR)));
        }
        scale
    }

    pub(super) fn integer(&mut self, key: &str, min: u64, max: u64) -> Option<u64> {
        let number = self.number(key, min as f64, max as f64)?;
        if number.fract() != 0. {
            self.warn(crate::i18n::tf("{}: expected a whole number", &[&key]));
            return None;
        }
        Some(number as u64)
    }

    /// One of the fixed options; any other value produces a warning.
    /// `git.rebaseWhenSync`: `"git"`, `"rebase"` or `"merge"`, or the older `true` and `false`.
    pub(super) fn pull_mode(&mut self, key: &str) -> Option<crate::git::PullMode> {
        let v = self.get(key)?.clone();
        let mode = crate::git::PullMode::from_setting(&v);
        if mode.is_none() {
            self.warn(crate::i18n::tf("{}: unknown value {} ({})", &[&key, &v.to_string(), &"git, rebase, merge"]));
        }
        mode
    }

    pub(super) fn choice(&mut self, key: &str, options: &[&str]) -> Option<String> {
        let v = self.string(key)?;
        if options.contains(&v.as_str()) {
            Some(v)
        } else {
            self.warn(crate::i18n::tf("{}: unknown value {} ({})", &[&key, &format!("\"{v}\""), &options.join(", ")]));
            None
        }
    }

    pub(super) fn numbers(&mut self, key: &str, min: f64, max: f64) -> Option<Vec<usize>> {
        match self.get(key)? {
            Value::Array(a) if a.iter().all(|v| v.as_f64().is_some_and(|n| (min..=max).contains(&n))) => {
                let mut v: Vec<usize> = a.iter().filter_map(Value::as_f64).map(|n| n as usize).collect();
                v.sort_unstable();
                v.dedup();
                Some(v)
            }
            _ => {
                self.warn(crate::i18n::tf("{}: expected a list of numbers ({}–{})", &[&key, &min, &max]));
                None
            }
        }
    }

    /// `{ "source.organizeImports": "explicit" }` (VS Code) or `["source.organizeImports"]`.
    /// Entries that are `false` / `"never"` are skipped.
    pub(super) fn code_actions(&mut self, key: &str) -> Option<Vec<String>> {
        match self.get(key)? {
            Value::Object(o) => Some(
                o.iter()
                    .filter(|(k, v)| k.starts_with("source") && !matches!(v, Value::Bool(false)) && v.as_str() != Some("never"))
                    .map(|(k, _)| k.clone())
                    .collect(),
            ),
            Value::Array(a) if a.iter().all(Value::is_string) => Some(a.iter().filter_map(Value::as_str).map(str::to_string).collect()),
            _ => {
                self.warn(crate::i18n::tf("{0}: expected {1} or a list of kinds", &[&key, &"{ \"source.organizeImports\": \"explicit\" }"]));
                None
            }
        }
    }

    pub(super) fn strings(&mut self, key: &str) -> Option<Vec<String>> {
        match self.get(key)? {
            Value::Array(a) if a.iter().all(Value::is_string) => Some(a.iter().filter_map(Value::as_str).map(str::to_string).collect()),
            _ => {
                self.warn(crate::i18n::tf("{}: expected a list of text", &[&key]));
                None
            }
        }
    }
}
