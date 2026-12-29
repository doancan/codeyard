//! Workbench's field groups: each holds the state of a single area. Related fields are gathered here
//! so `Workbench` stays slim (see docs/architecture.md).

use super::*;

/// Debug session and its settings (see workbench_debug.rs).
#[derive(Default)]
pub(super) struct DebugUi {
    /// Debug sessions (an ended one keeps its console until it is replaced), the one the controls act on, the next
    /// session id (events and answers of a session that is gone are dropped), breakpoints (including closed files; see
    /// debug_model.rs) and the last used configuration.
    pub(super) sessions: Vec<debug::DebugState>,
    pub(super) focused: Option<u64>,
    pub(super) next_id: u64,
    /// Watch expressions (kept across sessions and per project).
    pub(super) watch_exprs: Vec<String>,
    /// Selected exception filters (`None`: none selected yet, use the adapter's defaults).
    pub(super) exception_filters: Option<Vec<String>>,
    pub(super) bps: crate::debug_model::BreakpointStore,
    pub(super) last: Option<String>,
    /// Names of the launch file's configurations (the Run and Debug view's selector).
    pub(super) catalog: Vec<String>,
    /// Debug console inputs (per project) and the one ↑ / ↓ shows.
    pub(super) history: Vec<String>,
    pub(super) history_pos: Option<usize>,
    /// The console's filter field (one per window; it filters whichever session is shown).
    pub(super) console_filter: Option<Entity<crate::input::TextField>>,
    /// The console's output rows.
    pub(super) console_scroll: gpui::ScrollHandle,
    /// Where the output stood when the filter began to narrow it (restored when the filter is emptied).
    pub(super) console_unfiltered_at: Option<debug::console_view::ConsoleAnchor>,
    /// Group of the sessions a compound is starting (id, stop all together), set while they start.
    pub(super) starting_group: Option<(u64, bool)>,
    /// A configuration waiting for the answers to its `${input:…}` questions.
    pub(super) pending_launch: Option<debug::PendingLaunch>,
    /// A debug request waiting for workspace files to save; Stop cancels the pending start.
    pub(super) save_task: Option<gpui::Task<()>>,
    /// Invalidates late discovery/test-build replies when Stop or another preparation supersedes them.
    pub(super) prepare_epoch: u64,
}

/// Last task, plus the problems parsed from its terminal and output (see workbench_tasks.rs).
pub(super) struct TaskState {
    /// Last task that was run ("Tasks: Rerun Last Task").
    pub(super) last: Option<tasks::Task>,
    /// Problems parsed from the last task's terminal and output (they enter the Problems panel together with LSP diagnostics).
    pub(super) terminal: Option<gpui::EntityId>,
    /// Root the last task ran in (compiler paths are resolved against it).
    pub(super) root: Option<String>,
    pub(super) problems: Vec<(String, crate::lsp::Diagnostic)>,
    /// What *Rust: Audit Dependencies* found: its own bucket, so a task run does not clear it and its run replaces it.
    pub(super) audit: Vec<(String, crate::lsp::Diagnostic)>,
    /// The `Cargo.lock` those findings were read from: when it changes on disk they are out of date.
    pub(super) audit_lock: Option<String>,
    pub(super) scan_pending: bool,
    /// The Testing view: tests found, their results and the running test command.
    pub(super) tests: super::tests_glue::TestingState,
    /// Test coverage from the project's reports (see workbench_coverage.rs).
    pub(super) coverage: super::coverage_glue::CoverageState,
    /// A run waiting for answers to its inputs, and a counter of questions asked (a dismissed one cancels the run).
    pub(super) pending: Option<super::task_run_glue::PendingRun>,
    pub(super) asking: u64,
    /// Task runs: in progress, and finished ones until the next run starts.
    pub(super) runs: Vec<super::task_run_glue::LiveRun>,
    pub(super) next_token: u64,
}

