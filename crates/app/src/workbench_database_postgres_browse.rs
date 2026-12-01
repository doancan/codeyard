//! Shared filter and sort pickers, and server Data tab controls.

use database::{Preview, SqlDialect, SqlParameter};
use gpui::EntityId;

use super::{
    driver::{BrowseFilter, BrowseRequest, BrowseSort},
    workspace::display_text,
    *,
};
use crate::picker::InputKind;
use crate::workbench::database_glue::{related_record::quote_identifier, sql_parameters::Bindings};

const MAX_FILTERS: usize = 5;
const MAX_SORTS: usize = 5;
const MAX_PAGE: usize = 1_000_000;
const MAX_FILTER_BYTES: usize = 256;
pub(in crate::workbench::database_glue) const MAX_COLUMNS: usize = 32;

#[derive(Clone, Copy)]
pub(super) struct Target {
    pub(super) identity: EntityId,
    pub(super) tab_id: u64,
}

pub(super) struct State {
    pub(super) request: BrowseRequest,
    buttons: [FocusHandle; Toolbar::Refresh as usize + 1],
    columns: [FocusHandle; MAX_COLUMNS],
    filter_columns: [FocusHandle; MAX_COLUMNS],
}

impl State {
    pub(super) fn new(cx: &mut Context<DatabasePage>) -> Self {
        Self {
            request: BrowseRequest::default(),
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            columns: std::array::from_fn(|_| cx.focus_handle()),
            filter_columns: std::array::from_fn(|_| cx.focus_handle()),
        }
    }
}

#[derive(Clone, Copy)]
enum Toolbar {
    Previous,
    Next,
    Search,
    Columns,
    BuildSelect,
    Filter,
    Sort,
    Refresh,
}

impl Toolbar {
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Previous => ("postgres-page-previous", t("Previous page")),
            Self::Next => ("postgres-page-next", t("Next page")),
            Self::Search => ("postgres-browse-search", t("Search rows…")),
            Self::Columns => ("postgres-browse-columns", t("Columns…")),
            Self::BuildSelect => ("postgres-browse-build-select", t("Open as SQL…")),
            Self::Filter => ("postgres-browse-filter", t("Filter…")),
            Self::Sort => ("postgres-browse-sort", t("Sort…")),
            Self::Refresh => ("postgres-browse-refresh", t("Refresh data")),
        }
    }
}

#[derive(Clone)]
struct BrowseIntent {
    target: BrowseTarget,
    applied: BrowseRequest,
    focus: FocusHandle,
}

#[derive(Clone, Copy)]
enum BrowseTarget {
    Server(Target),
    Sqlite(u64),
}

impl BrowseTarget {
    fn picker(self, page: &DatabasePage) -> &Option<browse::InlinePicker> {
        match self {
            Self::Server(_) => &page.postgres.picker,
            Self::Sqlite(_) => &page.inline_picker,
        }
    }

    fn picker_mut(self, page: &mut DatabasePage) -> &mut Option<browse::InlinePicker> {
        match self {
            Self::Server(_) => &mut page.postgres.picker,
            Self::Sqlite(_) => &mut page.inline_picker,
        }
    }
}

impl BrowseIntent {
    fn preview<'a>(&self, page: &'a DatabasePage, cx: &App) -> Option<&'a Preview> {
        match self.target {
            BrowseTarget::Server(target) => {
                let (current, preview) = page.ready_browse(target, cx)?;
                (current == &self.applied).then_some(preview)
            }
            BrowseTarget::Sqlite(tab_id) => {
                let (current, preview) = page.ready_sqlite_browse(tab_id, cx)?;
                (sqlite_rules(current) == self.applied).then_some(preview)
            }
        }
    }

    fn submit(&self, page: &mut DatabasePage, request: BrowseRequest, window: &mut Window, cx: &mut Context<DatabasePage>) {
        if request != self.applied && self.preview(page, cx).is_some() {
            match self.target {
                BrowseTarget::Server(target) => page.request_postgres_browse(target.identity, target.tab_id, request, window, cx),
                BrowseTarget::Sqlite(tab_id) => page.browse(tab_id, sqlite_request(request), window, cx),
            }
        }
    }
}

pub(super) fn toolbar(
    target: Target,
    state: &State,
    preview: &Preview,
    available: bool,
    can_build_select: bool,
    p: &Palette,
    cx: &mut Context<DatabasePage>,
) -> impl IntoElement {
    let request = &state.request;
    let page = tf("Page {}", &[&(request.page + 1)]);
    let toolbar = div().id("postgres-browse-toolbar").flex().flex_col().flex_none().gap(px(4.)).px(px(8.)).py(px(2.)).border_b_1().border_color(c(p.border));
    let mut button = |action, enabled| browse_button(target, state, action, available && enabled, p, cx).into_any_element();
    toolbar
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(5.))
                .child(button(Toolbar::Refresh, true))
                .child(div().flex_1())
                .child(button(Toolbar::Previous, request.page > 0))
                .child(
                    div()
                        .relative()
                        .text_color(c(p.text_muted))
                        .child(control(Control::text(t("Database Manager"), "postgres-browse-page", accesskit::Role::Status, &page)))
                        .child(page),
                )
                .child(button(Toolbar::Next, preview.more_rows && request.page < MAX_PAGE))
                .child(button(Toolbar::Search, !preview.columns.is_empty() || request.search.is_some()))
                .child(button(Toolbar::Columns, preview.columns.len() > 1))
                .when(can_build_select, |row| row.child(button(Toolbar::BuildSelect, !preview.columns.is_empty())))
                .child(button(Toolbar::Sort, !preview.columns.is_empty() || !request.sorts.is_empty()))
                .child(button(Toolbar::Filter, !preview.columns.is_empty() || !request.filters.is_empty())),
        )
        .when(request.search.is_some() || !request.filters.is_empty() || !request.sorts.is_empty(), |bar| {
            let filters = request.filters.iter().enumerate().map(|(index, filter)| summary("filter", index, filter_label(filter)));
            let sorts = request.sorts.iter().enumerate().map(|(index, sort)| {
                let label = tf("Sort {} · {}", &[&(index + 1), &sort_label(sort)]);
                summary("sort", index, label)
            });
            let search = request.search.as_deref().map(|term| summary("search", 0, search_label(term)));
            bar.child(div().flex().flex_wrap().gap(px(8.)).text_color(c(p.text_muted)).children(search.into_iter().chain(filters).chain(sorts)))
        })
}

