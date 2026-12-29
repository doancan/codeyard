//! Workbench: the picker layer (`OverlayKind`), input purposes (`InputPurpose`) and context-menu commands (`MenuCmd`).
//! Kept in a separate file so `workbench.rs` doesn't grow; every new feature adds a variant.

use super::*;

pub(super) enum OverlayKind {
    /// Row -> theme id (including "auto"); the theme to revert to on Esc.
    Theme {
        ids: Vec<String>,
        original: String,
    },
    /// "Insert Snippet…": snippets for the active file's language.
    Snippets(Vec<crate::snippets::Snippet>),
    /// "Open Recent File…": the files listed, most recent first.
    RecentFiles(Vec<String>),
    /// "Extensions: New Extension…": which kind to scaffold.
    NewExtensionKind,
    /// File icon theme picker; the theme to revert to on Esc.
    IconTheme {
        original: crate::icon_theme::IconTheme,
    },
    /// Sources: 0 files, 1 commands, 2 line, 3 symbols (`#`, with their locations).
    /// `compare`: selecting a file doesn't open it, it is compared with the active file.
    Palette {
        root: Option<String>,
        commands: Vec<Command>,
        symbols: Vec<(String, u32, u32)>,
        compare: bool,
    },
    /// Name entry (new file/folder, rename).
    Input {
        purpose: InputPurpose,
        context: Option<InputContext>,
    },
    /// `window.quick-pick` of a code extension: its ticket completes with the chosen row.
    ExtPick {
        extension: String,
        ticket: u64,
    },
    /// Language server results: locations (references), symbols, code actions.
    Locations(Vec<(String, u32, u32)>),
    /// "Cargo: Add Dependency…": the manifest and the crates the search returned.
    CargoAdd {
        path: String,
        hits: Vec<crate::cargo_project::deps::registry::SearchHit>,
    },
    Symbols(Vec<(u32, u32)>),
    CodeActions {
        actions: Vec<crate::lsp::CodeAction>,
        client: Arc<crate::lsp::Client>,
    },
    /// Quick fixes from the language server and code extensions together.
    QuickFixes(Vec<super::providers_glue::QuickFix>),
    /// Project switcher (⌃R), remove from recents, favorites.
    Projects(Vec<projects::SwitchChoice>),
    ForgetRecent(Vec<RecentWorkspace>),
    Favorites(Vec<String>),
    /// "Tasks: Run Task…"
    Tasks(Vec<tasks::Task>),
    /// "Tasks: Configure Default Build Task" / "… Test Task": the folder and the tasks of its task files.
    DefaultTask {
        kind: tasks::TaskGroup,
        root: String,
        tasks: Vec<tasks::Task>,
    },
    /// A Rust picker: runnables to run or debug, target triples to build for.
    RustChoice(super::rust_glue::Choice),
    /// The mark of a test was pressed: run it, debug it or run its file.
    TestMark(super::test_marks_glue::TestMark),
    /// Extra folder to remove from the workspace.
    RemoveFolder(Vec<String>),
    /// Debugger: exception filters (id, name); selecting toggles them.
    ExceptionFilters(Vec<(String, String)>),
    /// F5: multiple debug configurations.
    DebugConfigs(Vec<crate::debug_config::LaunchConfig>),
    /// "Debug: Attach to Process…" and `${command:pickProcess}`: the processes, and the configuration waiting for the pid.
    AttachProcess {
        processes: Vec<crate::debug_config::process_list::Process>,
        then: Option<Box<crate::debug_config::LaunchConfig>>,
    },
    /// A `pickString` input of a starting configuration: its options.
    LaunchInput(Vec<String>),
    /// A `pickString` input of a task: the value of each row.
    TaskInput(Vec<String>),
    /// "Debug: Add Configuration…": the snippets offered.
    LaunchTemplates(Vec<serde_json::Value>),
    /// "Terminal: Run Saved Command…": the saved commands, then a row to save one.
    SavedCommand,
    /// "Terminal: Remove Saved Command…".
    ForgetCommand,
    /// A recent command or folder, or a quick fix, to type into a terminal (workbench_term_history.rs).
    TerminalPick(super::term_history_glue::TerminalPick),
    /// "Agents: Session Actions…": the session of each row.
    AgentSessionMenu(Vec<String>),
    /// "Agents: Resume Session…": what each row starts.
    AgentSession(Vec<super::agent_panel::AgentPick>),
    /// "Projects: Go to Project…": the project of each row.
    GoToProject(Vec<gpui::WindowId>),
    /// A folder command of the projects list: what each row does.
    ProjectFolders(Vec<super::project_rail::FolderPick>),
    /// "Terminal: New Terminal with Profile…": what each row opens.
    TerminalLaunch {
        context: InputContext,
        launches: Vec<crate::terminal::Launch>,
    },
    /// "Workspace: Manage Workspace Trust…": what each row does.
    WorkspaceTrust {
        context: InputContext,
        choices: Vec<super::trust_glue::TrustChoice>,
    },
    /// "Terminal: Select Default Profile…": profile names.
    TerminalDefaultProfile {
        context: InputContext,
        names: Vec<String>,
    },
    /// "Terminal: Change Color…".
    TerminalColor {
        terminal: gpui::EntityId,
    },
    /// "Ports: Open in Browser…", "Copy Local Address…" and "Stop Forwarding Port…": the forwarded server ports listed.
    PortPick {
        what: ports_glue::PortPick,
        ports: Vec<u16>,
    },
    /// "Terminal: Change Icon…".
    TerminalIcon {
        terminal: gpui::EntityId,
    },
    /// `Name <email>` of each author offered for a `Co-authored-by` trailer.
    CoAuthors(Vec<String>),
    Stashes {
        refs: Vec<String>,
        /// Each stash's message (its position alone may shift) and the repository the list was read from.
        msgs: Vec<String>,
        op: git_glue::StashOp,
        repo: Option<crate::scm::Target>,
    },
    FileHistory {
        root: String,
        log: Vec<crate::git::LogEntry>,
    },
    /// Open editors, most recently used first: row -> index into `editors`.
    Switcher(Vec<usize>),
    /// Profiles to switch to, rename or delete (`None`: the default profile).
    Profile {
        action: super::settings_ui::profiles_glue::ProfileAction,
        names: Vec<Option<String>>,
    },
    /// Files of the commit selected in the graph: (status, path, old path).
    CommitFiles {
        root: String,
        commit: crate::graph::GraphCommit,
        files: Vec<(char, String, Option<String>)>,
    },
    LspQuestion(lsp_glue::QuestionReply),
    Settings,
    /// Remote folder picker: the listed directory and the (filtered) names of its subfolders.
    RemoteFolder {
        dir: String,
        names: Vec<String>,
        /// The folder opens as a project of its own when this window holds one (the host was chosen again to connect to).
        new_project: bool,
        /// The host's recent folders listed above (`Pick::Recent(i)` is the `i`th), only while the path is untouched.
        recents: Vec<state::RecentWorkspace>,
    },
    // --- compare ---
    /// "Compare: Folders…": the folders to choose from, and the left one once it is chosen.
    CompareFolder {
        first: Option<compare_glue::Spot>,
        choices: Vec<compare_glue::CompareChoice>,
    },
    /// "Configure Language Settings…": the languages listed.
    LanguageSettings(Vec<String>),
    SettingChoice {
        key: &'static str,
        options: &'static [&'static str],
    },
    /// Active editor's setting from the status bar (line ending, indentation).
    EditorOption(Vec<EditorOpt>),
    /// Git branch picker (repo root, rows).
    Branches {
        host: Arc<dyn Host>,
        root: String,
        choices: Vec<git_glue::BranchChoice>,
        /// The repository the list was read from: a pick confirmed after another one was selected does nothing.
        repo: Option<crate::scm::Target>,
    },
    /// Merge / Delete / Rename Branch, Remove Remote: act on the selected name.
    BranchOp {
        host: Arc<dyn Host>,
        root: String,
        op: git_glue::BranchOp,
        names: Vec<String>,
    },
    // --- git-sync ---
    /// "Pull from…" / "Push to…": the step to run for each row.
    SyncTarget {
        host: Arc<dyn host::Host>,
        root: String,
        ops: Vec<crate::git::SyncOp>,
    },
    /// "Connect to Dev Container / WSL": alias of the selected target (`docker:name`, `wsl:name`).
    RemoteTargets(Vec<String>),
    ContainerEngines {
        choices: Vec<crate::container_engine::Choice>,
        action: docker_glue::Action,
    },
    DockerContexts {
        contexts: Vec<crate::docker::DockerContext>,
        action: docker_glue::Action,
    },
    DockerContainers {
        context: crate::docker::DockerContext,
        containers: Vec<crate::docker::Container>,
        services: bool,
    },
    DockerPlan {
        project: crate::docker::Project,
        context: crate::docker::DockerContext,
        rebuild: bool,
    },
    /// "Remove SSH Host…" / "Test Connection…": host aliases.
    /// "Pull Requests: Show…": open requests (GitHub's and extensions') and actions for the selected request, with the
    /// host and repository the list was read from.
    PullRequests {
        host: Arc<dyn Host>,
        root: String,
        rows: Vec<pulls_glue::PullRow>,
    },
    PullRequestActions {
        host: Arc<dyn Host>,
        root: String,
        remote: pulls_glue::PullRemote,
        pull: crate::github::Pull,
        choices: Vec<pulls_glue::PullAction>,
    },
    /// An extension's request: its actions, and its changed files.
    ExtPullActions {
        pull: Box<ext_pulls_glue::ExtPull>,
        choices: Vec<ext_pulls_glue::ExtPullAction>,
    },
    ExtPullFiles {
        pull: Box<ext_pulls_glue::ExtPull>,
        files: Vec<ext_api::value::ChangedFile>,
    },
    /// Spell check: list of corrections for a misspelled word.
    SpellFix {
        editor: gpui::WeakEntity<EditorView>,
        range: std::ops::Range<usize>,
        word: String,
        choices: Vec<spell_glue::SpellChoice>,
    },
    /// "Spelling: Install Dictionary…"
    Dictionaries,
    HostOp {
        op: hosts::HostOp,
        aliases: Vec<String>,
    },
    /// "Manage SSH hosts…": list of operations.
    HostMenu(Vec<hosts::HostMenu>),
    /// "Remote: Edit SSH Host…": the field to edit.
    HostField {
        alias: String,
        fields: Vec<host::ssh_config::Field>,
    },
    /// ssh is asking (password, host key); the answer goes to the askpass bridge.
    Ask {
        kind: AskKind,
        reply: AskReply,
    },
    // --- data ---
    /// "Data: Convert To…": the target of each row, and the text to convert.
    DataConvert(Box<data_glue::ConvertJob>),
    /// "Data: Decode Selection…": read-only lines.
    DataDecode,
}