/// Language servers, diagnostics, progress and log (see workbench_lsp.rs).
pub(super) struct LspState {
    /// `Cargo.toml` dependency lookups, hints and problems (see workbench_cargo.rs).
    pub(super) cargo: super::rust_glue::cargo::CargoState,
    /// Language servers (language key -> state), diagnostics (path -> list) and progress.
    pub(super) servers: std::collections::HashMap<String, lsp_glue::ServerSlot>,
    /// Folders for which the user was told the language server is off because the folder is untrusted (notified once per folder).
    pub(super) restricted_notified: std::collections::HashSet<String>,
    /// A refactoring under review, and the last one applied (see workbench_refactor.rs).
    pub(super) refactor: super::refactor_glue::RefactorState,
    pub(super) diagnostics: std::collections::BTreeMap<String, Vec<crate::lsp::Diagnostic>>,
    /// Output panel: language server logs (most recent 5,000 lines).
    pub(super) output: std::collections::VecDeque<String>,
    /// `willRenameFiles` edits to apply after a move (paths already mapped to the new location).
    pub(super) pending_rename_edits: Vec<serde_json::Value>,
    pub(super) progress: Option<SharedString>,
    pub(super) progress_next: Option<Option<SharedString>>,
    pub(super) progress_timer: Option<gpui::Task<()>>,
    pub(super) tasks: Vec<gpui::Task<()>>,
    pub(super) generation: u64,
    pub(super) restarts: std::collections::HashMap<String, u32>,
    /// Pending `workspace/symbol` search (dropped, i.e. cancelled, when a newer one arrives).
    pub(super) symbol_task: Option<gpui::Task<()>>,
    /// Position supplied by the language server: (path, line, UTF-16 column), 0-based.
    /// A location to show once its file is in front, and what to do there then.
    pub(super) pending_reveal: Option<(String, u32, u32, AfterReveal)>,
    /// JSON/YAML schema service (set up on first use) and the pending check per file.
    pub(super) schema: Option<Arc<schema::ide::Service>>,
    pub(super) schema_tasks: std::collections::HashMap<String, gpui::Task<()>>,
    /// Spell checker, list of installed languages and the list being loaded.
    pub(super) spell: Option<Arc<spell::Speller>>,
    pub(super) spell_langs: Vec<String>,
    pub(super) spell_loading: Option<Vec<String>>,
    /// Dictionary cache folder (set only in tests; the system cache otherwise).
    pub(super) spell_root: Option<std::path::PathBuf>,
    /// `.http`: responses of named requests (for chaining), the last response and the file of the response tab.
    pub(super) http_responses: std::collections::HashMap<String, crate::http_client::Stored>,
    pub(super) http_last: Option<crate::http_client::Response>,
    pub(super) http_tab: Option<String>,
    /// A request is being sent (overlapping sends are prevented) and files whose sensitive send was approved (for the session).
    pub(super) http_busy: bool,
    pub(super) http_trusted: std::collections::HashSet<String>, // `trust_key` of the file: same path, other host, asks again
    /// Hosts for which a schema-download approval question is open right now (so one host is asked about once).
    pub(super) schema_asking: std::collections::HashSet<String>,
    /// rust-analyzer's health, checks and the like (see workbench_rust.rs).
    pub(super) rust: RustState,
}

/// What the workbench knows about rust-analyzer beyond what any language server has.
#[derive(Default)]
pub(super) struct RustState {
    /// Per server slot: its health and the check it is running.
    pub(super) servers: std::collections::HashMap<String, crate::rust_toolchain::status::ServerInfo>,
    /// Which start of each language server is the current one (for every language: events of an older start are dropped).
    pub(super) starts: crate::rust_toolchain::status::Starts,
    /// The packages of each folder's Cargo workspace (`cargo metadata`), once read: what rust-analyzer's features are filtered by.
    pub(super) members: std::collections::HashMap<String, std::sync::Arc<[crate::cargo_project::PackageFeatures]>>,
    /// Per folder, the read of `members` that waits out a burst of changes to its manifests.
    pub(super) members_refresh: std::collections::HashMap<String, gpui::Task<()>>,
    /// Whether `cargo nextest` was found in each folder.
    pub(super) nextest: crate::rust_toolchain::nextest::ProbeMemory,
    /// Whether each tool Codeyard starts but does not ship (cargo-llvm-cov, Miri, samply) was found in each folder.
    pub(super) tools: crate::rust_toolchain::tools::Probes,
    /// The profile being taken (a test or program under samply) and its terminal.
    pub(super) profile: super::rust_glue::ProfileState,
    /// Tests: the commands that would have run (label, command line) instead of running Cargo.
    #[cfg(test)]
    pub(super) ran: Vec<(String, String)>,
}

