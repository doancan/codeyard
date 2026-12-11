use std::cmp::Ordering;
use std::collections::VecDeque;
use std::fmt;

use codeyard_extension::prelude::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::driver::{Cell, CellKind, Grid};
use crate::page_rows::matching_rows_literal;
use crate::query_library::{MAX_NAME_CHARS, validate_name};

pub(crate) const MAX_TABS: usize = 6;
const MAX_RECENTLY_CLOSED_TABS: usize = 6;
pub(crate) const EDITOR_LIMIT: usize = 4096;
pub(crate) const MAX_RESULT_FILTER_CHARS: usize = 256;
pub(crate) const MAX_PREVIEW_SORT_KEYS: usize = 5;
pub(crate) const MAX_PREVIEW_FILTERS: usize = 5;
pub(crate) const MAX_PREVIEW_FILTER_TERM_CHARS: usize = 256;
const MAX_RECOVERY_NEXT_TAB_ID: u64 = u32::MAX as u64;

pub(crate) fn editor_compatible(sql: &str) -> bool {
    sql.chars().count() <= EDITOR_LIMIT && !sql.chars().any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
}

#[derive(Debug)]
pub(crate) struct QueryTab {
    pub id: u64,
    pub title: String,
    pub draft: String,
    draft_before_format: Option<String>,
    pub(crate) editor_collapsed: bool,
    editor_revision: u64,
    pub result: Option<QueryResult>,
    pub(crate) result_filter: String,
    result_find_open: bool,
    pub(crate) result_filters: Vec<PreviewFilter>,
    pub(crate) result_sort: Vec<PreviewSort>,
    result_columns: Option<Vec<usize>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PreviewSort {
    pub column: usize,
    pub descending: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PreviewFilter {
    pub column: usize,
    pub operator: PreviewFilterOperator,
    pub term: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PreviewFilterOperator {
    Contains,
    Equals,
    NotEquals,
    GreaterThan,
    GreaterOrEqual,
    LessThan,
    LessOrEqual,
    IsNull,
    IsNotNull,
}

impl PreviewFilterOperator {
    pub(crate) const ALL: [Self; 9] = [
        Self::Contains,
        Self::Equals,
        Self::NotEquals,
        Self::GreaterThan,
        Self::GreaterOrEqual,
        Self::LessThan,
        Self::LessOrEqual,
        Self::IsNull,
        Self::IsNotNull,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Contains => "Contains",
            Self::Equals => "Equals",
            Self::NotEquals => "Does not equal",
            Self::GreaterThan => "Greater than",
            Self::GreaterOrEqual => "Greater than or equal",
            Self::LessThan => "Less than",
            Self::LessOrEqual => "Less than or equal",
            Self::IsNull => "Is NULL",
            Self::IsNotNull => "Is not NULL",
        }
    }

    pub(crate) const fn needs_term(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
    }

    pub(crate) fn validate_term(self, term: Option<&str>) -> Result<()> {
        self.matcher(term).map(drop)
    }

    fn matcher(self, term: Option<&str>) -> Result<PreviewMatch> {
        let invalid_term = || Error::Invalid("The filter value does not match its operator.".into());
        if !self.needs_term() {
            return if term.is_none() { Ok(PreviewMatch::Null(self == Self::IsNull)) } else { Err(invalid_term()) };
        }
        let term = term.ok_or_else(invalid_term)?;
        if term.chars().take(MAX_PREVIEW_FILTER_TERM_CHARS + 1).count() > MAX_PREVIEW_FILTER_TERM_CHARS || term.chars().any(char::is_control) {
            return Err(Error::Invalid(format!("Enter up to {MAX_PREVIEW_FILTER_TERM_CHARS} printable characters.")));
        }
        match self {
            Self::Contains if term.trim().is_empty() => Err(Error::Invalid("Enter text for Contains.".into())),
            Self::Contains => Ok(PreviewMatch::Contains(term.to_lowercase())),
            Self::Equals | Self::NotEquals => Ok(PreviewMatch::Text(term.to_lowercase(), self == Self::Equals)),
            Self::GreaterThan | Self::GreaterOrEqual | Self::LessThan | Self::LessOrEqual => PreviewDecimal::parse(term.trim())
                .map(|number| PreviewMatch::Number(number, self))
                .ok_or_else(|| Error::Invalid("Enter a decimal number for this filter.".into())),
            Self::IsNull | Self::IsNotNull => Err(invalid_term()),
        }
    }
}

enum PreviewMatch {
    Contains(String),
    Text(String, bool),
    Number(PreviewDecimal, PreviewFilterOperator),
    Null(bool),
}

impl PreviewMatch {
    fn matches(&self, cell: Option<&Cell>) -> bool {
        let Some(cell) = cell else { return false };
        match self {
            Self::Contains(term) => {
                matches!(cell.kind, CellKind::Text | CellKind::Truncated) && crate::view::grid_cell_text(cell).to_lowercase().contains(term)
            }
            Self::Text(term, equal) => cell.kind == CellKind::Text && (cell.text.to_lowercase() == *term) == *equal,
            Self::Number(term, operator) => {
                cell.kind == CellKind::Text
                    && PreviewDecimal::parse(&cell.text).is_some_and(|value| {
                        let ordering = value.compare(term);
                        match operator {
                            PreviewFilterOperator::GreaterThan => ordering.is_gt(),
                            PreviewFilterOperator::GreaterOrEqual => ordering.is_ge(),
                            PreviewFilterOperator::LessThan => ordering.is_lt(),
                            PreviewFilterOperator::LessOrEqual => ordering.is_le(),
                            _ => false,
                        }
                    })
            }
            Self::Null(is_null) => (cell.kind == CellKind::Null) == *is_null,
        }
    }
}

impl QueryTab {
    pub(crate) fn editor_key(&self, generation: u64) -> String {
        let key = format!("sql-input-{generation}-{}", self.id);
        if self.editor_revision == 0 { key } else { format!("{key}-{}", self.editor_revision) }
    }

    pub(crate) fn accepts_editor_input(&self, editor_revision: u64) -> bool {
        !self.editor_collapsed && self.editor_revision == editor_revision
    }

    pub(crate) fn toggle_editor(&mut self) -> bool {
        if self.result.is_none() {
            return false;
        }
        self.editor_collapsed = !self.editor_collapsed;
        if self.editor_collapsed {
            self.editor_revision = self.editor_revision.wrapping_add(1).max(1);
        }
        true
    }

    pub(crate) fn set_draft(&mut self, draft: String) {
        if self.draft != draft {
            self.draft = draft;
            self.draft_before_format = None;
        }
    }

    pub(crate) fn apply_format(&mut self, formatted: String) {
        self.draft_before_format = Some(std::mem::replace(&mut self.draft, formatted));
    }

    pub(crate) fn can_restore_format(&self) -> bool {
        self.draft_before_format.is_some()
    }

    pub(crate) fn restore_format(&mut self) -> bool {
        let Some(original) = self.draft_before_format.take() else { return false };
        self.draft = original;
        true
    }

    pub(crate) fn filter_key(&self, generation: u64) -> String {
        format!("query-result-filter-{generation}-{}", self.id)
    }

    pub(crate) fn has_result_find(&self) -> bool {
        self.result_find_open || !self.result_filter.is_empty()
    }

    pub(crate) fn toggle_result_find(&mut self) {
        self.result_find_open = !self.has_result_find();
        if !self.result_find_open {
            self.result_filter.clear();
        }
    }

    pub(crate) fn result_columns(&self) -> Option<&[usize]> {
        self.result_columns.as_deref()
    }

    pub(crate) fn set_result_columns(&mut self, mut selected: Vec<usize>) -> bool {
        let Some(result) = &self.result else { return false };
        let width = result.grid.columns.len();
        if selected.is_empty() || selected.iter().any(|&column| column >= width) {
            return false;
        }
        selected.sort_unstable();
        selected.dedup();
        let columns = (selected.len() < width).then_some(selected);
        if columns == self.result_columns {
            return false;
        }
        if let Some(visible) = &columns {
            self.result_sort.retain(|sort| visible.binary_search(&sort.column).is_ok());
            self.result_filters.retain(|filter| visible.binary_search(&filter.column).is_ok());
        }
        self.result_columns = columns;
        true
    }

    pub(crate) fn reset_result_columns(&mut self) -> bool {
        self.result_columns.take().is_some()
    }

    pub(crate) fn filtered_rows(&self) -> Option<Vec<usize>> {
        let result = self.result.as_ref()?;
        let searched = matching_rows_literal(&result.grid, self.result_columns(), &self.result_filter);
        if result.mode != QueryMode::Run || self.result_filters.is_empty() {
            return searched;
        }
        let filters = self
            .result_filters
            .iter()
            .take(MAX_PREVIEW_FILTERS)
            .filter(|filter| {
                filter.column < result.grid.columns.len() && self.result_columns().is_none_or(|visible| visible.binary_search(&filter.column).is_ok())
            })
            .map(|filter| Ok((filter.column, filter.operator.matcher(filter.term.as_deref())?)))
            .collect::<Result<Vec<_>>>();
        let Ok(filters) = filters else { return Some(Vec::new()) };
        if filters.is_empty() {
            return searched;
        }
        let mut rows = searched.unwrap_or_else(|| (0..result.grid.rows.len()).collect());
        rows.retain(|&index| {
            let row = &result.grid.rows[index];
            filters.iter().all(|(column, matcher)| matcher.matches(row.get(*column)))
        });
        Some(rows)
    }

    pub(crate) fn displayed_rows(&self) -> Option<Vec<usize>> {
        let result = self.result.as_ref()?;
        let filtered = self.filtered_rows();
        let mut sorts = self
            .result_sort
            .iter()
            .take(MAX_PREVIEW_SORT_KEYS)
            .rev()
            .filter(|sort| {
                result.mode == QueryMode::Run
                    && sort.column < result.grid.columns.len()
                    && self.result_columns().is_none_or(|visible| visible.binary_search(&sort.column).is_ok())
            })
            .peekable();
        if sorts.peek().is_none() {
            return filtered;
        }
        let mut rows = filtered.unwrap_or_else(|| (0..result.grid.rows.len()).collect());
        // Each pass is stable. Sort from the lowest to highest priority so
        // earlier keys dominate and rows tied on all keys keep their original order.
        for sort in sorts {
            sort_preview_column(&mut rows, &result.grid, *sort);
        }
        Some(rows)
    }
}

fn sort_preview_column(rows: &mut [usize], grid: &Grid, sort: PreviewSort) {
    let cells = grid.rows.iter().map(|row| row.get(sort.column).filter(|cell| cell.kind != CellKind::Null));
    // Check the whole loaded column so a filter cannot change its comparison type.
    let numeric_keys = cells
        .clone()
        .map(|cell| match cell {
            None => Some(None),
            Some(cell) if cell.kind == CellKind::Text => PreviewDecimal::parse(&cell.text).map(Some),
            Some(_) => None,
        })
        .collect::<Option<Vec<_>>>();
    if let Some(keys) = numeric_keys {
        sort_rows(rows, &keys, sort.descending, PreviewDecimal::compare);
    } else {
        let keys: Vec<_> = cells.map(|cell| cell.map(|cell| crate::view::grid_cell_text(cell).to_lowercase())).collect();
        sort_rows(rows, &keys, sort.descending, String::cmp);
    }
}

fn sort_rows<T>(rows: &mut [usize], keys: &[Option<T>], descending: bool, compare: impl Fn(&T, &T) -> Ordering) {
    rows.sort_by(|&left, &right| match (&keys[left], &keys[right]) {
        (Some(left), Some(right)) if descending => compare(right, left),
        (Some(left), Some(right)) => compare(left, right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    });
}

struct PreviewDecimal {
    sign: i8,
    magnitude: i64,
    digits: Vec<u8>,
}

impl PreviewDecimal {
    fn parse(value: &str) -> Option<Self> {
        let (sign, value) = match value.as_bytes().first() {
            Some(b'-') => (-1, &value[1..]),
            Some(b'+') => (1, &value[1..]),
            _ => (1, value),
        };
        let (mantissa, exponent) = match value.split_once(['e', 'E']) {
            Some((mantissa, exponent)) => (mantissa, i64::from(exponent.parse::<i32>().ok()?)),
            None => (value, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if (whole.is_empty() && fraction.is_empty()) || !whole.bytes().chain(fraction.bytes()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        let mut digits: Vec<_> = whole.bytes().chain(fraction.bytes()).collect();
        let Some(first) = digits.iter().position(|&digit| digit != b'0') else {
            return Some(Self { sign: 0, magnitude: 0, digits: Vec::new() });
        };
        let last = digits.iter().rposition(|&digit| digit != b'0')?;
        // Magnitude is the position of the decimal point relative to the first significant digit.
        let magnitude = exponent + whole.len() as i64 - first as i64;
        digits.truncate(last + 1);
        digits.drain(..first);
        Some(Self { sign, magnitude, digits })
    }

    fn compare(&self, other: &Self) -> Ordering {
        self.sign.cmp(&other.sign).then_with(|| {
            let magnitude = self.magnitude.cmp(&other.magnitude).then_with(|| self.digits.cmp(&other.digits));
            if self.sign < 0 { magnitude.reverse() } else { magnitude }
        })
    }
}

#[derive(Debug)]
pub(crate) struct QueryResult {
    pub mode: QueryMode,
    pub statement: String,
    pub origin: QueryOrigin,
    pub parameter_names: Vec<String>,
    pub elapsed_ms: Option<u64>,
    pub grid: Grid,
}

impl QueryResult {
    pub(crate) fn matches_draft(&self, draft: &str) -> bool {
        let submitted = match &self.origin {
            QueryOrigin::Statement => &self.statement,
            QueryOrigin::Selection(original) | QueryOrigin::Cursor(original) => original,
        };
        submitted == draft
    }
}

#[derive(Debug)]
pub(crate) enum QueryOrigin {
    Statement,
    Selection(String),
    Cursor(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QueryMode {
    Run,
    Explain,
}

impl QueryMode {
    pub fn operation(self) -> &'static str {
        match self {
            Self::Run => "query",
            Self::Explain => "explain",
        }
    }
}

#[derive(Debug)]
pub(crate) struct QueryTabs {
    pub tabs: Vec<QueryTab>,
    active: usize,
    next_id: u64,
    recently_closed: VecDeque<ClosedDraft>,
    close_placeholder: Option<u64>,
}

#[derive(Debug)]
struct ClosedDraft {
    position: usize,
    title: String,
    draft: String,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DraftSnapshot {
    tabs: Vec<DraftTab>,
    active_id: u64,
    next_id: u64,
}

#[derive(Clone, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct DraftTab {
    id: u64,
    title: String,
    draft: String,
}

impl fmt::Debug for DraftSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftSnapshot")
            .field("tab_count", &self.tabs.len())
            .field("active_id", &self.active_id)
            .field("next_id", &self.next_id)
            .finish_non_exhaustive()
    }
}

impl DraftSnapshot {
    pub(crate) fn validate(&self) -> Result<()> {
        let invalid = || Error::Invalid("The saved SQL draft tabs are invalid.".into());
        if !(1..=MAX_TABS).contains(&self.tabs.len()) || self.next_id > MAX_RECOVERY_NEXT_TAB_ID {
            return Err(invalid());
        }
        let mut previous = 0;
        let mut has_active_tab = false;
        for tab in &self.tabs {
            if tab.id <= previous || validate_name(&tab.title).ok() != Some(tab.title.as_str()) || !editor_compatible(&tab.draft) {
                return Err(invalid());
            }
            previous = tab.id;
            has_active_tab |= tab.id == self.active_id;
        }
        if !has_active_tab || self.next_id <= previous {
            return Err(invalid());
        }
        Ok(())
    }

    /// Restore the editor state from a validated snapshot.
    pub(crate) fn into_tabs(self) -> QueryTabs {
        let active = self.tabs.iter().position(|tab| tab.id == self.active_id).expect("validated SQL draft snapshot has its active tab");
        let tabs = self
            .tabs
            .into_iter()
            .map(|tab| QueryTab {
                id: tab.id,
                title: tab.title,
                draft: tab.draft,
                draft_before_format: None,
                editor_collapsed: false,
                editor_revision: 0,
                result: None,
                result_filter: String::new(),
                result_find_open: false,
                result_filters: Vec::new(),
                result_sort: Vec::new(),
                result_columns: None,
            })
            .collect();
        QueryTabs { tabs, active, next_id: self.next_id, recently_closed: VecDeque::new(), close_placeholder: None }
    }
}

impl Default for QueryTabs {
    fn default() -> Self {
        Self {
            tabs: vec![QueryTab {
                id: 1,
                title: "Query 1".into(),
                draft: String::new(),
                draft_before_format: None,
                editor_collapsed: false,
                editor_revision: 0,
                result: None,
                result_filter: String::new(),
                result_find_open: false,
                result_filters: Vec::new(),
                result_sort: Vec::new(),
                result_columns: None,
            }],
            active: 0,
            next_id: 2,
            recently_closed: VecDeque::new(),
            close_placeholder: None,
        }
    }
}

impl QueryTabs {
    pub fn active(&self) -> &QueryTab {
        &self.tabs[self.active]
    }

    pub fn active_mut(&mut self) -> &mut QueryTab {
        &mut self.tabs[self.active]
    }

    pub(crate) fn draft_snapshot(&self) -> Result<DraftSnapshot> {
        // Recovery snapshots from earlier versions require increasing IDs.
        // Assign the same IDs in visual order without changing live editor keys.
        let mut ids: Vec<_> = self.tabs.iter().map(|tab| tab.id).collect();
        ids.sort_unstable();
        let snapshot = DraftSnapshot {
            tabs: self.tabs.iter().zip(&ids).map(|(tab, &id)| DraftTab { id, title: tab.title.clone(), draft: tab.draft.clone() }).collect(),
            active_id: ids.get(self.active).copied().unwrap_or(0),
            next_id: self.next_id,
        };
        snapshot.validate()?;
        Ok(snapshot)
    }

    pub fn check_can_open(&self) -> Result<()> {
        if self.tabs.len() >= MAX_TABS {
            return Err(Error::Invalid(format!("Close a query tab before opening more than {MAX_TABS}.")));
        }
        if self.next_id == 0 || self.next_id >= MAX_RECOVERY_NEXT_TAB_ID {
            return Err(Error::Invalid("No further SQL tab identifiers are available.".into()));
        }
        Ok(())
    }

    pub fn new_tab(&mut self, title: Option<String>, draft: String) -> Result<()> {
        self.check_can_open()?;
        self.insert_tab(self.tabs.len(), title, draft);
        Ok(())
    }

    fn insert_tab(&mut self, position: usize, title: Option<String>, draft: String) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.insert(
            position,
            QueryTab {
                id,
                title: title.unwrap_or_else(|| format!("Query {id}")),
                draft,
                draft_before_format: None,
                editor_collapsed: false,
                editor_revision: 0,
                result: None,
                result_filter: String::new(),
                result_find_open: false,
                result_filters: Vec::new(),
                result_sort: Vec::new(),
                result_columns: None,
            },
        );
        self.active = position;
    }

    pub fn rename_active(&mut self, name: &str) -> Result<()> {
        let name = validate_name(name)?;
        if self.close_placeholder == Some(self.active().id) && self.active().title != name {
            self.close_placeholder = None;
        }
        self.active_mut().title = name.into();
        Ok(())
    }

    pub fn duplicate_active(&mut self) -> Result<()> {
        self.check_can_open()?;
        let tab = self.active();
        if !editor_compatible(&tab.draft) {
            return Err(Error::Invalid("Only drafts that fit the SQL editor can be duplicated.".into()));
        }
        let title: String = "Copy of ".chars().chain(tab.title.trim().chars()).filter(|ch| !ch.is_control()).take(MAX_NAME_CHARS).collect();
        self.new_tab(Some(validate_name(&title)?.into()), tab.draft.clone())
    }

    pub fn select(&mut self, id: u64) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
            self.active = index;
        }
    }

    pub fn edit(&mut self, id: u64, draft: String) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return false };
        if self.close_placeholder == Some(id) && tab.draft != draft {
            self.close_placeholder = None;
        }
        let was_current = tab.result.as_ref().is_some_and(|result| result.matches_draft(&tab.draft));
        tab.set_draft(draft);
        let now_current = tab.result.as_ref().is_some_and(|result| result.matches_draft(&tab.draft));
        was_current != now_current
    }