fn summary(kind: &'static str, index: usize, text: String) -> gpui::Div {
    div()
        .relative()
        .flex_none()
        .max_w_full()
        .child(control(Control::text(t("Database Manager"), format!("postgres-browse-{kind}-summary-{index}"), accesskit::Role::Label, &text)))
        .child(div().truncate().child(text))
}

fn browse_button(target: Target, state: &State, action: Toolbar, enabled: bool, p: &Palette, cx: &mut Context<DatabasePage>) -> impl IntoElement {
    let (id, label) = action.label();
    let focus = &state.buttons[action as usize];
    let intent = BrowseIntent { target: BrowseTarget::Server(target), applied: state.request.clone(), focus: focus.clone() };
    let activate = move |page: &mut DatabasePage, window: &mut Window, cx: &mut Context<DatabasePage>| {
        page.activate_browse(intent.clone(), action, window, cx);
    };
    let mut semantic = Control::new(t("Database Manager"), id, accesskit::Role::Button, label).focus(focus.clone());
    semantic.disabled = !enabled;
    if enabled {
        semantic = semantic.on_entity(cx.entity().downgrade(), activate.clone());
    }
    div()
        .id(id)
        .debug_selector(move || id.into())
        .relative()
        .track_focus(&focus.clone().tab_stop(enabled))
        .h(px(26.))
        .px(px(9.))
        .flex()
        .flex_none()
        .items_center()
        .border_1()
        .border_color(c(p.border))
        .rounded(px(theme::radius::SM))
        .focus(|button| button.border_color(c(p.accent)))
        .child(control(semantic))
        .child(label)
        .when_else(
            enabled,
            |button| {
                let click = activate.clone();
                button
                    .cursor_pointer()
                    .hover(|button| button.bg(c(p.surface_hover)))
                    .on_click(cx.listener(move |page, event: &gpui::ClickEvent, window, cx| {
                        if !event.is_keyboard() {
                            click(page, window, cx);
                        }
                    }))
                    .on_key_down(cx.listener(move |page, event: &gpui::KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            activate(page, window, cx);
                        }
                    }))
            },
            |button| button.text_color(c(p.text_muted)),
        )
}

pub(super) fn header(
    target: Target,
    state: &State,
    column: (usize, &str, f32),
    available: bool,
    p: &Palette,
    cx: &mut Context<DatabasePage>,
) -> (AnyElement, String) {
    let (index, name, width) = column;
    let safe_name = display_text(name);
    let Some(focus) = state.columns.get(index) else {
        return (grid_cell_sized(safe_name.clone(), false, width, p).into_any_element(), safe_name);
    };
    let sort = state.request.sorts.iter().enumerate().find(|(_, sort)| sort.column == name);
    let enabled = available && (sort.is_some() || state.request.sorts.len() < MAX_SORTS);
    let key = format!("postgres-browse-column-{index}");
    let title = sort.map_or_else(
        || safe_name.clone(),
        |(order, sort)| {
            let arrow = if sort.descending { "↓" } else { "↑" };
            if state.request.sorts.len() == 1 { format!("{safe_name} {arrow}") } else { format!("{safe_name} {arrow}{}", order + 1) }
        },
    );
    let description =
        sort.map_or_else(|| t("Sort by column").to_owned(), |(order, sort)| tf("Sort priority {} · {}", &[&(order + 1), &direction_label(sort.descending)]));
    let intent = BrowseIntent { target: BrowseTarget::Server(target), applied: state.request.clone(), focus: focus.clone() };
    let filter_key = format!("postgres-filter-column-{index}");
    let filter = if available {
        let filter_intent = BrowseIntent { focus: state.filter_columns[index].clone(), ..intent.clone() };
        column_filter_button(&filter_key, name, filter_intent, p, cx)
    } else {
        None
    };
    let name = name.to_owned();
    let activate = move |page: &mut DatabasePage, window: &mut Window, cx: &mut Context<DatabasePage>| {
        if page.postgres.picker.is_some() || !intent.preview(page, cx).is_some_and(|preview| preview.columns.get(index) == Some(&name)) {
            return;
        }
        let mut request = intent.applied.clone();
        if cycle_primary(&mut request.sorts, &name) {
            request.page = 0;
            window.focus(&intent.focus);
            intent.submit(page, request, window, cx);
        }
    };
    let mut semantic = Control::new(t("Database Manager"), key.clone(), accesskit::Role::ColumnHeader, safe_name).description(description).focus(focus.clone());
    semantic.disabled = !enabled;
    if enabled {
        semantic = semantic.on_entity(cx.entity().downgrade(), activate.clone());
    }
    let element = div()
        .id(gpui::SharedString::from(key.clone()))
        .debug_selector(move || key.clone())
        .relative()
        .track_focus(&focus.clone().tab_stop(enabled))
        .flex_none()
        .focus(|header| header.bg(c(p.surface_active)))
        .child(control(semantic))
        .child(grid_cell_sized(title.clone(), false, width, p).when(filter.is_some(), |cell| cell.pr(px(grid::FILTER_HEADER_PADDING))))
        .when(enabled, |header| {
            let click = activate.clone();
            header
                .cursor_pointer()
                .hover(|header| header.bg(c(p.surface_hover)))
                .on_click(cx.listener(move |page, event: &gpui::ClickEvent, window, cx| {
                    if !event.is_keyboard() {
                        click(page, window, cx);
                    }
                }))
                .on_key_down(cx.listener(move |page, event: &gpui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        cx.stop_propagation();
                        activate(page, window, cx);
                    }
                }))
        })
        .children(filter)
        .into_any_element();
    (element, title)
}