/// Git state of the open folder and refresh flags (see workbench_git.rs).
pub(super) struct GitState {
    pub(super) branch: Option<SharedString>,
    /// Git state of the open folder (`None` if it isn't a repository).
    pub(super) status: Option<Arc<crate::git::Status>>,
    pub(super) refresh: Option<gpui::Task<()>>,
    /// A `git status` is running (so polling doesn't overlap); if a new request arrived meanwhile,
    /// it runs once more when done (so the running refresh isn't cancelled and the update isn't lost).
    pub(super) refreshing: bool,
    pub(super) refresh_again: bool,
    /// Network operations: which one runs, and the background fetch's last error (see workbench_sync.rs).
    pub(super) sync: sync_glue::SyncState,
    pub(super) error: Option<SharedString>,
    /// Root source control looks at: the active file's root (`None` for the first root).
    pub(super) scm_root: Option<String>,
    /// Explorer tree root -> git marks of that root (trees show the marks of their own roots).
    /// Whether the marks of inactive roots are being refreshed right now.
    pub(super) marks_busy: std::collections::HashSet<String>,
    pub(super) tree_marks: std::collections::HashMap<String, Arc<std::collections::HashMap<String, crate::git::Mark>>>,
    /// The repositories of the workspace (see workbench_repos.rs).
    pub(super) repos: super::repos_glue::RepoState,
    /// The repository the open commit menu belongs to (its actions are pinned to it).
    pub(super) menu_repo: Option<crate::scm::Target>,
    /// The card that edits the message of a squash (workbench_message_dialog.rs).
    pub(super) message_dialog: Option<super::message_dialog_glue::MessageDialog>,
}

/// Layout: side panel, bottom panel, split editor, zoom, zen mode, window bounds.
pub(super) struct ChromeLayout {
    pub(super) a11y_bounds: super::a11y::PaintedBounds,
    /// Keyboard focus and cursor rows of the side view and panel lists (workbench_row_nav.rs).
    pub(super) row_nav: super::row_nav_glue::RowNav,
    pub(super) web_preview: super::web_preview_glue::State,
    pub(super) panel: Option<Panel>,
    /// The bottom panel shows the Problems list instead of the terminal.
    pub(super) bottom: Bottom,
    pub(super) agents: super::agent_panel::AgentPanel,
    /// The Problems panel's filter and its text field (workbench_problems.rs).
    pub(super) problems: super::panels_glue::ProblemsView,
    /// The Output panel's channel in view (workbench_git_output.rs).
    pub(super) output_channel: super::git_output_glue::OutputChannel,
    pub(super) sidebar_w: f32,
    pub(super) resizing_sidebar: bool,
    pub(super) panel_open: bool,
    pub(super) panel_h: f32,
    /// Views moved to the secondary side bar (right of the editor), the one it shows, the one it showed last, and the
    /// primary side bar's last view (where it goes back to when a moved view is asked for).
    pub(super) in_secondary: Vec<Panel>,
    pub(super) secondary: Option<Panel>,
    pub(super) secondary_last: Option<Panel>,
    pub(super) last_primary: Option<Panel>,
    /// Terminals in windows of their own.
    pub(super) detached: Vec<super::views_glue::Detached>,
    /// Editors in windows of their own (see workbench_editor_windows.rs).
    pub(super) editor_windows: Vec<super::editor_windows_glue::DetachedEditor>,
    /// The view slot of the editor window in use: commands act on its editor and its menus and pickers are drawn there.
    pub(super) editor_host: Option<usize>,
    /// Side views in windows of their own, and the one in use (its menus and pickers are drawn there).
    pub(super) view_windows: Vec<super::view_windows_glue::ViewWindowEntry>,
    pub(super) view_host: Option<gpui::AnyWindowHandle>,
    /// Panel on the right (next to the editor) and its width; maximized (covers the editor).
    pub(super) panel_dock: super::docks_glue::PanelDock,
    /// A side view being dragged by its activity bar icon (the side bars are drop zones meanwhile).
    pub(super) view_drag: Option<Panel>,
    /// The editor tab being dragged and the group it left (a release outside the window takes it out).
    pub(super) tab_drag: Option<(Entity<EditorView>, super::GroupKey)>,
    pub(super) panel_w: f32,
    pub(super) panel_max: bool,
    /// A running maximize/restore animation: when it started and whether it maximizes.
    pub(super) panel_anim: Option<(std::time::Instant, bool)>,
    /// The editor-and-panel area at the last draw: a maximizing panel grows to it.
    pub(super) panel_area: Option<gpui::Bounds<gpui::Pixels>>,
    pub(super) resizing_panel: bool,
    /// Scroll position of the strip of terminal tabs, and the terminal (with its place) last scrolled into view in it.
    pub(super) term_strip: gpui::ScrollHandle,
    pub(super) term_strip_revealed: Option<(gpui::EntityId, usize)>,
    /// A tab to scroll into view once the strip is laid out, with the frames it may still take (shared with the strip's
    /// draw, which applies it).
    pub(super) term_strip_reveal: std::rc::Rc<std::cell::Cell<Option<(usize, u8)>>>,
    pub(super) resizing_split: bool,
    /// Scroll position of the activity bar's view buttons (they scroll when the window is too short for all of them).
    pub(super) activity_scroll: gpui::ScrollHandle,
    /// Whether the last frame showed the "more above" and "more below" hints of the activity bar.
    pub(super) activity_hints: std::cell::Cell<(bool, bool)>,
    /// Zen mode: the previous layout is kept here while it is on.
    pub(super) zen: Option<ZenSaved>,
    /// Centered editor layout, this window's choice (saved with the window state; workbench_centered.rs).
    pub(super) centered_layout: bool,
    /// The project rail's refresh and what it says of this window (workbench_project_rail.rs).
    pub(super) rail: super::project_rail::RailState,
    /// Window bounds at the last draw (saved on exit, used at the next launch).
    pub(super) window_bounds: Option<gpui::WindowBounds>,
}