    pub(crate) fn accepts_editor_input(&self, id: u64, editor_revision: u64) -> bool {
        self.tabs.iter().any(|tab| tab.id == id && tab.accepts_editor_input(editor_revision))
    }

    pub(crate) fn can_move_left(&self) -> bool {
        self.active > 0
    }

    pub(crate) fn can_move_right(&self) -> bool {
        self.active + 1 < self.tabs.len()
    }

    pub(crate) fn move_left(&mut self) -> bool {
        if !self.can_move_left() {
            return false;
        }
        self.tabs.swap(self.active, self.active - 1);
        self.active -= 1;
        true
    }

    pub(crate) fn move_right(&mut self) -> bool {
        if !self.can_move_right() {
            return false;
        }
        self.tabs.swap(self.active, self.active + 1);
        self.active += 1;
        true
    }

    pub fn close_active(&mut self) -> Result<()> {
        let closing = self.active;
        if self.tabs.len() == 1 {
            self.new_tab(None, String::new())?;
            self.close_placeholder = Some(self.active().id);
        } else if self.close_placeholder == Some(self.active().id) {
            self.close_placeholder = None;
        }
        let closed = self.tabs.remove(closing);
        if !closed.draft.trim().is_empty() && editor_compatible(&closed.draft) && validate_name(&closed.title).ok() == Some(closed.title.as_str()) {
            if self.recently_closed.len() == MAX_RECENTLY_CLOSED_TABS {
                self.recently_closed.pop_front();
            }
            self.recently_closed.push_back(ClosedDraft { position: closing, title: closed.title, draft: closed.draft });
        }
        self.active = closing.min(self.tabs.len() - 1);
        Ok(())
    }

