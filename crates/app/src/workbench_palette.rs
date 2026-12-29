//! Workbench: command list, palette and overlay events.

use super::*;

/// The Pull Requests view's command: forge-neutral, since extensions add GitLab, Gitea and others next to GitHub.
pub(super) const PULL_REQUESTS_COMMAND: &str = "Pull Requests: Show…";

/// Reorder the terminal tabs. The action ids keep their names from when the terminals were a list (`terminal.moveUp`,
/// `terminal.moveDown`), so key bindings still work.
pub(super) const MOVE_TERMINAL_LEFT_COMMAND: &str = "Terminal: Move Terminal Left";
pub(super) const MOVE_TERMINAL_RIGHT_COMMAND: &str = "Terminal: Move Terminal Right";

/// Extra words the palette finds a command by: a former name, or another forge's word for the same thing.
pub(super) fn search_keywords(label: &str) -> &'static str {
    match label {
        PULL_REQUESTS_COMMAND => "GitHub: Pull Requests… Merge Requests", // i18n-keep: search words, not shown
        MOVE_TERMINAL_LEFT_COMMAND => "Terminal: Move Terminal Up",       // i18n-keep: former name, not shown
        MOVE_TERMINAL_RIGHT_COMMAND => "Terminal: Move Terminal Down",    // i18n-keep: former name, not shown
        "View: Source Control" => "git diff review changes undo discard değişiklikleri incele geri al", // i18n-keep: search words, not shown
        "Web Preview: Open in Browser" => "html preview önizleme tarayıcı", // i18n-keep: search words, not shown
        "Terminal: New Terminal with Profile…" => "cli codex claude gemini",
        _ => "",
    }
}

