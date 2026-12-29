//! "Settings" page: categories, search, toggles, option buttons and
//! number/text fields. It does not write values itself: it reports them to the workbench
//! with `SettingsEvent::Write` (written to `settings.jsonc` with comments preserved, applied immediately).

use std::collections::HashMap;

use gpui::{App, Context, Entity, EventEmitter, FocusHandle, Focusable, SharedString, Subscription, Window, div, prelude::*, px};
use serde_json::Value;

use crate::input::{FieldEvent, TextField};
use crate::settings::Settings;
use crate::ui::{self, c, icon, palette, text};
use crate::workbench::settings_ui::{CATALOG, Entry, Kind, current, parse_setting_input, platform_entries};

pub enum SettingsEvent {
    /// (key, value); `null`: revert to the default.
    Write(String, Value),
    /// A swatch of the theme row was clicked: this theme id (or "auto").
    SetTheme(String),
    PickTheme,
    PickIconTheme,
    OpenJson,
    ConfigureLanguage,
    OpenKeybindings,
    ResetAll,
}

/// The page as assistive technology reads it ([`SettingsPage::access_view`]).
#[derive(Clone, PartialEq, Debug)]
pub struct AccessPage {
    pub query: String,
    /// (label, count, selected) in `CATEGORIES` order.
    pub categories: Vec<(&'static str, usize, bool)>,
    pub heading: String,
    /// Where the search field, each category, and the "Open settings.jsonc", "Keyboard Shortcuts" and "File icon
    /// theme…" buttons were painted.
    pub search_bounds: Option<accesskit::Rect>,
    pub category_bounds: Vec<Option<accesskit::Rect>>,
    pub button_bounds: [Option<accesskit::Rect>; 5],
    pub rows: Vec<AccessSetting>,
    /// Visible settings (`rows` holds the first ones).
    pub total: usize,
    /// Why there are no rows.
    pub empty: Option<&'static str>,
    /// `Some(None)`: the search field; `Some(Some(key))`: that setting's field.
    pub focused: Option<Option<&'static str>>,
}

/// A setting's row: its title, description, value and error.
#[derive(Clone, PartialEq, Debug)]
pub struct AccessSetting {
    pub key: &'static str,
    pub title: String,
    pub about: String,
    pub control: AccessControl,
    pub modified: bool,
    pub error: Option<String>,
    pub source: Option<&'static str>,
    /// The row's painted, visible bounds (physical pixels); `None` while it is scrolled out of view.
    pub bounds: Option<accesskit::Rect>,
    /// Where its Reset button and each of its options were painted.
    pub reset_bounds: Option<accesskit::Rect>,
    pub option_bounds: Vec<Option<accesskit::Rect>>,
}

/// A part of the page whose painted bounds the accessibility tree reports.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum SetFrame {
    Row(&'static str),
    Reset(&'static str),
    Option(&'static str, usize),
    Search,
    Category(usize),
    Json,
    Language,
    Keys,
    Icons,
    ResetAll,
}

#[derive(Clone, PartialEq, Debug)]
pub enum AccessControl {
    /// The theme button and the theme it shows.
    Theme(String),
    Toggle(bool),
    /// The options and the one chosen.
    Choice(&'static [&'static str], Option<String>),
    /// The text in a number or text field.
    Field(String),
}

/// The categories of the page, in the order of its list. Everything about *writing* languages (the interface language, spelling)
/// is under "Language & Region" and everything about *programming* languages (language servers, schemas, `.http`) under
/// "Development".
pub const CATEGORIES: &[&str] = &[
    "Commonly Used",
    "Modified",
    "Modules",
    "Editor",
    "Workbench",
    "Files",
    "Explorer",
    "Search",
    "Git",
    "Terminal",
    "Window",
    "Language & Region",
    "Development",
    "Remote & Security",
];

/// The icon of a category in the list at the left (an id from `CATEGORIES`).
pub fn category_icon(name: &str) -> &'static str {
    match name {
        "Commonly Used" => "star",
        "Modified" => "pencil",
        "Modules" => "blocks",
        "Editor" => "code",
        "Workbench" => "panel-left",
        "Files" => "files",
        "Explorer" => "folder-tree",
        "Search" => "search",
        "Git" => "git-branch",
        "Terminal" => "terminal",
        "Window" => "maximize-2",
        "Language & Region" => "book-open",
        "Development" => "bug-play",
        _ => "lock",
    }
}

/// What the "beta" badge means; shown as the badge's tooltip and as the last line of the setting's explanation.
fn beta_note() -> &'static str {
    crate::i18n::t("Beta: this feature is still being tested. It may change, misbehave or be removed.")
}

/// Keys of the "Commonly Used" category.
const COMMON: &[&str] = &[
    "modules.containers.enabled",
    "modules.webPreview.enabled",
    "theme",
    "editor.fontSize",
    "editor.fontFamily",
    "editor.tabSize",
    "editor.wordWrap",
    "editor.minimap.enabled",
    "files.autoSave",
    "editor.formatOnSave",
    "workbench.iconTheme",
    "explorer.compactFolders",
    "window.startup",
    "window.restoreSession",
    "terminal.fontSize",
    "terminal.fontFamily",
    "terminal.lineHeight",
    "ui.scale",
];