/// Navigation history, closed tabs and the last edit location.
pub(super) struct NavState {
    /// Back/forward navigation (⌃- / ⌃⇧-) and closed tabs (⇧⌘T).
    pub(super) back: Vec<NavPos>,
    pub(super) forward: Vec<NavPos>,
    pub(super) navigating: bool,
    pub(super) closed: Vec<NavPos>,
    /// Last edit location (⌘K ⌘Q) and the last seen text version of each file.
    pub(super) last_edit: Option<NavPos>,
    pub(super) edit_versions: std::collections::HashMap<String, u64>,
    /// Recently opened files (absolute path, newest first): at the top in quick open.
    pub(super) recent_files: Vec<String>,
}

/// Settings files, project settings and workspace trust (see workbench_settings.rs).
#[derive(Default)]
pub(super) struct ConfigState {
    /// The active settings profile (`None`: the default one, the config folder itself); see workbench_profiles.rs.
    pub(super) profile: Option<String>,
    /// The profile whose temporary fall back was already reported (once per name, until it can be used again).
    pub(super) profile_warned: Option<String>,
    /// Settings folder (`None` in tests: the user's files are left alone).
    pub(super) dir: Option<std::path::PathBuf>,
    /// Change marks of (settings, keybindings, extensions lock) and the fingerprint of an extension in development
    /// (`cyx dev`): live reload.
    pub(super) stamp: (super::watch_glue::FileMark, super::watch_glue::FileMark, super::watch_glue::FileMark, u64),
    /// `--theme` was given: the theme in the settings file isn't applied this session.
    pub(super) theme_override: bool,
    /// Project settings: (file name, text, unknown-key warning). Applied on top of the
    /// user settings; when `config_dirty` is set the settings are re-read.
    pub(super) project: Vec<(String, String, bool)>,
    /// Folders trusted this session, as `trust_key`s so the same path on another host is not covered (persistent record: state
    /// `trust:` keys; only here if there is no state).
    pub(super) trusted: std::collections::HashSet<String>,
    /// The folder the opening question was last considered for, and the question while it is open (workbench_trust.rs).
    pub(super) trust_ask: trust_glue::TrustAsk,
    pub(super) dirty: bool,
    /// Own settings of extra folders (root -> settings): applied to that folder's files.
    pub(super) folders: std::collections::HashMap<String, Arc<crate::folder_settings::FolderSettings>>,
    /// Path and text of each extra folder's settings files (root -> layers, lowest first): re-resolved when the user file or the
    /// workspace file changes.
    pub(super) folder_texts: std::collections::HashMap<String, Vec<(String, String)>>,
    /// The user settings file as last read (`None`: no settings folder, as in tests).
    pub(super) user_text: Option<String>,
    /// The Extensions view: installed list, search, detail page and consent sheet (see workbench_ext.rs).
    pub(super) exts: super::ext_glue::ExtViewState,
}