    /// Close the tab `id`. Closing another tab than the active one keeps the active tab active.
    pub fn close(&mut self, id: u64) -> Result<()> {
        let active = self.active().id;
        self.select(id);
        self.close_active()?;
        if active != id {
            self.select(active);
        }
        Ok(())
    }

    pub(crate) fn can_reopen_closed(&self) -> bool {
        !self.recently_closed.is_empty() && self.check_can_open().is_ok()
    }

    pub(crate) fn reopen_closed(&mut self) -> Result<bool> {
        if self.recently_closed.is_empty() {
            return Ok(false);
        }
        self.check_can_open()?;
        let tab = self.active();
        if self.tabs.len() == 1
            && self.close_placeholder == Some(tab.id)
            && tab.draft.is_empty()
            && tab.result.is_none()
            && tab.result_filter.is_empty()
            && tab.result_filters.is_empty()
            && tab.result_sort.is_empty()
            && tab.result_columns.is_none()
            && tab.title == format!("Query {}", tab.id)
        {
            self.tabs.clear();
            self.close_placeholder = None;
        }
        let closed = self.recently_closed.pop_back().expect("checked recent draft history is nonempty");
        self.insert_tab(closed.position.min(self.tabs.len()), Some(closed.title), closed.draft);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use codeyard_extension::prelude::json;

    use super::*;

    #[test]
    fn draft_snapshot_restores_tabs_and_active_identity_without_result_state() {
        let mut tabs = QueryTabs::default();
        let draft = "\tSELECT {{parameter}}, 'İstanbul';\r\n ";
        tabs.active_mut().draft = draft.into();
        tabs.new_tab(None, "closed tab".into()).unwrap();
        tabs.new_tab(Some("Weekly report".into()), " \t\n".into()).unwrap();
        tabs.select(2);
        tabs.close_active().unwrap();
        assert_eq!(tabs.active().id, 3);
        let tab = tabs.active_mut();
        tab.result_filter = "private filter".into();
        tab.result_sort = vec![PreviewSort { column: 0, descending: true }];
        tab.result = Some(QueryResult {
            mode: QueryMode::Run,
            statement: "private result statement".into(),
            origin: QueryOrigin::Selection("private original selection draft".into()),
            parameter_names: vec!["private result parameter".into()],
            elapsed_ms: Some(12),
            grid: Grid {
                columns: vec!["private column".into()],
                rows: vec![vec![Cell { kind: CellKind::Text, text: "private result value".into() }]],
                more_rows: false,
                hidden_columns: 0,
            },
        });
        tab.toggle_editor();
        assert!(tab.editor_collapsed);

        let snapshot = tabs.draft_snapshot().unwrap();
        assert!(!format!("{snapshot:?}").contains("İstanbul"));
        let wire = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(wire, json!({"active_id":3,"next_id":4,"tabs":[{"id":1,"title":"Query 1","draft":draft},{"id":3,"title":"Weekly report","draft":" \t\n"}]}));
        let decoded: DraftSnapshot = serde_json::from_value(wire).unwrap();
        assert_eq!(decoded, snapshot);
        decoded.validate().unwrap();
        let mut restored = decoded.into_tabs();
        assert_eq!(restored.active().id, 3);
        assert_eq!(restored.tabs[0].draft, draft);
        assert_eq!(restored.active().draft, " \t\n");
        assert!(restored.tabs.iter().all(|tab| !tab.editor_collapsed
            && tab.editor_revision == 0
            && tab.result.is_none()
            && tab.result_filter.is_empty()
            && tab.result_sort.is_empty()));
        restored.new_tab(None, String::new()).unwrap();
        assert_eq!((restored.active().id, restored.active().title.as_str()), (4, "Query 4"));
    }

    #[test]
    fn draft_snapshot_rejects_invalid_ids_unknown_fields_and_incompatible_sql() {
        let snapshot = QueryTabs::default().draft_snapshot().unwrap();
        let source = serde_json::to_value(&snapshot).unwrap();
        for (field, value) in [("id", json!(0)), ("title", json!(" ")), ("title", json!("W".repeat(81))), ("draft", json!("SELECT\0 1"))] {
            let mut invalid = source.clone();
            invalid["tabs"][0][field] = value;
            assert!(serde_json::from_value::<DraftSnapshot>(invalid).unwrap().validate().is_err(), "accepted invalid tab field {field}");
        }
        for (field, value) in [("active_id", json!(9)), ("next_id", json!(1)), ("next_id", json!(u64::MAX - 1)), ("tabs", json!([]))] {
            let mut invalid = source.clone();
            invalid[field] = value;
            assert!(serde_json::from_value::<DraftSnapshot>(invalid).unwrap().validate().is_err(), "accepted invalid snapshot field {field}");
        }
        let mut invalid = source.clone();
        invalid["tabs"][0]["result"] = json!({});
        assert!(serde_json::from_value::<DraftSnapshot>(invalid).is_err());
        let mut invalid = source;
        invalid["parameter_values"] = json!({});
        assert!(serde_json::from_value::<DraftSnapshot>(invalid).is_err());

        let mut tabs = QueryTabs::default();
        tabs.new_tab(None, "🙂".repeat(EDITOR_LIMIT)).unwrap();
        assert!(tabs.draft_snapshot().is_ok());
        tabs.active_mut().draft.push('!');
        assert!(tabs.draft_snapshot().is_err());
        tabs.active_mut().draft.clear();
        tabs.active_mut().id = tabs.tabs[0].id;
        assert!(tabs.draft_snapshot().is_err());
    }

    #[test]
    fn exhausted_tab_id_does_not_discard_last_draft() {
        let mut tabs = QueryTabs { next_id: u64::MAX, ..QueryTabs::default() };
        tabs.active_mut().draft = "SELECT 1".into();
        assert!(tabs.new_tab(None, String::new()).is_err());
        assert!(tabs.close_active().is_err());
        assert_eq!(tabs.active().draft, "SELECT 1");
    }

    #[test]
    fn moving_a_tab_keeps_live_identity_and_recovers_the_visual_order() {
        let mut tabs = query_preview(Vec::new());
        tabs.rename_active("Original").unwrap();
        tabs.active_mut().draft = "SELECT 1".into();
        tabs.active_mut().result_filter = "kept filter".into();
        tabs.active_mut().result_sort = vec![PreviewSort { column: 0, descending: true }];
        tabs.new_tab(Some("Second".into()), "SELECT 2".into()).unwrap();
        assert!(tabs.can_move_left() && !tabs.can_move_right());
        assert!(!tabs.move_right());
        tabs.select(1);
        assert!(!tabs.can_move_left() && tabs.can_move_right());
        assert!(!tabs.move_left());
        assert!(tabs.move_right());
        assert_eq!(tabs.active().id, 1);
        assert!(tabs.active().result.is_some());
        assert_eq!(tabs.active().result_filter, "kept filter");
        assert_eq!(tabs.active().result_sort, vec![PreviewSort { column: 0, descending: true }]);
        assert!(tabs.move_left() && tabs.move_right());

        let snapshot = tabs.draft_snapshot().unwrap();
        assert_eq!(tabs.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(
            serde_json::to_value(&snapshot).unwrap(),
            json!({"active_id":2,"next_id":3,"tabs":[{"id":1,"title":"Second","draft":"SELECT 2"},{"id":2,"title":"Original","draft":"SELECT 1"}]})
        );
        let restored = snapshot.into_tabs();
        assert_eq!(restored.tabs[0].title, "Second");
        assert_eq!(restored.active().title, "Original");
        assert_eq!(restored.active().draft, "SELECT 1");
        assert!(restored.active().result.is_none());
    }

    #[test]
    fn reopening_recent_drafts_is_lifo_and_restores_position_with_a_fresh_identity() {
        let mut tabs = QueryTabs::default();
        assert!(!tabs.reopen_closed().unwrap());
        tabs.new_tab(Some("Second".into()), "SELECT 2".into()).unwrap();
        tabs.new_tab(Some("Third".into()), "SELECT {{x}}".into()).unwrap();
        tabs.active_mut().result = query_preview(Vec::new()).active_mut().result.take();
        tabs.active_mut().result_filter = "old result filter".into();
        tabs.select(2);
        tabs.close_active().unwrap();
        tabs.close_active().unwrap();
        assert_eq!(tabs.tabs.len(), 1);

        let saved = tabs.draft_snapshot().unwrap();
        assert!(!format!("{:?}", serde_json::to_value(&saved).unwrap()).contains("Third"));
        assert!(!saved.into_tabs().can_reopen_closed());
        assert!(tabs.reopen_closed().unwrap());
        assert_eq!((tabs.active().id, tabs.active().title.as_str(), tabs.active().draft.as_str()), (4, "Third", "SELECT {{x}}"));
        assert!(tabs.active().result.is_none() && tabs.active().result_filter.is_empty());
        assert!(tabs.reopen_closed().unwrap());
        assert_eq!((tabs.active().id, tabs.active().title.as_str()), (5, "Second"));
        assert_eq!(tabs.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(), [1, 5, 4]);
        assert!(!tabs.can_reopen_closed());
    }

    #[test]
    fn recent_drafts_are_bounded_and_capacity_failure_does_not_drop_one() {
        let mut tabs = QueryTabs::default();
        for i in 0..MAX_RECENTLY_CLOSED_TABS + 2 {
            tabs.active_mut().draft = format!("SELECT {i}");
            tabs.close_active().unwrap();
        }
        assert_eq!(tabs.recently_closed.len(), MAX_RECENTLY_CLOSED_TABS);
        assert!(tabs.reopen_closed().unwrap());
        assert_eq!(tabs.tabs.len(), 1, "reuse the sole auto-created pristine placeholder");
        assert_eq!(tabs.active().draft, "SELECT 7");
        for _ in 1..MAX_TABS {
            tabs.new_tab(None, String::new()).unwrap();
        }
        assert!(!tabs.can_reopen_closed());
        assert!(tabs.reopen_closed().is_err());
        tabs.close_active().unwrap();
        assert!(tabs.reopen_closed().unwrap());
        assert_eq!(tabs.active().draft, "SELECT 6");
        assert_eq!(tabs.recently_closed.front().unwrap().draft, "SELECT 2");
    }

    #[test]
    fn edited_placeholder_is_preserved_after_undo_to_blank() {
        let mut tabs = QueryTabs::default();
        tabs.active_mut().draft = "SELECT 1".into();
        tabs.close_active().unwrap();
        let placeholder = tabs.active().id;
        tabs.edit(placeholder, "SELECT 2".into());
        tabs.edit(placeholder, String::new());
        assert!(tabs.reopen_closed().unwrap());
        assert_eq!(tabs.tabs.len(), 2);
        assert_eq!(tabs.active().draft, "SELECT 1");
        assert_eq!(tabs.tabs[1].id, placeholder);

        tabs.active_mut().draft = "\n\t ".into();
        tabs.close_active().unwrap();
        tabs.active_mut().draft = "SELECT\0 3".into();
        tabs.close_active().unwrap();
        assert!(!tabs.can_reopen_closed());
    }

    #[test]
    fn rename_and_duplicate_preserve_only_the_intended_tab_state() {
        let mut tabs = QueryTabs::default();
        let sql = "\tSELECT '{{literal}}', 'İstanbul';\r\n ";
        let tab = tabs.active_mut();
        tab.draft = sql.into();
        tab.result_filter = "private filter".into();
        tab.result_sort = vec![PreviewSort { column: 0, descending: true }];
        tab.result = Some(QueryResult {
            mode: QueryMode::Run,
            statement: sql.into(),
            origin: QueryOrigin::Statement,
            parameter_names: vec![],
            elapsed_ms: Some(5),
            grid: Grid { columns: vec![], rows: vec![], more_rows: false, hidden_columns: 0 },
        });
        assert!(tabs.rename_active("\n\t").is_err());
        assert!(tabs.rename_active("bad\u{7f}title").is_err());
        assert_eq!(tabs.active().title, "Query 1");

        let longest = "🙂".repeat(MAX_NAME_CHARS);
        tabs.rename_active(&format!("  {longest}\t")).unwrap();
        let original = tabs.active();
        assert_eq!((original.id, original.title.as_str(), original.draft.as_str()), (1, longest.as_str(), sql));
        assert_eq!(original.result_filter, "private filter");
        assert_eq!(original.result_sort, vec![PreviewSort { column: 0, descending: true }]);
        assert_eq!(original.result.as_ref().unwrap().elapsed_ms, Some(5));

        tabs.duplicate_active().unwrap();
        let duplicate = tabs.active();
        assert_eq!(duplicate.id, 2);
        assert_eq!(duplicate.title, format!("Copy of {}", "🙂".repeat(MAX_NAME_CHARS - "Copy of ".len())));
        assert_eq!(duplicate.draft, sql);
        assert!(duplicate.result.is_none() && duplicate.result_filter.is_empty() && duplicate.result_sort.is_empty());
        assert_eq!(tabs.tabs[0].title, longest);
        assert!(tabs.tabs[0].result.is_some());
        assert!(tabs.draft_snapshot().is_ok());
    }

    #[test]
    fn duplicate_obeys_editor_tab_limits_and_recoverable_tab_id_bound() {
        let mut tabs = QueryTabs::default();
        tabs.active_mut().draft = "SELECT\0 1".into();
        assert!(tabs.duplicate_active().is_err());
        assert_eq!(tabs.tabs.len(), 1);
        tabs.active_mut().draft = "SELECT 1".into();
        for _ in 1..MAX_TABS {
            tabs.duplicate_active().unwrap();
        }
        let full = tabs.draft_snapshot().unwrap();
        assert!(tabs.check_can_open().is_err());
        assert!(tabs.duplicate_active().is_err());
        assert_eq!(tabs.draft_snapshot().unwrap(), full);

        let mut tabs = QueryTabs { next_id: MAX_RECOVERY_NEXT_TAB_ID - 1, ..QueryTabs::default() };
        tabs.active_mut().draft = "SELECT 1".into();
        tabs.new_tab(None, "SELECT 2".into()).unwrap();
        assert_eq!(tabs.active().id, MAX_RECOVERY_NEXT_TAB_ID - 1);
        let mut restored = tabs.draft_snapshot().unwrap().into_tabs();
        assert!(restored.check_can_open().is_err());
        assert!(restored.duplicate_active().is_err());
        restored.close_active().unwrap();
        assert!(restored.close_active().is_err());
        assert_eq!(restored.active().draft, "SELECT 1");
    }

    #[test]
    fn result_filter_matches_literal_visible_text_without_reordering_rows() {
        let mut tabs = QueryTabs::default();
        let text = |text: String| Cell { kind: CellKind::Text, text };
        let tab = tabs.active_mut();
        tab.result_filter = "café".into();
        assert_eq!(tab.filtered_rows(), None);
        assert_eq!(tab.filter_key(123), "query-result-filter-123-1");
        tab.result = Some(QueryResult {
            mode: QueryMode::Run,
            statement: "SELECT ...".into(),
            origin: QueryOrigin::Statement,
            parameter_names: vec![],
            elapsed_ms: None,
            grid: Grid {
                columns: vec!["first".into(), "second".into()],
                rows: vec![
                    vec![text("100%_ CAFÉ".into()), text(format!("{}offscreen", "x".repeat(240)))],
                    vec![Cell { kind: CellKind::Null, text: String::new() }, Cell { kind: CellKind::Blob, text: "0a22".into() }],
                    vec![text("Café bar".into()), text("retained".into()), text("extra".into())],
                    vec![text("\u{1}visible".into())],
                ],
                more_rows: true,
                hidden_columns: 1,
            },
        });
        assert_eq!(tab.filtered_rows(), Some(vec![0, 2]));
        for (needle, expected) in [
            (" \t", None),
            ("%_", Some(vec![0])),
            ("CAFÉ ", Some(vec![2])),
            ("null", Some(vec![1])),
            ("blob · 0A", Some(vec![1])),
            ("�visible", Some(vec![3])),
            ("offscreen", Some(vec![])),
            ("extra", Some(vec![])),
            ("—", Some(vec![])),
        ] {
            tab.result_filter = needle.into();
            assert_eq!(tab.filtered_rows(), expected, "{needle:?}");
        }
        tab.result_filter = "CAFÉ".into();
        tabs.new_tab(None, String::new()).unwrap();
        assert!(tabs.active().result_filter.is_empty());
        tabs.select(1);
        assert_eq!(tabs.active().result_filter, "CAFÉ");
    }

    #[test]
    fn result_projection_filters_only_visible_physical_columns_and_clears_a_hidden_sort() {
        let mut tabs = query_preview(vec![
            vec![text("hidden match"), text("visible miss")],
            vec![text("hidden miss"), text("visible match")],
            vec![text("hidden match")],
            vec![text("hidden miss"), text("visible miss"), text("extra match")],
        ]);
        let tab = tabs.active_mut();
        // Equal labels are distinct columns, as in a JOIN that reuses an alias.
        tab.result.as_mut().unwrap().grid.columns = vec!["duplicate".into(), "duplicate".into()];
        tab.result_filter = "match".into();
        tab.result_sort = vec![PreviewSort { column: 0, descending: false }];
        assert_eq!(tab.filtered_rows(), Some(vec![0, 1, 2]));

        assert!(tab.set_result_columns(vec![1, 1]));
        assert_eq!(tab.result_columns(), Some(&[1][..]));
        assert!(tab.result_sort.is_empty());
        assert_eq!(tab.displayed_rows(), Some(vec![1]));
        assert!(!tab.set_result_columns(vec![1]));
        assert!(!tab.set_result_columns(vec![1, 2]));
        assert!(!tab.set_result_columns(vec![]));
        assert_eq!(tab.result_columns(), Some(&[1][..]));
        assert_eq!(tab.filtered_rows(), Some(vec![1]));

        tab.result_sort = vec![PreviewSort { column: 1, descending: true }];
        assert!(tab.reset_result_columns());
        assert!(!tab.reset_result_columns());
        assert_eq!(tab.result_sort, vec![PreviewSort { column: 1, descending: true }]);
        assert_eq!(tab.filtered_rows(), Some(vec![0, 1, 2]));
    }

    #[test]
    fn explain_projection_normalizes_visible_ordinals_and_is_session_only() {
        let mut tabs = QueryTabs::default();
        assert!(!tabs.active_mut().set_result_columns(vec![0]));
        let mut tabs = query_preview(vec![vec![text("hidden"), text("visible"), text("last")]]);
        let tab = tabs.active_mut();
        let result = tab.result.as_mut().unwrap();
        result.mode = QueryMode::Explain;
        result.grid.columns.push("third".into());
        assert!(tab.set_result_columns(vec![2, 1, 1]));
        assert_eq!(tab.result_columns(), Some(&[1, 2][..]));
        tab.result_filter = "hidden".into();
        assert_eq!(tab.filtered_rows(), Some(vec![]));
        assert!(tab.set_result_columns(vec![2, 0, 1, 0]));
        assert!(tab.result_columns().is_none());
        assert_eq!(tab.filtered_rows(), Some(vec![0]));
        assert!(!tab.set_result_columns(vec![0, 1, 2]));

        assert!(tab.set_result_columns(vec![1]));
        let restored = tabs.draft_snapshot().unwrap().into_tabs();
        assert!(restored.active().result_columns().is_none());
        tabs.duplicate_active().unwrap();
        assert!(tabs.active().result_columns().is_none());
        assert_eq!(tabs.tabs[0].result_columns(), Some(&[1][..]));
    }

    fn query_preview(rows: Vec<Vec<Cell>>) -> QueryTabs {
        let mut tabs = QueryTabs::default();
        tabs.active_mut().result = Some(QueryResult {
            mode: QueryMode::Run,
            statement: "SELECT ...".into(),
            origin: QueryOrigin::Statement,
            parameter_names: vec![],
            elapsed_ms: None,
            grid: Grid { columns: vec!["value".into(), "tag".into()], rows, more_rows: false, hidden_columns: 0 },
        });
        tabs
    }

    fn text(value: &str) -> Cell {
        Cell { kind: CellKind::Text, text: value.into() }
    }

    #[test]
    fn partial_result_freshness_tracks_the_original_editor_draft() {
        let original = "SELECT 1;\nSELECT 2;";
        let executed = "SELECT 2;";
        for origin in [QueryOrigin::Selection(original.into()), QueryOrigin::Cursor(original.into())] {
            let mut tabs = query_preview(vec![]);
            let tab = tabs.active_mut();
            tab.draft = original.into();
            let result = tab.result.as_mut().unwrap();
            result.statement = executed.into();
            result.origin = origin;

            assert!(!tabs.edit(1, original.into()));
            assert!(tabs.edit(1, executed.into()));
            assert!(!tabs.edit(1, "SELECT 3;".into()));
            assert!(tabs.edit(1, original.into()));
            assert_eq!(tabs.active().result.as_ref().unwrap().statement, executed);
        }
    }

    #[test]
    fn result_sort_compares_exact_decimals_and_keeps_ties_and_nulls_stable() {
        let mut tabs = query_preview(vec![
            vec![text("9007199254740992.2"), text("match")],
            vec![text("2.00"), text("match")],
            vec![],
            vec![text("-10.025")],
            vec![text("+20e-1")],
            vec![Cell { kind: CellKind::Null, text: String::new() }],
            vec![text("9007199254740992.1"), text("match")],
            vec![text("-.02")],
            vec![text("-0")],
        ]);
        let tab = tabs.active_mut();
        assert_eq!(tab.displayed_rows(), None);
        tab.result_sort = vec![PreviewSort { column: 0, descending: false }];
        assert_eq!(tab.displayed_rows(), Some(vec![3, 7, 8, 1, 4, 6, 0, 2, 5]));
        tab.result_sort = vec![PreviewSort { column: 0, descending: true }];
        assert_eq!(tab.displayed_rows(), Some(vec![0, 6, 1, 4, 8, 7, 3, 2, 5]));

        tab.result_filter = "match".into();
        assert_eq!(tab.filtered_rows(), Some(vec![0, 1, 6]));
        assert_eq!(tab.displayed_rows(), Some(vec![0, 6, 1]));
        tab.result_sort = vec![PreviewSort { column: 2, descending: true }];
        assert_eq!(tab.displayed_rows(), Some(vec![0, 1, 6]));
        tab.result.as_mut().unwrap().mode = QueryMode::Explain;
        tab.result_sort = vec![PreviewSort { column: 0, descending: true }];
        assert_eq!(tab.displayed_rows(), Some(vec![0, 1, 6]));
        tab.result_filter.clear();
        assert_eq!(tab.displayed_rows(), None);
    }

    #[test]
    fn result_sort_uses_case_insensitive_text_when_any_loaded_value_is_nonnumeric() {
        let mut tabs = query_preview(vec![
            vec![text("2"), text("match")],
            vec![text("10"), text("match")],
            vec![text("Zulu")],
            vec![text("alpha")],
            vec![text("ALPHA")],
            vec![Cell { kind: CellKind::Null, text: String::new() }],
        ]);
        let tab = tabs.active_mut();
        tab.result_sort = vec![PreviewSort { column: 0, descending: false }];
        assert_eq!(tab.displayed_rows(), Some(vec![1, 0, 3, 4, 2, 5]));
        tab.result_filter = "match".into();
        assert_eq!(tab.displayed_rows(), Some(vec![1, 0]));
        tab.result_filter.clear();
        tab.result_sort = vec![PreviewSort { column: 0, descending: true }];
        assert_eq!(tab.displayed_rows(), Some(vec![2, 3, 4, 0, 1, 5]));
    }

    #[test]
    fn multiple_preview_sort_keys_keep_priorities_and_physical_row_ties() {
        let null = Cell { kind: CellKind::Null, text: String::new() };
        let mut tabs = query_preview(vec![
            vec![text("A"), text("9007199254740992.1"), text("keep")],
            vec![text("a"), text("9007199254740992.2"), text("keep")],
            vec![text("A"), null.clone(), text("keep")],
            vec![text("B"), text("9007199254740992.3"), text("keep")],
            vec![text("a"), text("9007199254740992.20"), text("drop")],
            vec![null, text("9007199254740992.4"), text("keep")],
            vec![text("A"), text("9007199254740992.2"), text("keep")],
        ]);
        let tab = tabs.active_mut();
        tab.result.as_mut().unwrap().grid.columns.push("marker".into());
        let group = PreviewSort { column: 0, descending: false };
        let amount = PreviewSort { column: 1, descending: true };
        let marker = PreviewSort { column: 2, descending: false };
        tab.result_sort = vec![group, amount, marker];
        assert_eq!(tab.displayed_rows(), Some(vec![4, 1, 6, 0, 2, 3, 5]));

        tab.result_filter = "keep".into();
        assert_eq!(tab.displayed_rows(), Some(vec![1, 6, 0, 2, 3, 5]));
        assert!(tab.set_result_columns(vec![0, 2]));
        assert_eq!(tab.result_sort, [group, marker]);
        assert_eq!(tab.displayed_rows(), Some(vec![0, 1, 2, 6, 3, 5]));
        assert!(tab.reset_result_columns());
        assert_eq!(tab.result_sort, [group, marker]);
    }

    #[test]
    fn preview_column_filters_use_complete_values_and_exact_decimal_ranges() {
        use PreviewFilterOperator::*;

        let mut tabs = query_preview(vec![
            vec![text("2.00"), text("CAFÉ")],
            vec![text("2"), text("café")],
            vec![text("2.0000000000000000001"), text("Café suffix")],
            vec![Cell { kind: CellKind::Truncated, text: "2.33…".into() }, text("café")],
            vec![Cell { kind: CellKind::Blob, text: "32".into() }, text("café")],
            vec![Cell { kind: CellKind::Null, text: String::new() }, text("café")],
            vec![],
            vec![text(""), text("other")],
        ]);
        let tab = tabs.active_mut();
        let filter = |column, operator, term: Option<&str>| PreviewFilter { column, operator, term: term.map(str::to_owned) };
        for (operator, term, expected) in [
            (Equals, Some("2.00"), vec![0]),
            (Equals, Some(""), vec![7]),
            (NotEquals, Some("2.00"), vec![1, 2, 7]),
            (Contains, Some("2"), vec![0, 1, 2, 3]),
            (GreaterThan, Some(" 2e0 "), vec![2]),
            (GreaterOrEqual, Some("2.00"), vec![0, 1, 2]),
            (LessThan, Some("2.0000000000000000001"), vec![0, 1]),
            (LessOrEqual, Some("2.00"), vec![0, 1]),
            (IsNull, None, vec![5]),
            (IsNotNull, None, vec![0, 1, 2, 3, 4, 7]),
        ] {
            tab.result_filters = vec![filter(0, operator, term)];
            assert_eq!(tab.filtered_rows(), Some(expected), "{operator:?}");
        }
        let value = filter(0, GreaterThan, Some("2"));
        let tag = filter(1, Contains, Some("CAFÉ"));
        tab.result_filters = vec![value, tag.clone()];
        tab.result_filter = "suffix".into();
        assert_eq!(tab.displayed_rows(), Some(vec![2]));
        tab.result_filter.clear();
        assert!(tab.set_result_columns(vec![1]));
        assert_eq!(tab.result_filters, [tag]);
        assert_eq!(tab.displayed_rows(), Some(vec![0, 1, 2, 3, 4, 5]));

        let restored = tabs.draft_snapshot().unwrap().into_tabs();
        assert!(restored.active().result_filters.is_empty());
    }

    #[test]
    fn preview_column_filters_validate_terms_without_coercing_text() {
        use PreviewFilterOperator::*;

        assert!(Contains.validate_term(Some("  ")).is_err());
        assert!(Contains.validate_term(Some("cafÉ %_")).is_ok());
        assert!(Equals.validate_term(Some("")).is_ok());
        assert!(Equals.validate_term(Some(&"é".repeat(MAX_PREVIEW_FILTER_TERM_CHARS + 1))).is_err());
        assert!(Equals.validate_term(Some("\0")).is_err());
        for invalid in ["", "not a number", "1,000", "NaN", "1e1e2"] {
            assert!(LessThan.validate_term(Some(invalid)).is_err());
        }
        assert!(LessOrEqual.validate_term(Some(" -.025e3 ")).is_ok());
        assert!(IsNull.validate_term(None).is_ok());
        assert!(IsNull.validate_term(Some("")).is_err());
    }
}