/// The category of a setting (from the key prefix).
pub fn category_of(key: &str) -> &'static str {
    match key {
        "ui.language" => return "Language & Region",
        "localHistory.remote" => return "Remote & Security",
        "localHistory.enabled" | "compare.folders.maxFiles" => return "Files",
        "diagnostics.logLevel" => return "Workbench",
        _ => {}
    }
    match key.split('.').next().unwrap_or("") {
        "editor" | "data" | "diffEditor" => "Editor",
        "workbench" | "theme" | "ui" | "extensions" | "keymap" => "Workbench",
        "spelling" => "Language & Region",
        "lsp" | "json" | "emmet" | "http" | "rust" => "Development",
        "ports" | "security" => "Remote & Security",
        "files" => "Files",
        "explorer" => "Explorer",
        "search" => "Search",
        "git" => "Git",
        "terminal" => "Terminal",
        "window" | "update" => "Window",
        "modules" | "webPreview" => "Modules",
        _ => "Workbench",
    }
}

/// "editor.fontSize" → "Editor: Font Size"; "workbench.statusBar.visible" → "Workbench › Status Bar: Visible".
pub fn title_of(key: &str) -> String {
    let words = |s: &str| {
        let mut out = String::new();
        for (i, ch) in s.chars().enumerate() {
            if i == 0 {
                out.extend(ch.to_uppercase());
            } else if ch.is_uppercase() {
                out.push(' ');
                out.push(ch);
            } else {
                out.push(ch);
            }
        }
        out
    };
    let parts: Vec<&str> = key.split('.').collect();
    match parts.as_slice() {
        [one] => words(one),
        [head, rest @ ..] => {
            let (last, mid) = rest.split_last().unwrap();
            let mut t = words(head);
            for m in mid {
                t.push_str(" › ");
                t.push_str(&words(m));
            }
            format!("{t}: {}", words(last))
        }
        [] => String::new(),
    }
}

/// Every search word may match a different part of the key, title or translated description.
pub fn matches_query(key: &str, about: &str, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let help = crate::settings_help::help_for(key).unwrap_or_default().to_lowercase();
    let searchable = [key.to_lowercase(), title_of(key).to_lowercase(), about.to_lowercase(), crate::i18n::t(about).to_lowercase(), help];
    q.split_whitespace().all(|word| searchable.iter().any(|part| part.contains(word)))
}

pub struct SettingsPage {
    query: Entity<TextField>,
    category: usize,
    /// Recompose from the actual editor pane, including split editors and UI zoom.
    compact: bool,
    /// Fields for number and text settings.
    fields: HashMap<&'static str, Entity<TextField>>,
    /// Last committed text shown in each field; differing text is an unsaved draft.
    synced_fields: HashMap<&'static str, String>,
    errors: HashMap<&'static str, String>,
    /// The theme whose swatch the pointer is on: the Dark or Light preview of the theme row shows it.
    theme_hover: Option<String>,
    /// Where each setting's row was painted in the last frame (accessibility).
    bounds: crate::painted::RowBounds<SetFrame>,
    focus_handle: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsPage {}

impl Focusable for SettingsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// A category name in the UI language. The id (`CATEGORIES`) stays English; only the displayed text is translated.
/// "Git" is a term and is not translated.
pub fn category_label(name: &str) -> &'static str {
    use crate::i18n::t;
    match name {
        "Commonly Used" => t("Commonly Used"),
        "Modified" => t("Modified"),
        "Modules" => t("Modules"),
        "Editor" => t("Editor"),
        "Workbench" => t("Workbench"),
        "Files" => t("Files"),
        "Explorer" => t("Explorer"),
        "Search" => t("Search"),
        "Terminal" => t("Terminal"),
        "Window" => t("Window"),
        "Language & Region" => t("Language & Region"),
        "Development" => t("Development"),
        "Remote & Security" => t("Remote & Security"),
        _ => "Git",
    }
}

/// Readable name of a theme id ("codeyard-light" → "Codeyard Light"); an unknown id is returned as is.
fn theme_label(id: &str) -> String {
    if id == "auto" {
        return crate::i18n::t("Auto (follow system)").into();
    }
    theme::themes::builtin().into_iter().find(|t| t.id == id).map_or_else(|| id.to_string(), |t| t.name)
}

/// Where the value in effect comes from, when it is not the user's own settings file: the workspace file or the folder.
pub fn source_note(key: &str, cx: &App) -> Option<&'static str> {
    match cx.try_global::<crate::settings::Sources>()?.of(key) {
        crate::settings::Scope::User => None,
        crate::settings::Scope::Workspace => Some(crate::i18n::t("Set by the workspace file")),
        crate::settings::Scope::Folder => Some(crate::i18n::t("Set by this folder's settings")),
    }
}

/// The title a setting's row shows.
fn row_title(key: &str) -> String {
    match key {
        "modules.containers.enabled" => crate::i18n::t("Container Environments").to_string(),
        "modules.webPreview.enabled" => crate::i18n::t("Web Preview").to_string(),
        _ => title_of(key),
    }
}

fn shown(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map_or(n.to_string(), |f| if f.fract() == 0. { format!("{}", f as i64) } else { format!("{f}") }),
        o => o.to_string(),
    }
}

/// The paragraphs of the "?" popup: the written help (in the UI language), then the facts the page works out itself.
fn help_lines(key: &str, kind: Option<Kind>, default: &Value) -> Vec<String> {
    let mut out: Vec<String> = crate::settings_help::help_for(key).map(|h| h.split('\n').map(str::to_string).collect()).unwrap_or_default();
    out.extend(crate::settings_help::facts(key, kind, default));
    if CATALOG.iter().any(|e| e.key == key && e.beta) {
        out.push(beta_note().to_string());
    }
    out
}

/// The small popup that shows while the pointer is on a setting's "?": plain text, no close button, gone when the pointer leaves.
struct HelpTip(Vec<String>);