/// The modes the palette's first character selects: (the character, what it does). `?` lists them.
pub(super) fn palette_modes() -> [(&'static str, String); 4] {
    use crate::i18n::t;
    [
        (">", t("Run a command").to_string()),
        (":", t("Go to a line in this file").to_string()),
        ("#", t("Go to a symbol in the workspace").to_string()),
        ("@", t("Go to a symbol in this file").to_string()),
    ]
}

impl Workbench {
    pub(super) fn quick_open(&mut self, _: &QuickOpen, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette("", window, cx);
    }

    pub(super) fn command_palette(&mut self, _: &CommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(">", window, cx);
    }

    pub(super) fn go_to_workspace_symbol(&mut self, _: &GoToWorkspaceSymbol, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette("#", window, cx);
    }

    pub(super) fn go_to_line(&mut self, _: &GoToLine, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(":", window, cx);
    }

    /// The command's name as shown in the palette (in the UI language); `label` stays as the English identifier.
    pub(super) fn command_title(c: &Command) -> String {
        match &c.run {
            Run::Connect(alias) => crate::i18n::tf("Remote: Connect to {}", &[alias]),
            _ => crate::i18n::t(&c.label).to_string(),
        }
    }

    pub(super) fn commands(&self) -> Vec<Command> {
        use crate::editor;
        let mut cmds = vec![
            Command::action("Go: File…", QuickOpen),
            Command::action("Go: Line…", GoToLine),
            Command::action("Search: Find in Files", FindInFiles),
            Command::action("Search: Find in Workspace", search_editor_glue::scope_files::SearchInWorkspace),
            Command::action("Search: Find in Open Editors", search_editor_glue::scope_files::SearchInOpenEditors),
            Command::action("Search: Find in Changed Files", search_editor_glue::scope_files::SearchInChangedFiles),
            Command::action("Search: Find in Current Folder", search_editor_glue::scope_files::SearchInCurrentFolder),
            Command::action("Search: Open Search Editor", OpenSearchInEditor),
            Command::action("Search: Undo Last Replace", UndoSearchReplace),
            Command::action("File: Follow (Tail) Active File", FollowFile),
            Command::action("File: Filter Log Lines…", FilterLog),
            Command::action("File: Open Active File as Hex", OpenAsHex),
            Command::action("Search: Find TODO Comments", FindTodos),
            // --- structural ---
            Command::action("Search: Structural Search…", crate::search::StructuralSearch),
            Command::action("Search: Structural Replace…", crate::search::StructuralReplace),
            Command::action("View: Switch Editor…", SwitchEditor),
            Command::action("View: Toggle Zen Mode", ToggleZenMode),
            Command::action("View: Toggle Centered Layout", ToggleCenteredLayout),
            Command::action("View: Toggle Projects", ToggleProjectRail),
            Command::action("Projects: Next Project", NextProject),
            Command::action("Projects: Previous Project", PreviousProject),
            Command::action("Projects: Next Project Needing Me", NextProjectNeedingMe),
            Command::action("Projects: Reopen Last Projects", ReopenLastProjects),
            Command::action("Projects: Go to Project…", GoToProject),
            Command::action("Projects: New Group…", NewProjectFolder),
            Command::action("Projects: Rename Group…", RenameProjectFolder),
            Command::action("Projects: Delete Group…", DeleteProjectFolder),
            Command::action("Projects: Undo Delete Group", UndoDeleteProjectFolder),
            Command::action("Projects: Move Group Up…", MoveProjectFolderUp),
            Command::action("Projects: Move Group Down…", MoveProjectFolderDown),
            Command::action("Projects: Move to Group…", MoveProjectToFolder),
            Command::action("Projects: Move Project Up", MoveProjectUp),
            Command::action("Projects: Move Project Down", MoveProjectDown),
            Command::action("Projects: Notify When Waiting…", ProjectNotifyWhenWaiting),
            Command::action("Projects: Focus Project List", FocusProjectList),
            Command::action("Projects: Toggle Icons Only", ToggleProjectIcons),
            Command::action("Projects: Detailed View", DetailedProjectList),
            Command::action("Projects: Compact View", CompactProjectList),
            Command::action("Projects: Customize Host…", CustomizeHost),
            Command::action("Projects: Customize Project…", CustomizeProject),
            Command::action("Projects: Reopen Closed Project", ReopenClosedProject),
            Command::action("Projects: Toggle Project Pin", ToggleProjectPin),
            Command::action("Projects: Search Projects…", SearchProjects),
            Command::action("Projects: Close Projects on This Host…", CloseHostProjects),
            // Both labels are keys of the tables on every system (`tr` marks them), whichever one this system shows.
            Command::action(
                if cfg!(target_os = "macos") {
                    crate::i18n::tr("Projects: Reveal Project in Finder")
                } else {
                    crate::i18n::tr("Projects: Reveal Project in File Manager")
                },
                RevealProject,
            ),
            Command::action("Projects: Copy Project Path", CopyProjectPath),
            Command::action("Projects: Close Project", CloseProject),
            Command::action("Projects: Fold or Unfold Group…", FoldProjectGroup),
            Command::action("Projects: Fold All Groups", FoldAllProjectGroups),
            Command::action("Projects: Unfold All Groups", UnfoldAllProjectGroups),
            Command::action("Projects: Move Host Group Up…", MoveProjectGroupUp),
            Command::action("Projects: Move Host Group Down…", MoveProjectGroupDown),
            Command::action("Projects: Notifications…", ProjectNotifications),
            Command::action("Agents: New Session", NewAgentSession),
            Command::action("Agents: Resume Session…", ResumeAgentSession),
            Command::action("Agents: Session Actions…", AgentSessionActions),
            Command::action("Agents: Choose Session History…", ChooseAgentHistory),
            Command::action("Agents: Mark Account as Limited", MarkAgentAccountLimited),
            Command::action("Agents: Mark Account as Available", MarkAgentAccountAvailable),
            Command::action("Shell Command: Install codeyard Command in PATH", InstallCodeyardCommand),
            Command::action("Extensions: Install cyx Command in PATH", InstallCyx),
            Command::action("Extensions: New Extension…", NewExtension),
            Command::action("View: Toggle Full Screen", ToggleFullScreen),
            Command::action("Files: Open Folder…", OpenFolder),
            Command::action("Editor: Save", editor::Save),
            Command::action("Editor: Save without Formatting", editor::SaveWithoutFormatting),
            Command::action("Editor: Close", CloseEditor),
            Command::action("Editor: Undo", editor::Undo),
            Command::action("Editor: Redo", editor::Redo),
            Command::action("Editor: Select All", editor::SelectAll),
            Command::action("Editor: Find", editor::Find),
            Command::action("Editor: Replace", editor::FindReplace),
            Command::action("Editor: Toggle Line Comment", editor::ToggleComment),
            Command::action("Editor: Move Line Up", editor::MoveLineUp),
            Command::action("Editor: Move Line Down", editor::MoveLineDown),
            Command::action("Editor: Copy Line Down", editor::CopyLineDown),
            Command::action("Editor: Delete Line", editor::DeleteLine),
            Command::action("View: Zoom In", ZoomIn),
            Command::action("View: Zoom Out", ZoomOut),
            Command::action("View: Reset Zoom", ZoomReset),
            Command::action("View: Editor Font Zoom In", EditorFontZoomIn),
            Command::action("View: Editor Font Zoom Out", EditorFontZoomOut),
            Command::action("View: Editor Font Zoom Reset", EditorFontZoomReset),
            Command::action("View: Toggle Word Wrap", ToggleWordWrap),
            Command::action("View: Toggle Tab Key Moves Focus", ToggleTabFocusMode),
            Command::action("View: Toggle Activity Bar Visibility", ToggleActivityBar),
            Command::action("View: Toggle Status Bar Visibility", ToggleStatusBar),
            Command::action("Editor: Fold", editor::FoldRegion),
            Command::action("Editor: Fold Level 1", editor::FoldLevel1),
            Command::action("Editor: Fold Level 2", editor::FoldLevel2),
            Command::action("Editor: Fold Level 3", editor::FoldLevel3),
            Command::action("Editor: Fold Level 4", editor::FoldLevel4),
            Command::action("Editor: Fold Level 5", editor::FoldLevel5),
            Command::action("Editor: Fold Level 6", editor::FoldLevel6),
            Command::action("Editor: Fold Level 7", editor::FoldLevel7),
            Command::action("Editor: Fold Recursively", editor::FoldRecursively),
            Command::action("Editor: Unfold Recursively", editor::UnfoldRecursively),
            Command::action("Editor: Go to Next Fold", editor::GoToNextFold),
            Command::action("Editor: Go to Previous Fold", editor::GoToPreviousFold),
            Command::action("Editor: Go to Parent Fold", editor::GoToParentFold),
            Command::action("Editor: Scroll Line Up", editor::ScrollLineUp),
            Command::action("Editor: Scroll Line Down", editor::ScrollLineDown),
            Command::action("Editor: Select All Occurrences of Find Match", editor::SelectAllOccurrences),
            Command::action("Editor: Cursor Undo", editor::CursorUndo),
            Command::action("Editor: Cursor Redo", editor::CursorRedo),
            Command::action("Editor: Expand Selection", editor::ExpandSelection),
            Command::action("Editor: Shrink Selection", editor::ShrinkSelection),
            Command::action("Editor: Join Lines", editor::JoinLines),
            Command::action("Editor: Sort Lines Ascending", editor::SortLinesAscending),
            Command::action("Editor: Sort Lines Descending", editor::SortLinesDescending),
            Command::action("Editor: Transform to Uppercase", editor::TransformToUppercase),
            Command::action("Editor: Transform to Title Case", editor::TransformToTitleCase),
            Command::action("Editor: Duplicate Selection", editor::DuplicateSelection),
            Command::action("Editor: Trim Trailing Whitespace", editor::TrimTrailingWhitespace),
            Command::action("Git: Stage Selected Lines", editor::StageHunk),
            Command::action("Editor: Delete All Right", editor::DeleteAllRight),
            Command::action("Editor: Select to Bracket", editor::SelectToBracket),
            Command::action("Editor: Add Line Comment", editor::AddLineComment),
            Command::action("Editor: Remove Line Comment", editor::RemoveLineComment),
            Command::action("Editor: Add Selection to Previous Find Match", editor::AddSelectionToPreviousFindMatch),
            Command::action("Editor: Move Last Selection to Next Find Match", editor::MoveLastSelectionToNextFindMatch),
            Command::action("Go: Next Change", editor::NextChange),
            Command::action("Editor: Peek Definition", editor::PeekDefinition),
            Command::action("Editor: Run Code Lens on This Line", editor::RunCodeLens),
            Command::action("Editor: Show Incoming Calls", editor::ShowIncomingCalls),
            Command::action("Editor: Show Outgoing Calls", editor::ShowOutgoingCalls),
            Command::action("Editor: Show Supertypes", editor::ShowSupertypes),
            Command::action("Editor: Show Subtypes", editor::ShowSubtypes),
            Command::action("Go: Previous Change", editor::PreviousChange),
            Command::action("View: Close Saved Editors", CloseSavedEditors),
            Command::action("Editor: Convert Indentation to Spaces", ConvertIndentToSpaces),
            Command::action("Editor: Convert Indentation to Tabs", ConvertIndentToTabs),
            Command::action("View: Toggle Minimap", ToggleMinimap),
            Command::action("View: Toggle Sticky Scroll", ToggleStickyScroll),
            Command::action("View: Toggle Breadcrumbs", ToggleBreadcrumbs),
            Command::action("View: Toggle Line Numbers", ToggleLineNumbers),
            Command::action("View: Toggle Indent Guides", ToggleIndentGuides),
            Command::action("View: Toggle Inlay Hints", ToggleInlayHints),
            Command::action("File: Toggle Auto Save", ToggleAutoSave),
            Command::action("Help: Release Notes", ShowReleaseNotes),
            Command::action("Help: Report Issue…", ReportIssue),
            Command::action("Help: Open Crash Reports Folder", OpenCrashReportsFolder),
            Command::action("Help: Copy Diagnostics", panels_glue::CopyDiagnostics),
            Command::action("Help: Toggle Keystroke Display", ToggleKeystrokeDisplay),
            Command::action("Help: Open Log File", panels_glue::OpenLogFile),
            Command::action("Help: Reveal Log Folder", panels_glue::RevealLogFolder),
            Command::action("View: Toggle Render Whitespace", ToggleRenderWhitespace),
            Command::action("Git: Revert Selected Lines", editor::RevertHunk),
            Command::action("Editor: Transpose Characters", editor::TransposeCharacters),
            Command::action("Editor: Transform to camelCase", editor::TransformToCamelCase),
            Command::action("Editor: Transform to PascalCase", editor::TransformToPascalCase),
            Command::action("Editor: Transform to snake_case", editor::TransformToSnakeCase),
            Command::action("Editor: Transform to kebab-case", editor::TransformToKebabCase),
            Command::action("Editor: Transform to CONSTANT_CASE", editor::TransformToConstantCase),
            Command::action("Editor: Toggle Block Comment", editor::ToggleBlockComment),
            Command::action("Editor: Base64 Encode", editor::TransformBase64Encode),
            Command::action("Editor: Base64 Decode", editor::TransformBase64Decode),
            Command::action("Editor: URL Encode", editor::TransformUrlEncode),
            Command::action("Editor: URL Decode", editor::TransformUrlDecode),
            Command::action("Editor: HTML Escape", editor::TransformHtmlEscape),
            Command::action("Editor: HTML Unescape", editor::TransformHtmlUnescape),
            Command::action("Editor: Pick Color…", editor::PickColor),
            Command::action("Editor: Sort Lines (Case-Insensitive)", editor::SortLinesInsensitive),
            Command::action("Editor: Sort Lines (Natural)", editor::SortLinesNatural),
            Command::action("Editor: Remove Blank Lines", editor::RemoveBlankLines),
            Command::action("Editor: Collapse Blank Lines", editor::CollapseBlankLines),
            Command::action("Editor: Insert Date", editor::InsertDate),
            Command::action("Editor: Insert Date and Time (UTC)", editor::InsertDateTime),
            Command::action("Editor: Insert UUID", editor::InsertUuid),
            Command::action("Editor: Increment Number by 1", editor::IncrementNumber),
            Command::action("Editor: Increment Number by 0.1", editor::IncrementNumberByTenth),
            Command::action("Editor: Increment Number by 10", editor::IncrementNumberByTen),
            Command::action("Editor: Decrement Number by 1", editor::DecrementNumber),
            Command::action("Editor: Decrement Number by 0.1", editor::DecrementNumberByTenth),
            Command::action("Editor: Decrement Number by 10", editor::DecrementNumberByTen),
            Command::action("Editor: Remove Brackets", editor::RemoveBrackets),
            Command::action("Editor: Toggle Fold", editor::ToggleFold),
            Command::action("Editor: Fold All Except Selected", editor::FoldAllExceptSelected),
            Command::action("Editor: Fold All Regions", editor::FoldAllRegions),
            Command::action("Editor: Reverse Lines", editor::ReverseLines),
            Command::action("Editor: Delete Duplicate Lines", editor::DeleteDuplicateLines),
            Command::action("Editor: Transform to Lowercase", editor::TransformToLowercase),
            Command::action("Go: Next Problem", editor::NextProblem),
            Command::action("Go: Previous Problem", editor::PreviousProblem),
            Command::action("Go: Next Problem in Files", panels_glue::NextProblemInFiles),
            Command::action("Go: Previous Problem in Files", panels_glue::PreviousProblemInFiles),
            Command::action("Editor: Go to Type Definition", editor::GoToTypeDefinition),
            Command::action("Editor: Go to Implementations", editor::GoToImplementation),
            Command::action("File: Revert File", editor::RevertFile),
            Command::action("Editor: Unfold", editor::UnfoldRegion),
            Command::action("Editor: Fold All", editor::FoldAll),
            Command::action("Editor: Unfold All", editor::UnfoldAll),
            Command::action("Editor: Go to Definition", editor::GoToDefinition),
            Command::action("Editor: Open Definition to the Side", editor::GoToDefinitionToSide),
            Command::action("Editor: Go to Matching Tag", editor::GoToMatchingTag),
            Command::action("Editor: Rename Symbol", RenameSymbol),
            Command::action("Editor: Find All References", FindReferences),
            Command::action("Go: Symbol in File…", GoToSymbol),
            Command::action("Go: Symbol in Workspace…", GoToWorkspaceSymbol),
            Command::action("Editor: Quick Fix…", CodeActions),
            Command::action("Editor: Organize Imports", OrganizeImports),
            Command::action("Editor: Source Action…", ShowSourceActions),
            Command::action("Editor: Refactor…", ShowRefactorActions),
            Command::action("Editor: Format Document", FormatDocument),
            Command::action("Editor: Format Selection", FormatSelection),
            Command::action("File: Save All", SaveAll),
            Command::action("File: New File…", NewFile),
            Command::action("File: New Window", NewWindow),
            Command::action("File: Open Workspace from File…", OpenWorkspaceFile),
            Command::action("File: Save Workspace", SaveWorkspace),
            Command::action("File: Save Workspace As…", SaveWorkspaceAs),
            Command::action("File: Reload Workspace", ReloadWorkspace),
            Command::action("File: Open Active File as Workspace", OpenActiveWorkspaceFile),
            Command::action("File: Add Folder in New Window…", AddFolderInNewWindow),
            Command::action("File: Add Folder to Workspace…", AddFolderToWorkspace),
            Command::action("File: Remove Folder from Workspace…", RemoveFolderFromWorkspace),
            Command::action("File: New Folder…", NewFolder),
            Command::action("File: Close Folder", CloseFolder),
            Command::action("Projects: Switch Project… (Open Recent)", SwitchProject),
            Command::action("Projects: Add Folder to Projects…", SaveProject),
            Command::action("Projects: Edit Projects", EditProjects),
            Command::action("Projects: Remove from Recent…", ForgetRecent),
            Command::action("Favorites: Toggle Active File", ToggleFavorite),
            Command::action("Favorites: Show Favorites…", ShowFavorites),
            Command::action("Tasks: Run Task…", RunTask),
            Command::action("Tasks: Run Build Task", RunBuildTask),
            Command::action("Tasks: Run Test Task", RunTestTask),
            Command::action("Tasks: Rerun Last Task", RerunLastTask),
            Command::action("Tasks: Terminate Task", TerminateTask),
            Command::action("Tasks: Restart Running Task", RestartRunningTask),
            Command::action("Debug: Start Debugging", StartDebugging),
            Command::action("Debug: Continue", DebugContinue),
            Command::action("Debug: Pause", DebugPause),
            Command::action("Debug: Step Over", DebugStepOver),
            Command::action("Debug: Step Into", DebugStepInto),
            Command::action("Debug: Step Out", DebugStepOut),
            Command::action("Debug: Restart", RestartDebugging),
            Command::action("Debug: Stop", StopDebugging),
            Command::action("Debug: Toggle Breakpoint", editor::ToggleBreakpoint),
            Command::action("Debug: Edit Breakpoint… (condition, log message, hit count)", EditBreakpoint),
            Command::action("Debug: Break on Exceptions…", BreakOnExceptions),
            Command::action("Debug: Break When Value Changes…", AddDataBreakpoint),
            Command::action("Debug: Remove Data Breakpoints", RemoveDataBreakpoints),
            Command::action("Debug: Add Watch Expression…", AddWatch),
            Command::action("Debug: Remove All Watch Expressions", RemoveAllWatches),
            Command::action("Debug: Install JavaScript Debugger", InstallJsDebug),
            Command::action("Debug: Remove All Breakpoints", RemoveAllBreakpoints),
            Command::action("Debug: Enable/Disable Breakpoint", ToggleBreakpointEnabled),
            Command::action("Debug: Enable All Breakpoints", EnableAllBreakpoints),
            Command::action("Debug: Disable All Breakpoints", DisableAllBreakpoints),
            Command::action("Debug: Deactivate/Activate Breakpoints", ToggleBreakpointsActive),
            Command::action("Debug: Add Function Breakpoint…", AddFunctionBreakpoint),
            Command::action("Debug: Show Debug Panel", ShowDebugPanel),
            Command::action("Test: Run Test at Cursor", RunTestAtCursor),
            Command::action("Test: Run Tests in File", RunFileTests),
            Command::action("Test: Run All Tests", RunAllTests),
            Command::action("Test: Run All Tests with Coverage", RunTestsWithCoverage),
            Command::action("Test: Run Failed Tests", RunFailedTests),
            Command::action("Test: Refresh Tests", RefreshTests),
            Command::action("Test: Stop Running Tests", StopTests),
            Command::action("Test: Debug Test at Cursor", DebugTestAtCursor),
            Command::action("Test: Toggle Coverage", ToggleCoverage),
            Command::action("Test: Toggle Continuous Run", ToggleContinuousRun),
            Command::action("Tasks: Configure Tasks", ConfigureTasks),
            Command::action("Tasks: Configure Default Build Task", ConfigureDefaultBuildTask),
            Command::action("Tasks: Configure Default Test Task", ConfigureDefaultTestTask),
            Command::action("Merge Conflict: Open Merge Editor", OpenMergeEditor),
            // GitHub's and every extension provider's (#186); found by its old name and "Merge Requests" too.
            Command::action(PULL_REQUESTS_COMMAND, ShowPullRequests),
            Command::action("HTTP: Send Request", SendRequest),
            Command::action("HTTP: Show Last Response Headers", ShowResponseHeaders),
            Command::action("Merge Conflict: Accept Current", editor::AcceptCurrentChange),
            Command::action("Merge Conflict: Accept Incoming", editor::AcceptIncomingChange),
            Command::action("Merge Conflict: Accept Both", editor::AcceptBothChanges),
            Command::action("Merge Conflict: Accept All Current", editor::AcceptAllCurrent),
            Command::action("Merge Conflict: Accept All Incoming", editor::AcceptAllIncoming),
            Command::action("Merge Conflict: Next Conflict", editor::NextConflict),
            Command::action("Merge Conflict: Previous Conflict", editor::PreviousConflict),
            Command::action("Bookmarks: Toggle", editor::ToggleBookmark),
            Command::action("Bookmarks: Jump to Next", editor::NextBookmark),
            Command::action("Bookmarks: Jump to Previous", editor::PreviousBookmark),
            Command::action("Bookmarks: List…", ListBookmarks),
            Command::action("Bookmarks: Clear in File", editor::ClearBookmarks),
            Command::action("Preferences: Open Workspace Settings", OpenWorkspaceSettings),
            Command::action("File: Refresh Explorer", RefreshExplorer),
            Command::action("Files: Filter Files in Explorer", crate::tree::ToggleFilter),
            Command::action("File: Cancel File Operation", CancelFileOperation),
            Command::action("File: Undo File Operation", crate::tree::UndoFileOperation),
            Command::action("File: Copy Path of Active File", CopyActivePath),
            Command::action("File: Copy Relative Path of Active File", CopyActiveRelativePath),
            Command::action("File: Compare Active File With…", CompareActiveWith),
            Command::action("View: Close All Editors", CloseAllEditors),
            Command::action("View: Close Other Editors", CloseOtherEditors),
            Command::action("View: Open Next Editor", NextEditor),
            Command::action("View: Open Previous Editor", PreviousEditor),
            Command::action("View: Keep Editor", KeepEditor),
            Command::action("Terminal: Clear", ClearTerminal),
            Command::action("File: Reveal Active File in Explorer", RevealActiveFile),
            Command::action("Editor: Change End of Line Sequence", ChangeEol),
            Command::action("Editor: Change Language Mode", ChangeLanguage),
            Command::action("File: Open Active File With…", OpenWith),
            Command::action("Editor: Change Indentation", ChangeIndentation),
            Command::action("Files: Collapse Folders in Explorer", CollapseFolders),
            Command::action("File: Save As…", SaveAs),
            Command::action("File: Save a Copy to This Computer…", SaveLocalCopy),
            Command::action("View: Reopen Closed Editor", ReopenClosedEditor),
            Command::action("File: Open Recent File…", OpenRecentFile),
            Command::action("File: Reopen with Encoding…", ReopenWithEncoding),
            Command::action("File: Save with Encoding…", SaveWithEncoding),
            Command::action("Go: Back", GoBack),
            Command::action("Go: Forward", GoForward),
            Command::action("Editor: Trigger Suggest", editor::TriggerCompletion),
            Command::action("Editor: Trigger Parameter Hints", editor::TriggerParameterHints),
            Command::action("Editor: Show Hover", editor::ShowHover),
            Command::action("Editor: Add Cursor Above", editor::AddCursorAbove),
            Command::action("Editor: Add Cursor Below", editor::AddCursorBelow),
            Command::action("Editor: Add Next Occurrence to Selection", editor::SelectNextOccurrence),
            Command::action("Workspace: Trust This Folder", TrustWorkspace),
            Command::action("Workspace: Manage Workspace Trust…", ManageWorkspaceTrust),
            Command::action("Git: Copy Permalink", CopyGitPermalink),
            Command::action("Git: Show Output", ShowGitOutput),
            Command::action("Git: Copy Changes as Patch", CopyChangesAsPatch),
            Command::action("Source Control: Open All Changes", OpenAllChanges),
            Command::action("Git: Apply Patch from Clipboard", ApplyPatchFromClipboard),
            Command::action("Git: Open File on Remote", OpenOnGitRemote),
            Command::action("View: Toggle Sidebar", ToggleSidebar),
            Command::action("View: Files", ShowExplorer),
            Command::action("Remote: Connect to Host or Switch Workspace…", ShowRemote),
            Command::action("Remote: Connect to SSH Host…", ConnectToSshHost),
            Command::action("Remote: Open Folder on This SSH Host…", OpenFolderOnHost),
            Command::action("Theme: Pick Color Theme…", SelectTheme),
            Command::action("Theme: Pick File Icon Theme…", SelectIconTheme),
            Command::action("Remote: Add SSH Host…", AddSshHost),
            Command::action("Remote: Remove SSH Host…", RemoveSshHost),
            Command::action("Remote: Test SSH Connection…", TestSshHost),
            Command::action("Remote: Reconnect", ReconnectHost),
            Command::action("Local History: Delete…", DeleteLocalHistory),
            Command::action("Developer: Reload Window", ReconnectHost),
            Command::action("Remote: Edit SSH Config", EditSshConfig),
            Command::action("Remote: Manage SSH Hosts…", ManageSshHosts),
            Command::action("Remote: Edit SSH Host…", EditSshHost),
            Command::action("Remote: Set Up Key Login…", SetupKeyLogin),
            Command::action("Schemas: Clear Download Cache", ClearSchemaCache),
            Command::action("Spelling: Fix Word at Cursor…", FixSpelling),
            Command::action("Spelling: Install Dictionary…", InstallDictionary),
            Command::action("Spelling: Toggle Spell Check", ToggleSpelling),
            Command::action("Remote: Upload Files to This Folder…", UploadHere),
            Command::action("Remote: Download Active File…", DownloadActive),
            Command::action("Help: About Codeyard", ShowAbout),
            Command::action("Help: Check for Updates…", CheckForUpdates),
            Command::action("Help: Grant Full Disk Access…", ShowDiskAccess),
            Command::action("Theme: Save Current Colors as User Theme…", SaveThemeAs),
            Command::action("Theme: Open User Themes Folder", OpenThemesFolder),
            Command::action("Preferences: Settings", ShowSettings),
            Command::action("Preferences: Keyboard Shortcuts", ShowKeyboardShortcuts),
            Command::action("Profiles: Create…", settings_ui::profiles_glue::CreateProfile),
            Command::action("Profiles: Switch…", settings_ui::profiles_glue::SwitchProfile),
            Command::action("Profiles: Rename…", settings_ui::profiles_glue::RenameProfile),
            Command::action("Profiles: Delete…", settings_ui::profiles_glue::DeleteProfile),
            Command::action("Profiles: Duplicate Current…", settings_ui::profiles_glue::DuplicateProfile),
            Command::action("Preferences: Open Settings", OpenSettingsPage),
            Command::action("Preferences: Open Settings (JSON)", OpenSettings),
            Command::action("Help: Welcome", ShowWelcome),
            Command::action("JSON: Minify Document", MinifyJson),
            Command::action("Help: Keyboard Shortcuts Reference", ShowShortcutsPage),
            Command::action("Snippets: Insert Snippet…", InsertSnippet),
            Command::action("Emmet: Wrap with Abbreviation…", WrapWithEmmet),
            Command::action("Preferences: Configure User Snippets", ConfigureSnippets),
            Command::action("Markdown: Open Preview", OpenMarkdownPreview),
            Command::action("File: Compare Active File with Clipboard", CompareWithClipboard),
            Command::action("File: Compare Selection with Clipboard", CompareSelectionWithClipboard),
            Command::action("File: Compare Active File with Saved", CompareWithSaved),
            // --- compare ---
            Command::action("Compare: Folders…", CompareFolders),
            Command::action("File: New Scratch File…", NewScratchFile),
            // --- data ---
            Command::action("Data: Convert To…", DataConvert),
            Command::action("Data: Query…", DataQuery),
            Command::action("Data: Copy Path at Cursor", DataCopyPath),
            Command::action("Data: Decode Selection…", DataDecode),
            Command::action("Terminal: Run Selected Text", RunSelectedText),
            Command::action("Terminal: Run Active File", RunActiveFile),
            Command::action("Go: Last Edit Location", GoToLastEdit),
            Command::action("Git: Clone Repository…", CloneRepository),
            Command::action("Git: Initialize Repository", GitInitRepository),
            Command::action("Preferences: Open Keyboard Shortcuts", OpenKeybindings),
            Command::action("Preferences: Import Settings and Shortcuts from Another Editor", ImportVsCode),
            Command::action("Preferences: Apply Rust Setup…", settings_ui::ApplyRustSetup),
            Command::action("Preferences: Reset Rust Setup…", settings_ui::ResetRustSetup),
            Command::action("Preferences: Reset Settings to Defaults…", settings_ui::ResetSettings),
            Command::action("Preferences: Configure Language Settings…", language_settings_ui::ConfigureLanguageSettings),
            Command::action("View: Problems", ShowProblems),
            Command::action("Problems: Copy Full Diagnostic", CopyFullDiagnostic),
            Command::action("Problems: Copy All", panels_glue::CopyAllProblems),
            Command::action("Notifications: Show", panels_glue::ShowNotifications),
            Command::action("Notifications: Clear", panels_glue::ClearNotifications),
            Command::action("Notifications: Toggle Do Not Disturb", panels_glue::ToggleDoNotDisturb),
            Command::action("Go: Pick Symbol at the Cursor's Level", outline_glue::BreadcrumbSymbols),
            Command::action("Problems: Toggle Active File Only", panels_glue::ToggleProblemsActiveFile),
            Command::action("Rust: Expand Macro Recursively", RustExpandMacro),
            Command::action("Rust: Locate Parent Module", RustParentModule),
            Command::action("Rust: Open Cargo.toml", RustOpenCargoToml),
            Command::action("Cargo: Add Dependency…", rust_glue::cargo::AddDependency),
            Command::action("Cargo: Remove Dependency at Cursor", rust_glue::cargo::RemoveDependency),
            Command::action("Cargo: Show Why a Dependency Is Here", rust_glue::cargo::WhyDependency),
            Command::action("Cargo: Show Duplicate Dependencies", rust_glue::cargo::ShowDuplicateDependencies),
            Command::action("Rust: Audit Dependencies", rust_glue::cargo::AuditDependencies),
            Command::action("Cargo: Update Dependency at Cursor to Latest", rust_glue::cargo::UpdateDependency),
            Command::action("Cargo: Update All Dependencies in This File (Compatible)", rust_glue::cargo::UpdateAllCompatible),
            Command::action("Cargo: Update All Dependencies in This File to Latest", rust_glue::cargo::UpdateAllLatest),
            Command::action("Cargo: Check Dependency Updates", rust_glue::cargo::CheckDependencyUpdates),
            Command::action("Rust: Run Runnable at Cursor", rust_glue::RustRunRunnable),
            Command::action("Rust: Run with Miri at Cursor", rust_glue::RustRunMiri),
            Command::action("Rust: Profile Runnable at Cursor", rust_glue::RustProfileRunnable),
            Command::action("Rust: Hover Actions…", rust_glue::RustHoverActions),
            Command::action("Rust: Select Target…", rust_glue::RustSelectTarget),
            Command::action("Rust: Select Features…", rust_glue::RustSelectFeatures),
            Command::action("Rust: Explain Error at Cursor", rust_glue::RustExplainError),
            Command::action("Rust: Open Documentation", rust_glue::RustOpenDocs),
            Command::action("Rust: View HIR", rust_glue::RustViewHir),
            Command::action("Rust: View MIR", rust_glue::RustViewMir),
            Command::action("Rust: View Syntax Tree", rust_glue::RustViewSyntaxTree),
            Command::action("Rust: View Item Tree", rust_glue::RustViewItemTree),
            Command::action("Rust: View Memory Layout", rust_glue::RustViewMemoryLayout),
            Command::action("Rust: Find Related Tests", rust_glue::RustRelatedTests),
            Command::action("Rust: Show rust-analyzer Status", rust_glue::RustShowStatus),
            Command::action("Rust: Reload Workspace", rust_glue::RustReloadWorkspace),
            Command::action("Rust: Rebuild Proc Macros", rust_glue::RustRebuildProcMacros),
            Command::action("Rust: Run Flycheck", rust_glue::RustRunFlycheck),
            Command::action("Rust: Cancel Flycheck", rust_glue::RustCancelFlycheck),
            Command::action("Rust: Clear Flycheck", rust_glue::RustClearFlycheck),
            Command::action("Rust: Restart rust-analyzer", rust_glue::RustRestartAnalyzer),
            Command::action("View: Output", ShowOutput),
            Command::action("Output: Clear", ClearOutput),
            Command::action("View: Ports (SSH port forwarding)", ShowPorts),
            Command::action("Ports: Forward a Port…", ForwardPortPrompt),
            Command::action("Ports: Open in Browser…", OpenForwardedPort),
            Command::action("Ports: Copy Local Address…", CopyForwardedAddress),
            Command::action("Ports: Stop Forwarding Port…", StopForwardingPort),
            Command::action("Ports: Stop All Forwards", StopAllForwards),
            Command::action("Ports: Retry Failed Forwards", RetryFailedForwards),
            Command::action("Ports: Toggle Automatic Forwarding", ToggleAutoForward),
            Command::action("View: Split Editor", SplitEditor),
            Command::action("View: Split Editor Left", SplitEditorLeft),
            Command::action("View: Split Editor Up", SplitEditorUp),
            Command::action("View: Reset Editor Group Sizes", ResetEditorGroupSizes),
            Command::action("View: Toggle Maximize Editor Group", ToggleMaximizeEditorGroup),
            Command::action("View: Choose Status Bar Items…", ChooseStatusBarItems),
            Command::action("View: Show All Status Bar Items", ShowAllStatusBarItems),
            Command::action("View: Split Editor Down", SplitEditorDown),
            Command::action("View: Close Empty Editor Group", CloseEmptyEditorGroup),
            Command::action("View: Move Editor into Other Group", MoveEditorToOtherGroup),
            Command::action("View: Focus Left Editor Group", FocusLeftGroup),
            Command::action("View: Focus Right Editor Group", FocusRightGroup),
            Command::action("View: Focus Upper Editor Group", FocusUpGroup),
            Command::action("View: Focus Lower Editor Group", FocusDownGroup),
            Command::action("View: Source Control", ShowScm),
            Command::action("View: Run and Debug", ShowRunAndDebug),
            Command::action("View: Testing", ShowTesting),
            Command::action("Extensions: Show Extensions", ShowExtensions),
            Command::action("Extensions: Install from File…", InstallExtensionFromFile),
            Command::action("Extensions: Install from Registry…", InstallExtensionFromRegistry),
            Command::action("Extensions: Open Market", ShowMarket),
            Command::action("Extensions: Install from Folder…", InstallExtensionFromFolder),
            Command::action("Developer: Extension Inspector", ShowExtensionInspector),
            Command::action("Terminal: New Terminal with Profile…", NewTerminalWithProfile),
            Command::action("Terminal: Run Saved Command…", RunSavedCommand),
            Command::action("Terminal: Save Command…", SaveTerminalCommand),
            Command::action("Terminal: Remove Saved Command…", RemoveSavedCommand),
            Command::action("Terminal: Select Default Profile…", SelectDefaultTerminalProfile),
            Command::action("Terminal: Rename…", RenameTerminal),
            Command::action("Terminal: Change Color…", ChangeTerminalColor),
            Command::action("Terminal: Change Icon…", ChangeTerminalIcon),
            Command::action("Terminal: Kill All Terminals", KillAllTerminals),
            Command::action("Terminal: Kill Other Terminals", KillOtherTerminals),
            Command::action("Terminal: Focus Next Terminal", FocusNextTerminal),
            Command::action("Terminal: Focus Previous Terminal", FocusPreviousTerminal),
            Command::action(MOVE_TERMINAL_LEFT_COMMAND, MoveTerminalUp),
            Command::action(MOVE_TERMINAL_RIGHT_COMMAND, MoveTerminalDown),
            Command::action("Terminal: Configure Terminal Settings", ConfigureTerminalSettings),
            Command::action("Terminal: Go to Previous Command or Message", crate::terminal::TermPrevCommand),
            Command::action("Terminal: Go to Next Command or Message", crate::terminal::TermNextCommand),
            Command::action("Terminal: Copy Last Command Output", crate::terminal::TermCopyLastOutput),
            Command::action("Terminal: Run Recent Command…", RunRecentCommand),
            Command::action("Terminal: Go to Recent Directory…", GoToRecentDirectory),
            Command::action("Terminal: Show Quick Fixes", ShowTerminalQuickFixes),
            Command::action("Terminal: Paste as Image", crate::terminal::TermPasteAsImage),
            Command::action("Terminal: Cancel Picture Upload", crate::terminal::TermCancelPictureUpload),
            Command::action("Terminal: Reset Terminal", crate::terminal::TermReset),
            Command::action("Terminal: Scroll to Top", crate::terminal::TermScrollToTop),
            Command::action("Terminal: Scroll to Bottom", crate::terminal::TermScrollToBottom),
            Command::action("Terminal: Select All", crate::terminal::TermSelectAll),
            Command::action("Debug: Run Without Debugging", RunWithoutDebugging),
            Command::action("Debug: Run to Cursor", RunToCursor),
            Command::action("Debug: Jump to Cursor", JumpToCursor),
            Command::action("Debug: Filter Console", FocusConsoleFilter),
            Command::action("Debug: Add Configuration…", AddDebugConfiguration),
            Command::action("Debug: Attach to Process…", AttachToProcess),
            Command::action("Debug: Open Launch Configuration", OpenLaunchConfiguration),
            Command::action("Debug: Stop All", StopAllDebugging),
            Command::action("View: Remote Explorer", ShowRemoteExplorer),
            Command::action("Git: Checkout to…", GitCheckout),
            Command::action("Git: Create Branch…", GitCreateBranch),
            Command::action("Remote: Connect to Dev Container…", RemoteDocker),
            Command::action("Docker: Open Project in Dev Container…", DockerOpenProject),
            Command::action("Docker: Rebuild Dev Container…", DockerRebuild),
            Command::action("Docker: Show Containers and Services…", DockerServices),
            Command::action("Docker: Cancel Operation", DockerCancel),
            Command::action("View: Containers", ShowContainers),
            Command::action("Web Preview: Open in Browser", OpenWebPreview),
            Command::action("Web Preview: Copy URL", CopyWebPreviewUrl),
            Command::action("Web Preview: Stop Server", StopWebPreview),
            Command::action("Web Preview: Show Server Log", WebPreviewLog),
            Command::action("Remote: Connect to WSL Distro…", RemoteWsl),
            Command::action("Git: Merge Branch…", GitMergeBranch),
            Command::action("Git: Rebase Branch…", GitRebaseBranch),
            Command::action("Git: Continue Rebase", GitContinueRebase),
            Command::action("Git: Abort Rebase", GitAbortRebase),
            Command::action("Git: Add Worktree…", GitAddWorktree),
            Command::action("Git: Open Worktree…", GitOpenWorktree),
            Command::action("Git: Delete Branch…", GitDeleteBranch),
            Command::action("Git: Rename Branch…", GitRenameBranch),
            Command::action("Git: Publish Branch", GitPublishBranch),
            Command::action("Git: Abort Merge", GitAbortMerge),
            Command::action("Git: Continue Cherry-pick or Revert", GitContinueSequencer),
            Command::action("Git: Abort Cherry-pick or Revert", GitAbortSequencer),
            Command::action("Git: Add Remote…", GitAddRemote),
            Command::action("Git: Remove Remote…", GitRemoveRemote),
            Command::action("Git: Create Tag…", GitCreateTag),
            Command::action("Git: Pull", GitPull),
            Command::action("Git: Push", GitPush),
            Command::action("Git: Fetch", GitFetch),
            Command::action("Git: Sync", GitSync),
            // --- git-sync ---
            Command::action("Git: Pull (Rebase)", GitPullRebase),
            Command::action("Git: Push (Force)…", GitPushForce),
            Command::action("Git: Pull from…", GitPullFrom),
            Command::action("Git: Push to…", GitPushTo),
            Command::action("Git: Fetch (All Remotes)", GitFetchAll),
            Command::action("Git: Toggle Auto Pull", GitToggleAutoPull),
            Command::action("Git: Commit Signed Off", GitCommitSignedOff),
            Command::action("Git: Add Co-author…", GitAddCoAuthor),
            Command::action("Git: Autosquash Fixup Commits", GitAutosquash),
            Command::action("Git: Commit (No Verify)", GitCommitNoVerify),
            Command::action("Git: Commit & Push", GitCommitAndPush),
            Command::action("Git: Commit & Sync", GitCommitAndSync),
            Command::action("Developer: Restart Language Servers", RestartLanguageServers),
            Command::action("Languages: Manage Language Services", ManageLanguageServices),
            Command::action("Git: View File History", GitFileHistory),
            Command::action("Git: Blame Line", GitBlameLine),
            Command::action("Git: Commit (Amend)", GitCommitAmend),
            Command::action("Git: Undo Last Commit", GitUndoLastCommit),
            Command::action("Git: Stage All Changes", GitStageAll),
            Command::action("Git: Unstage All Changes", GitUnstageAll),
            Command::action("Git: Discard All Changes", GitDiscardAll),
            Command::action("Git: Stash", GitStash),
            Command::action("Git: Stash (Include Untracked)", GitStashIncludeUntracked),
            Command::action("Git: Pop Latest Stash", GitPopLatestStash),
            Command::action("Git: Pop Stash…", GitPopStash),
            Command::action("Git: Apply Stash…", GitApplyStash),
            Command::action("Git: Drop Stash…", GitDropStash),
            // --- git-refs ---
            Command::action("Git: Delete Tag…", GitDeleteTag),
            Command::action("Git: Delete Remote Tag…", GitDeleteRemoteTag),
            Command::action("Git: Push Tags", GitPushTags),
            Command::action("Git: Push Tag…", GitPushTag),
            Command::action("Git: Checkout (Detached)…", GitCheckoutDetached),
            Command::action("Git: Create Branch From…", GitCreateBranchFrom),
            Command::action("Git: Delete Remote Branch…", GitDeleteRemoteBranch),
            Command::action("Git: Set Upstream Branch…", GitSetUpstream),
            Command::action("Git: Stash Staged Changes", GitStashStaged),
            Command::action("Git: Stash with Name…", GitStashNamed),
            Command::action("Git: Show Stash…", GitShowStash),
            Command::action("Git: Open Changes", GitOpenChanges),
            Command::action("Git: Open File (HEAD)", GitOpenFileHead),
            Command::action("Git: Compare with Branch…", GitCompareBranch),
            Command::action("Git: Compare with Commit…", GitCompareCommit),
            Command::action("Git: Add to .gitignore", GitAddToGitignore),
            Command::action("Git: Rename Remote…", GitRenameRemote),
            Command::action("Git: Edit Remote URL…", GitSetRemoteUrl),
            Command::action("Git: Remove Worktree…", GitRemoveWorktree),
            Command::action("Git: Prune Worktrees", GitPruneWorktrees),
            Command::action("Terminal: New", NewTerminal),
            Command::action("Terminal: Toggle", ToggleTerminal),
            Command::action("Terminal: Close", KillTerminal),
            Command::action("Terminal: Split", SplitTerminal),
            Command::action("View: Toggle Panel", TogglePanel),
            Command::action("View: Move Panel (bottom ⇄ right)", TogglePanelPosition),
            Command::action("View: Move Panel Left", MovePanelLeft),
            Command::action("View: Move Panel Right", MovePanelRight),
            Command::action("View: Move Panel to Bottom", MovePanelToBottom),
            Command::action("View: Move View to Secondary Side Bar", MoveViewToSecondarySideBar),
            Command::action("View: Move View to Primary Side Bar", MoveViewToPrimarySideBar),
            Command::action("View: Toggle Secondary Side Bar", ToggleSecondarySideBar),
            Command::action("View: Move View into New Window", MoveViewIntoNewWindow),
            Command::action("View: Move View Back to Side Bar", MoveViewBackToSideBar),
            Command::action("View: Move Editor into New Window", MoveEditorIntoNewWindow),
            Command::action("View: Copy Editor into New Window", CopyEditorIntoNewWindow),
            Command::action("View: Move Editors Back to Main Window", MoveEditorsBackToMainWindow),
            Command::action("Terminal: Move Terminal into New Window", MoveTerminalIntoNewWindow),
            Command::action("Terminal: Move Terminals Back to Panel", MoveTerminalsBackToPanel),
            Command::action("Terminal: Move Terminal into Editor Area", MoveTerminalIntoEditorArea),
            Command::action("Terminal: Move Terminal Back to Panel", MoveTerminalBackToPanelFromEditor),
            Command::action("Terminal: Clear Saved Terminal History", ClearSavedTerminalHistory),
            Command::action("View: Toggle Maximized Panel", ToggleMaximizedPanel),
        ];
        for h in self.remote.ssh_hosts.iter().filter(|h| h.alias != "github.com" && h.alias != "gitlab.com") {
            cmds.push(Command { label: format!("Remote: Connect to {}", h.alias), run: Run::Connect(h.alias.clone()) });
        }
        if matches!(self.remote.conn, Conn::Connected { .. }) {
            cmds.push(Command { label: "Remote: Disconnect".into(), run: Run::Disconnect });
        }
        cmds.extend(self.extension_commands());
        cmds.push(Command::action("App: Quit", Quit));
        cmds
    }

    /// Palette: "" files, ">" commands, ":" line, "#" symbols in the project.
    pub(super) fn open_palette(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Overlay { kind: OverlayKind::Palette { .. }, .. }) = &self.overlay {
            return;
        }
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        // Recently used commands go first (like VS Code); the rest keep their order.
        let mut commands = self.commands();
        if !cx.global::<Settings>().docker_enabled {
            commands.retain(|c| !docker_glue::is_command(&c.label));
        }
        if !cx.global::<Settings>().web_preview_enabled {
            commands.retain(|c| !c.label.starts_with("Web Preview:"));
        }
        let rank = |label: &str| self.recent_commands.iter().position(|r| r == label).unwrap_or(usize::MAX);
        commands.sort_by_key(|c| rank(&c.label));
        // Labels are shown in the UI language; search also matches the English name, identifiers (recents, tests) stay English.
        let shown: Vec<String> = commands.iter().map(Self::command_title).collect();
        let aliases: Vec<SharedString> = commands
            .iter()
            .zip(&shown)
            .map(|(c, s)| {
                let english = if *s == c.label { "" } else { c.label.as_str() };
                format!("{english} {}", search_keywords(&c.label)).trim().to_string().into()
            })
            .collect();
        let items = commands
            .iter()
            .zip(shown)
            .map(|(c, label)| PickItem {
                label: label.into(),
                detail: (rank(&c.label) != usize::MAX).then(|| crate::i18n::t("recently used").to_string().into()),
                keys: c.shortcut(cx).map(Into::into),
            })
            .collect();
        let max_line = match &self.tabs.large {
            Some(v) if self.tabs.large_active => v.read(cx).line_count() as usize,
            _ => self.active_editor().map_or(0, |e| e.read(cx).line_count()),
        };
        let root = self.roots.primary.read(cx).root().map(str::to_string);
        let placeholder =
            if root.is_some() { crate::i18n::t("Search files by name (> commands, : line, # symbols, ? help)") } else { crate::i18n::t("Type > for commands") };
        let sources = vec![
            PickSource::paths(""),
            PickSource::List { prefix: ">", items },
            PickSource::Line { prefix: ":", max: max_line },
            PickSource::Remote { prefix: "#", items: Vec::new(), status: SYMBOL_HINT.into() },
            PickSource::List {
                prefix: "?",
                items: palette_modes().into_iter().map(|(key, about)| PickItem { label: about.into(), detail: None, keys: Some(key.into()) }).collect(),
            },
        ];
        let picker = cx.new(|cx| Picker::new(sources, placeholder, query, None, cx).with_aliases(1, aliases));

        match &root {
            None => picker.update(cx, |p, cx| p.set_paths(0, Vec::new(), false, cx)),
            Some(root) => {
                let first = (!self.roots.extra_roots.is_empty()).then(|| ui::file_name(root).to_string());
                picker.update(cx, |p, _| p.set_first_folder(first));
                // Cached list first (instant), then a fresh one in the background.
                if let Some(ix) = self.roots.file_index.as_ref().filter(|ix| ix.root == *root) {
                    let (ordered, recent) = self.mru_first(root, &ix.paths, cx);
                    let truncated = ix.truncated;
                    picker.update(cx, |p, cx| {
                        p.set_recent(recent);
                        p.set_paths(0, ordered, truncated, cx)
                    });
                }
                let host = self.remote.host.clone();
                let r = root.clone();
                let extras = self.roots.extra_roots.clone();
                // Files of extra folders are listed as `folder › path`.
                let expected_host = host.clone();
                let expected_extras = extras.clone();
                let task = cx.background_executor().spawn(async move {
                    let mut list = host.list_files(&r, FILE_LIMIT)?;
                    for e in &extras {
                        if let Ok(more) = host.list_files(e, FILE_LIMIT) {
                            let label = ui::file_name(e).to_string();
                            list.paths.extend(more.paths.into_iter().map(|p| format!("{label}{ROOT_SEP}{p}")));
                            list.truncated |= more.truncated;
                        }
                    }
                    Ok::<_, host::HostError>(list)
                });
                let weak_picker = picker.downgrade();
                let root = root.clone();
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    this.update(cx, |this, cx| {
                        if !Arc::ptr_eq(&expected_host, &this.remote.host) || this.root(cx).as_ref() != Some(&root) || this.roots.extra_roots != expected_extras
                        {
                            return;
                        }
                        match result {
                            Ok(list) => {
                                let (ordered, recent) = this.mru_first(&root, &list.paths, cx);
                                this.roots.file_index = Some(FileIndex { root, paths: list.paths, truncated: list.truncated });
                                weak_picker
                                    .update(cx, |p, cx| {
                                        p.set_recent(recent);
                                        p.set_paths(0, ordered, list.truncated, cx)
                                    })
                                    .ok();
                            }
                            Err(e) => {
                                this.notify(NoticeSource::App, Notice::Error(crate::i18n::tf("Could not list files: {}", &[&e]).into()));
                                weak_picker.update(cx, |p, cx| p.set_paths(0, Vec::new(), false, cx)).ok();
                                cx.notify();
                            }
                        }
                    })
                    .ok();
                })
                .detach();
            }
        }
        self.show_overlay(picker, OverlayKind::Palette { root, commands, symbols: Vec::new(), compare: false }, window, cx);
    }

    /// Recently opened files first, then the rest in folder order.
    pub(super) fn mru_first(&self, root: &str, paths: &[String], cx: &App) -> (Vec<String>, usize) {
        let excludes = &cx.global::<Settings>().files_exclude;
        let prefix = format!("{}/", root.trim_end_matches('/'));
        let recent: Vec<String> = self
            .nav
            .recent_files
            .iter()
            .filter_map(|p| match p.strip_prefix(&prefix) {
                Some(rel) => Some(rel.to_string()),
                // Last file in an extra folder: `folder › path`.
                None => self
                    .roots
                    .extra_roots
                    .iter()
                    .find_map(|e| p.strip_prefix(&format!("{}/", e.trim_end_matches('/'))).map(|rel| format!("{}{ROOT_SEP}{rel}", ui::file_name(e)))),
            })
            .collect();
        // Index just the small recent list. Clone each visible path once.
        let mut wanted: std::collections::HashMap<&str, usize> = recent.iter().enumerate().rev().map(|(i, p)| (p.as_str(), i)).collect();
        let mut front = Vec::with_capacity(wanted.len());
        let mut out = Vec::with_capacity(paths.len());
        for path in paths {
            if crate::globs::is_excluded(excludes, path) {
                continue;
            }
            if let Some(rank) = wanted.remove(path.as_str()) {
                front.push((rank, path));
            } else {
                out.push(path.clone());
            }
        }
        front.sort_unstable_by_key(|(rank, _)| *rank);
        let recent_count = front.len();
        out.extend(front.into_iter().map(|(_, path)| path.clone()));
        out.rotate_right(recent_count);
        (out, recent_count)
    }

    pub(super) fn on_overlay_event(&mut self, event: &PickerEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ov) = &self.overlay else { return };
        if matches!(ov.kind, OverlayKind::RemoteFolder { .. }) && self.on_folder_event(event, window, cx) {
            return;
        }
        // --- data ---
        if self.on_data_overlay_event(event, window, cx) {
            return;
        }
        let Some(ov) = &self.overlay else { return };
        match (&ov.kind, event) {
            (OverlayKind::Theme { ids, .. }, PickerEvent::Preview(Pick::Item { index, .. })) => {
                let id = ids[*index].clone();
                self.apply_theme(&id, window, cx);
            }
            (OverlayKind::Theme { ids, .. }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let id = ids[*index].clone();
                self.choose_theme(&id, window, cx);
                self.close_overlay(window, cx);
            }
            (OverlayKind::Theme { original, .. }, PickerEvent::Dismiss) => {
                let original = original.clone();
                self.apply_theme(&original, window, cx);
                self.close_overlay(window, cx);
            }
            (OverlayKind::Snippets(list), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let body = list[*index].body.clone();
                self.close_overlay(window, cx);
                if let Some(ed) = self.active_editor().cloned() {
                    ed.update(cx, |e, cx| e.insert_snippet(&body, cx));
                    window.focus(&ed.focus_handle(cx));
                }
            }
            (OverlayKind::IconTheme { .. }, PickerEvent::Preview(Pick::Item { index, .. })) => {
                crate::icon_theme::set(crate::icon_theme::ALL[*index]);
                cx.notify();
            }
            (OverlayKind::NewExtensionKind, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let kind = super::cyx_glue::KINDS[*index];
                self.close_overlay(window, cx);
                self.show_input(
                    InputPurpose::NewExtension { kind },
                    crate::i18n::t("Create"),
                    crate::i18n::t("Name of the new extension, like my-theme"),
                    "",
                    window,
                    cx,
                );
            }
            (OverlayKind::RecentFiles(paths), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let path = paths[*index].clone();
                self.close_overlay(window, cx);
                self.open_file(path, window, cx);
            }
            (OverlayKind::RecentFiles(_), PickerEvent::Dismiss) => {
                self.close_overlay(window, cx);
            }
            (OverlayKind::NewExtensionKind, PickerEvent::Dismiss) => {
                self.close_overlay(window, cx);
            }
            (OverlayKind::IconTheme { .. }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let t = crate::icon_theme::ALL[*index];
                self.close_overlay(window, cx);
                self.write_setting("workbench.iconTheme", serde_json::Value::String(t.id().into()), window, cx);
            }
            (OverlayKind::IconTheme { original }, PickerEvent::Dismiss) => {
                crate::icon_theme::set(*original);
                self.close_overlay(window, cx);
            }
            (OverlayKind::Ask { .. }, PickerEvent::Dismiss) => self.finish_ask(None, window, cx),
            (OverlayKind::Ask { .. }, PickerEvent::Confirm(Pick::Input)) => {
                let secret = ov.picker.read(cx).query().to_string();
                self.finish_ask(Some(secret), window, cx);
            }
            (OverlayKind::Ask { kind, .. }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let answer = match (kind, index) {
                    (AskKind::HostKey, 0) => Some("yes".to_string()),
                    (AskKind::HostKey, _) => Some("no".to_string()),
                    (_, 0) => Some(String::new()),
                    _ => None,
                };
                self.finish_ask(answer, window, cx);
            }
            (OverlayKind::Locations(locs), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (path, line, col) = locs[*index].clone();
                self.close_overlay(window, cx);
                self.open_location(path, line, col, window, cx);
            }
            (OverlayKind::Symbols(pos), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (line, col) = pos[*index];
                self.close_overlay(window, cx);
                self.record_nav(cx);
                if let Some(ed) = self.active_editor().cloned() {
                    ed.update(cx, |e, cx| e.reveal_lsp(line, col, window, cx));
                }
            }
            (OverlayKind::CargoAdd { .. }, PickerEvent::Query(q)) => {
                let q = q.clone();
                self.cargo_search(q, cx);
            }
            (OverlayKind::CargoAdd { path, hits }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (path, hit) = (path.clone(), hits[*index].clone());
                self.cargo_add_chosen(path, hit, window, cx);
            }
            (OverlayKind::QuickFixes(fixes), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let fix = fixes[*index].clone();
                self.close_overlay(window, cx);
                self.run_quick_fix(fix, window, cx);
            }
            (OverlayKind::CodeActions { actions, client }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (action, client) = (actions[*index].clone(), client.clone());
                self.close_overlay(window, cx);
                self.run_code_action(client, action, cx);
            }
            (OverlayKind::Projects(choices), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let choice = choices[*index].clone();
                self.close_overlay(window, cx);
                self.pick_switch(choice, window, cx);
            }
            (OverlayKind::ForgetRecent(list), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let r = list[*index].clone();
                self.close_overlay(window, cx);
                self.forget_recent(r, cx);
            }
            (OverlayKind::LspQuestion(_), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let index = *index;
                if let Some(Overlay { kind: OverlayKind::LspQuestion(reply), .. }) = self.close_overlay(window, cx) {
                    reply.answer(index);
                }
            }
            (OverlayKind::FileHistory { root, log }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (root, entry) = (root.clone(), log[*index].clone());
                self.close_overlay(window, cx);
                self.open_commit_diff(root, entry, window, cx);
            }
            (OverlayKind::Switcher(order), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let ix = order[*index];
                self.close_overlay(window, cx);
                self.activate(ix, window, cx);
            }
            (OverlayKind::CommitFiles { root, commit, files }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (root, commit) = (root.clone(), commit.clone());
                let (_, path, old) = files[*index].clone();
                self.close_overlay(window, cx);
                let entry =
                    crate::git::LogEntry { hash: commit.hash, short: commit.short, author: commit.author, when: commit.when, subject: commit.subject, path };
                self.open_commit_diff_from(root, entry, old, window, cx);
            }
            (OverlayKind::Settings, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let index = *index;
                self.close_overlay(window, cx);
                self.pick_setting(index, window, cx);
            }
            (OverlayKind::Profile { action, names }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (action, name) = (*action, names.get(*index).cloned().flatten());
                self.close_overlay(window, cx);
                self.profile_picked(action, name, window, cx);
            }
            (OverlayKind::LanguageSettings(languages), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let language = languages[*index].clone();
                self.close_overlay(window, cx);
                self.open_language_block(&language, window, cx);
            }
            (OverlayKind::SettingChoice { key, options }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (key, value) = (*key, options[*index]);
                self.close_overlay(window, cx);
                self.write_setting(key, serde_json::Value::String(value.into()), window, cx);
            }
            (OverlayKind::CoAuthors(list), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let who = list[*index].clone();
                self.close_overlay(window, cx);
                self.chrome.panel = Some(super::Panel::Scm);
                self.scm.update(cx, |s, cx| s.add_message_trailer(crate::git::CO_AUTHORED_BY, &who, window, cx));
                cx.notify();
            }
            (OverlayKind::Stashes { refs, msgs, op, repo }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (stash, msg, op, repo) = (refs[*index].clone(), msgs.get(*index).cloned(), *op, repo.clone());
                self.close_overlay(window, cx);
                // --- git-refs ---
                if matches!(op, git_glue::StashOp::Show) {
                    if self.repo_unchanged(&repo, cx) {
                        self.show_stash_files(stash, window, cx);
                    }
                    return;
                }
                // Pinned to the repository the list was read from, and to the entry picked (position and message).
                let Some(repo) = repo else { return };
                let action = match op {
                    git_glue::StashOp::Pop => crate::scm::StashAction::Pop,
                    git_glue::StashOp::Apply => crate::scm::StashAction::Apply,
                    git_glue::StashOp::Drop => crate::scm::StashAction::Drop,
                    git_glue::StashOp::Show => return,
                };
                self.with_scm(cx, |s, cx| s.stash_action_in(Some(repo), stash, msg, action, cx));
            }
            (OverlayKind::Tasks(list), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let task = list[*index].clone();
                self.close_overlay(window, cx);
                self.run_task(task, window, cx);
            }
            (OverlayKind::DefaultTask { kind, root, tasks }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (kind, root, chosen, tasks) = (*kind, root.clone(), tasks[*index].clone(), tasks.clone());
                self.close_overlay(window, cx);
                self.set_default_task(kind, root, chosen, tasks, window, cx);
            }
            (OverlayKind::ExceptionFilters(list), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let id = list[*index].0.clone();
                self.close_overlay(window, cx);
                self.toggle_exception_filter(id, cx);
            }
            (OverlayKind::RemoveFolder(list), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let path = list[*index].clone();
                self.close_overlay(window, cx);
                self.remove_workspace_folder(&path, cx);
            }
            (OverlayKind::DebugConfigs(list), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let config = list[*index].clone();
                self.close_overlay(window, cx);
                self.launch_with_inputs(config, window, cx);
            }
            (OverlayKind::AttachProcess { processes, then }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (process, then) = (processes[*index].clone(), then.clone());
                self.close_overlay(window, cx);
                self.attach_chosen(process, then, window, cx);
            }
            (OverlayKind::LaunchInput(options), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let value = options[*index].clone();
                self.close_overlay(window, cx);
                self.answer_launch_input(value, window, cx);
            }
            (OverlayKind::TaskInput(options), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let value = options[*index].clone();
                self.close_overlay(window, cx);
                self.answer_task_input(value, window, cx);
            }
            (OverlayKind::AgentSessionMenu(ids), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let id = ids[*index].clone();
                self.close_overlay(window, cx);
                self.open_agent_session_menu(&id, window, cx);
            }
            (OverlayKind::AgentSession(picks), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let pick = picks[*index].clone();
                self.close_overlay(window, cx);
                self.start_picked_agent_session(pick, window, cx);
            }
            (OverlayKind::ProjectFolders(picks), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let pick = picks[*index].clone();
                self.close_overlay(window, cx);
                self.rail_folder_pick(pick, window, cx);
            }
            (OverlayKind::GoToProject(ids), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let id = ids[*index];
                self.close_overlay(window, cx);
                self.switch_to_project(id, window, cx);
            }
            (OverlayKind::ForgetCommand, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let index = *index;
                self.close_overlay(window, cx);
                self.forget_saved_command(index, window, cx);
            }
            (OverlayKind::SavedCommand, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let index = *index;
                self.close_overlay(window, cx);
                if index < Self::saved_commands(cx).len() {
                    self.run_saved_command(index, window, cx);
                } else {
                    self.save_terminal_command(&SaveTerminalCommand, window, cx);
                }
            }
            (OverlayKind::TerminalLaunch { context, launches }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                if !context.matches(self, cx) {
                    self.close_overlay(window, cx);
                    return;
                }
                let launch = launches[*index].clone();
                self.close_overlay(window, cx);
                let cwd = self.active_root(cx);
                self.new_terminal_launch(cwd, launch, window, cx);
            }
            (OverlayKind::WorkspaceTrust { context, choices }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                if !context.matches(self, cx) {
                    self.close_overlay(window, cx);
                    return;
                }
                let choice = choices[*index].clone();
                self.close_overlay(window, cx);
                self.apply_trust_choice(choice, window, cx);
            }
            (OverlayKind::TerminalDefaultProfile { context, names }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                if !context.matches(self, cx) {
                    self.close_overlay(window, cx);
                    return;
                }
                let name = names[*index].clone();
                self.close_overlay(window, cx);
                self.write_setting("terminal.defaultProfile", serde_json::json!(name), window, cx);
            }
            (OverlayKind::TerminalColor { terminal }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let terminal = *terminal;
                let color = crate::terminal_profiles::COLORS[*index];
                self.close_overlay(window, cx);
                self.set_terminal_color(terminal, color, cx);
            }
            (OverlayKind::PortPick { what, ports }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (what, port) = (*what, ports.get(*index).copied());
                self.close_overlay(window, cx);
                if let Some(port) = port {
                    self.finish_port_pick(what, port, window, cx);
                }
            }
            (OverlayKind::TerminalIcon { terminal }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let terminal = *terminal;
                let icon = crate::terminal_profiles::ICONS[*index];
                self.close_overlay(window, cx);
                self.set_terminal_icon(terminal, icon, cx);
            }
            (OverlayKind::LaunchTemplates(list), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let snippet = list[*index].clone();
                self.close_overlay(window, cx);
                self.insert_debug_configuration(snippet, window, cx);
            }
            (OverlayKind::Favorites(list), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let rel = list[*index].clone();
                self.close_overlay(window, cx);
                self.open_favorite(rel, window, cx);
            }
            (OverlayKind::EditorOption(opts), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let opt = opts[*index];
                self.close_overlay(window, cx);
                if let EditorOpt::Associate(i) = opt {
                    self.associate_extension(i, window, cx);
                }
                if let EditorOpt::OpenWith(kind) = opt {
                    match kind {
                        OpenWithKind::Hex => self.open_as_hex(window, cx),
                        OpenWithKind::MarkdownPreview => self.open_markdown_preview(&OpenMarkdownPreview, window, cx),
                        OpenWithKind::CompareSaved => self.compare_with_saved(&CompareWithSaved, window, cx),
                    }
                    return;
                }
                if let Some(ed) = self.active_editor().cloned() {
                    ed.update(cx, |e, cx| match opt {
                        EditorOpt::OpenWith(_) => {}
                        EditorOpt::Language(ext) => e.set_language(ext, cx),
                        EditorOpt::Associate(_) => {}
                        EditorOpt::Eol { crlf } => e.set_line_ending(crlf, cx),
                        EditorOpt::Indent(n) => e.set_indent(n, cx),
                        EditorOpt::Convert { to_tabs } => e.convert_indentation(to_tabs, cx),
                        EditorOpt::Reopen(enc) => e.reopen_with_encoding(enc, cx),
                        EditorOpt::SaveIn(enc) => e.save_with_encoding(enc, cx),
                    });
                }
            }
            (OverlayKind::Branches { host, root, choices, repo }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                // Another connection: the list belongs to none of its repositories. Another repository on this one is
                // reported below (`repo_unchanged`).
                if !Arc::ptr_eq(host, &self.remote.host) {
                    self.close_overlay(window, cx);
                    return;
                }
                let (root, choice, repo) = (root.clone(), choices[*index].clone(), repo.clone());
                self.close_overlay(window, cx);
                // The branches listed are this repository's: picked after another one was selected, nothing runs.
                if self.repo_unchanged(&repo, cx) {
                    self.pick_branch(root, choice, window, cx);
                }
            }

            (OverlayKind::RemoteTargets(aliases), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let alias = aliases[*index].clone();
                self.close_overlay(window, cx);
                self.connect(alias, window, cx);
            }
            (OverlayKind::DockerContexts { contexts, action }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (context, action) = (contexts[*index].clone(), action.clone());
                self.close_overlay(window, cx);
                self.docker_context_picked(context, action, window, cx);
            }
            (OverlayKind::ContainerEngines { choices, action }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (choice, action) = (choices[*index].clone(), action.clone());
                self.close_overlay(window, cx);
                self.container_engine_picked(choice, action, window, cx);
            }
            (OverlayKind::DockerContainers { context, containers, services }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (context, container, services) = (context.clone(), containers[*index].clone(), *services);
                self.close_overlay(window, cx);
                self.docker_container_picked(context, container, services, window, cx);
            }
            (OverlayKind::DockerPlan { project, context, rebuild }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (project, context, rebuild, index) = (project.clone(), context.clone(), *rebuild, *index);
                self.close_overlay(window, cx);
                if index == 0 {
                    self.docker_build(project, context, rebuild, window, cx);
                }
            }
            (OverlayKind::SpellFix { editor, range, word, choices }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (editor, range, word, choice) = (editor.clone(), range.clone(), word.clone(), choices[*index].clone());
                self.close_overlay(window, cx);
                self.apply_spell_choice(editor, range, word, choice, cx);
            }
            (OverlayKind::PullRequests { host, root, rows }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                if !self.git_context_matches(host, root) {
                    self.close_overlay(window, cx);
                    return;
                }
                let (host, root, row) = (host.clone(), root.clone(), rows[*index].clone());
                self.close_overlay(window, cx);
                match row {
                    pulls_glue::PullRow::GitHub { remote, pull } => self.pick_pull_request(host, root, remote, pull, window, cx),
                    pulls_glue::PullRow::Extension(pull) => self.pick_ext_pull(pull, window, cx),
                }
            }
            (OverlayKind::ExtPullActions { pull, choices }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (pull, action) = (pull.clone(), choices[*index]);
                self.close_overlay(window, cx);
                self.run_ext_pull_action(*pull, action, window, cx);
            }
            (OverlayKind::ExtPullFiles { pull, files }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (pull, file) = (pull.clone(), files[*index].clone());
                self.close_overlay(window, cx);
                self.open_ext_pull_file(*pull, file, window, cx);
            }
            (OverlayKind::PullRequestActions { host, root, remote, pull, choices }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                if !self.git_context_matches(host, root) {
                    self.close_overlay(window, cx);
                    return;
                }
                let (remote, pull, action) = (remote.clone(), pull.clone(), choices[*index]);
                self.close_overlay(window, cx);
                self.run_pull_action(remote, pull, action, cx);
            }
            (OverlayKind::Dictionaries, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let index = *index;
                self.close_overlay(window, cx);
                self.run_install_dictionary(index, window, cx);
            }
            (OverlayKind::HostMenu(choices), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let choice = choices[*index];
                self.close_overlay(window, cx);
                self.run_host_menu(choice, window, cx);
            }
            (OverlayKind::HostField { alias, fields }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (alias, field) = (alias.clone(), fields[*index]);
                self.close_overlay(window, cx);
                self.edit_host_field(alias, field, window, cx);
            }
            (OverlayKind::HostOp { op, aliases }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let (op, alias) = (*op, aliases[*index].clone());
                self.close_overlay(window, cx);
                self.run_host_op(op, alias, window, cx);
            }
            // --- git-sync ---
            (OverlayKind::SyncTarget { host, root, ops }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                if !self.git_context_matches(host, root) {
                    self.close_overlay(window, cx);
                    return;
                }
                let op = ops[*index].clone();
                self.close_overlay(window, cx);
                self.git_sync(vec![op], cx);
            }
            (OverlayKind::BranchOp { host, root, op, names }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                if !self.git_context_matches(host, root) {
                    self.close_overlay(window, cx);
                    return;
                }
                let (root, op, name) = (root.clone(), *op, names[*index].clone());
                self.close_overlay(window, cx);
                self.run_branch_op(root, op, name, window, cx);
            }
            (
                OverlayKind::Locations(_)
                | OverlayKind::Symbols(_)
                | OverlayKind::CodeActions { .. }
                | OverlayKind::QuickFixes(_)
                | OverlayKind::Branches { .. }
                | OverlayKind::BranchOp { .. }
                | OverlayKind::SyncTarget { .. }
                | OverlayKind::RemoteTargets(_)
                | OverlayKind::DockerContexts { .. }
                | OverlayKind::ContainerEngines { .. }
                | OverlayKind::DockerContainers { .. }
                | OverlayKind::DockerPlan { .. }
                | OverlayKind::HostOp { .. }
                | OverlayKind::HostField { .. }
                | OverlayKind::HostMenu(_)
                | OverlayKind::SpellFix { .. }
                | OverlayKind::Dictionaries
                | OverlayKind::PullRequests { .. }
                | OverlayKind::PullRequestActions { .. }
                | OverlayKind::ExtPullActions { .. }
                | OverlayKind::ExtPullFiles { .. }
                | OverlayKind::EditorOption(_)
                | OverlayKind::Projects(_)
                | OverlayKind::ForgetRecent(_)
                | OverlayKind::Favorites(_)
                | OverlayKind::Tasks(_)
                | OverlayKind::DefaultTask { .. }
                | OverlayKind::DebugConfigs(_)
                | OverlayKind::LaunchInput(_)
                | OverlayKind::AttachProcess { .. }
                | OverlayKind::TaskInput(_)
                | OverlayKind::LaunchTemplates(_)
                | OverlayKind::TerminalLaunch { .. }
                | OverlayKind::SavedCommand
                | OverlayKind::ForgetCommand
                | OverlayKind::GoToProject(_)
                | OverlayKind::ProjectFolders(_)
                | OverlayKind::AgentSession(_)
                | OverlayKind::AgentSessionMenu(_)
                | OverlayKind::TerminalDefaultProfile { .. }
                | OverlayKind::WorkspaceTrust { .. }
                | OverlayKind::TerminalColor { .. }
                | OverlayKind::TerminalIcon { .. }
                | OverlayKind::PortPick { .. }
                | OverlayKind::RemoveFolder(_)
                | OverlayKind::CompareFolder { .. }
                | OverlayKind::ExceptionFilters(_)
                | OverlayKind::Stashes { .. }
                | OverlayKind::CoAuthors(_)
                | OverlayKind::Settings
                | OverlayKind::FileHistory { .. }
                | OverlayKind::CommitFiles { .. }
                | OverlayKind::Switcher(_)
                | OverlayKind::LspQuestion(_)
                | OverlayKind::LanguageSettings(_)
                | OverlayKind::TestMark(_)
                | OverlayKind::SettingChoice { .. }
                | OverlayKind::Profile { .. },
                PickerEvent::Dismiss,
            ) => {
                self.close_overlay(window, cx);
            }
            (OverlayKind::RustChoice(_), _) => self.on_rust_choice_event(event, window, cx),
            (OverlayKind::TestMark(_), PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let index = *index;
                if let Some(Overlay { kind: OverlayKind::TestMark(mark), .. }) = self.close_overlay(window, cx) {
                    self.chose_test_action(mark, index, window, cx);
                }
            }
            (OverlayKind::TerminalPick(_), _) => self.on_terminal_pick_event(event, window, cx),
            (OverlayKind::ExtPick { .. } | OverlayKind::Input { purpose: InputPurpose::ExtInput { .. }, .. }, _) => {
                self.on_extension_overlay_event(event, window, cx);
            }
            (OverlayKind::Palette { .. } | OverlayKind::Input { .. }, PickerEvent::Dismiss) => {
                self.close_overlay(window, cx);
            }
            // --- compare ---
            (OverlayKind::CompareFolder { .. }, PickerEvent::Confirm(Pick::Item { index, .. })) => {
                let index = *index;
                self.on_compare_pick(index, window, cx);
            }
            (OverlayKind::Input { purpose: InputPurpose::EmmetWrap, .. }, PickerEvent::Confirm(Pick::Input)) => self.finish_emmet_wrap(window, cx),
            (OverlayKind::Input { .. }, PickerEvent::Confirm(Pick::Input)) => {
                let query = ov.picker.read(cx).query();
                let name = if matches!(&ov.kind, OverlayKind::Input { purpose: InputPurpose::SetRemoteUrl { .. }, .. }) {
                    query.to_string()
                } else {
                    query.trim().to_string()
                };
                if let Some(Overlay { kind: OverlayKind::Input { purpose, context }, .. }) = self.close_overlay(window, cx) {
                    if context.is_some_and(|context| !context.matches(self, cx)) {
                        return;
                    }
                    self.finish_input(purpose, name, window, cx);
                }
            }
            (OverlayKind::Palette { root, compare, .. }, PickerEvent::Confirm(Pick::Item { source: 0, index })) => {
                let rel = ov.picker.read(cx).path_at(0, *index);
                let goto = ov.picker.read(cx).goto();
                let (root, compare) = (root.clone(), *compare);
                self.close_overlay(window, cx);
                if let (Some(root), Some(rel)) = (root, rel) {
                    let path = self.palette_path(&root, &rel);
                    if compare {
                        return self.compare_active_with(path, window, cx);
                    }
                    if let Some((line, col)) = goto {
                        self.tabs.pending_reveal = Some((path.clone(), line as u32, col.unwrap_or(1).saturating_sub(1) as u32, 0.into()));
                    }
                    self.open_file(path, window, cx);
                }
            }
            (OverlayKind::Palette { commands, .. }, PickerEvent::Confirm(Pick::Item { source: 1, index })) => {
                let (run, label) = (commands[*index].run.clone(), commands[*index].label.clone());
                self.remember_command(label);
                self.close_overlay(window, cx);
                self.run_command(run, window, cx);
            }
            // The help rows: each one names a mode of the palette and takes you into it.
            (OverlayKind::Palette { .. }, PickerEvent::Confirm(Pick::Item { source: 4, index })) => {
                let key = palette_modes()[*index].0;
                if key == "@" {
                    self.close_overlay(window, cx);
                    window.dispatch_action(Box::new(GoToSymbol), cx);
                } else if let Some(Overlay { picker, .. }) = &self.overlay {
                    picker.update(cx, |p, cx| p.set_query(key.to_string(), cx));
                }
            }
            (OverlayKind::Palette { .. }, PickerEvent::Query(q)) => {
                let q = q.clone();
                self.search_workspace_symbols(q, cx);
            }
            (OverlayKind::Palette { symbols, .. }, PickerEvent::Confirm(Pick::Item { source: 3, index })) => {
                let (path, line, col) = symbols[*index].clone();
                self.close_overlay(window, cx);
                self.open_location(path, line, col, window, cx);
            }
            (OverlayKind::Palette { .. }, PickerEvent::Confirm(Pick::Line(n, col))) => {
                let (n, col) = (*n, *col);
                self.close_overlay(window, cx);
                self.record_nav(cx);
                if let Some(v) = self.tabs.large.clone().filter(|_| self.tabs.large_active) {
                    v.update(cx, |v, cx| v.go_to_line(n, window, cx));
                } else if let Some(ed) = self.active_editor().cloned() {
                    ed.update(cx, |e, cx| match col {
                        Some(c) => e.reveal(n, c - 1, 0, window, cx),
                        None => e.go_to_line(n, window, cx),
                    });
                }
            }
            _ => {}
        }
    }

    // --- Bottom panel and terminals ---
}