fn column_filter_button(key: &str, column: &str, intent: BrowseIntent, p: &Palette, cx: &mut Context<DatabasePage>) -> Option<AnyElement> {
    let index = intent.applied.filters.iter().position(|filter| filter.column == column);
    if index.is_none() && intent.applied.filters.len() >= MAX_FILTERS {
        return None;
    }
    let title = tf("Filter {}…", &[&display_text(column)]);
    let key = key.to_owned();
    let column = column.to_owned();
    let focus = intent.focus.clone();
    let activate = move |page: &mut DatabasePage, window: &mut Window, cx: &mut Context<DatabasePage>| {
        if intent.target.picker(page).is_none() && intent.preview(page, cx).is_some_and(|preview| preview.columns.contains(&column)) {
            page.edit_browse_filter(intent.clone(), column.clone(), index, true, window, cx);
        }
    };
    let semantic = Control::new(t("Database Manager"), key.clone(), accesskit::Role::Button, title.clone())
        .focus(focus.clone())
        .on_entity(cx.entity().downgrade(), activate.clone());
    let click = activate.clone();
    Some(
        div()
            .id(gpui::SharedString::from(key.clone()))
            .debug_selector(move || key.clone())
            .absolute()
            .top(px(1.))
            .right(px(10.))
            .w(px(24.))
            .h(px(super::ROW_HEIGHT - 2.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(theme::radius::SM))
            .cursor_pointer()
            .track_focus(&focus.tab_stop(true))
            .focus(|button| button.bg(c(p.surface_active)).border_1().border_color(c(p.accent)))
            .hover(|button| button.bg(c(p.surface_active)))
            .child(control(semantic))
            .child(icon("list-filter", 13., if index.is_some() { p.accent } else { p.text_muted }))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(title.clone().into())).into())
            .on_click(cx.listener(move |page, event: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                if !event.is_keyboard() {
                    click(page, window, cx);
                }
            }))
            .on_key_down(cx.listener(move |page, event: &gpui::KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    activate(page, window, cx);
                }
            }))
            .into_any_element(),
    )
}

fn cycle_primary(sorts: &mut Vec<BrowseSort>, column: &str) -> bool {
    match sorts.iter().position(|sort| sort.column == column) {
        Some(0) if sorts[0].descending => {
            sorts.remove(0);
        }
        Some(0) => sorts[0].descending = true,
        Some(index) => {
            let sort = sorts.remove(index);
            sorts.insert(0, sort);
        }
        None if sorts.len() < MAX_SORTS => sorts.insert(0, BrowseSort { column: column.into(), descending: false }),
        None => return false,
    }
    true
}

#[derive(Clone, Copy)]
pub(in crate::workbench::database_glue) enum Edit {
    Filter,
    Sort,
}

enum DraftChoice {
    Add,
    Edit(usize),
    Clear,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColumnEdit {
    Visibility,
    Select,
}

impl DatabasePage {
    pub(in crate::workbench::database_glue) fn sqlite_column_filter_button(
        &self,
        tab_id: u64,
        column: &str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (request, preview) = self.ready_sqlite_browse(tab_id, cx)?;
        let index = preview.columns.iter().position(|name| name == column)?;
        let focus = self.column_filter_focus.get(index)?.clone();
        let intent = BrowseIntent { target: BrowseTarget::Sqlite(tab_id), applied: sqlite_rules(request), focus };
        column_filter_button(&format!("sqlite-filter-column-{column}"), column, intent, p, cx)
    }

    pub(in crate::workbench::database_glue) fn render_column_filter(&self, picker: Option<&browse::InlinePicker>, p: &Palette) -> Option<gpui::Div> {
        let picker = picker.filter(|picker| Some(picker.picker.entity_id()) == self.column_filter_picker)?;
        Some(
            div()
                .debug_selector(|| "database-column-filter".into())
                .flex_none()
                .p(px(6.))
                .border_b_1()
                .border_color(c(p.border))
                .bg(c(p.surface))
                .child(div().w_full().max_w(px(440.)).child(picker.picker.clone())),
        )
    }

