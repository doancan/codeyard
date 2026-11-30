//! Successful native Database Manager statements kept for the current database session.

use gpui::{AppContext as _, Context, Focusable as _, Window};

use super::{DatabasePage, browse};
use crate::i18n::t;
use crate::picker::{Pick, PickItem, Picker, PickerEvent, Source};

const MAX_ENTRIES: usize = 50;
// Matches the native SQLite statement limit.
const MAX_SQL_BYTES: usize = 128 * 1024;
const MAX_LABEL_CHARS: usize = 96;

#[derive(Default)]
pub(super) struct QueryHistory {
    entries: Vec<String>,
}

impl QueryHistory {
    pub(super) fn record(&mut self, sql: &str) {
        if sql.len() > MAX_SQL_BYTES || sql.contains('\0') || sql.trim().is_empty() {
            return;
        }
        let statement = match self.entries.iter().position(|entry| entry == sql) {
            Some(0) => return,
            Some(index) => self.entries.remove(index),
            None => sql.to_owned(),
        };
        self.entries.insert(0, statement);
        self.entries.truncate(MAX_ENTRIES);
    }

    pub(super) fn entries(&self) -> &[String] {
        &self.entries
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}

pub(super) fn history_label(sql: &str) -> String {
    let mut lines = sql.lines().map(str::trim).filter(|line| !line.is_empty());
    let Some(line) = lines.next() else { return String::new() };
    let mut chars = line.chars().map(|ch| match ch {
        '\t' => ' ',
        ch if ext_manifest::is_deceptive(ch) => '�',
        ch => ch,
    });
    let mut label: String = chars.by_ref().take(MAX_LABEL_CHARS).collect();
    if chars.next().is_some() || lines.next().is_some() {
        if label.chars().count() == MAX_LABEL_CHARS {
            label.pop();
        }
        label.push('…');
    }
    label
}

impl DatabasePage {
    pub(super) fn show_sql_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.can_open_sql() || self.history.entries().is_empty() {
            return;
        }
        let entries = self.history.entries().to_vec();
        let items = entries.iter().map(|sql| PickItem { label: history_label(sql).into(), detail: None, keys: None }).collect();
        let picker = cx.new(|cx| Picker::new(vec![Source::List { prefix: "", items }], t("Choose a previous query"), "", None, cx));
        let subscription = cx.subscribe_in(&picker, window, move |this, _, event: &PickerEvent, window, cx| match event {
            PickerEvent::Confirm(Pick::Item { index, .. }) => {
                this.inline_picker = None;
                if let Some(query) = entries.get(*index)
                    && this.tabs.can_open_sql()
                {
                    this.new_sql(window, cx);
                    if let Some(field) = this.active_sql() {
                        field.update(cx, |field, cx| field.set_text(query, cx));
                    }
                }
                cx.notify();
            }
            PickerEvent::Dismiss => {
                this.inline_picker = None;
                if let Some(field) = this.active_sql() {
                    window.focus(&field.focus_handle(cx));
                }
                cx.notify();
            }
            _ => {}
        });
        window.focus(&picker.focus_handle(cx));
        self.inline_picker = Some(browse::InlinePicker { picker, _subscription: subscription });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_exact_sql_in_unique_most_recent_order_with_a_bound() {
        let mut history = QueryHistory::default();
        let sql = " \r\nSELECT 'İstanbul'\r\n";
        history.record(sql);
        history.record("SELECT 'İstanbul'");
        history.record(sql);
        assert_eq!(history.entries(), [sql, "SELECT 'İstanbul'"]);

        for index in 0..MAX_ENTRIES {
            history.record(&format!("SELECT {index}"));
        }
        let next = history.entries().last().unwrap().to_owned();
        history.record(&next);
        assert_eq!(history.entries().len(), MAX_ENTRIES);
        assert_eq!(history.entries()[0], "SELECT 0");
        assert!(history.entries().iter().all(|entry| entry != sql));
        history.record(" \r\n");
        history.record("SELECT '\0'");
        history.record(&"é".repeat(MAX_SQL_BYTES / 2 + 1));
        assert_eq!(history.entries().len(), MAX_ENTRIES);
        assert_eq!(history.entries()[0], "SELECT 0");
        history.clear();
        assert!(history.entries().is_empty());
    }

    #[test]
    fn picker_label_is_single_line_safe_and_bounded_without_changing_sql() {
        assert_eq!(history_label(" \r\n SELECT\t'🐈\u{202e}'\r\n FROM cats"), "SELECT '🐈�'…");
        assert_eq!(history_label("SELECT '茶'\r\n  "), "SELECT '茶'");
        assert_eq!(history_label(&"🐈".repeat(MAX_LABEL_CHARS + 1)), format!("{}…", "🐈".repeat(MAX_LABEL_CHARS - 1)));
    }
}