impl Render for HelpTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *palette(cx);
        div()
            .font_family(ui::UI_FONT)
            .max_w(px(380.))
            .flex()
            .flex_col()
            .gap(px(theme::SPACE[2]))
            .px(px(theme::SPACE[5]))
            .py(px(theme::SPACE[4]))
            .bg(c(p.surface_raised))
            .border_1()
            .border_color(c(p.border))
            .rounded(px(theme::radius::MD))
            .text_size(px(text::XS.0))
            .line_height(px(18.))
            .text_color(c(p.text))
            .children(self.0.iter().map(|l| div().child(l.clone())))
    }
}

/// The built-in themes, parsed once (they are drawn on every frame of the theme row).
fn builtin_themes() -> &'static [theme::themes::Theme] {
    static BUILTIN: std::sync::OnceLock<Vec<theme::themes::Theme>> = std::sync::OnceLock::new();
    BUILTIN.get_or_init(theme::themes::builtin)
}

/// The ids of the themes the Dark and Light previews show: the chosen theme in its own kind (the Codeyard theme of the other kind
/// beside it), and a hovered theme in its kind instead.
fn preview_ids(themes: &[theme::themes::Theme], chosen: &str, hovered: Option<&str>) -> (String, String) {
    let find = |id: &str| themes.iter().find(|t| t.id == id);
    let (mut dark, mut light) = ("codeyard-dark".to_string(), "codeyard-light".to_string());
    for t in [chosen, hovered.unwrap_or("")].into_iter().filter_map(find) {
        if t.dark { dark = t.id.clone() } else { light = t.id.clone() }
    }
    (dark, light)
}

/// A small picture of the workbench in a theme's colours: side bar, tab, lines of code, a selection and the status bar.
fn theme_preview(pal: &theme::Palette) -> gpui::Div {
    let bar = |w: f32, color: u32| div().h(px(5.)).w(px(w)).rounded_full().bg(c(color));
    let code = |parts: &[(f32, u32)]| div().flex().items_center().gap(px(4.)).children(parts.iter().map(|(w, color)| bar(*w, *color)));
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(c(pal.bg))
        .child(
            div()
                .flex_1()
                .flex()
                .child(
                    div()
                        .w(px(44.))
                        .h_full()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .p(px(8.))
                        .bg(c(pal.surface_raised))
                        .child(bar(26., pal.text))
                        .child(bar(20., pal.text_muted))
                        .child(bar(24., pal.text_muted))
                        .child(bar(16., pal.text_muted)),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(7.))
                        .p(px(10.))
                        .child(div().h(px(14.)).w(px(54.)).rounded(px(3.)).bg(c(pal.surface_active)))
                        .child(code(&[(24., pal.syntax_keyword), (38., pal.syntax_function), (14., pal.text)]))
                        .child(div().rounded(px(2.)).bg(c(pal.selection)).child(code(&[(14., pal.text), (46., pal.syntax_string), (22., pal.text_muted)])))
                        .child(code(&[(18., pal.syntax_keyword), (30., pal.text), (34., pal.syntax_string)]))
                        .child(code(&[(42., pal.syntax_function), (20., pal.text_muted)])),
                ),
        )
        .child(div().h(px(10.)).w_full().flex_none().bg(c(pal.accent)))
}

