//! Settings: `~/.config/codeyard/settings.jsonc` and `keybindings.jsonc`.
//! JSONC (comments and trailing commas allowed). A bad value never breaks the app:
//! that key falls back to its default and a warning is recorded.

use gpui::Global;
use serde_json::{Map, Value};

/// The open-tab limit (`workbench.editor.limit.value`): its bounds and the value used until it is set.
pub const MIN_EDITOR_LIMIT: usize = 1;
pub const MAX_EDITOR_LIMIT: usize = 100;
pub const DEFAULT_EDITOR_LIMIT: usize = 10;

/// What happens when the app starts without arguments (`window.startup`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Startup {
    /// Welcome screen: recent folders are listed, nothing (SSH included) reconnects by itself.
    #[default]
    Welcome,
    /// Like a browser: the last folder (or SSH server) and tabs come back as they were.
    Continue,
    /// Blank window: no welcome content, just the faint logo.
    Blank,
}

impl Startup {
    pub fn id(self) -> &'static str {
        match self {
            Startup::Welcome => "welcome",
            Startup::Continue => "continue",
            Startup::Blank => "blank",
        }
    }

    pub fn from_id(id: &str) -> Option<Startup> {
        [Startup::Welcome, Startup::Continue, Startup::Blank].into_iter().find(|s| s.id() == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AutoSave {
    Off,
    /// This many ms after the last edit.
    AfterDelay(u64),
    /// When the editor loses focus.
    OnFocusChange,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Optional Docker / Dev Container module; user settings only.
    pub docker_enabled: bool,
    /// Optional static web preview server; user settings only.
    pub web_preview_enabled: bool,
    pub web_preview: crate::web_preview_config::Config,
    pub theme: String,
    pub editor_font_family: Option<String>,
    pub editor_font_size: f32,
    pub editor_line_height: f32,
    /// `None`: guess from the file.
    pub tab_size: Option<usize>,
    pub insert_spaces: Option<bool>,
    pub word_highlight: bool,
    pub indent_guides: bool,
    pub trim_trailing_whitespace: bool,
    pub insert_final_newline: bool,
    /// Remove the blank lines at the end of a file when saving (`files.trimFinalNewlines`).
    pub trim_final_newlines: bool,
    pub auto_save: AutoSave,
    /// Which keys the keystroke display shows and for how long (`screencast.mode`, `screencast.duration` in ms).
    pub screencast_mode: crate::screencast::Mode,
    pub screencast_duration: u32,
    /// Names/globs hidden in the tree and skipped by search and quick open.
    pub files_exclude: Vec<String>,
    /// Coverage reports the Testing view reads, relative to the folder (`testing.coverageFiles`, globs allowed).
    pub testing_coverage_files: Vec<String>,
    pub search_max_results: u32,
    // --- git-sync ---
    /// Fetch in the background while the window is in front (`git.autofetch`, every `git.autofetchPeriod` seconds).
    pub git_autofetch: bool,
    pub git_autofetch_period: u32,
    pub git_auto_pull: String,
    /// Ask before a sync that pulls or pushes.
    pub git_confirm_sync: bool,
    /// How a pull joins diverged branches: as git is configured (the default), rebase or merge.
    pub git_rebase_when_sync: crate::git::PullMode,
    pub git_prune_on_fetch: bool,
    pub git_pull_tags: bool,
    /// Fetch every remote before pulling.
    pub git_fetch_on_pull: bool,
    /// "none", "push" or "sync": what runs after a commit.
    pub git_post_commit: String,
    /// Commit all tracked changes when nothing is staged.
    pub git_smart_commit: bool,
    // --- structural ---
    /// Most files a structural search reads and parses.
    pub search_structural_max_files: usize,
    // --- compare ---
    /// Globs the folder comparison skips on both sides.
    pub compare_ignore: Vec<String>,
    /// Entries per side before the folder comparison stops and says so.
    pub compare_max_files: u32,
    pub terminal_shell: Option<String>,
    pub terminal_font_size: f32,
    /// `terminal.fontFamily`; unset: the editor's font (see `Settings::terminal_font`).
    pub terminal_font_family: Option<String>,
    /// Row height as a multiple of the terminal's font size.
    pub terminal_line_height: f32,
    pub terminal_scrollback: usize,
    /// A program may erase the whole history with `CSI 3 J` (`terminal.allowClearHistory`); off: it cannot.
    pub terminal_allow_clear_history: bool,
    /// Programs may draw pictures (`terminal.images`).
    pub terminal_images: bool,
    /// The command whose output fills the view stays pinned at the top (`terminal.stickyScroll.enabled`).
    pub terminal_sticky_scroll: bool,
    /// Commands that keep a shortcut a program in the terminal would otherwise get (`terminal.commandsToSkipShell`).
    pub terminal_commands_to_skip_shell: Vec<String>,
    /// Lines of each terminal's history saved for the next start (`terminal.persistentScrollback`; 0: none).
    pub terminal_persistent_scrollback: usize,
    /// Minutes terminals keep running after Codeyard quits, crashes or is killed (`terminal.persistentSessionTimeout`; 0: not kept).
    pub terminal_persistent_session_timeout: u64,
    /// Minutes an SSH project's terminals keep running on the server when the connection drops (`terminal.disconnectedSessionTimeout`;
    /// 0: they end with the connection).
    pub terminal_disconnected_session_timeout: u64,
    pub terminal_scroll_sensitivity: f32,
    /// When a program in the terminal may put text on the clipboard (OSC 52): "copy" (right after you copy in it: a drag or a
    /// double-click let go, or Ctrl+C), "always" or "off".
    pub terminal_allow_clipboard_write: String,
    /// Where a right click goes while a program reads the mouse: "menu" (the terminal's menu) or "program"
    /// (`terminal.rightClick`; Shift or ⌥ still opens the menu).
    pub terminal_right_click: String,
    /// A program that reads the mouse is also told where the pointer moves while no button is held (`terminal.mouseHover`).
    pub terminal_mouse_hover: bool,
    /// zsh, bash, fish and PowerShell mark prompts, commands and their folder (`terminal.shellIntegration`).
    pub terminal_shell_integration: bool,
    /// The bell and program notifications (OSC 9/777) show a notice and flag the taskbar (`terminal.notifications`).
    pub terminal_notifications: bool,
    /// The recent commands and folders of a workspace are kept for the next start (`terminal.history.persist`).
    pub terminal_history_persist: bool,
    /// A failed command with a usual way out gets a light bulb with quick fixes (`terminal.quickFixes.enabled`).
    pub terminal_quick_fixes: bool,
    /// A sound when a project starts waiting for the person (`terminal.notificationSound`); off by default.
    pub terminal_notification_sound: bool,
    /// When a change in a project posts a banner of the system (`terminal.systemNotifications`).
    pub terminal_system_notifications: crate::workbench::rail_notify::NotifyMode,
    /// Commands kept for a quick start in a new terminal, e.g. `claude`, `codex` (`terminal.commands`).
    pub terminal_commands: Vec<String>,
    /// When a finished mouse selection goes to the clipboard: "agents" (Claude Code or Codex runs), "always", "off".
    pub terminal_copy_on_selection: String,
    /// What a maximized panel does when something opens in the editor area: "half", "restore" or "tab" (`workbench.panel.openFromMaximized`).
    pub panel_open_from_maximized: String,
    /// The first terminal opened in a window fills the editor area (`workbench.panel.firstTerminalMaximized`).
    pub panel_first_terminal_maximized: bool,
    /// What the log file records (`diagnostics.logLevel`).
    pub log_level: crate::diagnostics::log::Level,
    /// Whether a language server's multi-file edit is reviewed before it is applied (`editor.refactorPreview`).
    pub refactor_preview: crate::lsp::refactor::plan::ReviewMode,
    /// Closing a terminal asks first: "running" (a program is in the foreground), "always" or "never".
    pub terminal_confirm_close: String,
    /// Terminal profiles per operating system of the machine (`terminal.profiles.macos` / `.linux` / `.windows`).
    pub terminal_profiles: std::collections::BTreeMap<String, Vec<crate::terminal_profiles::Profile>>,
    /// Profile new terminals use (`terminal.defaultProfile`).
    pub terminal_default_profile: Option<String>,
    /// What pasting into the terminal removes (`terminal.sanitizePaste`).
    pub terminal_sanitize_paste: crate::terminal_paste::Sanitize,
    /// When a paste of several lines asks first (`terminal.warnMultilinePaste`).
    pub terminal_warn_multiline: crate::terminal_paste::WarnMultiline,
    pub stop_runtime_on_quit: bool,
    pub restore_session: bool,
    /// Whether to start with the welcome screen or continue where you left off.
    pub startup: Startup,
    pub hot_exit: bool,
    /// `localHistory.enabled`: a copy of a file is kept on every save.
    pub local_history: bool,
    /// `localHistory.exclude`: patterns of files that are not copied, added to the built-in list of secret files.
    pub local_history_exclude: Vec<String>,
    /// `localHistory.remote`: whether copies of a server's files are kept on this computer.
    pub local_history_remote: crate::history::Remote,
    /// Small preview on the right (off by default).
    pub minimap: bool,
    /// Long lines wrap at the window width (⌥Z).
    pub word_wrap: bool,
    /// Tab and Shift+Tab move the focus out of the editor instead of indenting (⌃⇧M); not saved, it is a switch for now.
    pub tab_focus_mode: bool,
    /// With `editor.wordWrap` "wordWrapColumn" or "bounded": the column and whether the window edge may come first.
    pub word_wrap_limit: Option<(usize, bool)>,
    /// The active file is selected and visible in the tree.
    pub auto_reveal: bool,
    /// Deleted files go to the Trash, or on an SSH host to its folder of deleted files (`files.enableTrash`, off: deletes are
    /// permanent and ask first).
    pub enable_trash: bool,
    /// In files without a language server, suggest words from the document.
    pub word_based_suggestions: bool,
    /// Whether the cursor blinks (`editor.cursorBlinking`; "solid" turns it off).
    pub cursor_blinking: bool,
    /// Cmd/Ctrl + mouse wheel over an editor zooms its text (`editor.mouseWheelZoom`; editor_zoom.rs).
    pub mouse_wheel_zoom: bool,
    /// Selected text can be dragged to another place (`editor.dragAndDrop`; editor_text_drag.rs).
    pub drag_and_drop: bool,
    /// The key a click holds to add a cursor (`editor.multiCursorModifier`): "alt" or "ctrlCmd" (then Alt-click goes to the definition).
    pub multi_cursor_modifier: crate::multi_cursor::MultiCursorModifier,
    /// Format with the language server on save.
    pub format_on_save: bool,
    /// What a save formats: the whole file or only the lines changed against source control (`editor.formatOnSaveMode`).
    pub format_on_save_mode: crate::save_format::FormatOnSaveMode,
    /// Code actions run on save (`editor.codeActionsOnSave`), e.g. `source.organizeImports`.
    pub code_actions_on_save: Vec<String>,
    /// `editor.formatters`: (language id, `lsp` or the id of an extension that formats it).
    pub formatters: Vec<(String, String)>,
    /// Format pasted text with the language server (`editor.formatOnPaste`).
    pub format_on_paste: bool,
    /// Ask the server to format on triggers like `}` `;` Enter (`editor.formatOnType`).
    pub format_on_type: bool,
    /// Apply `.editorconfig` rules.
    pub editorconfig: bool,
    /// Language server type/parameter hints (at the end of the line).
    pub inlay_hints: bool,
    pub code_lens: bool,
    /// Mark invisible and confusable Unicode characters with a box.
    pub unicode_highlight: bool,
    pub semantic_highlighting: bool,
    /// Expand an Emmet abbreviation with Tab (`emmet.triggerExpansionOnTab`).
    pub emmet: bool,
    /// Language of the upper/lower-case commands (`editor.caseLocale`): "auto", "tr" or "en".
    pub case_locale: String,
    /// Font ligatures (`editor.fontLigatures`).
    pub font_ligatures: bool,
    /// HTML/XML/JSX: the tag name changes together with its matching tag.
    pub linked_editing: bool,
    /// Commands run from an untrusted folder (tasks, debugging, project-level
    /// `terminal.shell` / `lsp.servers`) ask for confirmation (`security.workspaceTrust.enabled`).
    pub workspace_trust: bool,
    /// Ask about an untrusted folder when it opens: "once" (until answered), "always" or "never"
    /// (`security.workspaceTrust.startupPrompt`).
    pub workspace_trust_prompt: String,
    /// Open the diff view as a single column (inline).
    pub diff_inline: bool,
    /// Auto-close brackets and quotes.
    pub auto_close_brackets: bool,
    /// Write the closing tag when `>` ends an opening tag, and complete a tag name after `</` (`editor.autoClosingTags`).
    pub auto_close_tags: bool,
    /// Enter in a Markdown list item continues the list (`markdown.editor.listContinuation`; editor_markdown.rs).
    pub markdown_list_continuation: bool,
    /// Pasting a URL over selected Markdown text makes it a link (`markdown.editor.pasteUrlAsLink`; editor_markdown.rs).
    pub markdown_paste_url_as_link: bool,
    /// Whether ports opened later over SSH are forwarded automatically.
    pub ports_auto_forward: bool,
    /// Say where each forward goes when it opens (`ports.notifyForwards`).
    pub ports_notify_forwards: bool,
    /// Local addresses forwarded ports listen on (`ports.localBind`: this computer only, or every interface).
    pub ports_local_bind: host::forward::LocalBind,
    /// Per-port label, protocol and detection behaviour (`ports.rules`).
    pub ports_rules: Vec<crate::port_forwards::PortRule>,
    /// Whether language servers are enabled.
    pub lsp_enabled: bool,
    /// Language key → command, arguments, settings and initialization options (`None`: disabled for that language).
    /// Overrides the defaults.
    pub lsp_servers: Vec<ServerOverride>,
    /// Files that are not UTF-8 (and have no BOM) are read with this encoding.
    pub fallback_encoding: crate::encoding::Encoding,
    /// Chains of folders that each hold a single subfolder show on one row ("a/b/c").
    pub compact_folders: bool,
    /// "default" (folders first), "filesFirst", "mixed", "type".
    pub sort_order: String,
    pub explorer_nesting: crate::tree::nesting::Nesting,
    /// "Open Editors" section above the explorer.
    pub open_editors: bool,
    /// Vertical rulers (column numbers).
    pub rulers: Vec<usize>,
    /// "none", "boundary" (all but between words), "all".
    pub render_whitespace: String,
    /// "on", "off", "relative".
    pub line_numbers: String,
    /// "line", "block", "underline".
    pub cursor_style: String,
    /// Matching bracket pairs are colored by depth.
    pub bracket_colors: bool,
    /// Scope headers (function/class line) stay pinned at the top.
    pub sticky_scroll: bool,
    /// Color swatch next to #rrggbb.
    pub color_decorators: bool,
    /// File and folder icon theme (`workbench.iconTheme`).
    pub icon_theme: String,
    /// A keymap preset from an installed extension, `<publisher.name>/<label>` (`keymap.preset`); empty: none.
    pub keymap_preset: String,
    /// `extensions.enabled`: false loads no extension, like `--no-extensions` but kept across sessions.
    pub extensions_enabled: bool,
    /// `extensions.autoUpdate`: what happens when a registry has a newer version of an installed extension. User
    /// settings only.
    pub extension_auto_update: ext_core::update::AutoUpdate,
    /// `extensions.registries`: registries besides the public one (user settings only).
    pub extension_registries: Vec<ext_core::registry::Registry>,
    /// Values of settings that installed extensions declare (`ext.<publisher.name>.<key>`), checked against their type.
    pub ext_settings: std::collections::BTreeMap<String, Value>,
    pub status_bar: bool,
    /// Status bar entries hidden from the bar's context menu (`crate::status_items` ids, or an extension entry's id).
    pub status_bar_hidden: Vec<String>,
    pub activity_bar: bool,
    /// Explorer indent width (px).
    pub tree_indent: f32,
    /// Also ask for confirmation when moving to the Trash.
    pub confirm_delete: bool,
    /// Ask when moving by drag and drop in the explorer.
    pub confirm_drag_and_drop: bool,
    /// Validate JSON and YAML files against their schema (diagnostics, hover, completion).
    pub schema_validate: bool,
    /// Download schemas from SchemaStore (cached); when off, only local and cached schemas are used.
    pub schema_download: bool,
    /// `json.schemas` and `yaml.schemas`: (file patterns, schema URL or path).
    pub schema_associations: Vec<(Vec<String>, String)>,
    /// Spell checking: enabled or not, whether comments in code are checked too, which dictionaries (`en` ships with the app).
    pub spelling: bool,
    pub spelling_comments: bool,
    pub spell_languages: Vec<String>,
    /// `rust.features`, `rust.noDefaultFeatures`, `rust.profile`, `rust.targetDir`: how Run and Debug build with Cargo.
    pub rust_build: crate::cargo_project::BuildOptions,
    /// `rust.cargo.dependencyLookups`: Cargo.toml hints, completion and hover ask crates.io (cargo_deps.rs).
    pub rust_dependency_lookups: bool,
    // --- data ---
    /// Data lens: spaces per level in JSON and YAML output, and whether output keys are sorted.
    pub data_indent: usize,
    pub data_sort_keys: bool,
    /// Where `.http` requests run: "workspace" (on the server when you are on SSH) or "local".
    pub http_run_on: String,
    /// `never`, `remote` (first request to each non-local host per session) or `always`; see `schema::gate`.
    pub http_confirm: String,
    /// UI language (`ui.language`): "auto" (system language), "en" or "tr"; user settings only. "en" in tests.
    pub ui_language: String,
    /// Interface scale (`ui.scale`): every window's layout, text and hit regions, on top of the display's own scale.
    /// Always within `UI_SCALE_MIN..=UI_SCALE_MAX`; user settings only.
    pub ui_scale: f32,
    /// Update checks (`update.check`); user settings only, because it decides whether the app contacts the network by itself.
    pub update_check: crate::update::Policy,
    /// Folder hierarchy lines in the explorer.
    pub tree_guides: bool,
    /// Whether the Git graph shows the author (avatar and name) and the short hash.
    pub graph_show_author: bool,
    pub graph_show_hash: bool,
    /// Default view of the Git graph: "graph", "compact" or "dates".
    pub graph_view: String,
    /// Search is case-insensitive unless an uppercase letter is typed.
    pub search_smart_case: bool,
    pub search_line_numbers: bool,
    /// "auto", "alwaysCollapse", "alwaysExpand".
    pub search_collapse: String,
    /// Maximum commits in the Git graph; maximum commits in TIMELINE.
    pub graph_limit: usize,
    pub timeline_limit: usize,
    /// The graph shows all branches by default.
    pub graph_all_branches: bool,
    /// Author/time of the cursor line at the end of the line (`git.inlineBlame`).
    pub inline_blame: bool,
    pub render_line_highlight: bool,
    pub match_brackets: bool,
    pub folding: bool,
    /// `workbench.colorCustomizations`: (theme id or name (every theme if empty), role, color).
    pub color_overrides: Vec<(Option<String>, String, u32)>,
    /// UI font (`workbench.fontFamily`).
    pub ui_font: Option<String>,
    pub show_tabs: bool,
    /// `workbench.editor.highlightModifiedTabs`: a tab with unsaved changes gets a coloured line on its top edge.
    pub highlight_modified_tabs: bool,
    /// `workbench.editor.limit.enabled` / `.value`: a group that would hold more tabs than the limit closes its least recently
    /// used saved, unpinned tab that is not in front (`editor_limit`, within `MIN_EDITOR_LIMIT..=MAX_EDITOR_LIMIT`).
    pub editor_limit_enabled: bool,
    pub editor_limit: usize,
    /// `workbench.editor.centeredLayout`: the starting choice, used until the toggle has been used once (its last choice is then shared by all windows); `centered_layout_width` is the
    /// column's width in logical px, within `centered_layout::MIN_WIDTH..=MAX_WIDTH`.
    pub centered_layout: bool,
    pub centered_layout_width: f32,
    pub tab_icons: bool,
    /// "hover", "always", "off".
    pub tab_close: String,
    /// Leave out animations (`workbench.reduceMotion`): `None` follows the system ("auto").
    pub reduce_motion: Option<bool>,
    pub breadcrumbs: bool,
    pub cursor_width: f32,
    pub hover_enabled: bool,
    pub quick_suggestions: bool,
    /// Additionally skipped by search (`search.exclude`).
    pub search_exclude: Vec<String>,
    /// `files.associations`: (glob, language or extension).
    pub file_associations: Vec<(String, String)>,
    /// What language blocks (`"[rust]": { … }`) set, over the plain values whichever file those come from.
    pub languages: Languages,
}

/// Language key → server entry; `None`: disabled for that language.
pub type ServerOverride = (String, Option<crate::lsp::ServerSpec>);

impl Global for Settings {}

impl Settings {
    /// Whether to show welcome content in an empty editor (only `window.startup = "blank"` does not).
    pub fn shows_welcome(&self) -> bool {
        self.startup != Startup::Blank
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            docker_enabled: false,
            web_preview_enabled: false,
            web_preview: crate::web_preview_config::Config::default(),
            theme: "auto".into(),
            editor_font_family: None,
            editor_font_size: theme::text::CODE.0,
            editor_line_height: theme::text::CODE.1,
            tab_size: None,
            insert_spaces: None,
            word_highlight: true,
            indent_guides: true,
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            trim_final_newlines: false,
            auto_save: AutoSave::Off,
            screencast_mode: Default::default(),
            screencast_duration: crate::screencast::DEFAULT_DURATION_MS,
            files_exclude: vec![".git".into(), ".DS_Store".into()],
            testing_coverage_files: crate::coverage::DEFAULT_FILES.iter().map(|f| f.to_string()).collect(),
            search_max_results: 2000,
            // --- git-sync ---
            git_autofetch: true,
            git_autofetch_period: 180,
            git_auto_pull: "off".into(),
            git_confirm_sync: false,
            git_rebase_when_sync: crate::git::PullMode::Git,
            git_prune_on_fetch: true,
            git_pull_tags: true,
            git_fetch_on_pull: false,
            git_post_commit: "none".into(),
            git_smart_commit: true,
            // --- structural ---
            search_structural_max_files: 5000,
            // --- compare ---
            compare_ignore: vec![".git".into(), "node_modules".into(), "target".into()],
            compare_max_files: 50_000,
            terminal_shell: None,
            terminal_font_size: theme::text::CODE.0,
            terminal_font_family: None,
            terminal_line_height: crate::terminal::LINE_HEIGHT,
            terminal_scrollback: 50_000,
            terminal_allow_clear_history: false,
            terminal_images: true,
            terminal_sticky_scroll: true,
            terminal_commands_to_skip_shell: Vec::new(),
            terminal_persistent_scrollback: 0,
            terminal_persistent_session_timeout: 5,
            terminal_disconnected_session_timeout: 180,
            terminal_scroll_sensitivity: 2.,
            terminal_allow_clipboard_write: "copy".into(),
            terminal_right_click: "menu".into(),
            terminal_mouse_hover: false,
            terminal_shell_integration: true,
            terminal_notifications: true,
            terminal_history_persist: true,
            terminal_quick_fixes: true,
            terminal_notification_sound: false,
            terminal_system_notifications: Default::default(),
            terminal_commands: Vec::new(),
            terminal_copy_on_selection: "agents".into(),
            panel_open_from_maximized: "half".into(),
            panel_first_terminal_maximized: true,
            log_level: crate::diagnostics::log::Level::Info,
            refactor_preview: Default::default(),
            terminal_confirm_close: "agent".into(),
            terminal_profiles: Default::default(),
            terminal_default_profile: None,
            terminal_sanitize_paste: Default::default(),
            terminal_warn_multiline: Default::default(),
            stop_runtime_on_quit: false,
            restore_session: true,
            startup: Startup::Welcome,
            hot_exit: true,
            local_history: true,
            local_history_exclude: Vec::new(),
            local_history_remote: crate::history::Remote::default(),
            auto_close_brackets: true,
            auto_close_tags: true,
            markdown_list_continuation: true,
            markdown_paste_url_as_link: true,
            format_on_save: false,
            format_on_save_mode: crate::save_format::FormatOnSaveMode::File,
            code_actions_on_save: Vec::new(),
            formatters: Vec::new(),
            format_on_paste: false,
            format_on_type: false,
            editorconfig: true,
            inlay_hints: true,
            code_lens: true,
            unicode_highlight: true,
            semantic_highlighting: true,
            emmet: true,
            case_locale: "auto".into(),
            font_ligatures: false,
            linked_editing: true,
            // Tests treat folders as trusted; those exercising the trust gate turn this on.
            workspace_trust: !cfg!(test),
            // Like the gate itself, off in tests: the many tests that open folders would each be asked.
            workspace_trust_prompt: if cfg!(test) { "never" } else { "once" }.into(),
            diff_inline: false,
            minimap: true,
            word_wrap: false,
            tab_focus_mode: false,
            word_wrap_limit: None,
            auto_reveal: true,
            cursor_blinking: true,
            mouse_wheel_zoom: false,
            drag_and_drop: true,
            multi_cursor_modifier: crate::multi_cursor::MultiCursorModifier::Alt,
            word_based_suggestions: true,
            enable_trash: false,
            ports_auto_forward: true,
            ports_notify_forwards: false,
            ports_local_bind: host::forward::LocalBind::Loopback,
            ports_rules: Vec::new(),
            // Unit tests never launch an installed language server; LSP integration tests turn it on explicitly.
            lsp_enabled: !cfg!(test),
            lsp_servers: Vec::new(),
            fallback_encoding: crate::encoding::Encoding::Windows1254,
            compact_folders: true,
            sort_order: "default".into(),
            explorer_nesting: crate::tree::nesting::Nesting::default().with_enabled(crate::tree::nesting::ENABLED_BY_DEFAULT),
            open_editors: true,
            rulers: Vec::new(),
            render_whitespace: "none".into(),
            line_numbers: "on".into(),
            cursor_style: "line".into(),
            bracket_colors: true,
            sticky_scroll: true,
            color_decorators: true,
            icon_theme: crate::icon_theme::ALL[0].id().into(),
            keymap_preset: String::new(),
            extensions_enabled: true,
            extension_auto_update: ext_core::update::AutoUpdate::Install,
            extension_registries: Vec::new(),
            ext_settings: std::collections::BTreeMap::new(),
            status_bar: true,
            status_bar_hidden: Vec::new(),
            activity_bar: true,
            tree_indent: theme::layout::TREE_INDENT,
            confirm_delete: true,
            confirm_drag_and_drop: true,
            schema_validate: true,
            schema_download: true,
            schema_associations: Vec::new(),
            spelling: true,
            spelling_comments: true,
            spell_languages: vec!["en".into()],
            rust_build: Default::default(),
            rust_dependency_lookups: false,
            data_indent: 2,
            data_sort_keys: false,
            http_run_on: "workspace".into(),
            http_confirm: "remote".into(),
            ui_language: if cfg!(test) { "en" } else { "auto" }.into(),
            ui_scale: 1.,
            update_check: crate::update::Policy::Ask,
            tree_guides: true,
            graph_show_author: true,
            graph_show_hash: false,
            graph_view: "graph".into(),
            search_smart_case: false,
            search_line_numbers: true,
            search_collapse: "auto".into(),
            graph_limit: 300,
            timeline_limit: 100,
            graph_all_branches: true,
            inline_blame: true,
            render_line_highlight: true,
            match_brackets: true,
            folding: true,
            color_overrides: Vec::new(),
            ui_font: None,
            show_tabs: true,
            highlight_modified_tabs: false,
            editor_limit_enabled: false,
            editor_limit: DEFAULT_EDITOR_LIMIT,
            centered_layout: false,
            centered_layout_width: crate::centered_layout::DEFAULT_WIDTH,
            tab_icons: true,
            tab_close: "hover".into(),
            reduce_motion: None,
            breadcrumbs: true,
            cursor_width: 2.,
            hover_enabled: true,
            quick_suggestions: true,
            search_exclude: Vec::new(),
            file_associations: Vec::new(),
            languages: Languages::default(),
        }
    }
}

#[path = "settings_templates.rs"]
mod templates;
pub use templates::{KEYBINDINGS_TEMPLATE, RUST_ANALYZER_RETIRED, TEMPLATE, rust_setup};
pub use templates::{config_dir, ensure_file};
#[path = "settings_text.rs"]
mod text;
pub(crate) use text::skip_trivia;
pub use text::{Seg, after_trivia, array_items, insert_item, members, set_path_in, set_string_in, set_value_in, value_range};
#[path = "settings_scope.rs"]
mod scope;
pub use scope::RESTRICTED_KEYS;
#[cfg(test)]
pub use scope::USER_ONLY_KEYS;
pub use scope::{Scope, ScopedLayer, Sources, is_user_only, name_layer};
#[path = "settings_keybindings.rs"]
mod keybindings;
#[path = "settings_lsp.rs"]
mod lsp_servers;
#[path = "settings_overrides.rs"]
mod overrides;
#[path = "settings_reader.rs"]
mod reader;
#[path = "settings_rust.rs"]
mod rust;
#[path = "settings_scale.rs"]
mod scale;
#[path = "settings_terminal.rs"]
mod terminal;
#[path = "settings_workbench.rs"]
mod workbench;
pub use keybindings::parse_keybindings;
pub use overrides::{Languages, Overrides, block_languages, language_warnings};
use reader::Reader;
#[cfg(test)]
pub use scale::UI_SCALE_STEPS;
pub use scale::{SessionScale, UI_SCALE_ERROR, UI_SCALE_MAX, UI_SCALE_MIN, UnsavedScale, parse_ui_scale, step_ui_scale, ui_scale_percent, ui_scale_value};

#[cfg(test)]
pub fn parse(text: &str) -> (Settings, Vec<String>) {
    parse_checked(text).unwrap_or_else(|e| (Settings::default(), vec![e]))
}

/// `Err`: the file could not be read as JSON (half-written). The caller keeps the last valid
/// settings; individual bad values only produce warnings and the rest is applied.
#[cfg(test)]
pub fn parse_checked(text: &str) -> Result<(Settings, Vec<String>), String> {
    parse_layers(text, &[])
}

/// Project settings layer: (file name, text, whether to warn about unknown keys).
/// `.vscode/settings.json` is full of extension settings: no warnings there.
pub type Layer<'a> = (&'a str, &'a str, bool);

/// User settings + project layers (later over earlier, key by key).
/// `Err` if the user file cannot be read (the last valid settings stay); a broken project file
/// only produces a warning.
pub fn parse_layers(user: &str, project: &[Layer]) -> Result<(Settings, Vec<String>), String> {
    parse_layers_trusted(user, project, false)
}

/// `trusted`: the folder is trusted. If not, `RESTRICTED_KEYS` in the project layer are ignored and a warning is recorded.
pub fn parse_layers_trusted(user: &str, project: &[Layer], trusted: bool) -> Result<(Settings, Vec<String>), String> {
    let layers: Vec<ScopedLayer> = project.iter().map(|&(name, text, warn)| ScopedLayer { name, text, warn, trusted, scope: Scope::Folder }).collect();
    parse_scoped(user, &layers).map(|(s, w, _)| (s, w))
}

/// User settings, then each layer in order (later over earlier, key by key), each with its own trust; also returns which
/// layer set each key in effect.
pub fn parse_scoped(user: &str, layers: &[ScopedLayer]) -> Result<(Settings, Vec<String>, Sources), String> {
    let mut warnings = Vec::new();
    let value: Value = serde_json::from_str(&theme::themes::strip_jsonc(user))
        .map_err(|e| format!("settings.jsonc: {}", crate::i18n::tf("{} (previous settings kept)", &[&e])))?;
    let Some(user_obj) = value.as_object() else {
        return Err(format!("settings.jsonc: {}", crate::i18n::t("expected an object { … } (previous settings kept)")));
    };
    let mut merged = user_obj.clone();
    let mut languages = overrides::take_languages(&mut merged, "settings.jsonc", true, &mut warnings);
    let mut quiet: Vec<String> = Vec::new();
    let mut sources = Sources::default();
    // The file each effective key was read from, so a warning about its value names that file.
    let mut origin: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
    for &ScopedLayer { name, text, warn, trusted, scope } in layers {
        match serde_json::from_str::<Value>(&theme::themes::strip_jsonc(text)) {
            Ok(Value::Object(mut o)) => {
                languages.put_over(overrides::take_languages(&mut o, name, warn, &mut warnings));
                for (k, v) in o {
                    if is_user_only(&k) {
                        warnings.push(crate::i18n::tf("{}: “{}” can only be set in your own settings.jsonc", &[&name, &k]));
                        continue;
                    }
                    if !trusted && RESTRICTED_KEYS.contains(&k.as_str()) {
                        warnings.push(crate::i18n::tf("{}: “{}” is ignored until you trust this folder (Workspace: Trust This Folder)", &[&name, &k]));
                        continue;
                    }
                    if !warn && !user_obj.contains_key(&k) {
                        quiet.push(k.clone());
                    }
                    sources.0.insert(k.clone(), scope);
                    origin.insert(k.clone(), name);
                    merged.insert(k, v);
                }
            }
            Ok(_) => warnings.push(crate::i18n::tf("{}: expected an object { … }", &[&name])),
            Err(e) => warnings.push(format!("{name}: {e}")),
        }
    }
    let (mut s, more) = parse_object(&merged, &quiet);
    s.languages = languages;
    warnings.extend(more.into_iter().map(|w| name_layer(w, &origin)));
    Ok((s, warnings, sources))
}

/// The settings a file can have of its own, plain and per language; `None` when the text is not a settings object. The
/// warnings about them are given where the file is read as a layer (`parse_scoped`).
pub fn read_overrides(text: &str) -> Option<(Overrides, Languages)> {
    let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(&theme::themes::strip_jsonc(text)) else { return None };
    let mut warnings = Vec::new();
    let languages = overrides::take_languages(&mut obj, "", false, &mut warnings);
    Some((Overrides::read(&mut Reader { obj: &obj, warnings: &mut warnings }), languages))
}

fn parse_object(obj: &Map<String, Value>, quiet: &[String]) -> (Settings, Vec<String>) {
    let mut s = Settings::default();
    let mut warnings = Vec::new();
    let mut r = Reader { obj, warnings: &mut warnings };
    let plain = Overrides::read(&mut r);
    s.tab_size = plain.tab_size;
    s.insert_spaces = plain.insert_spaces;
    s.format_on_save = plain.format_on_save.unwrap_or(s.format_on_save);
    s.format_on_save_mode = plain.format_on_save_mode.unwrap_or(s.format_on_save_mode);
    s.code_actions_on_save = plain.code_actions_on_save.unwrap_or(s.code_actions_on_save);
    s.format_on_paste = plain.format_on_paste.unwrap_or(s.format_on_paste);
    s.format_on_type = plain.format_on_type.unwrap_or(s.format_on_type);
    s.trim_trailing_whitespace = plain.trim_trailing_whitespace.unwrap_or(s.trim_trailing_whitespace);
    s.insert_final_newline = plain.insert_final_newline.unwrap_or(s.insert_final_newline);
    s.trim_final_newlines = plain.trim_final_newlines.unwrap_or(s.trim_final_newlines);
    s.rulers = plain.rulers.unwrap_or(s.rulers);
    if let Some(v) = r.string("theme") {
        s.theme = v;
    }
    s.editor_font_family = r.string("editor.fontFamily");
    if let Some(v) = r.number("editor.fontSize", crate::editor_zoom::MIN_FONT_SIZE as f64, crate::editor_zoom::MAX_FONT_SIZE as f64) {
        s.editor_font_size = v as f32;
    }
    if let Some(v) = r.number("editor.lineHeight", 10., 80.) {
        s.editor_line_height = v as f32;
    }
    if let Some(v) = r.bool("editor.wordHighlight") {
        s.word_highlight = v;
    }
    if let Some(v) = r.bool("editor.indentGuides") {
        s.indent_guides = v;
    }
    let delay = r.number("files.autoSaveDelay", 100., 600_000.).unwrap_or(1000.) as u64;
    if let Some(v) = r.string("files.autoSave") {
        s.auto_save = match v.as_str() {
            "off" => AutoSave::Off,
            "afterDelay" => AutoSave::AfterDelay(delay),
            "onFocusChange" => AutoSave::OnFocusChange,
            other => {
                r.warn(crate::i18n::tf("files.autoSave: unknown value {} (off, afterDelay, onFocusChange)", &[&format!("\"{other}\"")]));
                AutoSave::Off
            }
        };
    }
    if let Some(v) = r.strings("files.exclude") {
        s.files_exclude = v;
    }
    if let Some(v) = r.bool("files.hotExit") {
        s.hot_exit = v;
    }
    if let Some(v) = r.bool("localHistory.enabled") {
        s.local_history = v;
    }
    if let Some(v) = r.strings("localHistory.exclude") {
        s.local_history_exclude = v;
    }
    if let Some(v) = r.choice("localHistory.remote", &["ask", "keep", "off"]) {
        s.local_history_remote = crate::history::Remote::parse(&v).unwrap_or_default();
    }
    if let Some(v) = r.number("search.maxResults", 1., 100_000.) {
        s.search_max_results = v as u32;
    }
    // --- git-sync ---
    if let Some(v) = r.bool_or("git.autofetch", &[("all", true)]) {
        s.git_autofetch = v;
    }
    if let Some(v) = r.number("git.autofetchPeriod", 30., 86_400.) {
        s.git_autofetch_period = v as u32;
    }
    if let Some(v) = r.bool("git.confirmSync") {
        s.git_confirm_sync = v;
    }
    if let Some(v) = r.pull_mode("git.rebaseWhenSync") {
        s.git_rebase_when_sync = v;
    }
    if let Some(v) = r.bool("git.pruneOnFetch") {
        s.git_prune_on_fetch = v;
    }
    if let Some(v) = r.bool("git.pullTags") {
        s.git_pull_tags = v;
    }
    if let Some(v) = r.bool("git.fetchOnPull") {
        s.git_fetch_on_pull = v;
    }
    if let Some(v) = r.choice("git.postCommitCommand", &["none", "push", "sync"]) {
        s.git_post_commit = v;
    }
    if let Some(v) = r.bool("git.enableSmartCommit") {
        s.git_smart_commit = v;
    }
    // --- structural ---
    if let Some(v) = r.number("search.structural.maxFiles", 1., 100_000.) {
        s.search_structural_max_files = v as usize;
    }
    // --- compare ---
    if let Some(v) = r.strings("compare.folders.ignore") {
        s.compare_ignore = v;
    }
    if let Some(v) = r.number("compare.folders.maxFiles", 100., 5_000_000.) {
        s.compare_max_files = v as u32;
    }
    terminal::parse(&mut s, &mut r, obj);
    workbench::parse(&mut s, &mut r);
    rust::parse(&mut s, &mut r);
    lsp_servers::parse(&mut s, &mut r);
    if let Some(v) = r.bool("window.stopRuntimeOnQuit") {
        s.stop_runtime_on_quit = v;
    }
    if let Some(v) = r.bool("window.restoreSession") {
        s.restore_session = v;
    }
    // Old key: `workbench.startupEditor: "none"` meant a blank window; follow it if the new one is not written.
    if r.choice("workbench.startupEditor", &["welcome", "none"]).as_deref() == Some("none") {
        s.startup = Startup::Blank;
    }
    if let Some(v) = r.choice("window.startup", &["welcome", "continue", "blank"]) {
        s.startup = Startup::from_id(&v).unwrap_or_default();
    }
    if let Some(v) = r.bool("explorer.autoReveal") {
        s.auto_reveal = v;
    }
    if let Some(v) = r.bool("editor.wordBasedSuggestions") {
        s.word_based_suggestions = v;
    }
    if let Some(v) = r.bool("files.enableTrash") {
        s.enable_trash = v;
    }
    if let Some(v) = r.string("editor.cursorBlinking") {
        s.cursor_blinking = v != "solid";
    }
    if let Some(v) = r.bool("editor.mouseWheelZoom") {
        s.mouse_wheel_zoom = v;
    }
    if let Some(v) = r.bool("editor.dragAndDrop") {
        s.drag_and_drop = v;
    }
    if let Some(v) = r.choice("editor.multiCursorModifier", &crate::multi_cursor::MultiCursorModifier::CHOICES) {
        s.multi_cursor_modifier = crate::multi_cursor::MultiCursorModifier::parse(&v).unwrap_or_default();
    }
    let wrap_column = r.integer("editor.wordWrapColumn", 1, 1000).map_or(80, |v| v as usize);
    if let Some(v) = r.string("editor.wordWrap") {
        s.word_wrap = v != "off";
        s.word_wrap_limit = match v.as_str() {
            "wordWrapColumn" => Some((wrap_column, false)),
            "bounded" => Some((wrap_column, true)),
            _ => None,
        };
    }
    if let Some(v) = r.bool("editor.minimap.enabled") {
        s.minimap = v;
    }
    if let Some(v) = r.bool("diffEditor.renderSideBySide") {
        s.diff_inline = !v;
    }
    if let Some(v) = r.choice("editor.caseLocale", &["auto", "tr", "en"]) {
        s.case_locale = v;
    }
    if let Some(v) = r.bool("editor.fontLigatures") {
        s.font_ligatures = v;
    }
    if let Some(v) = r.bool("emmet.triggerExpansionOnTab") {
        s.emmet = v;
    }
    if let Some(v) = r.bool("editor.codeLens") {
        s.code_lens = v;
    }
    if let Some(v) = r.bool("editor.unicodeHighlight.enabled") {
        s.unicode_highlight = v;
    }
    if let Some(v) = r.bool("editor.semanticHighlighting.enabled") {
        s.semantic_highlighting = v;
    }
    if let Some(v) = r.bool("editor.linkedEditing") {
        s.linked_editing = v;
    }
    if let Some(v) = r.bool("security.workspaceTrust.enabled") {
        s.workspace_trust = v;
    }
    if let Some(v) = r.bool("editor.inlayHints.enabled") {
        s.inlay_hints = v;
    }
    if let Some(v) = r.bool("editor.editorconfig") {
        s.editorconfig = v;
    }
    if let Some(v) = r.bool("editor.autoClosingBrackets") {
        s.auto_close_brackets = v;
    }
    if let Some(v) = r.bool("editor.autoClosingTags") {
        s.auto_close_tags = v;
    }
    if let Some(v) = r.bool("markdown.editor.listContinuation") {
        s.markdown_list_continuation = v;
    }
    if let Some(v) = r.bool("markdown.editor.pasteUrlAsLink") {
        s.markdown_paste_url_as_link = v;
    }
    if let Some(v) = r.string("files.fallbackEncoding").and_then(|n| crate::encoding::Encoding::from_setting(&n)) {
        s.fallback_encoding = v;
    }
    if let Some(v) = r.bool("explorer.compactFolders") {
        s.compact_folders = v;
    }
    if let Some(v) = r.choice("http.runOn", &["workspace", "local"]) {
        s.http_run_on = v;
    }
    if let Some(v) = r.choice("http.confirmRequests", &["never", "remote", "always"]) {
        s.http_confirm = v;
    }
    if let Some(v) = r.choice("ui.language", crate::i18n::SETTING_CHOICES) {
        s.ui_language = v;
    }
    if let Some(v) = r.scale("ui.scale") {
        s.ui_scale = v;
    }
    if let Some(v) = r.choice("update.check", &["ask", "daily", "manual"]).and_then(|v| v.parse().ok()) {
        s.update_check = v;
    }
    if let Some(v) = r.choice("explorer.sortOrder", &["default", "filesFirst", "mixed", "type"]) {
        s.sort_order = v;
    }
    if let Some(v) = r.bool("explorer.openEditors") {
        s.open_editors = v;
    }
    if let Some(v) = r.choice("editor.renderWhitespace", &["none", "boundary", "all"]) {
        s.render_whitespace = v;
    }
    if let Some(v) = r.choice("editor.lineNumbers", &["on", "off", "relative"]) {
        s.line_numbers = v;
    }
    if let Some(v) = r.choice("editor.cursorStyle", &["line", "block", "underline"]) {
        s.cursor_style = v;
    }
    if let Some(v) = r.bool("editor.bracketPairColorization") {
        s.bracket_colors = v;
    }
    if let Some(v) = r.bool("editor.stickyScroll.enabled") {
        s.sticky_scroll = v;
    }
    if let Some(v) = r.bool("editor.colorDecorators") {
        s.color_decorators = v;
    }
    if let Some(v) = r.bool("workbench.statusBar.visible") {
        s.status_bar = v;
    }
    if let Some(v) = r.strings("workbench.statusBar.hidden") {
        s.status_bar_hidden = v;
    }
    if let Some(v) = r.bool("workbench.activityBar.visible") {
        s.activity_bar = v;
    }
    if let Some(v) = r.number("workbench.tree.indent", 8., 32.) {
        s.tree_indent = v as f32;
    }
    if let Some(v) = r.bool("explorer.confirmDelete") {
        s.confirm_delete = v;
    }
    if let Some(v) = r.bool("explorer.confirmDragAndDrop") {
        s.confirm_drag_and_drop = v;
    }
    if let Some(v) = r.bool("spelling.enabled") {
        s.spelling = v;
    }
    if let Some(v) = r.bool("spelling.checkComments") {
        s.spelling_comments = v;
    }
    // --- data ---
    if let Some(v) = r.number("data.indent", 1., 8.) {
        s.data_indent = v as usize;
    }
    if let Some(v) = r.bool("data.sortKeys") {
        s.data_sort_keys = v;
    }
    if let Some(v) = r.bool("json.validate.enable") {
        s.schema_validate = v;
    }
    if let Some(v) = r.bool("json.schemaDownload.enable") {
        s.schema_download = v;
    }
    if let Some(v) = r.bool("workbench.tree.guides") {
        s.tree_guides = v;
    }
    if let Some(v) = r.bool("git.graph.showAuthor") {
        s.graph_show_author = v;
    }
    if let Some(v) = r.bool("git.graph.showHash") {
        s.graph_show_hash = v;
    }
    if let Some(v) = r.choice("git.graph.view", &["graph", "compact", "dates"]) {
        s.graph_view = v;
    }
    if let Some(v) = r.bool("search.smartCase") {
        s.search_smart_case = v;
    }
    if let Some(v) = r.bool("search.showLineNumbers") {
        s.search_line_numbers = v;
    }
    if let Some(v) = r.choice("search.collapseResults", &["auto", "alwaysCollapse", "alwaysExpand"]) {
        s.search_collapse = v;
    }
    if let Some(v) = r.number("git.graph.limit", 20., 5000.) {
        s.graph_limit = v as usize;
    }
    if let Some(v) = r.number("git.timeline.limit", 5., 1000.) {
        s.timeline_limit = v as usize;
    }
    if let Some(v) = r.bool("git.inlineBlame") {
        s.inline_blame = v;
    }
    if let Some(v) = r.bool("git.graph.allBranches") {
        s.graph_all_branches = v;
    }
    if let Some(v) = r.choice("editor.renderLineHighlight", &["line", "none"]) {
        s.render_line_highlight = v == "line";
    }
    if let Some(v) = r.bool("editor.matchBrackets") {
        s.match_brackets = v;
    }
    if let Some(v) = r.bool("editor.folding") {
        s.folding = v;
    }
    let mut cw: Vec<String> = Vec::new();
    s.ui_font = r.string("workbench.fontFamily");
    s.keymap_preset = r.string("keymap.preset").unwrap_or_default();
    if let Some(v) = r.bool("extensions.enabled") {
        s.extensions_enabled = v;
    }
    if let Some(v) = r.choice("extensions.autoUpdate", &["off", "notify", "install"]).and_then(|v| ext_core::update::AutoUpdate::parse(&v)) {
        s.extension_auto_update = v;
    }
    if let Some(v) = r.bool("workbench.editor.showTabs") {
        s.show_tabs = v;
    }
    if let Some(v) = r.bool("workbench.editor.highlightModifiedTabs") {
        s.highlight_modified_tabs = v;
    }
    if let Some(v) = r.bool("workbench.editor.limit.enabled") {
        s.editor_limit_enabled = v;
    }
    if let Some(v) = r.integer("workbench.editor.limit.value", MIN_EDITOR_LIMIT as u64, MAX_EDITOR_LIMIT as u64) {
        s.editor_limit = v as usize;
    }
    if let Some(v) = r.bool("workbench.editor.centeredLayout") {
        s.centered_layout = v;
    }
    if let Some(v) = r.number("workbench.editor.centeredLayoutWidth", crate::centered_layout::MIN_WIDTH as f64, crate::centered_layout::MAX_WIDTH as f64) {
        s.centered_layout_width = v as f32;
    }
    if let Some(v) = r.bool("workbench.tabs.showIcons") {
        s.tab_icons = v;
    }
    if let Some(v) = r.choice("workbench.tabs.closeButton", &["hover", "always", "off"]) {
        s.tab_close = v;
    }
    if let Some(v) = r.choice("workbench.reduceMotion", &["auto", "on", "off"]) {
        s.reduce_motion = match v.as_str() {
            "on" => Some(true),
            "off" => Some(false),
            _ => None,
        };
    }
    if let Some(v) = r.bool("workbench.breadcrumbs.enabled") {
        s.breadcrumbs = v;
    }
    if let Some(v) = r.number("editor.cursorWidth", 1., 8.) {
        s.cursor_width = v as f32;
    }
    if let Some(v) = r.bool("editor.hover.enabled") {
        s.hover_enabled = v;
    }
    if let Some(v) = r.quick_suggestions("editor.quickSuggestions") {
        s.quick_suggestions = v;
    }
    if let Some(v) = r.strings("search.exclude") {
        s.search_exclude = v;
    }
    s.formatters = crate::ext::formatters_setting(obj.get("editor.formatters"), &mut cw);
    match obj.get("files.associations") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (glob, lang) in m {
                match lang.as_str() {
                    Some(l) if !l.trim().is_empty() => s.file_associations.push((glob.clone(), l.trim().to_string())),
                    _ => cw.push(crate::i18n::tf("files.associations.{}: expected a language name or extension", &[&glob])),
                }
            }
        }
        Some(_) => cw.push(crate::i18n::tf("{0}: expected an object {1}", &[&"files.associations", &"{ \"*.tpl\": \"html\" }"])),
    }
    match obj.get("workbench.colorCustomizations") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            let mut add = |scope: Option<String>, colors: &Map<String, Value>, warnings: &mut Vec<String>| {
                for (role, v) in colors {
                    if !theme::ROLES.contains(&role.as_str()) {
                        warnings.push(crate::i18n::tf(
                            "workbench.colorCustomizations: unknown color role {0} (see crates/theme/design/tokens.json: {1})",
                            &[&format!("\"{role}\""), &theme::ROLES.join(", ")],
                        ));
                        continue;
                    }
                    match v.as_str().and_then(|h| theme::themes::parse_color(h, 0)) {
                        Some(c) => s.color_overrides.push((scope.clone(), role.clone(), c)),
                        None => warnings
                            .push(crate::i18n::tf("{0}: expected a color like {1}", &[&format!("workbench.colorCustomizations.{role}"), &"\"#ff8800\""])),
                    }
                }
            };
            for (k, v) in m {
                match (k.strip_prefix('[').and_then(|k| k.strip_suffix(']')), v) {
                    (Some(theme_name), Value::Object(inner)) => add(Some(theme_name.to_string()), inner, &mut cw),
                    (Some(_), _) => cw.push(crate::i18n::tf("{}: expected an object", &[&format!("workbench.colorCustomizations.{k}")])),
                    (None, _) => add(None, &Map::from_iter([(k.clone(), v.clone())]), &mut cw),
                }
            }
        }
        Some(_) => cw.push(crate::i18n::tf("{0}: expected an object {1}", &[&"workbench.colorCustomizations", &"{ \"accent\": \"#ff8800\" }"])),
    }
    for w in cw {
        r.warn(w);
    }
    if let Some(v) = r.bool("ports.autoForward") {
        s.ports_auto_forward = v;
    }
    if let Some(v) = r.bool("ports.notifyForwards") {
        s.ports_notify_forwards = v;
    }
    if let Some(v) = r.choice("ports.localBind", &["loopback", "all"]) {
        s.ports_local_bind = if v == "all" { host::forward::LocalBind::All } else { host::forward::LocalBind::Loopback };
    }
    match obj.get("ports.rules") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            let mut w = Vec::new();
            s.ports_rules = crate::port_forwards::parse_rules(m, &mut w);
            for w in w {
                r.warn(w);
            }
        }
        Some(_) => r.warn(crate::i18n::tf("{0}: expected an object {1}", &[&"ports.rules", &"{ \"3000\": { \"label\": \"web\" } }"])),
    }
    if let Some(v) = r.bool("modules.webPreview.enabled") {
        s.web_preview_enabled = v;
    }
    if let Some(v) = r.integer("webPreview.port", 0, 65535) {
        s.web_preview.port = v as u16;
    }
    if let Some(v) = r.choice("webPreview.host", &["127.0.0.1", "::1", "0.0.0.0", "::"])
        && let Ok(host) = v.parse()
    {
        s.web_preview.host = host;
    }
    if let Some(v) = r.bool("webPreview.liveReload") {
        s.web_preview.live_reload = v;
    }
    if let Some(v) = r.integer("webPreview.reloadInterval", 250, 60000) {
        s.web_preview.reload_interval = v;
    }
    if let Some(v) = r.string("webPreview.root") {
        if v.chars().any(char::is_control) {
            r.warn(crate::i18n::tf("{}: path must not contain control characters", &[&"webPreview.root"]));
        } else {
            s.web_preview.root = v;
        }
    }
    if let Some(v) = r.bool("modules.containers.enabled") {
        s.docker_enabled = v;
    }
    if let Some(v) = r.bool("lsp.enabled") {
        s.lsp_enabled = v;
    }
    match obj.get("extensions.registries") {
        None | Some(Value::Null) => {}
        Some(Value::Array(list)) => {
            for (i, v) in list.iter().enumerate() {
                match ext_core::registry::Registry::from_setting(v) {
                    Ok(r) if s.extension_registries.iter().any(|o| o.name == r.name) => warnings
                        .push(format!("settings.jsonc: {}", crate::i18n::tf("extensions.registries[{0}]: the name “{1}” is used twice", &[&i, &r.name]))),
                    Ok(r) => s.extension_registries.push(r),
                    Err(e) => warnings.push(format!("settings.jsonc: extensions.registries[{i}]: {e}")),
                }
            }
        }
        Some(_) => warnings.push(format!("settings.jsonc: {}", crate::i18n::tf("{}: expected a list", &[&"extensions.registries"]))),
    }
    match obj.get("lsp.servers") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (lang, cfg) in m {
                match lsp_servers::server_entry(lang, cfg, &mut warnings) {
                    Some(e) => s.lsp_servers.push((lang.clone(), e)),
                    None => warnings.push(format!(
                        "settings.jsonc: {}",
                        crate::i18n::tf(
                            "{0}: expected {1} or null",
                            &[&format!("lsp.servers.{lang}"), &"{ \"command\": \"…\", \"args\": [], \"settings\": {} }"]
                        )
                    )),
                }
            }
        }
        Some(_) => warnings.push(format!("settings.jsonc: {}", crate::i18n::tf("{}: expected an object", &[&"lsp.servers"]))),
    }
    rust::apply_hint_settings(&mut s);
    match obj.get("spelling.languages") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            let ids: Vec<String> = a.iter().filter_map(|x| x.as_str()).filter(|id| spell::valid_id(id)).map(str::to_string).collect();
            if ids.len() != a.len() {
                warnings.push(format!(
                    "settings.jsonc: {}",
                    crate::i18n::tf("{0}: expected dictionary names like {1}", &[&"spelling.languages", &"\"en\", \"tr\", \"de\""])
                ));
            }
            if !ids.is_empty() {
                s.spell_languages = ids;
            }
        }
        Some(_) => {
            warnings.push(format!("settings.jsonc: {}", crate::i18n::tf("{0}: expected an array like {1}", &[&"spelling.languages", &"[\"en\", \"tr\"]"])))
        }
    }
    // `json.schemas`: [{ "fileMatch": ["*.cfg.json"], "url": "./schema.json" }]; `yaml.schemas`: { "url": "glob" | ["glob"] }.
    match obj.get("json.schemas") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            for item in a {
                let globs: Vec<String> = match item.get("fileMatch") {
                    Some(Value::Array(g)) => g.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                    Some(Value::String(g)) => vec![g.clone()],
                    _ => Vec::new(),
                };
                match item.get("url").and_then(Value::as_str) {
                    Some(url) if !globs.is_empty() && !url.trim().is_empty() => s.schema_associations.push((globs, url.trim().to_string())),
                    _ => warnings.push(format!(
                        "settings.jsonc: {}",
                        crate::i18n::tf("{0}: each entry needs {1} and {2}", &[&"json.schemas", &"\"fileMatch\"", &"\"url\""])
                    )),
                }
            }
        }
        Some(_) => warnings.push(format!(
            "settings.jsonc: {}",
            crate::i18n::tf("{0}: expected an array of {1}", &[&"json.schemas", &"{ \"fileMatch\": [...], \"url\": \"...\" }"])
        )),
    }
    match obj.get("yaml.schemas") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (url, globs) in m {
                let globs: Vec<String> = match globs {
                    Value::Array(g) => g.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                    Value::String(g) => vec![g.clone()],
                    _ => Vec::new(),
                };
                if globs.is_empty() {
                    warnings.push(format!(
                        "settings.jsonc: {}",
                        crate::i18n::tf("{}: expected a file pattern or a list of patterns", &[&format!("yaml.schemas.{url}")])
                    ));
                } else {
                    s.schema_associations.push((globs, url.clone()));
                }
            }
        }
        Some(_) => {
            warnings.push(format!("settings.jsonc: {}", crate::i18n::tf("{0}: expected an object {1}", &[&"yaml.schemas", &"{ \"schema-url\": \"pattern\" }"])))
        }
    }
    const KNOWN: &[&str] = &[
        "ui.language",
        "ui.scale",
        "update.check",
        "http.runOn",
        "http.confirmRequests",
        "spelling.enabled",
        "spelling.checkComments",
        "spelling.languages",
        "rust.features",
        "rust.noDefaultFeatures",
        "rust.profile",
        "rust.targetDir",
        "rust.cargo.dependencyLookups",
        // --- data ---
        "data.indent",
        "data.sortKeys",
        "json.validate.enable",
        "json.schemaDownload.enable",
        "json.schemas",
        "yaml.schemas",
        "theme",
        "editor.fontFamily",
        "editor.fontSize",
        "editor.lineHeight",
        "editor.tabSize",
        "editor.insertSpaces",
        "editor.wordHighlight",
        "editor.indentGuides",
        "files.trimTrailingWhitespace",
        "files.insertFinalNewline",
        "files.trimFinalNewlines",
        "files.autoSave",
        "files.autoSaveDelay",
        "files.exclude",
        "files.hotExit",
        "localHistory.enabled",
        "localHistory.exclude",
        "localHistory.remote",
        "search.maxResults",
        // --- git-sync ---
        "git.autofetch",
        "git.autofetchPeriod",
        "git.confirmSync",
        "git.rebaseWhenSync",
        "git.pruneOnFetch",
        "git.pullTags",
        "git.fetchOnPull",
        "git.postCommitCommand",
        "git.enableSmartCommit",
        // --- structural ---
        "search.structural.maxFiles",
        "compare.folders.ignore",
        "compare.folders.maxFiles",
        "workbench.panel.openFromMaximized",
        "workbench.panel.firstTerminalMaximized",
        "window.stopRuntimeOnQuit",
        "window.restoreSession",
        "window.startup",
        "lsp.enabled",
        "modules.containers.enabled",
        "modules.webPreview.enabled",
        "webPreview.port",
        "webPreview.host",
        "webPreview.liveReload",
        "webPreview.reloadInterval",
        "webPreview.root",
        "lsp.servers",
        "ports.autoForward",
        "ports.notifyForwards",
        "ports.localBind",
        "ports.rules",
        "editor.autoClosingBrackets",
        "editor.autoClosingTags",
        "markdown.editor.listContinuation",
        "markdown.editor.pasteUrlAsLink",
        "editor.formatOnSave",
        "editor.formatOnSaveMode",
        "editor.formatOnPaste",
        "editor.formatOnType",
        "editor.codeActionsOnSave",
        "editor.editorconfig",
        "editor.inlayHints.enabled",
        "editor.linkedEditing",
        "editor.codeLens",
        "editor.unicodeHighlight.enabled",
        "editor.semanticHighlighting.enabled",
        "emmet.triggerExpansionOnTab",
        "editor.fontLigatures",
        "editor.caseLocale",
        "diffEditor.renderSideBySide",
        "editor.minimap.enabled",
        "editor.wordWrap",
        "editor.wordWrapColumn",
        "explorer.autoReveal",
        "files.fallbackEncoding",
        "editor.cursorBlinking",
        "editor.mouseWheelZoom",
        "editor.dragAndDrop",
        "editor.multiCursorModifier",
        "files.enableTrash",
        "editor.wordBasedSuggestions",
        "explorer.compactFolders",
        "explorer.sortOrder",
        "explorer.openEditors",
        "editor.rulers",
        "editor.renderWhitespace",
        "editor.lineNumbers",
        "editor.cursorStyle",
        "editor.bracketPairColorization",
        "editor.stickyScroll.enabled",
        "editor.colorDecorators",
        "workbench.iconTheme",
        "workbench.startupEditor",
        "workbench.statusBar.visible",
        "workbench.statusBar.hidden",
        "workbench.activityBar.visible",
        "workbench.tree.indent",
        "workbench.fontFamily",
        "keymap.preset",
        "extensions.enabled",
        "extensions.autoUpdate",
        "extensions.registries",
        "workbench.editor.showTabs",
        "workbench.editor.highlightModifiedTabs",
        "workbench.editor.limit.enabled",
        "workbench.editor.limit.value",
        "workbench.editor.centeredLayout",
        "workbench.editor.centeredLayoutWidth",
        "workbench.tabs.showIcons",
        "workbench.tabs.closeButton",
        "workbench.reduceMotion",
        "workbench.breadcrumbs.enabled",
        "editor.cursorWidth",
        "editor.hover.enabled",
        "editor.quickSuggestions",
        "search.exclude",
        "files.associations",
        "editor.formatters",
        "workbench.colorCustomizations",
        "security.workspaceTrust.enabled",
        "security.workspaceTrust.startupPrompt",
        "explorer.confirmDelete",
        "explorer.confirmDragAndDrop",
        "workbench.tree.guides",
        "git.graph.showAuthor",
        "git.graph.showHash",
        "git.graph.view",
        "search.smartCase",
        "search.showLineNumbers",
        "search.collapseResults",
        "git.graph.limit",
        "git.timeline.limit",
        "git.graph.allBranches",
        "git.inlineBlame",
        "editor.renderLineHighlight",
        "editor.matchBrackets",
        "editor.folding",
    ];
    for k in obj.keys().filter(|k| {
        !KNOWN.iter().chain(&rust::KEYS).chain(workbench::KEYS).chain(terminal::KEYS).chain(&lsp_servers::KEYS).any(|n| *n == k.as_str()) && !quiet.contains(k)
    }) {
        // A setting an installed extension declares: kept when its value has the declared type.
        if k.starts_with("ext.") {
            match crate::ext::check_setting(k, &obj[k]) {
                Ok(()) => {
                    s.ext_settings.insert(k.clone(), obj[k].clone());
                }
                Err(e) => warnings.push(format!("settings.jsonc: {e}")),
            }
            continue;
        }
        warnings.push(format!("settings.jsonc: {}", crate::i18n::tf("unknown setting {}", &[&format!("\"{k}\"")])));
    }
    (s, warnings)
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
