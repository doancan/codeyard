//! Editor: indentation. The unit (tab or n spaces) from EditorConfig, the folder and the global settings, converting a file
//! between tabs and spaces, the labels the status bar shows, and how many indent guides a line gets.

use super::*;
use crate::settings::Overrides;

/// (indent is spaces?, width) as the settings say; `None`: guessed from the file.
pub type IndentPrefs = (Option<bool>, Option<usize>);

impl EditorView {
    /// Settings (including project settings) changed: re-resolve the indent unit.
    pub fn refresh_indent(&mut self, cx: &mut Context<Self>) {
        let s = cx.global::<Settings>();
        self.indent = indent_with_rules(&self.buffer, &self.rules, s.editorconfig, self.indent_prefs(s));
        self.display_key = None;
        cx.notify();
    }

    /// Something the settings are looked up by changed (the settings themselves, the language, the path): re-resolve the
    /// indent unit if they say something else than `before`. An indentation picked for this file stays otherwise.
    pub fn refresh_indent_if_changed(&mut self, before: IndentPrefs, cx: &mut Context<Self>) {
        if self.indent_prefs(cx.global::<Settings>()) != before {
            self.refresh_indent(cx);
        }
    }

    /// What the settings `s` say about this file's indentation.
    pub fn indent_prefs(&self, s: &Settings) -> IndentPrefs {
        let (spaces, size) = (self.own_setting(s, |o| o.insert_spaces), self.own_setting(s, |o| o.tab_size));
        // Fully resolved for its own folder: "not set" means guess from the file, not the first folder's value.
        if self.is_isolated() { (spaces, size) } else { (spaces.or(s.insert_spaces), size.or(s.tab_size)) }
    }

    /// The language id settings name this file's language by.
    pub fn language_id(&self) -> &'static str {
        match self.lang_override {
            Some(Some(ext)) => crate::language_ids::of_name(&format!("x.{ext}")),
            Some(None) => crate::language_ids::PLAIN,
            None => crate::language_ids::of_path(&self.path),
        }
    }

    fn is_isolated(&self) -> bool {
        self.folder.as_deref().is_some_and(|f| f.isolated)
    }

    /// What this file's language, or else its folder, sets. A language block beats every plain value, also a nearer one.
    fn own_setting<T>(&self, s: &Settings, pick: impl Fn(&Overrides) -> Option<T>) -> Option<T> {
        let language = self.language_id();
        let folder = self.folder.as_deref();
        // The global blocks carry the first folder's: an isolated folder has the user's and the workspace's among its own.
        let global = s.languages.get(language).filter(|_| !self.is_isolated());
        [folder.and_then(|f| f.languages.get(language)), global, folder.map(|f| &f.plain)].into_iter().flatten().find_map(pick)
    }

    /// The value of a setting for this file: what its language or folder sets, otherwise `global`.
    pub(super) fn scoped<T>(&self, s: &Settings, pick: impl Fn(&Overrides) -> Option<T>, global: T) -> T {
        self.own_setting(s, pick).unwrap_or(global)
    }

    /// Folder setting (files in additional folders): the indent is re-resolved when it changes.
    pub fn set_folder_settings(&mut self, folder: Option<Arc<crate::folder_settings::FolderSettings>>, cx: &mut Context<Self>) {
        if self.folder == folder {
            return;
        }
        self.folder = folder;
        self.refresh_indent(cx);
    }

    /// Indent unit: `None` is tab, `Some(n)` is n spaces (for text written from now on).
    pub fn set_indent(&mut self, spaces: Option<usize>, cx: &mut Context<Self>) {
        self.indent = spaces.map_or("\t".to_string(), |n| " ".repeat(n));
        self.display_key = None; // tab width affects scrolling
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    /// Convert the indentation at line starts to tabs or spaces (single undo step).
    pub fn convert_indentation(&mut self, to_tabs: bool, cx: &mut Context<Self>) {
        let unit = self.indent_unit();
        let mut edits = Vec::new();
        for l in 0..self.buffer.len_lines() {
            let line = self.buffer.line(l);
            let lead: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            if lead.is_empty() {
                continue;
            }
            let width: usize = lead.chars().map(|c| if c == '\t' { unit } else { 1 }).sum();
            let new = if to_tabs { format!("{}{}", "\t".repeat(width / unit), " ".repeat(width % unit)) } else { " ".repeat(width) };
            if new != lead {
                let start = self.buffer.line_to_char(l);
                edits.push((start..start + lead.chars().count(), new));
            }
        }
        self.indent = if to_tabs { "\t".into() } else { " ".repeat(unit) };
        if !edits.is_empty() {
            self.buffer.apply_edits(edits);
            self.after_edit(cx);
        }
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    /// The indentation as the English key the indent picker compares against.
    pub fn indent_key(&self) -> String {
        if self.indent == "\t" { "Tabs".into() } else { format!("{} spaces", self.indent.len()) }
    }

    pub fn indent_label(&self) -> String {
        if self.indent == "\t" { crate::i18n::t("Tabs").into() } else { crate::i18n::tn("{} space", "{} spaces", self.indent.len(), &[]) }
    }

    /// Column width of one indent level. A tab is 4 columns in the text painter.
    #[cfg(test)]
    pub fn indent_unit_for_test(&self) -> usize {
        self.indent_unit()
    }

    pub(super) fn indent_unit(&self) -> usize {
        if self.indent == "\t" { TAB_COLS } else { self.indent.len().max(1) }
    }

    /// Number of guide lines. On an empty line, the smaller of the surrounding non-empty lines
    /// (so a guide doesn't break on an empty line inside a block).
    pub(super) fn guide_levels(&self, ix: usize) -> usize {
        let unit = self.indent_unit();
        if let Some(l) = indent_level(&self.buffer.line(ix), unit) {
            return l;
        }
        let n = self.buffer.len_lines();
        let up = (ix.saturating_sub(50)..ix).rev().find_map(|i| indent_level(&self.buffer.line(i), unit));
        let down = (ix + 1..(ix + 50).min(n)).find_map(|i| indent_level(&self.buffer.line(i), unit));
        up.unwrap_or(0).min(down.unwrap_or(0))
    }
}