#[derive(Clone, Copy)]
pub(super) struct TabTarget {
    pub group: GroupKey,
    pub editor: gpui::EntityId,
}

pub(super) enum InputContext {
    Git { host: Arc<dyn Host>, root: String },
    Workspace { host: Arc<dyn Host>, root: Option<String> },
}

impl InputContext {
    pub(super) fn matches(&self, workbench: &Workbench, cx: &gpui::App) -> bool {
        match self {
            Self::Git { host, root } => workbench.git_context_matches(host, root),
            Self::Workspace { host, root } => Arc::ptr_eq(host, &workbench.remote.host) && workbench.root(cx) == *root,
        }
    }
}

pub(super) enum InputPurpose {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    RuntimeCommand,
    /// *Terminal: Save Command…*: a command for `terminal.commands`.
    SaveCommand,
    /// *Emmet: Wrap with Abbreviation…*: the abbreviation; the prompt stays open with the reason until it is valid.
    EmmetWrap,
    RailLabel(project_rail::project_folders::Target),
    /// The name of a folder of the projects list: a new one (with `put`, a project, in it) or folder `rename`.
    ProjectFolder {
        rename: Option<u64>,
        put: Option<(Option<String>, String)>,
    },
    /// A profile name: create, duplicate or rename.
    Profile(super::settings_ui::profiles_glue::ProfileInput),
    /// `window.input-box` of a code extension: its ticket completes with the text.
    ExtInput {
        extension: String,
        ticket: u64,
    },
    Create {
        dir: String,
        is_dir: bool,
    },
    Rename {
        path: String,
    },
    /// Rename a symbol via the language server.
    RenameSymbol {
        client: Arc<crate::lsp::Client>,
        path: String,
        pos: (u32, u32),
    },
    /// ⌘N: path relative to the folder (may be a subfolder).
    NewFile {
        base: String,
    },
    /// ⇧⌘S: write the content to the new path, switch the tab to it.
    SaveAs {
        from: String,
    },
    /// Over SSH, write a copy of the active file to this computer; the tab stays on the remote file.
    SaveLocalCopy {
        from: String,
    },
    /// Git: new branch from the current branch.
    CreateBranch {
        root: String,
    },
    RenameBranch {
        root: String,
        old: String,
    },
    /// "name url"
    AddRemote {
        root: String,
    },
    /// "path branch"
    AddWorktree {
        root: String,
    },
    /// Scratch file name.
    Scratch,
    // --- compare ---
    /// A typed folder path for "Compare: Folders…"; `first` is the left folder once chosen.
    CompareFolder {
        first: Option<compare_glue::Spot>,
    },
    /// Debugger: condition / log message / hit count of the breakpoint on the line.
    EditBreakpoint {
        path: String,
        line: usize,
    },
    /// Debugger: expression to watch.
    AddWatch,
    /// Debugger: function name to break in.
    FunctionBreakpoint,
    /// Debugger: the answer to a `promptString` input of a starting configuration.
    LaunchInput,
    /// The answer to a `promptString` input of a task.
    TaskInput,
    /// New name of the active terminal.
    RenameTerminal {
        terminal: gpui::EntityId,
    },
    /// Debugger: new value of a variable of the scope or object `parent`.
    SetVariable {
        parent: i64,
        name: String,
    },
    /// Debugger: variable to break on when its value changes.
    DataBreakpoint,
    /// Save the active colors (including customizations) as a user theme.
    SaveTheme,
    /// "Clone Git Repository…": URL first, then the target folder.
    CloneUrl,
    /// A comment on an extension's pull request.
    PullComment(Box<ext_pulls_glue::ExtPull>),
    /// `host client-id` of a self-managed instance of an extension's `[[oauth]]` provider (#184).
    AddInstance {
        extension: String,
        provider: String,
    },
    /// A server an extension with `net-from-setting` may connect to (workbench_ext_hosts.rs).
    AllowHost {
        extension: String,
    },
    /// Workspace switcher: connect to the typed host name (or `user@host`).
    ConnectHost,
    /// `user@host[:port] [as name]` -> ~/.ssh/config.
    AddSshHost,
    /// New value of the host setting.
    EditHostField {
        alias: String,
        field: host::ssh_config::Field,
    },
    /// "File: Filter Log Lines…": pattern (regular expression).
    FilterLog {
        path: String,
    },
    CloneTarget {
        url: String,
    },
    /// `publisher.name[@version]` to install from a registry.
    InstallFromRegistry,
    /// The name of a new extension of this kind (`cyx new <kind>`).
    NewExtension {
        kind: &'static str,
    },
    /// New branch / tag from a commit in the graph.
    CommitBranch {
        hash: String,
        repo: Option<crate::scm::Target>,
    },
    CommitTag {
        hash: String,
        repo: Option<crate::scm::Target>,
    },
    // --- git-refs ---
    /// Name of a new branch that starts at `start`.
    CreateBranchFrom {
        root: String,
        start: String,
    },
    RenameRemote {
        root: String,
        old: String,
    },
    SetRemoteUrl {
        root: String,
        name: String,
        original: String,
    },
    /// Description of a new stash.
    StashNamed {
        repo: Option<crate::scm::Target>,
    },