/// Workspace record, backups, session state and recents.
pub(super) struct PersistState {
    /// Record of the open folder (session and backups are tied to it).
    pub(super) workspace_id: Option<i64>,
    /// Folder the backups are written to (`None` in tests: no backups).
    pub(super) data_dir: Option<std::path::PathBuf>,
    /// Workspace to restore on the next render (the window lives there).
    pub(super) pending_restore: Option<i64>,
    /// Workspace whose workspace file is being read again after a restart (its extra folders follow the file).
    pub(super) pending_restore_workspace: Option<i64>,
    /// Saved tabs being read (one per restore that has begun).
    pub(super) restores_running: usize,
    pub(super) backup_task: Option<gpui::Task<()>>,
    /// Keeps a late background backup write from replacing a newer one.
    pub(super) backup_order: super::session_glue::BlobOrder,
    /// Path -> the revision (`EditorView::revision`) in its backup.
    pub(super) backed_up: std::collections::HashMap<String, (u64, u64)>,
    /// Servers whose Local History question is open (one question per server at a time).
    pub(super) history_asking: std::collections::HashSet<String>,
    pub(super) state: Option<State>,
    pub(super) recent: Vec<RecentWorkspace>,
    /// Pinned folders (host alias or `None`, path).
    pub(super) pinned: Vec<(Option<String>, String)>,
    /// Recent entry opened over SSH: if it can't connect or the folder is missing, asks "remove from the list?".
    pub(super) opening_recent: Option<RecentWorkspace>,
    /// This window's session on the terminal daemon, and the daemon socket to use (workbench_term_daemon.rs).
    pub(super) term_daemon: Option<super::term_daemon_glue::TermDaemon>,
    pub(super) term_socket: Option<super::term_daemon_glue::Sockets>,
    /// The window's session is being taken back; terminals outside the panel wait in `pending_moved` until it is.
    pub(super) term_restoring: bool,
    /// Counts the restores of saved terminals: only the latest one places them.
    pub(super) restore_turn: u64,
    /// `remote.reconnects` when the latest restore asked for the saved terminals.
    pub(super) restore_asked_at: u64,
    /// The latest restore asked for them on an SSH connection to the session they ran in.
    pub(super) restore_same_session: bool,
    /// The panel's terminals are being restored (any kind of restore, until it lands), and a new terminal was asked for
    /// meanwhile or before the restore started: it opens after them, so the restore is not dropped and the new shell
    /// runs where the window's do.
    pub(super) panel_restoring: bool,
    pub(super) terminal_wanted: bool,
    pub(super) pending_moved: Option<super::term_tabs_glue::restore::SavedTerminals>,
    /// Terminals outside the panel taken back before their places were restored (by position), waiting for them.
    pub(super) moved_back: super::term_tabs_glue::restore::MovedBack,
    /// The views of a reloading window's terminals, until their shells are taken back (workbench_term_park.rs).
    pub(super) parked: Option<super::term_daemon_glue::park::Parked>,
    /// The app is quitting and this window's terminals are kept for the next start: nothing ends them on the way out.
    pub(super) keeping_terminals: bool,
    /// The SSH session id this window resumed, so no other window of the app takes it.
    pub(super) remote_claim: Option<super::term_daemon_glue::Claim>,
    /// The terminals' recent commands and folders, and what quick fixes need (workbench_term_history.rs).
    pub(super) term_history: super::term_history_glue::TermHistoryState,
    /// What the terminals' quick fixes need: the host's program names (workbench_term_fixes.rs).
    pub(super) term_fixes: super::term_fixes_glue::TermFixesState,
}

/// Connection: host machine, SSH details and pending questions (see workbench_folder.rs).
pub(super) struct RemoteState {
    pub(super) docker: crate::docker::State,
    pub(super) host: Arc<dyn Host>,
    /// For things that always open on this machine, such as settings files.
    pub(super) local_host: Arc<dyn Host>,
    pub(super) conn: Conn,
    /// State of the still-open workspace while a different connection is pending.
    pub(super) connection_origin: Option<Conn>,
    /// While Reload Window makes a new connection to this window's session: keeps the present one from taking it back.
    pub(super) reconnect_hold: Option<host::ReconnectHold>,
    /// Folder to open once connected (if picked from recents).
    pub(super) pending_path: Option<String>,
    /// The folder of an SSH project whose first connection is being made or failed (nothing is open yet): the project is
    /// still that folder on that host, for the rail, the projects kept for the next start and Reconnect.
    pub(super) wanted_path: Option<String>,
    pub(super) ssh_hosts: Vec<SshHost>,
    pub(super) bundle: Arc<AgentBundle>,
    /// ssh questions waiting in the queue (several connections can be active at once).
    pub(super) asks: std::collections::VecDeque<(AskRequest, AskReply)>,
    /// Ongoing file transfer (upload, download, copy); one at a time.
    pub(super) transfer: Option<Arc<super::transfer::TransferRun>>,
    /// Files that commands in this host's terminals want opened (workbench_remote_open.rs).
    pub(super) opens: super::remote_open_glue::Opens,
    /// The Remote Explorer view.
    pub(super) view: super::remote_glue::RemoteView,
    /// How many times the present connection, or one before it, came back by itself.
    pub(super) reconnects: u64,
    /// Tests: how many times a dropped connection came back with its terminals kept. The notice says so too, but it goes away.
    #[cfg(test)]
    pub(super) resumed_reconnects: u32,
}

