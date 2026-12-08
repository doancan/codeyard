//! Ordered table filters and sort priorities, with the native driver's wire format.

use codeyard_extension::prelude::{Context, Error, InputOptions, PickItem, PickOptions, Result};
use serde::{Deserialize, Serialize};

use crate::view;

const MAX_FILTERS: usize = 5;
const MAX_SORTS: usize = 5;
const MAX_TERM_BYTES: usize = 256;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Filter {
    pub column: String,
    pub operator: Operator,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
}

impl Filter {
    pub(crate) fn summary(&self) -> String {
        let column = view::label(&self.column);
        let operator = self.operator.label().to_lowercase();
        match self.term.as_deref() {
            Some(term) => {
                let term = if term.trim().is_empty() { term.to_owned() } else { view::label(term) };
                format!("{column} {operator} {term:?}")
            }
            None => format!("{column} {operator}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Operator {
    Contains,
    StartsWith,
    EndsWith,
    Equals,
    NotEquals,
    GreaterThan,
    GreaterOrEqual,
    LessThan,
    LessOrEqual,
    IsNull,
    IsNotNull,
}

impl Operator {
    const ALL: [Self; 11] = [
        Self::Contains,
        Self::StartsWith,
        Self::EndsWith,
        Self::Equals,
        Self::NotEquals,
        Self::GreaterThan,
        Self::GreaterOrEqual,
        Self::LessThan,
        Self::LessOrEqual,
        Self::IsNull,
        Self::IsNotNull,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Contains => "Contains",
            Self::StartsWith => "Starts with",
            Self::EndsWith => "Ends with",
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

    const fn needs_term(self) -> bool {
        !matches!(self, Self::IsNull | Self::IsNotNull)
    }

    const fn needs_nonempty_term(self) -> bool {
        matches!(self, Self::Contains | Self::StartsWith | Self::EndsWith | Self::GreaterThan | Self::GreaterOrEqual | Self::LessThan | Self::LessOrEqual)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Sort {
    pub column: String,
    pub direction: Direction,
}

impl Sort {
    pub(crate) fn summary(&self) -> String {
        format!("{} {}", view::label(&self.column), self.direction.label().to_lowercase())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Direction {
    Asc,
    Desc,
}

impl Direction {
    const ALL: [Self; 2] = [Self::Asc, Self::Desc];

    const fn label(self) -> &'static str {
        match self {
            Self::Asc => "Ascending",
            Self::Desc => "Descending",
        }
    }
}

/// Select one change to the ordered filter list. A dismissed picker leaves the list untouched.
pub(crate) async fn choose_filters(ctx: &Context, columns: &[String], current: &[Filter]) -> Result<Option<Vec<Filter>>> {
    let can_add = !columns.is_empty() && current.len() < MAX_FILTERS;
    let Some(change) = choose_change(ctx, "Filter rows", current.iter().map(Filter::summary), can_add).await? else { return Ok(None) };
    let mut next = current.to_vec();
    match change {
        Change::Set(index) => {
            let previous = index.map(|index| &current[index]);
            let Some(filter) = choose_filter(ctx, columns, previous).await? else { return Ok(None) };
            match index {
                Some(index) => next[index] = filter,
                None => next.push(filter),
            }
        }
        Change::Remove(index) => {
            next.remove(index);
        }
        Change::Clear => next.clear(),
    }
    Ok(Some(next))
}

/// Select one change to the sort priorities. The first item remains the primary sort.
pub(crate) async fn choose_sorts(ctx: &Context, columns: &[String], current: &[Sort]) -> Result<Option<Vec<Sort>>> {
    let can_add = current.len() < MAX_SORTS && columns.iter().any(|column| current.iter().all(|sort| sort.column != *column));
    let Some(change) = choose_change(ctx, "Sort rows", current.iter().map(Sort::summary), can_add).await? else { return Ok(None) };
    let mut next = current.to_vec();
    match change {
        Change::Set(index) => {
            let previous = index.map(|index| &current[index]);
            let available = columns
                .iter()
                .map(String::as_str)
                .filter(|column| current.iter().enumerate().all(|(position, sort)| Some(position) == index || sort.column != *column));
            let Some(column) = choose_column(ctx, "Sort column", available, previous.map(|sort| sort.column.as_str())).await? else { return Ok(None) };
            let Some(direction) = choose_option(ctx, "Sort direction", Direction::ALL, Direction::label, previous.map(|sort| sort.direction)).await? else {
                return Ok(None);
            };
            let sort = Sort { column: column.into(), direction };
            match index {
                Some(index) => next[index] = sort,
                None => next.push(sort),
            }
        }
        Change::Remove(index) => {
            next.remove(index);
        }
        Change::Clear => next.clear(),
    }
    Ok(Some(next))
}

async fn choose_filter(ctx: &Context, columns: &[String], previous: Option<&Filter>) -> Result<Option<Filter>> {
    let Some(column) = choose_column(ctx, "Filter column", columns.iter().map(String::as_str), previous.map(|filter| filter.column.as_str())).await? else {
        return Ok(None);
    };
    let Some(operator) = choose_option(ctx, "Filter operator", Operator::ALL, Operator::label, previous.map(|filter| filter.operator)).await? else {
        return Ok(None);
    };
    let term = if operator.needs_term() {
        let value = previous.filter(|filter| filter.column == column && filter.operator == operator).and_then(|filter| filter.term.clone());
        let options = InputOptions { prompt: Some(format!("Value for {}", view::label(column))), value, ..Default::default() };
        let Some(term) = ctx.input(options).await? else { return Ok(None) };
        validate_term(operator, &term)?;
        Some(term)
    } else {
        None
    };
    Ok(Some(Filter { column: column.into(), operator, term }))
}

fn validate_term(operator: Operator, term: &str) -> Result<()> {
    if term.len() > MAX_TERM_BYTES || term.contains('\0') {
        return Err(Error::Invalid(format!("Filter values can contain up to {MAX_TERM_BYTES} UTF-8 bytes and no NUL characters.")));
    }
    if term.is_empty() && operator.needs_nonempty_term() {
        return Err(Error::Invalid("Enter a value for this filter operator.".into()));
    }
    Ok(())
}

async fn choose_column<'a>(ctx: &Context, title: &str, columns: impl Iterator<Item = &'a str>, preferred: Option<&str>) -> Result<Option<&'a str>> {
    let columns: Vec<_> = columns.collect();
    if columns.is_empty() {
        return Ok(None);
    }
    let items = columns.iter().map(|&column| PickItem { label: view::label(column), picked: preferred == Some(column), ..Default::default() });
    let options = PickOptions { title: Some(title.into()), ..Default::default() };
    Ok(ctx.quick_pick(items, options).await?.and_then(|index| columns.get(index).copied()))
}

async fn choose_option<T: Copy + PartialEq>(
    ctx: &Context,
    title: &str,
    options: impl AsRef<[T]>,
    label: impl Fn(T) -> &'static str,
    preferred: Option<T>,
) -> Result<Option<T>> {
    let options = options.as_ref();
    let items = options.iter().map(|&option| PickItem { label: label(option).into(), picked: preferred == Some(option), ..Default::default() });
    let picker = PickOptions { title: Some(title.into()), ..Default::default() };
    Ok(ctx.quick_pick(items, picker).await?.and_then(|index| options.get(index).copied()))
}

enum Change {
    Set(Option<usize>),
    Remove(usize),
    Clear,
}

async fn choose_change(ctx: &Context, title: &str, entries: impl Iterator<Item = String>, can_add: bool) -> Result<Option<Change>> {
    let entries: Vec<_> = entries.collect();
    if entries.is_empty() {
        return Ok(can_add.then_some(Change::Set(None)));
    }

    let actions = ["Add", "Replace", "Remove", "Clear all"];
    let start = usize::from(!can_add);
    let options = PickOptions { title: Some(format!("{title} · {} active", entries.len())), ..Default::default() };
    let Some(index) = ctx.quick_pick(actions[start..].iter().copied(), options).await?.filter(|&index| index < actions.len() - start) else {
        return Ok(None);
    };
    match index + start {
        0 => Ok(Some(Change::Set(None))),
        1 | 2 => {
            let replace = index + start == 1;
            let title = if replace { "Choose an entry to replace" } else { "Choose an entry to remove" };
            let entry_count = entries.len();
            let options = PickOptions { title: Some(title.into()), ..Default::default() };
            let items = entries.into_iter().enumerate().map(|(position, entry)| format!("{}. {entry}", position + 1));
            Ok(ctx
                .quick_pick(items, options)
                .await?
                .filter(|&index| index < entry_count)
                .map(|index| if replace { Change::Set(Some(index)) } else { Change::Remove(index) }))
        }
        3 => Ok(Some(Change::Clear)),
        _ => Ok(None),
    }
}