    /// Add the open folder to the saved projects under its name.
    SaveProject {
        path: String,
    },
    /// Number or text setting from the settings picker.
    Setting {
        key: &'static str,
    },
    /// Label of the forward of a server port.
    PortLabel {
        remote: u16,
    },
    /// `Ports: Forward a Port…`: `3000` or `3000:8080`.
    PortForward,
    /// Local port for the forward of a server port.
    PortLocal {
        remote: u16,
    },
}

#[derive(Clone, Copy)]
pub(super) enum MenuCmd {
    TerminalLink(crate::links::LinkAction),
    /// The terminal strip's +N menu: bring this terminal to the front.
    SelectTerminal(gpui::EntityId),
    AgentProvider(super::claude_store::Provider),
    /// The New Terminal menu: a new session of this agent.
    AgentNew(super::claude_store::Provider),
    /// The New Terminal menu: *Resume Agent Session…*.
    AgentResume,
    /// The New Terminal menu: the agent's accounts.
    AgentAccounts,
    AgentProfile(u32),
    AgentHistory(super::claude_store::HistoryMode),
    AgentAddAccount,
    AgentSignIn,
    AgentRefreshUsage,
    AgentPin,
    AgentCopyContext,
    AgentContinueIn(super::claude_store::Provider),
    AgentHandoff(u32),
    ContainerTool(usize),
    Container(super::container_overview_glue::ContainerAction),
    NewFile,
    NewFolder,
    Rename,
    Delete,
    CopyPath,
    CopyRelativePath,
    Reveal,
    CloseTab,
    CloseOthers,
    CloseLeft,
    CloseRight,
    CloseSaved,
    TogglePin,
    Favorite,
    CutEntry,
    CopyEntry,
    PasteEntry,
    Duplicate,
    OpenTerminal,
    SelectForCompare,
    CompareWithSelected,
    // --- compare ---
    SelectFolderForCompare,
    CompareFolderWithSelected,
    OpenSide,
    ExpandAllInside,
    CollapseAllInside,
    FindInFolder,
    /// File transfer with the server (remote workspace only).
    Download,
    Upload,
    /// Open the file in the tail view (`tail -f`).
    Follow,
    /// Graph commit menu (`MenuTarget::path` = commit summary).
    CopyHash,
    CopySubject,
    CommitFiles,
    CommitCheckout,
    /// The nth branch that points at the commit (`scm::switchable_branches`).
    CommitCheckoutBranch(u8),
    CommitBranch,
    CommitTag,
    CommitCherryPick,
    CommitRevert,
    CommitReset(crate::graph::ResetMode),
    CommitSquash,
    /// Give an unpushed commit a new message.
    CommitReword,
    /// Commit the staged changes as `fixup!` of this commit.
    CommitFixup,
    /// Fold every `fixup!` / `squash!` commit into the commit it names.
    CommitAutosquash,
    /// Worktree row menu (`MenuTarget::path` = the worktree's folder).
    WorktreeOpen,
    WorktreeRemove,
    CommitMove {
        down: bool,
    },
    // --- git-refs ---
    GitIgnore,
    GitOpenChanges,
    GitOpenHead,
    ScmFile(crate::scm::FileAction),
    /// A view or filter choice of the GRAPH section's "…" menu.
    Graph(crate::scm::GraphOption),
    /// A line of a side bar view header's "…" menu.
    Run(super::view_header_glue::HeaderRun),
    /// Send the action in `MenuState::actions` to the focused item.
    Dispatch(usize),
    /// Start the terminal at this index of `Workbench::term_launches` (the New Terminal button's menu).
    TerminalLaunch(usize),
    /// Run saved command `n` (`terminal.commands`) in a new terminal.
    SavedCommand(usize),
    /// Save a new command (*Terminal: Save Command…*).
    SaveCommand,
    AppSubmenu(usize),
    /// A row of the PORTS table (`MenuTarget::path` = the server port).
    Port(ports_glue::PortMenuCmd),
    /// A host row of the Remote Explorer (`MenuTarget::path` = the alias).
    Remote(remote_glue::RemoteMenuCmd),
    /// The Run and Debug view: configuration selector, breakpoint rows (`MenuTarget::path` = "path\tline").
    Debug(debug::DebugMenuCmd),
    /// An option of an extension view's select (`ViewsState::choosing`).
    ExtViewChoice(usize),
    /// A row action of an extension view's table (`ViewsState::row_menu`).
    ExtViewRowAction(usize),
    /// An entry of a menu of the projects list (`RailState::menu_on` says on what).
    Rail(super::project_rail::rail_menu::RailCmd),
}

impl OverlayKind {
    /// Whether what is typed into this overlay is secret: an ssh password or passphrase, or an extension's input (which may
    /// ask for a token). The keystroke display shows nothing while it has the keyboard. A hidden-input picker is checked
    /// separately, by `Picker::masked`.
    pub(super) fn takes_secret(&self) -> bool {
        matches!(self, OverlayKind::Ask { kind: AskKind::Secret, .. } | OverlayKind::Input { purpose: InputPurpose::ExtInput { .. }, .. })
    }
}