/// Explorer roots, clipboard and favorites.
pub(super) struct RootsState {
    pub(super) primary: Entity<FileTree>,
    /// Extra folders added to the workspace (the first root is `tree`); at most `MAX_EXTRA_ROOTS`.
    pub(super) extra_roots: Vec<String>,
    pub(super) extra_trees: Vec<Entity<FileTree>>,
    /// Extra folders returning from the previous session: their paths are known until the trees are built (so tabs, bookmarks and
    /// the language server root resolve correctly).
    pub(super) pending_extra_roots: Vec<String>,
    /// Path taken in the tree with ⌘C / ⌘X (`true` if cut).
    pub(super) file_clip: Option<Arc<crate::file_batch::Clipboard>>,
    pub(super) file_operation: Option<Arc<crate::file_batch::Progress>>,
    pub(super) file_undo: crate::file_undo::History,
    /// File marked with "Select for Compare".
    pub(super) compare_a: Option<String>,
    // --- compare ---
    /// Folder marked with "Select Folder for Compare".
    pub(super) compare_folder_a: Option<compare_glue::Spot>,
    /// Favorite files/folders of the open project (relative to the root).
    pub(super) favorites: Vec<String>,
    pub(super) file_index: Option<FileIndex>,
    /// The workspace file this window was opened through (folder names, shared settings, tasks and launch).
    pub(super) workspace: Option<super::workspace_glue::OpenWorkspace>,
    /// Bumped by every workspace file open and every change of folder or host (never reset): replies of older
    /// workspace reads and writes are dropped.
    pub(super) workspace_request: u64,
    /// Bumped whenever a workspace file is applied again (never reset, unlike `workspace`).
    pub(super) workspace_generation: u64,
}

/// Editor groups keep all tab-local state together when focus changes.
#[derive(Default)]
pub(super) struct TabsState {
    pub(super) current: Group,
    pub(super) groups: std::collections::BTreeMap<crate::editor_layout::GroupId, Group>,
    pub(super) layout: crate::editor_layout::Layout,
    pub(super) resizing: Option<GroupResize>,
    pub(super) revision: u64,
    pub(super) grid_scroll: gpui::ScrollHandle,
    pub(super) grid_viewport: std::rc::Rc<std::cell::Cell<gpui::Size<gpui::Pixels>>>,
    pub(super) reveal_group: std::rc::Rc<std::cell::Cell<Option<GroupKey>>>,
    /// The group shown alone over the whole editor area ("View: Toggle Maximize Editor Group"); the layout keeps every
    /// group and its sizes, so showing the grid again restores them. Never saved with the session.
    pub(super) maximized: Option<GroupKey>,
}

impl std::ops::Deref for TabsState {
    type Target = Group;
    fn deref(&self) -> &Group {
        &self.current
    }
}
impl std::ops::DerefMut for TabsState {
    fn deref_mut(&mut self) -> &mut Group {
        &mut self.current
    }
}