    pub(in crate::workbench::database_glue) fn pick_sqlite_browse_rule(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(intent) = self.sqlite_browse_intent(window, cx) {
            self.choose_browse_rule(intent, edit, window, cx);
        }
    }

    pub(in crate::workbench::database_glue) fn pick_sqlite_browse_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(intent) = self.sqlite_browse_intent(window, cx) {
            self.edit_browse_search(intent, window, cx);
        }
    }

    pub(in crate::workbench::database_glue) fn pick_sqlite_browse_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(intent) = self.sqlite_browse_intent(window, cx) {
            self.edit_browse_columns(intent, ColumnEdit::Visibility, window, cx);
        }
    }

    pub(in crate::workbench::database_glue) fn pick_sqlite_select_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(intent) = self.sqlite_browse_intent(window, cx) {
            self.edit_browse_columns(intent, ColumnEdit::Select, window, cx);
        }
    }

    fn sqlite_browse_intent(&self, window: &Window, cx: &App) -> Option<BrowseIntent> {
        let tab_id = self.tabs.active().filter(|_| self.inline_picker.is_none())?.id;
        let (request, _) = self.ready_sqlite_browse(tab_id, cx)?;
        let focus = window.focused(cx).unwrap_or_else(|| self.tab_focus.clone());
        Some(BrowseIntent { target: BrowseTarget::Sqlite(tab_id), applied: sqlite_rules(request), focus })
    }

    fn ready_browse(&self, target: Target, cx: &App) -> Option<(&BrowseRequest, &Preview)> {
        if self.choosing_file || self.postgres.running() || !cx.global::<Settings>().database_enabled {
            return None;
        }
        self.postgres.session.as_ref().filter(|session| !session.data.edit.has_pending())?;
        self.active_postgres_browse(target.identity, target.tab_id)
    }

    fn activate_browse(&mut self, intent: BrowseIntent, action: Toolbar, window: &mut Window, cx: &mut Context<Self>) {
        if self.postgres.picker.is_some() {
            return;
        }
        let Some(preview) = intent.preview(self, cx) else { return };
        match action {
            Toolbar::Previous if intent.applied.page > 0 => {
                let mut request = intent.applied.clone();
                request.page -= 1;
                intent.submit(self, request, window, cx);
            }
            Toolbar::Next if preview.more_rows && intent.applied.page < MAX_PAGE => {
                let mut request = intent.applied.clone();
                request.page += 1;
                intent.submit(self, request, window, cx);
            }
            Toolbar::Filter => self.choose_browse_rule(intent, Edit::Filter, window, cx),
            Toolbar::Search => self.edit_browse_search(intent, window, cx),
            Toolbar::Columns => self.edit_browse_columns(intent, ColumnEdit::Visibility, window, cx),
            Toolbar::BuildSelect => self.edit_browse_columns(intent, ColumnEdit::Select, window, cx),
            Toolbar::Sort => self.choose_browse_rule(intent, Edit::Sort, window, cx),
            Toolbar::Refresh => {
                if let BrowseTarget::Server(target) = intent.target {
                    self.request_postgres_browse(target.identity, target.tab_id, intent.applied, window, cx);
                }
            }
            _ => {}
        }
    }

    fn choose_browse_rule(&mut self, intent: BrowseIntent, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = intent.preview(self, cx) else { return };
        let (title, add_label, clear_label, labels) = match edit {
            Edit::Filter => (t("Filter rows"), t("Add filter…"), t("Clear all filters"), intent.applied.filters.iter().map(filter_label).collect::<Vec<_>>()),
            Edit::Sort => (t("Sort rows"), t("Add sort column…"), t("Clear all sorting"), intent.applied.sorts.iter().map(sort_label).collect::<Vec<_>>()),
        };
        if labels.is_empty() {
            self.choose_browse_column(intent, edit, window, cx);
            return;
        }
        let can_add = match edit {
            Edit::Filter => labels.len() < MAX_FILTERS && !preview.columns.is_empty(),
            Edit::Sort => labels.len() < MAX_SORTS && preview.columns.iter().any(|column| !intent.applied.sorts.iter().any(|sort| &sort.column == column)),
        };
        let mut choices = Vec::new();
        if can_add {
            choices.push((DraftChoice::Add, pick_item(add_label, None)));
        }
        choices.extend(labels.iter().enumerate().map(|(index, label)| (DraftChoice::Edit(index), pick_item(label, None))));
        choices.push((DraftChoice::Clear, pick_item(clear_label, None)));
        let items = choices.iter().map(|(_, item)| item.clone()).collect();
        let picker = cx.new(|cx| {
            let picker = Picker::new(vec![Source::List { prefix: "", items }], title, "", None, cx);
            if matches!(edit, Edit::Filter) { picker.with_message(t("Rows must match every filter.")) } else { picker }
        });
        self.browse_picker(
            picker,
            intent,
            move |page, intent, pick, _, window, cx| {
                let Pick::Item { source: 0, index } = pick else { return };
                let Some((choice, _)) = choices.get(index) else { return };
                page.dismiss_browse_picker(intent, window);
                match choice {
                    DraftChoice::Add => page.choose_browse_column(intent.clone(), edit, window, cx),
                    DraftChoice::Edit(index) => match edit {
                        Edit::Filter => {
                            let filter = &intent.applied.filters[*index];
                            page.edit_browse_filter(intent.clone(), filter.column.clone(), Some(*index), false, window, cx);
                        }
                        Edit::Sort => {
                            let sort = &intent.applied.sorts[*index];
                            page.edit_browse_sort(intent.clone(), sort.column.clone(), Some(*index), window, cx);
                        }
                    },
                    DraftChoice::Clear => {
                        let mut request = intent.applied.clone();
                        request.page = 0;
                        match edit {
                            Edit::Filter => request.filters.clear(),
                            Edit::Sort => request.sorts.clear(),
                        }
                        intent.submit(page, request, window, cx);
                    }
                }
            },
            window,
            cx,
        );
    }

    fn choose_browse_column(&mut self, intent: BrowseIntent, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = intent.preview(self, cx) else { return };
        let columns: Vec<_> = preview
            .columns
            .iter()
            .filter(|column| matches!(edit, Edit::Filter) || !intent.applied.sorts.iter().any(|sort| &sort.column == *column))
            .cloned()
            .collect();
        if columns.is_empty() {
            return;
        }
        let title = match edit {
            Edit::Filter => t("Choose a filter column"),
            Edit::Sort => t("Choose a sort column"),
        };
        let items = columns.iter().map(|column| pick_item(&display_text(column), None)).collect();
        let picker = cx.new(|cx| Picker::new(vec![Source::List { prefix: "", items }], title, "", None, cx));
        self.browse_picker(
            picker,
            intent,
            move |page, intent, pick, _, window, cx| {
                let Pick::Item { source: 0, index } = pick else { return };
                let Some(column) = columns.get(index) else { return };
                page.dismiss_browse_picker(intent, window);
                match edit {
                    Edit::Filter => page.edit_browse_filter(intent.clone(), column.clone(), None, false, window, cx),
                    Edit::Sort => page.edit_browse_sort(intent.clone(), column.clone(), None, window, cx),
                }
            },
            window,
            cx,
        );
    }

    fn edit_browse_columns(&mut self, intent: BrowseIntent, edit: ColumnEdit, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = intent.preview(self, cx) else { return };
        if edit == ColumnEdit::Select && intent.applied.search.is_some() && preview.hidden_columns > 0 {
            match intent.target {
                BrowseTarget::Sqlite(_) => self.info = Some(t("Clear the row search to build a SELECT for this wide relation.").into()),
                BrowseTarget::Server(_) => self.postgres.notice = Some(Notice::BuildSelectRequiresVisibleSearchColumns),
            }
            cx.notify();
            return;
        }
        let columns = preview.columns.clone();
        if columns.is_empty() || edit == ColumnEdit::Visibility && columns.len() < 2 {
            return;
        }
        let settings = match intent.target {
            BrowseTarget::Sqlite(id) => self.tabs.active().filter(|tab| tab.id == id).map(|tab| &tab.state.table_column_widths),
            BrowseTarget::Server(_) => self.postgres.session.as_ref().map(|session| &session.data.data_widths),
        };
        let Some(settings) = settings else { return };
        let visible = settings.visible(&columns);
        let items = columns.iter().map(|name| PickItem { label: display_text(name).into(), detail: None, keys: None }).collect();
        let (title, message) = match edit {
            ColumnEdit::Visibility => (t("Visible columns"), t("Choose columns to show in the grid. Leave at least one selected.")),
            ColumnEdit::Select => {
                (t("Columns for the SQL query"), t("Opens a SQL tab that selects these columns with the current search, filters and sorting."))
            }
        };
        let picker = cx.new(|cx| Picker::new(vec![Source::List { prefix: "", items }], title, "", None, cx).with_many_selection(visible).with_message(message));
        self.open_browse_picker(
            picker,
            intent,
            move |page, intent, event, _, window, cx| {
                let PickerEvent::ConfirmMany(visible) = event else { return };
                if visible.is_empty() || intent.preview(page, cx).is_none_or(|preview| preview.columns != columns) {
                    return;
                }
                if edit == ColumnEdit::Select {
                    page.dismiss_browse_picker(intent, window);
                    page.preview_built_select(intent, &columns, visible, window, cx);
                    return;
                }
                match intent.target {
                    BrowseTarget::Sqlite(id) => {
                        let Some(tab) = page.tabs.get_mut(id) else { return };
                        tab.state.table_column_widths.set_visible(&columns, visible);
                        if let Some(output) = &mut tab.state.output
                            && output.cell.is_some_and(|cell| !visible.contains(&cell.column))
                        {
                            output.cell = None;
                            output.inspector_open = false;
                        }
                    }
                    BrowseTarget::Server(_) => {
                        let Some(session) = page.postgres.session.as_mut() else { return };
                        session.data.data_widths.set_visible(&columns, visible);
                    }
                }
                page.dismiss_browse_picker(intent, window);
            },
            window,
            cx,
        );
    }

    fn preview_built_select(&mut self, intent: &BrowseIntent, columns: &[String], visible: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        match intent.target {
            BrowseTarget::Sqlite(id) => {
                let Some(tab) = self.tabs.active().filter(|tab| tab.id == id && self.tabs.can_open_sql()) else { return };
                let TabKind::Data(relation) = &tab.kind else { return };
                let Some((sql, bindings)) = select_draft(SqlDialect::Sqlite, "main", &relation.name, columns, visible, &intent.applied) else { return };
                self.run_sqlite_bound_query(&sql, bindings, window, cx);
            }
            BrowseTarget::Server(target) => {
                let Some(session) = self.postgres.session.as_ref().filter(|session| session.can_open_sql()) else { return };
                let Some(relation) = &session.data.selected else { return };
                let dialect = match session.endpoint.engine {
                    Engine::Postgres => SqlDialect::Postgres,
                    Engine::Mysql => SqlDialect::Mysql,
                    Engine::SqlServer => return,
                };
                let Some((sql, bindings)) = select_draft(dialect, &relation.schema, &relation.name, columns, visible, &intent.applied) else { return };
                self.new_postgres_sql(target.identity, window, cx);
                let Some(session) = self.postgres.session.as_ref().filter(|session| session.sql_active()) else { return };
                session.sql.field.update(cx, |field, cx| field.set_text_at_end(&sql, cx));
                self.execute_postgres_sql_with_bindings(workspace::sql::SqlMode::Run, (!bindings.names.is_empty()).then_some(bindings), window, cx);
            }
        }
    }

    fn edit_browse_search(&mut self, intent: BrowseIntent, window: &mut Window, cx: &mut Context<Self>) {
        let value = intent.applied.search.as_deref().unwrap_or_default();
        let picker = cx.new(|cx| {
            Picker::new(vec![Source::Input { verb: t("Apply search"), kind: InputKind::Text }], t("Search rows…"), value, None, cx)
                .with_message(t("Enter up to 256 bytes of text to match across searchable columns. Leave blank to clear the search."))
        });
        self.browse_picker(
            picker,
            intent,
            |page, intent, pick, picker, window, cx| {
                if pick != Pick::Input {
                    return;
                }
                let value = picker.read(cx).query();
                if value.len() > MAX_FILTER_BYTES || value.contains('\0') {
                    return;
                }
                let search = (!value.is_empty()).then(|| value.to_owned());
                page.dismiss_browse_picker(intent, window);
                if search != intent.applied.search {
                    intent.submit(page, BrowseRequest { page: 0, search, ..intent.applied.clone() }, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn edit_browse_filter(&mut self, intent: BrowseIntent, column: String, index: Option<usize>, inline: bool, window: &mut Window, cx: &mut Context<Self>) {
        let value = index.map_or("", |index| intent.applied.filters[index].value.as_str());
        let title = tf("Filter {}…", &[&display_text(&column)]);
        let message = if index.is_some() {
            t("Enter up to 256 bytes of text to match. Leave blank to remove this filter.")
        } else {
            t("Enter up to 256 bytes of text to match anywhere in the column.")
        };
        let picker =
            cx.new(|cx| Picker::new(vec![Source::Input { verb: t("Apply filter"), kind: InputKind::Text }], &title, value, None, cx).with_message(message));
        if inline {
            self.column_filter_picker = Some(picker.entity_id());
        }
        self.browse_picker(
            picker,
            intent,
            move |page, intent, pick, picker, window, cx| {
                if pick != Pick::Input {
                    return;
                }
                let value = picker.read(cx).query();
                if value.len() > MAX_FILTER_BYTES || value.contains('\0') {
                    return;
                }
                let mut request = intent.applied.clone();
                if value.is_empty() {
                    if let Some(index) = index {
                        request.filters.remove(index);
                    }
                } else if let Some(index) = index {
                    request.filters[index].value = value.into();
                } else if request.filters.len() < MAX_FILTERS {
                    request.filters.push(BrowseFilter { column: column.clone(), value: value.into() });
                }
                page.dismiss_browse_picker(intent, window);
                if request.filters != intent.applied.filters {
                    request.page = 0;
                    intent.submit(page, request, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn edit_browse_sort(&mut self, intent: BrowseIntent, column: String, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        #[derive(Clone, Copy)]
        enum OptionKind {
            Ascending,
            Descending,
            Earlier,
            Later,
            Remove,
        }
        let sorts = &intent.applied.sorts;
        let mut choices = vec![(OptionKind::Ascending, t("Ascending")), (OptionKind::Descending, t("Descending"))];
        if let Some(index) = index {
            if index > 0 {
                choices.push((OptionKind::Earlier, t("Move earlier")));
            }
            if index + 1 < sorts.len() {
                choices.push((OptionKind::Later, t("Move later")));
            }
            choices.push((OptionKind::Remove, t("Remove sort column")));
        }
        let title = tf("Sort {}…", &[&display_text(&column)]);
        let initial = index.map(|index| Pick::Item { source: 0, index: usize::from(sorts[index].descending) });
        let items = choices.iter().map(|(_, label)| pick_item(label, None)).collect();
        let picker = cx.new(|cx| Picker::new(vec![Source::List { prefix: "", items }], &title, "", initial, cx));
        self.browse_picker(
            picker,
            intent,
            move |page, intent, pick, _, window, cx| {
                let Pick::Item { source: 0, index: chosen } = pick else { return };
                let Some((choice, _)) = choices.get(chosen) else { return };
                let mut request = intent.applied.clone();
                match (index, choice) {
                    (Some(index), OptionKind::Earlier) => request.sorts.swap(index, index - 1),
                    (Some(index), OptionKind::Later) => request.sorts.swap(index, index + 1),
                    (Some(index), OptionKind::Remove) => {
                        request.sorts.remove(index);
                    }
                    (Some(index), _) => request.sorts[index].descending = matches!(choice, OptionKind::Descending),
                    (None, _) if request.sorts.len() < MAX_SORTS => {
                        request.sorts.push(BrowseSort { column: column.clone(), descending: matches!(choice, OptionKind::Descending) });
                    }
                    _ => {}
                }
                page.dismiss_browse_picker(intent, window);
                if request.sorts != intent.applied.sorts {
                    request.page = 0;
                    intent.submit(page, request, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn browse_picker(
        &mut self,
        picker: Entity<Picker>,
        intent: BrowseIntent,
        mut confirm: impl FnMut(&mut Self, &BrowseIntent, Pick, &Entity<Picker>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_browse_picker(
            picker,
            intent,
            move |page, intent, event, picker, window, cx| {
                if let PickerEvent::Confirm(pick) = event {
                    confirm(page, intent, *pick, picker, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn open_browse_picker(
        &mut self,
        picker: Entity<Picker>,
        intent: BrowseIntent,
        mut confirm: impl FnMut(&mut Self, &BrowseIntent, &PickerEvent, &Entity<Picker>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let intent_target = intent.target;
        let subscription = cx.subscribe_in(&picker, window, move |page, picker, event: &PickerEvent, window, cx| {
            if intent.target.picker(page).as_ref().is_none_or(|active| &active.picker != picker) {
                return;
            }
            match event {
                PickerEvent::Confirm(_) | PickerEvent::ConfirmMany(_) if intent.preview(page, cx).is_some() => {
                    confirm(page, &intent, event, picker, window, cx);
                }
                PickerEvent::Confirm(_) | PickerEvent::ConfirmMany(_) | PickerEvent::Dismiss => {
                    let active = match intent.target {
                        BrowseTarget::Server(target) => page.active_postgres_browse(target.identity, target.tab_id).is_some(),
                        BrowseTarget::Sqlite(tab_id) => page.tabs.active().is_some_and(|tab| tab.id == tab_id),
                    };
                    if active {
                        page.dismiss_browse_picker(&intent, window);
                    } else {
                        *intent.target.picker_mut(page) = None;
                    }
                }
                _ => return,
            }
            cx.notify();
        });
        window.focus(&picker.focus_handle(cx));
        *intent_target.picker_mut(self) = Some(browse::InlinePicker { picker, _subscription: subscription });
        cx.notify();
    }

    fn dismiss_browse_picker(&mut self, intent: &BrowseIntent, window: &mut Window) {
        *intent.target.picker_mut(self) = None;
        window.focus(&intent.focus);
    }
}

pub(in crate::workbench::database_glue) fn cycle_sqlite_primary(request: &database::BrowseRequest, column: &str) -> Option<database::BrowseRequest> {
    let mut rules = sqlite_rules(request);
    if !cycle_primary(&mut rules.sorts, column) {
        return None;
    }
    rules.page = 0;
    Some(sqlite_request(rules))
}

fn sqlite_rules(request: &database::BrowseRequest) -> BrowseRequest {
    BrowseRequest {
        page: request.page as usize,
        search: request.search.clone(),
        filters: request.filters.iter().map(|filter| BrowseFilter { column: filter.column.clone(), value: filter.value.clone() }).collect(),
        sorts: request
            .sorts
            .iter()
            .map(|sort| BrowseSort { column: sort.column.clone(), descending: sort.direction == database::SortDirection::Descending })
            .collect(),
    }
}

fn sqlite_request(request: BrowseRequest) -> database::BrowseRequest {
    database::BrowseRequest {
        page: request.page as u32,
        search: request.search,
        filters: request.filters.into_iter().map(|filter| database::BrowseFilter { column: filter.column, value: filter.value }).collect(),
        sorts: request
            .sorts
            .into_iter()
            .map(|sort| database::BrowseSort {
                column: sort.column,
                direction: if sort.descending { database::SortDirection::Descending } else { database::SortDirection::Ascending },
            })
            .collect(),
    }
}

fn filter_label(filter: &BrowseFilter) -> String {
    tf("{} contains {}", &[&brief(&filter.column), &format!("“{}”", brief(&filter.value))])
}

pub(in crate::workbench::database_glue) fn search_label(term: &str) -> String {
    tf("Search for “{}”", &[&brief(term)])
}

fn select_draft(
    dialect: SqlDialect,
    schema: &str,
    table: &str,
    columns: &[String],
    projection: &[usize],
    request: &BrowseRequest,
) -> Option<(String, Bindings)> {
    let quote = |part: &str| quote_identifier(part, dialect);
    let projection = projection.iter().map(|&index| columns.get(index).map(|name| quote(name))).collect::<Option<Vec<_>>>()?;
    let mut sql = format!("SELECT\n    {}\nFROM {}.{}", projection.join(",\n    "), quote(schema), quote(table));
    let mut bindings = Bindings { names: Vec::new(), values: Default::default() };
    let term = |column: &str, placeholder: &str| {
        let column = quote(column);
        match dialect {
            SqlDialect::Postgres => format!("strpos(lower(CAST({column} AS TEXT)), lower({placeholder})) > 0"),
            SqlDialect::Mysql => format!("locate(lower({placeholder}), lower(CAST({column} AS CHAR))) > 0"),
            _ => format!("instr(lower(CAST({column} AS TEXT)), lower({placeholder})) > 0"),
        }
    };
    let mut predicates = Vec::new();
    if let Some(search) = &request.search {
        let matches: Vec<_> = columns.iter().map(|name| term(name, "{{row_search}}")).collect();
        predicates.push(format!("({})", matches.join(" OR ")));
        bindings.names.push("row_search".into());
        bindings.values.insert("row_search".into(), SqlParameter::Text(search.clone()));
    }
    for (index, filter) in request.filters.iter().enumerate() {
        let name = format!("filter_{}", index + 1);
        predicates.push(term(&filter.column, &format!("{{{{{name}}}}}")));
        bindings.values.insert(name.clone(), SqlParameter::Text(filter.value.clone()));
        bindings.names.push(name);
    }
    if !predicates.is_empty() {
        sql.push_str("\nWHERE ");
        sql.push_str(&predicates.join("\n  AND "));
    }
    let order: Vec<_> = request.sorts.iter().map(|sort| format!("{} {}", quote(&sort.column), if sort.descending { "DESC" } else { "ASC" })).collect();
    if !order.is_empty() {
        sql.push_str("\nORDER BY ");
        sql.push_str(&order.join(", "));
    }
    Some((sql, bindings))
}

fn sort_label(sort: &BrowseSort) -> String {
    format!("{} · {}", brief(&sort.column), direction_label(sort.descending))
}

fn direction_label(descending: bool) -> &'static str {
    if descending { t("Descending") } else { t("Ascending") }
}

fn brief(value: &str) -> String {
    let mut chars = value.chars();
    let mut shown = display_text(&chars.by_ref().take(64).collect::<String>());
    if chars.next().is_some() {
        shown.push('…');
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_primary_sort_cycles_without_discarding_other_keys() {
        let mut sorts: Vec<_> = (0..MAX_SORTS).map(|column| BrowseSort { column: column.to_string(), descending: column == 2 }).collect();
        assert!(!cycle_primary(&mut sorts, "new"));
        assert!(cycle_primary(&mut sorts, "2"));
        assert!(sorts[0].descending);
        assert_eq!(sorts.iter().map(|sort| sort.column.as_str()).collect::<Vec<_>>(), ["2", "0", "1", "3", "4"]);
        assert!(cycle_primary(&mut sorts, "2"));
        assert_eq!(sorts.iter().map(|sort| sort.column.as_str()).collect::<Vec<_>>(), ["0", "1", "3", "4"]);
        assert!(cycle_primary(&mut sorts, "new"));
        assert!(!sorts[0].descending);
        assert!(cycle_primary(&mut sorts, "new"));
        assert!(sorts[0].descending);
    }

    #[gpui::test]
    fn server_browse_state_follows_its_document_and_stale_picker_is_inert(cx: &mut gpui::TestAppContext) {
        let (workbench, cx) = crate::qa_workbench_tests::setup(cx);
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        workbench.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(OpenDatabaseManager), cx));
        let page = workbench.read_with(cx, |workbench, _| match workbench.tabs.page.clone() {
            Some(Page::Database(page)) => page,
            _ => panic!("Database Manager did not open"),
        });
        let relation = |name: &str| driver::RemoteRelation { schema: "public".into(), name: name.into(), kind: "table".into() };
        let first = relation("inventory");
        let second = relation("orders");
        let applied = BrowseRequest {
            filters: vec![BrowseFilter { column: "label".into(), value: "Part".into() }, BrowseFilter { column: "label".into(), value: "%".into() }],
            sorts: vec![BrowseSort { column: "label".into(), descending: true }],
            page: 2,
            search: Some("Part".into()),
        };
        let preview = |text: &str| Preview {
            columns: vec!["label".into()],
            rows: vec![vec![database::Cell::Text { value: text.into(), complete: true }]],
            more_rows: true,
            hidden_columns: 0,
        };
        let first_id = page.update_in(cx, |page, window, cx| {
            let endpoint = Endpoint::parse_for(Engine::Postgres, "reader@localhost inventory").expect("fixture address is valid");
            let catalog = driver::RemoteCatalog { relations: vec![first.clone(), second.clone()], more: false };
            let mut session = workspace::Session::new(endpoint, None, String::new(), catalog, None, window, cx);
            assert!(session.open_data(first.clone(), cx));
            session.show_data();
            session.set_preview(preview("Part %"));
            session.data.browse.request = applied.clone();
            let id = session.data.id;
            page.postgres.session = Some(session);
            cx.notify();
            id
        });
        cx.run_until_parked();
        let filter = cx.debug_bounds("postgres-browse-filter").expect("filter button is painted");
        cx.simulate_click(filter.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(page.read_with(cx, |page, _| page.postgres.picker.is_some()));

        page.update_in(cx, |page, _, cx| {
            let session = page.postgres.session.as_mut().unwrap();
            assert!(session.open_data(second.clone(), cx));
            session.show_data();
            session.set_preview(preview("Other"));
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(page.read_with(cx, |page, _| {
            let session = page.postgres.session.as_ref().unwrap();
            session.data.browse.request == BrowseRequest::default()
                && session.data.preview.as_ref() == Some(&preview("Other"))
                && page.postgres.picker.is_none()
                && !page.postgres.running()
        }));

        page.update_in(cx, |page, _, cx| {
            let session = page.postgres.session.as_mut().unwrap();
            assert!(session.open_data(first, cx));
            session.show_data();
            assert_eq!(session.data.id, first_id);
            assert_eq!(session.data.browse.request, applied);
            assert_eq!(session.data.preview.as_ref(), Some(&preview("Part %")));
        });
    }
}