impl SettingsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| TextField::new(crate::i18n::tr("Search settings"), cx));
        let mut subs = vec![cx.observe(&query, |_, _, cx| cx.notify())];
        let mut fields = HashMap::new();
        for e in CATALOG.iter().filter(|e| matches!(e.kind, Kind::Number { .. } | Kind::Text)) {
            let field = cx.new(|cx| TextField::new(crate::i18n::tr("default"), cx));
            let (key, kind) = (e.key, e.kind);
            subs.push(cx.subscribe(&field, move |this, f, ev: &FieldEvent, cx| {
                if matches!(ev, FieldEvent::Changed) {
                    this.errors.remove(key);
                    return cx.notify();
                }
                if !matches!(ev, FieldEvent::Submit) {
                    return;
                }
                let text = f.read(cx).text().to_string();
                match parse_setting_input(key, kind, &text) {
                    Ok(v) => {
                        this.errors.remove(key);
                        f.update(cx, |field, cx| field.set_text(&shown(&v), cx));
                        cx.emit(SettingsEvent::Write(key.to_string(), v));
                    }
                    Err(msg) => {
                        this.errors.insert(key, msg);
                    }
                }
                cx.notify();
            }));
            fields.insert(e.key, field);
        }
        let mut page = SettingsPage {
            query,
            category: 0,
            compact: true,
            fields,
            synced_fields: HashMap::new(),
            errors: HashMap::new(),
            theme_hover: None,
            bounds: Default::default(),
            focus_handle: cx.focus_handle(),
            _subs: subs,
        };
        page.sync_fields(cx);
        page
    }

    /// Fill the fields from the current settings (when the settings file changes).
    pub fn sync_fields(&mut self, cx: &mut Context<Self>) {
        let s = cx.global::<Settings>().clone();
        for (key, field) in &self.fields {
            let text = shown(&current(&s, key));
            let draft = field.read(cx).text();
            if self.synced_fields.get(key).is_some_and(|previous| previous != draft) && draft != text {
                continue;
            }
            if draft != text {
                field.update(cx, |f, cx| f.set_text(&text, cx));
            }
            self.synced_fields.insert(key, text);
        }
    }

    /// Called only after an explicit reset has succeeded or when resetting one field.
    pub fn discard_drafts(&mut self) {
        self.synced_fields.clear();
        self.errors.clear();
    }

    fn has_draft(&self, key: &str, cx: &App) -> bool {
        self.fields.get(key).zip(self.synced_fields.get(key)).is_some_and(|(field, previous)| field.read(cx).text() != previous)
    }

    pub fn focus_search(&self, window: &mut Window, cx: &App) {
        window.focus(&self.query.focus_handle(cx));
    }

    /// Filter the page as if `q` had been typed into its search field.
    pub fn set_query(&mut self, q: &str, cx: &mut Context<Self>) {
        self.query.update(cx, |f, cx| f.set_text(q, cx));
    }

    /// Shows a category (the search is cleared), as clicking it does.
    pub fn select_category(&mut self, i: usize, cx: &mut Context<Self>) {
        self.category = i.min(CATEGORIES.len() - 1);
        self.query.update(cx, |q, cx| q.set_text("", cx));
        cx.notify();
    }

    /// Focuses a number or text setting's field.
    pub fn focus_field(&self, key: &str, window: &mut Window, cx: &App) {
        if let Some(f) = self.fields.get(key) {
            window.focus(&f.focus_handle(cx));
        }
    }

    /// Puts `text` into a number or text setting's field and submits it as Enter does (checked, then written).
    pub fn submit_field(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        if let Some(f) = self.fields.get(key).cloned() {
            f.update(cx, |f, cx| {
                f.set_text(text, cx);
                cx.emit(FieldEvent::Submit);
            });
        }
    }

    #[cfg(test)]
    pub fn error_for_test(&self, key: &str) -> Option<String> {
        self.errors.get(key).cloned()
    }

    /// Every setting (key, description): theme + catalog.
    fn all_entries() -> Vec<(&'static str, &'static str)> {
        let mut keys: Vec<(&'static str, &'static str)> = vec![("theme", "Color theme of the whole window and the editor")];
        keys.extend(platform_entries().map(|e| (e.key, e.about)));
        keys
    }

    /// Whether it differs from the default (against the effective settings, not a restart).
    fn is_modified(s: &Settings, key: &str) -> bool {
        let (now, default) =
            if key == "theme" { (Value::String(s.theme.clone()), Value::String("auto".into())) } else { (current(s, key), current(&Settings::default(), key)) };
        now != default && !(now.is_null() && default.is_null())
    }

    /// Number of settings per category (the counter in the sidebar).
    fn category_count(cat: &str, s: &Settings) -> usize {
        Self::all_entries()
            .into_iter()
            .filter(|(k, _)| match cat {
                "Commonly Used" => COMMON.contains(k),
                "Modified" => Self::is_modified(s, k),
                _ => category_of(k) == cat,
            })
            .count()
    }

    /// Visible setting keys: all categories when searching, otherwise the selected category.
    pub fn visible_keys(&self, cx: &App) -> Vec<&'static str> {
        let query = self.query.read(cx).text().to_string();
        let searching = !query.trim().is_empty();
        let modified_only = query.split_whitespace().any(|word| word.eq_ignore_ascii_case("@modified"));
        let words = query.split_whitespace().filter(|word| !word.eq_ignore_ascii_case("@modified")).collect::<Vec<_>>().join(" ");
        let cat = CATEGORIES[self.category];
        let s = cx.global::<Settings>();
        let mut keys: Vec<_> = Self::all_entries()
            .into_iter()
            .filter(|(k, about)| {
                if searching {
                    (!modified_only || Self::is_modified(s, k)) && matches_query(k, about, &words)
                } else if cat == "Commonly Used" {
                    COMMON.contains(k)
                } else if cat == "Modified" {
                    Self::is_modified(s, k)
                } else {
                    category_of(k) == cat
                }
            })
            .map(|(k, _)| k)
            .collect();
        if !searching && cat == "Commonly Used" {
            keys.sort_by_key(|key| *key != "modules.containers.enabled");
        } else if searching {
            // Put settings named by the query before incidental mentions in descriptions.
            keys.sort_by_key(|key| !matches_query(key, "", &words));
        }
        keys
    }

    /// What assistive technology is told about the page: the same categories, rows, values and errors as on screen,
    /// at most `max` rows.
    pub fn access_view(&self, max: usize, window: &Window, cx: &App) -> AccessPage {
        let s = cx.global::<Settings>();
        let query = self.query.read(cx).text().to_string();
        let searching = !query.trim().is_empty();
        let keys = self.visible_keys(cx);
        let rows = keys
            .iter()
            .take(max)
            .map(|&key| {
                let entry = CATALOG.iter().find(|e| e.key == key);
                let about = entry.map_or("Color theme of the whole window and the editor", |e| e.about);
                let now = if key == "theme" { Value::String(s.theme.clone()) } else { current(s, key) };
                let control = match entry.map(|e| e.kind) {
                    None => AccessControl::Theme(theme_label(&shown(&now))),
                    Some(Kind::Bool) => AccessControl::Toggle(now.as_bool().unwrap_or(false)),
                    Some(Kind::Choice(opts)) => AccessControl::Choice(opts, now.as_str().map(str::to_string)),
                    Some(Kind::Number { .. } | Kind::Text) => {
                        AccessControl::Field(self.fields.get(key).map(|f| f.read(cx).text().to_string()).unwrap_or_default())
                    }
                };
                AccessSetting {
                    key,
                    title: row_title(key),
                    about: {
                        let mut about = crate::i18n::t(about).to_string();
                        if entry.is_some_and(|e| e.beta) {
                            about = format!("{}: {about}", crate::i18n::t("beta"));
                        }
                        about = format!("{about} {}", help_lines(key, entry.map(|e| e.kind), &current(&Settings::default(), key)).join(" "));
                        if self.has_draft(key, cx) {
                            about = format!("{about} {}", crate::i18n::t("Press Enter to apply"));
                        }
                        about
                    },
                    control,
                    modified: Self::is_modified(s, key),
                    error: self.errors.get(key).cloned(),
                    source: source_note(key, cx),
                    bounds: crate::painted::physical(&self.bounds, &SetFrame::Row(key), window),
                    reset_bounds: crate::painted::physical(&self.bounds, &SetFrame::Reset(key), window),
                    option_bounds: match entry.map(|e| e.kind) {
                        Some(Kind::Choice(opts)) => {
                            (0..opts.len()).map(|k| crate::painted::physical(&self.bounds, &SetFrame::Option(key, k), window)).collect()
                        }
                        _ => Vec::new(),
                    },
                }
            })
            .collect();
        let focused = if self.query.focus_handle(cx).is_focused(window) {
            Some(None)
        } else {
            self.fields.iter().find(|(_, f)| f.focus_handle(cx).is_focused(window)).map(|(key, _)| Some(*key))
        };
        AccessPage {
            categories: CATEGORIES
                .iter()
                .enumerate()
                .map(|(i, name)| (category_label(name), Self::category_count(name, s), i == self.category && !searching))
                .collect(),
            heading: if searching {
                crate::i18n::tn("{} result", "{} results", keys.len(), &[])
            } else {
                category_label(CATEGORIES[self.category]).to_string()
            },
            empty: keys.is_empty().then(|| {
                if CATEGORIES[self.category] == "Modified" && !searching {
                    crate::i18n::t("Nothing changed: every setting has its default value.")
                } else {
                    crate::i18n::t("No setting matches.")
                }
            }),
            query,
            rows,
            total: keys.len(),
            focused,
            search_bounds: crate::painted::physical(&self.bounds, &SetFrame::Search, window),
            category_bounds: (0..CATEGORIES.len()).map(|i| crate::painted::physical(&self.bounds, &SetFrame::Category(i), window)).collect(),
            button_bounds: [SetFrame::Json, SetFrame::Language, SetFrame::Keys, SetFrame::Icons, SetFrame::ResetAll]
                .map(|f| crate::painted::physical(&self.bounds, &f, window)),
        }
    }

    /// The theme row: a Dark and a Light preview, then every built-in theme as a dot with its name. Pointing at a theme shows it in the
    /// preview of its kind (a light theme in Light, a dark one in Dark); a click applies it. The button under them opens the full
    /// picker (user and extension themes, keyboard and screen readers).
    fn theme_control(&self, chosen: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = *palette(cx);
        let themes = builtin_themes();
        let (dark_id, light_id) = preview_ids(themes, chosen, self.theme_hover.as_deref());
        let chosen_dark = themes.iter().find(|t| t.id == chosen).map(|t| t.dark);
        let card = |id: &str, dark: bool| {
            let theme = themes.iter().find(|t| t.id == id);
            let selected = chosen_dark == Some(dark);
            let pal = theme.map_or(if dark { theme::DARK } else { theme::LIGHT }, |t| t.palette);
            let name = theme.map_or_else(String::new, |t| t.name.clone());
            div()
                .debug_selector(move || if dark { "theme-card-dark" } else { "theme-card-light" }.to_string())
                .w(px(252.))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .h(px(132.))
                        .w_full()
                        .rounded(px(theme::radius::MD))
                        .overflow_hidden()
                        .border_2()
                        .border_color(c(if selected { p.accent } else { p.border }))
                        .child(theme_preview(&pal)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(text::XS.0))
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(c(p.text)).child(if dark {
                            crate::i18n::t("Dark")
                        } else {
                            crate::i18n::t("Light")
                        }))
                        .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(c(p.text_muted)).child(name)),
                )
        };
        let chip = |id: String, name: String, pal: Option<theme::Palette>| {
            let selected = id == chosen;
            let (hover_id, value) = (id.clone(), id.clone());
            div()
                .id(SharedString::from(format!("theme-chip-{id}")))
                .debug_selector({
                    let id = id.clone();
                    move || format!("theme-chip-{id}")
                })
                // Every dot has the same width, so the names line up in columns whatever their length.
                .w(px(168.))
                .flex_none()
                .h(px(28.))
                .px(px(theme::SPACE[4]))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(theme::radius::MD))
                .cursor_pointer()
                .text_size(px(text::XS.0))
                .when(selected, |d| d.bg(c(p.surface_active)).text_color(c(p.text)))
                .when(!selected, |d| d.text_color(c(p.text_muted)).hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text))))
                .child(match pal {
                    Some(pal) => div()
                        .flex_none()
                        .size(px(12.))
                        .rounded_full()
                        .bg(c(pal.bg))
                        .border_1()
                        .border_color(c(pal.border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().size(px(6.)).rounded_full().bg(c(pal.accent))),
                    None => div()
                        .flex_none()
                        .size(px(12.))
                        .rounded_full()
                        .overflow_hidden()
                        .flex()
                        .child(div().w(px(6.)).h_full().bg(c(0x1f2428)))
                        .child(div().w(px(6.)).h_full().bg(c(0xf6f8fa))),
                })
                .child(div().min_w_0().flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis().child(name))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.theme_hover = Some(hover_id.clone());
                    } else if this.theme_hover.as_deref() == Some(hover_id.as_str()) {
                        this.theme_hover = None;
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::SetTheme(value.clone()))))
        };
        let mut chips = vec![chip("auto".into(), crate::i18n::t("Auto (follow system)").into(), None)];
        chips.extend(themes.iter().map(|t| chip(t.id.clone(), t.name.clone(), Some(t.palette))));
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(14.))
            .child(div().w_full().flex().gap(px(16.)).child(card(&dark_id, true)).child(card(&light_id, false)))
            .child(div().w_full().flex().flex_wrap().gap(px(4.)).children(chips))
            .child(
                div()
                    .id("set-theme")
                    .h(px(32.))
                    .px(px(theme::SPACE[4]))
                    .flex()
                    .items_center()
                    .gap(px(theme::SPACE[3]))
                    .rounded(px(theme::radius::SM))
                    .bg(c(p.surface_hover))
                    .cursor_pointer()
                    .hover(|d| d.bg(c(p.surface_active)))
                    .child(icon("palette", 14., p.accent))
                    .child(div().text_size(px(text::SM.0)).child(format!("{}: {}", crate::i18n::t("Theme"), theme_label(chosen))))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::PickTheme))),
            )
            .into_any_element()
    }

    /// The file icon row: a card per icon set showing a small file tree in that set's icons (folders, then files by language), so the
    /// choice is made by looking. Cards have one size and sit in columns; a click writes the setting.
    fn icon_theme_control(&self, chosen: &str, cx: &mut Context<Self>) -> gpui::AnyElement {
        use crate::icon_theme::{ALL, file_icon_in, folder_icon_in};
        let p = *palette(cx);
        let chosen = crate::icon_theme::IconTheme::from_setting(chosen);
        const FILES: [&str; 6] = ["main.rs", "index.ts", "package.json", "README.md", "Cargo.toml", ".gitignore"];
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .children(ALL.iter().enumerate().map(|(oi, set)| {
                let set = *set;
                let selected = set == chosen;
                let value = set.id().to_string();
                let row = |icon: gpui::AnyElement, name: &'static str, muted: bool| {
                    div()
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(icon)
                        .child(div().text_size(px(text::XS.0)).text_color(c(if muted { p.text_muted } else { p.text })).whitespace_nowrap().child(name))
                };
                div()
                    .id((SharedString::from("icon-card"), oi))
                    .debug_selector(move || format!("icon-card-{}", set.id()))
                    .relative()
                    .child(crate::painted::probe(&self.bounds, SetFrame::Option("workbench.iconTheme", oi)))
                    .w(px(200.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .cursor_pointer()
                    .child(
                        div()
                            .h(px(172.))
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .p(px(12.))
                            .rounded(px(theme::radius::MD))
                            .bg(c(p.surface))
                            .border_2()
                            .border_color(c(if selected { p.accent } else { p.border }))
                            .hover(|d| d.border_color(c(if selected { p.accent } else { p.border_input })))
                            .child(row(folder_icon_in(set, "src", true, 16., &p), "src", false))
                            .children(FILES.iter().map(|name| div().pl(px(14.)).child(row(file_icon_in(set, name, 16., &p), name, true)))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(text::XS.0))
                            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(c(p.text)).child(set.label()))
                            .when(selected, |d| d.child(icon("check", 12., p.accent))),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::Write("workbench.iconTheme".into(), Value::String(value.clone())))))
            }))
            .into_any_element()
    }

    fn entry_view(&self, key: &'static str, ix: usize, s: &Settings, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = *palette(cx);
        let entry: Option<&Entry> = CATALOG.iter().find(|e| e.key == key);
        let about = entry.map_or(crate::i18n::tr("Color theme of the whole window and the editor"), |e| e.about);
        let now = if key == "theme" { Value::String(s.theme.clone()) } else { current(s, key) };
        let default = if key == "theme" { Value::String("auto".into()) } else { current(&Settings::default(), key) };
        let modified = now != default && !(now.is_null() && default.is_null());
        let control: gpui::AnyElement = match (key, entry.map(|e| e.kind)) {
            ("theme", _) => self.theme_control(&shown(&now), cx),
            (_, Some(Kind::Bool)) => {
                let on = now.as_bool().unwrap_or(false);
                div()
                    .id(("sw", ix))
                    .flex_none()
                    .w(px(36.))
                    .h(px(20.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(c(if on { p.accent } else { p.surface_active }))
                    .border_1()
                    .border_color(c(if on { p.accent } else { p.border_input }))
                    .relative()
                    .child(div().absolute().top(px(2.)).left(px(if on { 18. } else { 2. })).size(px(14.)).rounded_full().bg(c(if on {
                        p.on_accent
                    } else {
                        p.text_muted
                    })))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::Write(key.to_string(), Value::Bool(!on)))))
                    .into_any_element()
            }
            ("workbench.iconTheme", _) => self.icon_theme_control(now.as_str().unwrap_or_default(), cx),
            (_, Some(Kind::Choice(opts))) => div()
                .flex()
                .flex_wrap()
                .gap(px(theme::SPACE[2]))
                .children(opts.iter().enumerate().map(|(oi, o)| {
                    let active = now.as_str() == Some(*o);
                    let value = (*o).to_string();
                    div()
                        .id((SharedString::from(format!("opt-{key}")), oi))
                        .relative()
                        .child(crate::painted::probe(&self.bounds, SetFrame::Option(key, oi)))
                        .h(px(32.))
                        .px(px(theme::SPACE[4]))
                        .flex()
                        .items_center()
                        .rounded(px(theme::radius::SM))
                        .text_size(px(text::XS.0))
                        .cursor_pointer()
                        .when(active, |d| d.bg(c(p.accent)).text_color(c(p.on_accent)))
                        .when(!active, |d| d.bg(c(p.surface_hover)).text_color(c(p.text)).hover(|d| d.bg(c(p.surface_active))))
                        .child(*o)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::Write(key.to_string(), Value::String(value.clone())))))
                }))
                .into_any_element(),
            (_, Some(Kind::Number { .. } | Kind::Text)) => match self.fields.get(key) {
                Some(f) => div()
                    .flex()
                    .items_center()
                    .w(px(if matches!(entry.map(|e| e.kind), Some(Kind::Text)) { 480. } else { 180. }))
                    .max_w_full()
                    .min_h(px(32.))
                    .bg(c(p.surface))
                    .border_1()
                    .border_color(c(if self.errors.contains_key(key) { p.danger } else { p.border_input }))
                    .rounded(px(theme::radius::SM))
                    .child(f.clone())
                    .into_any_element(),
                None => div().into_any_element(),
            },
            _ => div().into_any_element(),
        };
        let beta = entry.is_some_and(|e| e.beta);
        let (help_kind, help_default) = (entry.map(|e| e.kind), default.clone());
        let reset = (modified || self.has_draft(key, cx)).then(|| {
            div()
                .id(("reset", ix))
                .relative()
                .child(crate::painted::probe(&self.bounds, SetFrame::Reset(key)))
                .flex_none()
                .cursor_pointer()
                .text_size(px(text::XXS.0))
                .text_color(c(p.accent))
                .hover(|d| d.underline())
                .child(crate::i18n::t("Reset"))
                .tooltip(|_, cx| {
                    cx.new(|_| crate::workbench::Tooltip(crate::i18n::t("Back to the default (removes the value from settings.jsonc)").into())).into()
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.synced_fields.remove(key);
                    this.errors.remove(key);
                    cx.emit(SettingsEvent::Write(key.to_string(), Value::Null));
                }))
        });
        div()
            .id(("setting", ix))
            .debug_selector(move || format!("setting-row-{key}"))
            .relative()
            .child(crate::painted::probe(&self.bounds, SetFrame::Row(key)))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .py(px(24.))
            .border_b_1()
            .border_color(c(p.border))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .children(modified.then(|| div().flex_none().size(px(6.)).rounded_full().bg(c(p.accent))))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_size(px(text::SM.0)).child(row_title(key)))
                    .child(
                        div()
                            .id(SharedString::from(format!("help-{key}")))
                            .debug_selector(move || format!("setting-help-{key}"))
                            .flex_none()
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(|d| d.bg(c(p.surface_hover)))
                            .child(icon("circle-help", 15., p.text_muted))
                            .tooltip(move |_, cx| {
                                let lines = help_lines(key, help_kind, &help_default);
                                cx.new(|_| HelpTip(lines)).into()
                            }),
                    )
                    .children(beta.then(|| {
                        div()
                            .id(("beta", ix))
                            .debug_selector(move || format!("setting-beta-{key}"))
                            .flex_none()
                            .h(px(16.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(c(p.warning))
                            .text_color(c(ui::readable_on(p.warning)))
                            .text_size(px(text::XXS.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(crate::i18n::t("beta"))
                            .tooltip(|_, cx| cx.new(|_| crate::workbench::Tooltip(beta_note().into())).into())
                    }))
                    .children(reset),
            )
            .child(
                div()
                    .debug_selector(move || format!("setting-description-{key}"))
                    .text_size(px(text::SM.0))
                    .line_height(px(20.))
                    .text_color(c(p.text_muted))
                    .child(crate::i18n::t(about).to_string()),
            )
            .child(div().font_family(ui::MONO_FONT).text_size(px(text::XXS.0)).text_color(c(p.line_number)).child(key.to_string()))
            .children(
                source_note(key, cx)
                    .map(|note| div().debug_selector(move || format!("setting-source-{key}")).text_size(px(text::XS.0)).text_color(c(p.accent)).child(note)),
            )
            .child(
                div()
                    .debug_selector(move || format!("setting-control-{key}"))
                    .w_full()
                    .min_w_0()
                    .pt(px(4.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(8.))
                    .child(control)
                    .when(self.has_draft(key, cx), |d| {
                        d.child(div().text_size(px(text::XS.0)).text_color(c(p.text_muted)).child(crate::i18n::t("Press Enter to apply")))
                    }),
            )
            .when_some(self.errors.get(key).cloned(), |d, e| d.child(div().text_size(px(text::XS.0)).text_color(c(p.danger)).child(e)))
            .into_any_element()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *palette(cx);
        let s = cx.global::<Settings>().clone();
        let keys = self.visible_keys(cx);
        let searching = !self.query.read(cx).text().trim().is_empty();
        self.bounds.borrow_mut().clear();
        let rows: Vec<gpui::AnyElement> = keys.iter().enumerate().map(|(i, k)| self.entry_view(k, i, &s, cx)).collect();
        let compact = self.compact;
        let entity = cx.weak_entity();
        let nav = CATEGORIES.iter().enumerate().map(|(i, name)| {
            let active = i == self.category && !searching;
            let count = Self::category_count(name, &s);
            let hot = *name == "Modified" && count > 0;
            div()
                .id(("set-cat", i))
                .relative()
                .child(crate::painted::probe(&self.bounds, SetFrame::Category(i)))
                .flex_none()
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(if compact { 8. } else { 12. }))
                .rounded(px(theme::radius::MD))
                .cursor_pointer()
                .text_size(px(text::SM.0))
                .when(active, |d| d.bg(c(p.surface_active)).text_color(c(p.text)))
                .when(!active, |d| d.text_color(c(p.text_muted)).hover(|d| d.bg(c(p.surface_hover))))
                .child(icon(category_icon(name), 16., if active { p.text } else { p.text_muted }))
                .child(div().when(!compact, |d| d.flex_1()).child(category_label(name)))
                .child(div().flex_none().text_size(px(text::XXS.0)).text_color(c(if hot { p.accent } else { p.line_number })).child(count.to_string()))
                .on_click(cx.listener(move |this, _, _, cx| this.select_category(i, cx)))
        });
        let heading =
            if searching { crate::i18n::tn("{} result", "{} results", rows.len(), &[]) } else { category_label(CATEGORIES[self.category]).to_string() };
        let tools = [
            ("set-open-json", "Open settings.jsonc", "file-json", SetFrame::Json),
            ("set-language", "Language Settings…", "code", SetFrame::Language),
            ("set-open-keys", "Keyboard Shortcuts", "keyboard", SetFrame::Keys),
            ("set-icon-theme", "File icon theme…", "folder-tree", SetFrame::Icons),
            ("set-reset-all", "Reset All Settings…", "rotate-ccw", SetFrame::ResetAll),
        ]
        .into_iter()
        .map(|(id, label, glyph, frame)| {
            div()
                .id(id)
                .relative()
                .child(crate::painted::probe(&self.bounds, frame))
                .h(px(if compact { 28. } else { 30. }))
                .px(px(if compact { 6. } else { 10. }))
                .flex()
                .items_center()
                .rounded(px(theme::radius::SM))
                .cursor_pointer()
                .hover(|d| d.bg(c(p.surface_hover)).text_color(c(p.text)))
                .text_size(px(text::XS.0))
                .text_color(c(p.text_muted))
                .when(compact, |d| d.child(icon(glyph, 14., p.text_muted)))
                .when(!compact, |d| d.child(crate::i18n::t(label)))
                .tooltip(move |_, cx| cx.new(|_| crate::workbench::Tooltip(crate::i18n::t(label).into())).into())
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(match frame {
                        SetFrame::Json => SettingsEvent::OpenJson,
                        SetFrame::Language => SettingsEvent::ConfigureLanguage,
                        SetFrame::Keys => SettingsEvent::OpenKeybindings,
                        SetFrame::Icons => SettingsEvent::PickIconTheme,
                        _ => SettingsEvent::ResetAll,
                    });
                }))
        });
        div()
            .id("settings-page")
            .debug_selector(|| "settings-page".to_string())
            .relative()
            .child(
                gpui::canvas(
                    |bounds, _, _| bounds.size.width < px(760.),
                    move |_, measured, _, cx| {
                        if compact != measured {
                            let entity = entity.clone();
                            cx.defer(move |cx| {
                                entity
                                    .update(cx, |page, cx| {
                                        if page.compact != measured {
                                            page.compact = measured;
                                            cx.notify();
                                        }
                                    })
                                    .ok();
                            });
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .key_context("SettingsPage")
            .track_focus(&self.focus_handle)
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(c(p.bg))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(if compact { 12. } else { 16. }))
                    .px(px(if compact { 12. } else { 32. }))
                    .py(px(if compact { 12. } else { 24. }))
                    .border_b_1()
                    .border_color(c(p.border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(icon("settings", if compact { 18. } else { 20. }, p.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(if compact { text::LG.0 } else { text::XL.0 }))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(crate::i18n::t("Settings")),
                                    ),
                            )
                            .child(div().min_w_0().flex().flex_wrap().justify_end().gap(px(if compact { 0. } else { 4. })).children(tools)),
                    )
                    .child(
                        crate::ui::input_box("settings-search-box", &p, p.surface, self.query.focus_handle(cx).is_focused(window))
                            .relative()
                            .child(crate::painted::probe(&self.bounds, SetFrame::Search))
                            .w_full()
                            .min_h(px(36.))
                            .child(crate::ui::search_icon(&p))
                            .child(div().flex_1().min_w_0().child(self.query.clone())),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .when(compact, |d| d.flex_col())
                    .child(
                        div()
                            .id("settings-categories")
                            .debug_selector(|| "settings-categories".to_string())
                            .flex_none()
                            .min_w_0()
                            .flex()
                            .gap(px(4.))
                            .p(px(if compact { 8. } else { 12. }))
                            .when(compact, |d| d.w_full().overflow_x_scroll().border_b_1())
                            .when(!compact, |d| d.w(px(208.)).h_full().flex_col().overflow_y_scroll().border_r_1())
                            .border_color(c(p.border))
                            .children(nav),
                    )
                    .child(
                        div()
                            .id("settings-list")
                            .debug_selector(|| "settings-list".to_string())
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .overflow_y_scroll()
                            .px(px(if compact { 20. } else { 32. }))
                            .py(px(28.))
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(880.))
                                    .mx_auto()
                                    .child(div().pb(px(4.)).text_size(px(text::LG.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(heading))
                                    .children(rows)
                                    .when(keys.is_empty(), |d| {
                                        d.child(div().pt(px(24.)).text_color(c(p.text_muted)).child(if CATEGORIES[self.category] == "Modified" && !searching {
                                            crate::i18n::t("Nothing changed: every setting has its default value.")
                                        } else {
                                            crate::i18n::t("No setting matches.")
                                        }))
                                    }),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
#[path = "settings_page_tests.rs"]
mod tests;