/// In-app updates: what the updater is doing, the dialog, and the worker thread (see workbench_update.rs).
pub(super) struct UpdateUi {
    /// The network, the installer, the clock and quitting; replaced by a fake in tests.
    pub(super) backend: Arc<dyn crate::update_backend::UpdateBackend>,
    pub(super) state: update_glue::UpdateState,
    pub(super) dialog: update_glue::Dialog,
    /// The check in progress was asked for by the user: its dialog is open and its errors are shown.
    pub(super) manual: bool,
    /// Release notes of the offered release (parsed once) and how this copy can be updated (looked up when a release is
    /// offered, because it probes the disk).
    pub(super) notes: Vec<crate::markdown::Block>,
    /// The same notes as plain text for the accessibility tree (capped, with a pointer to the release page).
    pub(super) notes_text: String,
    /// The notes region takes the keyboard (Up, Down, Page Up/Down, Home, End scroll it) and is reached by Tab before the buttons.
    pub(super) notes_focus: FocusHandle,
    /// The status bar's update button.
    pub(super) button_focus: FocusHandle,
    pub(super) notes_scroll: gpui::ScrollHandle,
    pub(super) kind: crate::update_install::InstallKind,
    pub(super) run: Option<update_glue::Run>,
    pub(super) next_run: u64,
    /// Time of the last check that got an answer (also kept in the state database).
    pub(super) last_check: Option<std::time::SystemTime>,
    /// Checks that failed within the last day (not stored: a restart is a fresh start), see `update::retry_allowed`.
    pub(super) failures: Vec<std::time::SystemTime>,
    /// When a key was last pressed in any window: the first-run question waits for a quiet keyboard.
    pub(super) last_key: Option<std::time::SystemTime>,
    /// One handle per dialog button, in tab order, and where focus returns when the dialog closes.
    pub(super) focus: Vec<FocusHandle>,
    pub(super) return_focus: Option<FocusHandle>,
    /// Enter and Space answer the first-run question only after a short delay (see `ARM_AFTER`).
    pub(super) armed: bool,
    pub(super) arm: Option<gpui::Task<()>>,
    /// The startup timers (the question, then the daily check).
    pub(super) schedule: Option<gpui::Task<()>>,
    /// macOS: the dialog lives in a window of its own (like the update windows of other Mac apps) instead of a card over the editor.
    /// Off in tests, which drive the card, and on other systems.
    pub(super) native: bool,
    /// That window while it is open, and whether it is being opened (the open is deferred out of `render`).
    pub(super) window: Option<gpui::WindowHandle<update_window_glue::UpdateWindow>>,
    pub(super) opening: bool,
    /// The version this one replaced, while the "what's new" dialog tells about it.
    pub(super) previous: Option<String>,
    /// "Install and Restart" (the dialog's or the status bar's) was pressed: the app restarts by itself once the update is
    /// installed. Hiding the dialog or cancelling the download takes it back (the update then waits for the user, with its badge).
    pub(super) restart_when_ready: bool,
}

impl UpdateUi {
    pub(super) fn new(dev: bool, cx: &mut App) -> Self {
        UpdateUi {
            backend: crate::update_backend::default_backend(dev),
            state: update_glue::UpdateState::Idle,
            dialog: update_glue::Dialog::Closed,
            manual: false,
            notes: Vec::new(),
            notes_text: String::new(),
            notes_focus: cx.focus_handle().tab_stop(true),
            button_focus: cx.focus_handle(),
            notes_scroll: gpui::ScrollHandle::new(),
            kind: crate::update_install::InstallKind::Manual(crate::update_install::ManualReason::NotInstalled),
            run: None,
            next_run: 0,
            last_check: None,
            failures: Vec::new(),
            last_key: None,
            focus: (0..update_glue::MAX_BUTTONS).map(|_| cx.focus_handle().tab_stop(true)).collect(),
            return_focus: None,
            armed: false,
            arm: None,
            schedule: None,
            native: cfg!(all(target_os = "macos", not(test))),
            window: None,
            opening: false,
            previous: None,
            restart_when_ready: false,
        }
    }
}

/// The keystroke display (see workbench_screencast.rs): whether it is on, the overlay that draws the keys and the keyboard
/// listener, which exists only while it is on.
pub(super) struct ScreencastState {
    pub(super) overlay: Entity<crate::screencast::KeystrokeOverlay>,
    pub(super) listener: Option<Subscription>,
}

impl ScreencastState {
    pub(super) fn new(cx: &mut App) -> Self {
        ScreencastState { overlay: crate::screencast::new_overlay(cx), listener: None }
    }

    pub(super) fn is_on(&self) -> bool {
        self.listener.is_some()
    }
}

/// What follows when a location the language server named is shown in its editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AfterReveal {
    /// Only the caret moves there.
    Nothing,
    /// Its fixes are asked for (Problems' Quick Fix…).
    QuickFix,
    /// The problem there is described in a hover (Go to Next Problem in Files).
    Describe,
}
