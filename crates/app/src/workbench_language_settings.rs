//! "Preferences: Configure Language Settings…": pick a language, and its block (`"[rust]": { }`) opens in `settings.jsonc`
//! with the cursor inside, where the suggestions list what can be set for one language.

use gpui::{AppContext as _, Context, Window};

use super::notifications_glue::errors::Verb;
use super::{OpenSettings, OverlayKind, Workbench};
use crate::i18n::t;
use crate::picker::{PickItem, Picker, Source as PickSource};
use crate::settings::{self, Seg};

gpui::actions!(workbench, [ConfigureLanguageSettings]);

/// The settings text with a block for `language` (added when it has none) and the byte offset right inside the block.
fn with_block(text: &str, language: &str) -> std::io::Result<(String, usize)> {
    let key = format!("[{language}]");
    let inside = |text: &str| settings::value_range(text, &[Seg::Key(&key)]).filter(|r| text.as_bytes().get(r.start) == Some(&b'{')).map(|r| r.start + 1);
    if let Some(at) = inside(text) {
        return Ok((text.to_string(), at));
    }
    let new = settings::set_value_in(text, &key, &serde_json::json!({}))?;
    let at = inside(&new).ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
    Ok((new, at))
}

impl Workbench {
    pub(super) fn configure_language_settings(&mut self, _: &ConfigureLanguageSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.config_paths().is_none() {
            return;
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        // The language in front is the likely one: first in the list.
        let front = self.active_editor().map(|e| e.read(cx).language_id());
        let mut languages = crate::language_ids::all();
        languages.sort_by_key(|id| Some(id.as_str()) != front);
        let items = languages
            .iter()
            .map(|id| PickItem { label: id.clone().into(), detail: (Some(id.as_str()) == front).then(|| t("active file").into()), keys: None })
            .collect();
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], t("Language to configure"), "", None, cx));
        self.show_overlay(picker, OverlayKind::LanguageSettings(languages), window, cx);
    }

    /// The language was chosen: its block is in the file and the cursor in the block.
    pub(super) fn open_language_block(&mut self, language: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((spath, _)) = self.config_paths() else { return };
        let written = settings::ensure_file(&spath, settings::TEMPLATE).and_then(|_| std::fs::read_to_string(&spath)).and_then(|text| {
            let (new, at) = with_block(&text, language)?;
            if new != text {
                crate::fsutil::write_atomic(&spath, &new)?;
            }
            Ok(schema::doc::position(&new, at))
        });
        match written {
            Ok((line, column)) => {
                self.settings_file_written(&spath);
                let path = crate::ui::local_path(&spath);
                self.lsp.pending_reveal = Some((path, line, column, super::AfterReveal::Nothing));
                self.open_settings(&OpenSettings, window, cx);
            }
            Err(e) => self.report_settings_file_failed(&spath, &e, Verb::Write, None),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_added_once_and_the_rest_of_the_file_stays() {
        let text = "{\n  // mine\n  \"theme\": \"auto\",\n}\n";
        let (new, at) = with_block(text, "rust").unwrap();
        assert!(new.contains("// mine") && new.contains("\"[rust]\": {}"), "{new}");
        assert_eq!((&new[at - 1..at], &new[at..at + 1]), ("{", "}"));
        assert_eq!(settings::parse_layers(&new, &[]).unwrap().1, Vec::<String>::new());
        let filled = new.replace("{}", "{ \"editor.tabSize\": 4 }");
        let (same, at) = with_block(&filled, "rust").unwrap();
        assert_eq!((same.as_str(), &same[at..at + 2]), (filled.as_str(), " \""), "an existing block is only opened");
        assert!(with_block("[1]", "rust").is_err(), "a file that is no settings object is left alone");
    }
}
