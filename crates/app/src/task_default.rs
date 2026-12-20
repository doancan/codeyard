//! "Tasks: Configure Default Build Task" / "… Test Task": one entry of a task file becomes its group's default, written in
//! place so the file's comments, order and layout stay as they were.

use std::ops::Range;

use serde_json::Value;

use crate::settings::{Seg, array_items, members, value_range};
use crate::workbench::tasks::{Grouping, TaskGroup, entry_label, grouping};

/// Why a task file was left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultError {
    /// The file is not a task list this editor reads (`[ … ]` or `{ "tasks": [ … ] }`), or not valid JSON with comments.
    Unreadable,
    /// No entry of the file has the label any more (the file changed since the tasks were listed).
    Missing,
    /// Several entries have the label: which one was chosen cannot be told.
    Ambiguous,
}

/// `text` with the entry labelled `label` the default task of `kind`, and every other default of `kind` in the file
/// turned into a plain member of the group. An entry that already is the default is left as it is.
pub fn make_default(text: &str, label: &str, kind: TaskGroup) -> Result<String, DefaultError> {
    rewrite(text, Some(label), kind)
}

/// `text` with no default task of `kind`: each one stays in the group as a plain member.
pub fn clear_default(text: &str, kind: TaskGroup) -> Result<String, DefaultError> {
    rewrite(text, None, kind)
}

fn rewrite(text: &str, label: Option<&str>, kind: TaskGroup) -> Result<String, DefaultError> {
    if serde_json::from_str::<Value>(&theme::themes::strip_jsonc(text)).is_err() {
        return Err(DefaultError::Unreadable);
    }
    let entries = entries(text).ok_or(DefaultError::Unreadable)?;
    let default = Some(Grouping { kind, is_default: true });
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut target = None;
    for range in entries {
        let Ok(entry) = serde_json::from_str::<Value>(&theme::themes::strip_jsonc(&text[range.clone()])) else {
            return Err(DefaultError::Unreadable);
        };
        let is_default = grouping(&entry["group"]) == default;
        if label.is_some() && entry_label(&entry).as_deref() == label {
            if target.is_some() {
                return Err(DefaultError::Ambiguous);
            }
            target = Some(range.clone());
            if !is_default {
                edits.push(set_group(text, range, kind).ok_or(DefaultError::Unreadable)?);
            }
        } else if is_default {
            let group = member(text, range, "group").ok_or(DefaultError::Unreadable)?;
            edits.push((group, quoted(kind.name())));
        }
    }
    if label.is_some() && target.is_none() {
        return Err(DefaultError::Missing);
    }
    let mut out = text.to_string();
    edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, replacement) in edits {
        out.replace_range(range, &replacement);
    }
    Ok(out)
}

/// The value ranges of the file's task entries: the list itself, or the `tasks` list of an object.
fn entries(text: &str) -> Option<Vec<Range<usize>>> {
    let root = value_range(text, &[])?;
    array_items(text, root).or_else(|| array_items(text, value_range(text, &[Seg::Key("tasks")])?))
}

/// The value range of the object member `key` (the last one, as a JSON parser reads it).
fn member(text: &str, object: Range<usize>, key: &str) -> Option<Range<usize>> {
    members(text, object)?.into_iter().rev().find(|(k, _)| k == key).map(|(_, value)| value)
}

fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a string serializes")
}

/// The edit that makes the entry at `entry` the default of `kind`: its `group` replaced, or a `group` member put before
/// the first member (on a line of its own when the entry spreads over lines), so no comma needs moving.
fn set_group(text: &str, entry: Range<usize>, kind: TaskGroup) -> Option<(Range<usize>, String)> {
    let value = format!("{{ \"kind\": {}, \"isDefault\": true }}", quoted(kind.name()));
    if let Some(group) = member(text, entry.clone(), "group") {
        return Some((group, value));
    }
    let first = crate::settings::skip_trivia(text.as_bytes(), entry.start + 1);
    if text.as_bytes().get(first) != Some(&b'"') || first >= entry.end {
        return None;
    }
    let line_start = text[..first].rfind('\n').map_or(0, |i| i + 1);
    let indent = &text[line_start..first];
    if line_start > entry.start && indent.chars().all(|c| c == ' ' || c == '\t') {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        Some((line_start..line_start, format!("{indent}\"group\": {value},{newline}")))
    } else {
        Some((first..first, format!("\"group\": {value}, ")))
    }
}

#[cfg(test)]
#[path = "task_default_tests.rs"]
mod tests;
