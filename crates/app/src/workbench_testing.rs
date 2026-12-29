//! Workbench: accessors and shortcuts used only by tests (not part of production code).

use super::*;

impl Workbench {
    pub fn file_operation_active_for_test(&self) -> bool {
        self.roots.file_operation.is_some()
    }

    pub fn file_clipboard_paths_for_test(&self) -> Vec<String> {
        self.roots.file_clip.as_ref().map_or_else(Vec::new, |c| c.paths.clone())
    }

    /// The label of the host the workspace's files go through, when it is a remote one.
    pub fn remote_host_label_for_test(&self) -> Option<String> {
        self.remote.host.is_remote().then(|| self.remote.host.label())
    }
    /// Recents in display order: (host, path, pinned).
    pub fn recent_for_test(&self) -> Vec<(Option<String>, String, bool)> {
        super::projects::ordered_recent(&self.persist.recent, &self.persist.pinned).into_iter().map(|(r, pinned)| (r.host, r.path, pinned)).collect()
    }

    /// Write a folder into history (without connecting).
    pub fn record_recent_for_test(&self, host: Option<&str>, path: &str) {
        if let Some(s) = &self.persist.state {
            let _ = s.record_workspace(host, path);
        }
    }

    pub fn toggle_pin_recent_for_test(&mut self, host: Option<&str>, path: &str, cx: &mut Context<Self>) {
        let r = RecentWorkspace { host: host.map(str::to_string), path: path.into(), last_opened_at: 0 };
        self.toggle_pin_recent(r, cx);
    }

    pub fn forget_recent_for_test(&mut self, host: Option<&str>, path: &str, cx: &mut Context<Self>) {
        let r = RecentWorkspace { host: host.map(str::to_string), path: path.into(), last_opened_at: 0 };
        self.forget_recent(r, cx);
    }

    pub fn conn_label_for_test(&self) -> String {
        match &self.remote.conn {
            Conn::Local => "local".into(),
            Conn::Connecting { .. } => "connecting".into(),
            Conn::Connected { .. } => "connected".into(),
            Conn::Reconnecting { attempt, .. } => format!("reconnecting#{attempt}"),
            Conn::Failed { message, .. } => format!("failed: {message}"),
        }
    }

    pub fn resumed_reconnects_for_test(&self) -> u32 {
        self.remote.resumed_reconnects
    }

    pub fn reconnect_lost_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reconnect_lost(window, cx);
    }

    pub fn is_trusted_root_for_test(&self, root: &str, cx: &App) -> bool {
        self.is_trusted_root(root, cx)
    }

    pub fn apply_workspace_edit_for_test(&mut self, edit: &serde_json::Value, cx: &mut Context<Self>) -> bool {
        self.apply_workspace_edit(edit, cx)
    }

    /// Shows a response the way a finished request does.
    pub fn show_response_for_test(&mut self, r: crate::http_client::Response, window: &mut Window, cx: &mut Context<Self>) {
        let prepared = crate::http_client::Prepared { method: "GET".into(), url: "http://a.test/".into(), headers: Vec::new(), body: None };
        self.show_response(None, &prepared, r, window, cx);
    }

    /// The file the response tab is backed by, once the tab is open.
    pub fn response_tab_for_test(&self) -> Option<String> {
        self.lsp.http_tab.clone()
    }

    pub fn discard_response_on_quit_for_test(&mut self) {
        self.discard_response_on_quit();
    }

    pub fn bottom_panel_open_for_test(&self) -> bool {
        self.chrome.panel_open
    }

    pub fn set_data_dir(&mut self, dir: std::path::PathBuf) {
        self.persist.data_dir = Some(dir);
    }

    // --- Session and backups (hot exit) ---

    pub fn theme_picker_open(&self) -> bool {
        matches!(self.overlay, Some(Overlay { kind: OverlayKind::Theme { .. }, .. }))
    }

    pub fn palette_open(&self) -> bool {
        matches!(self.overlay, Some(Overlay { kind: OverlayKind::Palette { .. }, .. }))
    }

    pub fn active_path(&self, cx: &App) -> Option<String> {
        self.active_editor().map(|e| e.read(cx).path.clone())
    }

    pub fn active_cursor(&self, cx: &App) -> Option<(usize, usize)> {
        self.active_editor().map(|e| e.read(cx).cursor_position())
    }

    pub fn tree_event_for_test(&mut self, ev: crate::tree::TreeEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The real handler, so tests exercise the path the app runs rather than a copy.
        self.on_tree_event(&ev, window, cx);
    }

    pub fn set_notice_for_test(&mut self, text: &str, error: bool, cx: &mut Context<Self>) {
        self.notify(NoticeSource::App, if error { Notice::Error(text.to_string().into()) } else { Notice::Info(text.to_string().into()) });
        cx.notify();
    }

    pub fn menu_labels(&self, cx: &App) -> Option<Vec<String>> {
        self.menu.as_ref().map(|m| m.menu.read(cx).labels())
    }

    pub fn menu_checked_for_test(&self, label: &str, cx: &App) -> Option<bool> {
        self.menu.as_ref().and_then(|m| m.menu.read(cx).checked_for_test(label))
    }

    pub fn open_manage_menu_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_manage_menu(window, cx);
    }

    pub fn menu_anchor_for_test(&self, cx: &App) -> Option<gpui::Corner> {
        self.menu.as_ref().map(|m| m.menu.read(cx).anchor())
    }

    pub fn menu_position_for_test(&self) -> Option<gpui::Point<gpui::Pixels>> {
        self.menu.as_ref().map(|m| m.position)
    }

    pub fn menu_separators_for_test(&self, cx: &App) -> Option<Vec<bool>> {
        self.menu.as_ref().map(|m| m.menu.read(cx).separators())
    }

    pub fn manage_menu_origin_for_test(viewport_height: gpui::Pixels, status_bar: bool) -> gpui::Point<gpui::Pixels> {
        Self::manage_menu_origin(viewport_height, status_bar)
    }

    pub fn open_editor_menu_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_editor_menu(gpui::point(px(300.), px(200.)), window, cx);
    }

    pub fn close_menu_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
    }

    pub fn open_tab_menu_for_test(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab_menu(ix, gpui::point(px(120.), px(40.)), window, cx);
    }

    pub fn select_menu_for_test(&mut self, label: &str, cx: &mut Context<Self>) {
        let menu = self.menu.as_ref().expect("menu is not open").menu.clone();
        menu.update(cx, |m, cx| m.select_for_test(label, cx));
    }

    pub fn terminal_cwds_for_test(&self, cx: &App) -> Vec<Option<String>> {
        self.terminals.iter().map(|t| t.read(cx).cwd_for_test()).collect()
    }

    pub fn current_theme_id(&self) -> &str {
        &self.theme_choice
    }

    /// Open a permanent tab inside the open folder (without changing the root).
    pub fn open_in_root(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file(path.to_string(), window, cx);
    }

    pub fn preview_file(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.remote.host.clone();
        self.open_file_as(host, path.to_string(), true, window, cx);
    }

    pub fn tab_flags(&self, cx: &App) -> Vec<(String, bool, bool)> {
        self.tabs
            .editors
            .iter()
            .map(|e| {
                let e = e.read(cx);
                (ui::file_name(&e.path).to_string(), e.preview, e.pinned)
            })
            .collect()
    }

    /// Tab menu commands (without opening the menu with the mouse in a test).
    pub fn tab_command(&mut self, ix: usize, cmd: &str, window: &mut Window, cx: &mut Context<Self>) {
        let cmd = match cmd {
            "pin" => MenuCmd::TogglePin,
            "close-others" => MenuCmd::CloseOthers,
            "close-left" => MenuCmd::CloseLeft,
            "close-right" => MenuCmd::CloseRight,
            "close-saved" => MenuCmd::CloseSaved,
            _ => MenuCmd::CloseTab,
        };
        let path = self.tabs.editors[ix].read(cx).path.clone();
        let tab = super::types::TabTarget { group: self.tabs.current_key(), editor: self.tabs.editors[ix].entity_id() };
        self.run_menu_cmd(cmd, MenuTarget { path, is_dir: false, tab: Some(tab) }, window, cx);
    }

    /// The language server diagnostics of a file (task problems not included).
    pub fn lsp_diagnostics_for_test(&self, path: &str) -> Vec<crate::lsp::Diagnostic> {
        self.lsp.diagnostics.get(path).cloned().unwrap_or_default()
    }

    /// Language-server slots (starting, running or failed): any entry means a server process was attempted.
    pub fn lsp_server_keys_for_test(&self) -> Vec<String> {
        self.lsp.servers.keys().cloned().collect()
    }

    pub fn open_paths(&self, cx: &App) -> Vec<String> {
        self.tabs.editors.iter().map(|e| e.read(cx).path.clone()).collect()
    }

    pub fn active_editor_entity(&self) -> Option<Entity<EditorView>> {
        self.active_editor().cloned()
    }

    pub fn open_error_text(&self) -> Option<String> {
        self.tabs.open_error.as_ref().map(|(_, m)| m.to_string())
    }

    pub fn open_hex_of_for_test(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_hex_of(path, window, cx);
    }

    pub fn tree_names(&self, cx: &App) -> Vec<String> {
        self.roots.primary.read(cx).row_names()
    }

    /// "local", "connecting", "connected", "reconnecting" or "failed: <message>".
    pub fn conn_for_test(&self) -> String {
        match &self.remote.conn {
            Conn::Local => "local".into(),
            Conn::Connecting { .. } => "connecting".into(),
            Conn::Connected { .. } => "connected".into(),
            Conn::Reconnecting { .. } => "reconnecting".into(),
            Conn::Failed { message, .. } => format!("failed: {message}"),
        }
    }

    /// The connection's state and the last step it took: `conn_for_test`, the step of an attempt under way, and once connected
    /// whether the server's ports were listed (`ports_ready`). Empty for a local window.
    pub fn connection_report_for_test(&self) -> String {
        let detail = match &self.remote.conn {
            Conn::Local => return String::new(),
            Conn::Connecting { step, .. } => match step.load(Ordering::Relaxed) {
                s if s == Step::Probing as u8 => "probing the server".into(),
                s if s == Step::Downloading as u8 => "the server downloads the agent".into(),
                s if s == Step::Uploading as u8 => "uploading the agent".into(),
                _ => "starting the agent".into(),
            },
            Conn::Connected { .. } if self.ports_ready() => "ports listed".into(),
            Conn::Connected { .. } => format!("ports not listed: {}", self.ports_note().unwrap_or_else(|| "no scan has ended".into())),
            Conn::Reconnecting { attempt, .. } => format!("attempt {attempt}"),
            Conn::Failed { .. } => return format!("connection {}", self.conn_for_test()),
        };
        format!("connection {} ({detail})", self.conn_for_test())
    }

    /// Whether the activity bar showed its "more above" and "more below" hints in the last frame.
    pub fn activity_hints_for_test(&self) -> (bool, bool) {
        self.chrome.activity_hints.get()
    }

    pub fn sidebar_width_for_test(&self) -> f32 {
        self.chrome.sidebar_w
    }

    pub fn set_sidebar_width_for_test(&mut self, w: f32) {
        self.chrome.sidebar_w = w;
    }

    pub fn zen_for_test(&self) -> bool {
        self.chrome.zen.is_some()
    }

    pub fn panel_for_test(&self) -> Option<&'static str> {
        self.chrome.panel.map(|p| match p {
            Panel::Explorer => "explorer",
            Panel::Search => "search",
            Panel::Scm => "scm",
            Panel::Debug => "debug",
            Panel::Testing => "testing",
            Panel::Remote => "remote",
            Panel::Containers => "containers",
            Panel::Extensions => "extensions",
            Panel::ExtView => "extension-view",
        })
    }

    pub fn search_summary_for_test(&self, cx: &App) -> Option<(usize, usize)> {
        self.search.read(cx).summary_for_test()
    }

    pub fn search_results_for_test(&self, cx: &App) -> Vec<(String, usize)> {
        self.search.read(cx).results_for_test()
    }

    pub fn search_state_for_test(&self, cx: &App) -> (String, bool, bool) {
        self.search.read(cx).state_for_test(cx)
    }

    pub fn tree_selected_for_test(&self, cx: &App) -> Option<String> {
        self.roots.primary.read(cx).selected_path()
    }

    pub fn tree_row_names_for_test(&self, cx: &App) -> Vec<String> {
        self.roots.primary.read(cx).row_names()
    }

    pub fn tree_toggle_for_test(&mut self, path: &str, cx: &mut Context<Self>) {
        self.roots.primary.update(cx, |t, cx| t.toggle_for_test(path, cx));
    }

    pub fn tree_guide_for_test(&self, cx: &App) -> Option<(usize, usize, usize)> {
        self.roots.primary.read(cx).guide_for_test()
    }

    pub fn tree_reveal_dir_for_test(&mut self, path: &str, cx: &mut Context<Self>) {
        self.roots.primary.update(cx, |t, cx| t.reveal_dir(path, cx));
    }

    /// Switch the settings folder, as another profile does.
    pub fn set_config_dir_for_test(&mut self, dir: std::path::PathBuf) {
        self.cfg.dir = Some(dir);
    }

    pub fn reload_config_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_config(window, cx);
    }

    pub fn tree_clear_selection_for_test(&mut self, cx: &mut Context<Self>) {
        self.roots.primary.update(cx, |t, cx| t.clear_selection(cx));
    }

    pub fn tree_target_for_test(&self, cx: &App) -> Option<String> {
        self.roots.primary.read(cx).target_dir()
    }

    pub fn tree_expand_for_test(&mut self, path: &str, recursive: bool, cx: &mut Context<Self>) {
        self.roots.primary.update(cx, |t, cx| if recursive { t.expand_recursive(path, cx) } else { t.collapse_recursive(path, cx) });
    }

    pub fn saved_tree_for_test(&self) -> Option<String> {
        self.persist.state.as_ref()?.get(&format!("tree:{}", self.persist.workspace_id?))
    }

    pub fn section_for_test(&mut self, id: &'static str, open: bool, height: Option<f32>) {
        self.sections.set_open(id, open);
        if let Some(h) = height {
            self.sections.set_height(id, h);
        }
        self.sections_text_for_test();
    }

    pub fn sections_text_for_test(&self) -> String {
        self.sections.encode()
    }

    pub fn tree_options_for_test(&mut self, compact: bool, sort: &str, cx: &mut Context<Self>) {
        let opts = crate::tree::ViewOptions { compact, sort: crate::tree::SortOrder::from_setting(sort), nesting: crate::tree::nesting::Nesting::off() };
        self.roots.primary.update(cx, |t, cx| t.set_options(opts, cx));
    }

    pub fn favorite_list(&self) -> Vec<String> {
        self.roots.favorites.clone()
    }

    pub fn root_for_test(&self, cx: &App) -> Option<String> {
        self.root(cx)
    }

    pub fn tree_selected(&self, cx: &App) -> Option<String> {
        self.roots.primary.read(cx).selected_path()
    }

    pub fn active_selection(&self, cx: &App) -> Option<String> {
        self.active_editor().and_then(|e| e.read(cx).selected_text())
    }

    pub fn search_panel(&self) -> Entity<SearchPanel> {
        self.search.clone()
    }

    /// Run a command by its palette name (for tests).
    pub fn command_labels_for_test(&self) -> Vec<String> {
        self.commands().into_iter().map(|c| c.label).collect()
    }

    /// Welcome tips (for the translation table test).
    pub fn tips_for_test() -> &'static [&'static str] {
        welcome_glue::TIPS
    }

    pub fn tip_for_test(day: u64) -> &'static str {
        welcome_glue::tip_of_the_day(day)
    }

    /// Replace the network for extensions (`net.fetch`, `auth.fetch`) in this window.
    pub fn set_ext_transport_for_test(&mut self, transport: std::sync::Arc<dyn crate::ext_fetch::Transport>) {
        self.cfg.exts.accounts.transport = transport;
    }

    /// Confirms line `index` of the open picker, as Enter on it does.
    pub fn confirm_overlay_item_for_test(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.on_overlay_event(&crate::picker::PickerEvent::Confirm(crate::picker::Pick::Item { source: 0, index }), window, cx);
    }

    pub fn has_overlay_for_test(&self) -> bool {
        self.overlay.is_some()
    }

    /// The last JSON a command of the extension answered.
    pub fn extension_answer_for_test(&self, id: &str) -> Option<String> {
        self.cfg.exts.code.last_answer.get(id).cloned()
    }

    /// Makes timers skip their tick while the window is not focused, as they do in the app (a test window never is focused).
    pub fn gate_timers_on_focus_for_test(&mut self) {
        self.cfg.exts.code.focus_gates_timers = true;
    }

    /// Whether the extension's exthost is running in this window.
    pub fn extension_running_for_test(&self, id: &str) -> bool {
        self.cfg.exts.code.running(id)
    }

    pub fn run_command_for_test(&mut self, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        let run = self.commands().into_iter().find(|c| c.label == label).unwrap_or_else(|| panic!("no such command: {label}")).run;
        self.run_command(run, window, cx);
    }

    pub fn checkout_for_test(&mut self, root: String, branch: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.git_checkout(root, branch.into(), false, false, window, cx);
    }

    pub fn focus_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.roots.primary.focus_handle(cx));
    }

    /// (open editor count, startup error)
    pub fn open_state(&self) -> (usize, Option<String>) {
        (self.tabs.editors.len(), self.tabs.open_error.as_ref().map(|(_, m)| m.to_string()))
    }

    pub fn overlay_labels(&self, cx: &App) -> Option<Vec<String>> {
        self.overlay.as_ref().map(|o| o.picker.read(cx).labels())
    }

    pub fn remote_folder_open(&self) -> bool {
        matches!(self.overlay, Some(Overlay { kind: OverlayKind::RemoteFolder { .. }, .. }))
    }

    pub fn overlay_query(&self, cx: &App) -> Option<String> {
        self.overlay.as_ref().map(|o| o.picker.read(cx).query().to_string())
    }

    /// The open overlay's query as the screen shows it (dots for a password).
    pub fn overlay_query_shown_for_test(&self, cx: &App) -> Option<String> {
        self.overlay.as_ref().map(|o| o.picker.read(cx).shown_query())
    }

    pub fn set_overlay_query_for_test(&mut self, query: String, cx: &mut Context<Self>) {
        if let Some(o) = &self.overlay {
            o.picker.update(cx, |p, cx| p.set_query(query, cx));
        }
    }

    pub fn overlay_details(&self, cx: &App) -> Option<Vec<String>> {
        self.overlay.as_ref().map(|o| o.picker.read(cx).details())
    }

    /// Legacy two-group test adapter uses spatial order, independent of slot allocation.
    pub fn drop_tab_for_test(&mut self, from_left: bool, name: &str, to_left: bool, before: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.tabs.layout.groups();
        let from = self.tabs.key(ids[usize::from(!from_left)]).expect("source group");
        let to = self.tabs.key(ids[usize::from(!to_left)]).expect("target group");
        let find = |id, name: &str| self.tabs.group(id).and_then(|g| g.editors.iter().find(|e| ui::file_name(&e.read(cx).path) == name)).cloned();
        let ed = find(from.id, name).expect("no such tab");
        let before = before.and_then(|name| find(to.id, name));
        self.drop_tab(ed, from, to, before, window, cx);
    }

    pub fn groups(&self, cx: &App) -> (Vec<String>, Option<Vec<String>>, bool) {
        let ids = self.tabs.layout.groups();
        let names = |id| self.tabs.group(id).map(|g| g.editors.iter().map(|e| ui::file_name(&e.read(cx).path).to_string()).collect()).unwrap_or_default();
        (names(ids[0]), ids.get(1).map(|id| names(*id)), self.tabs.layout.focused() == ids[0])
    }

    pub fn editor_grid_snapshot(&self) -> (crate::editor_layout::Layout, Vec<(u8, Vec<String>)>) {
        let groups = self
            .tabs
            .layout
            .groups()
            .into_iter()
            .map(|id| (id, self.tabs.group(id).expect("layout group").editors.iter().map(|e| e.entity_id().to_string()).collect()))
            .collect();
        (self.tabs.layout.clone(), groups)
    }

    /// Open without changing the root (for tests; same path as ⌘P / the tree).
    pub fn open_file_in_root(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_file(path, window, cx);
    }

    /// File transfer (without the confirmation dialog): upload items to a folder on the server.
    pub fn upload_for_test(&mut self, alias: &str, items: Vec<std::path::PathBuf>, remote_dir: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        let job = super::transfer::Job::Upload { alias: alias.into(), items, remote_dir: remote_dir.to_string_lossy().into_owned() };
        self.begin(job, window, cx);
    }

    pub fn download_for_test(
        &mut self,
        alias: &str,
        remote: &std::path::Path,
        is_dir: bool,
        local_dir: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let job = super::transfer::Job::Download {
            source: self.remote.host.clone(),
            alias: alias.into(),
            remote: remote.to_string_lossy().into_owned(),
            is_dir,
            local_dir: local_dir.into(),
        };
        self.begin(job, window, cx);
    }

    pub fn drop_external_for_test(&mut self, items: Vec<std::path::PathBuf>, dir: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        // The explorer names its folders in the app's form (`C:/dir` on Windows).
        self.drop_external(items, crate::ui::local_path(dir), window, cx);
    }

    /// `test`: probe the connection; otherwise remove it (a confirmation dialog appears).
    pub fn run_host_op_for_test(&mut self, test: bool, alias: String, window: &mut Window, cx: &mut Context<Self>) {
        self.run_host_op(if test { super::hosts::HostOp::Test } else { super::hosts::HostOp::Remove }, alias, window, cx);
    }

    pub fn finish_add_ssh_host_for_test(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_add_ssh_host(text, window, cx);
    }

    /// Rebuild spell checking from the settings (no settings file in tests).
    pub fn refresh_speller_for_test(&mut self, cx: &mut Context<Self>) {
        self.refresh_speller(cx);
    }

    pub fn spell_choice_for_test(&mut self, editor: &Entity<EditorView>, range: std::ops::Range<usize>, word: &str, add: bool, cx: &mut Context<Self>) {
        let choice = if add { super::spell_glue::SpellChoice::AddToDictionary } else { super::spell_glue::SpellChoice::IgnoreOnce };
        self.apply_spell_choice(editor.downgrade(), range, word.to_string(), choice, cx);
    }

    /// Pull request action (the list comes from the network; run directly here): 0 fetch, 1 open, 2 link, 3 branch name.
    pub fn pull_action_for_test(&mut self, remote: &str, number: u64, head: &str, action: u8, cx: &mut Context<Self>) {
        let pull = crate::github::Pull {
            number,
            title: "t".into(),
            author: "a".into(),
            head: head.into(),
            base: "main".into(),
            draft: false,
            updated: String::new(),
            url: format!("https://github.com/o/r/pull/{number}"),
            review: None,
            checks: None,
        };
        let action = [
            super::pulls_glue::PullAction::Checkout,
            super::pulls_glue::PullAction::Open,
            super::pulls_glue::PullAction::CopyLink,
            super::pulls_glue::PullAction::CopyBranch,
        ][action as usize];
        self.run_pull_action(self.pull_remote_for_test(remote.to_string()), pull, action, cx);
    }

    pub fn open_large_for_test(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_large(path.to_string(), window, cx);
    }

    pub fn follow_path_for_test(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_path(path.to_string(), window, cx);
    }

    pub fn filter_log_for_test(&mut self, path: &str, pattern: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.run_filter_log(path.to_string(), pattern.to_string(), window, cx);
    }

    /// Key-based login setup (without the confirmation dialog): takes a test directory and the `authorized_keys` path on the server.
    pub fn key_setup_for_test(&mut self, alias: &str, ssh_dir: std::path::PathBuf, authorized_keys: &str, cx: &mut Context<Self>) {
        self.run_key_setup(alias.to_string(), Some(ssh_dir), Some(authorized_keys.to_string()), cx);
    }

    pub fn finish_edit_host_field_for_test(&mut self, alias: &str, field: host::ssh_config::Field, value: &str, cx: &mut Context<Self>) {
        self.finish_edit_host_field(alias.to_string(), field, value.to_string(), cx);
    }

    pub fn start_download_for_test(&mut self, remote: String, window: &mut Window, cx: &mut Context<Self>) {
        self.start_download(remote, false, window, cx);
    }

    pub fn http_busy_for_test(&self) -> bool {
        self.lsp.http_busy
    }

    /// The host gate shared by `.http` requests and schema downloads.
    pub fn net_gate_for_test(&mut self, cx: &gpui::App) -> Arc<schema::gate::HostGate> {
        self.schema_service(cx).store.gate().clone()
    }

    /// Ask about the hosts that background schema downloads are waiting for (normally done after an analysis).
    pub fn ask_schema_hosts_for_test(&mut self, cx: &mut Context<Self>) {
        let svc = self.schema_service(cx);
        self.ask_schema_hosts(&svc, cx);
    }

    pub fn close_tabs_for_test(&mut self, indices: Vec<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tabs(indices, window, cx);
    }

    pub fn start_upload_for_test(&mut self, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        self.start_upload(dir, window, cx);
    }

    pub fn set_spell_root_for_test(&mut self, root: std::path::PathBuf) {
        self.lsp.spell_root = Some(root);
    }

    // --- Updates ---

    pub fn set_update_backend_for_test(&mut self, backend: Arc<dyn crate::update_backend::UpdateBackend>) {
        self.update.backend = backend;
    }

    /// The updater's state as one line: `idle`, `checking`, `up-to-date`, `available 0.2.0`, `downloading 0.2.0`, `installing 0.2.0`,
    /// `ready 0.2.0` or `error <kind>`.
    pub fn update_state_for_test(&self) -> String {
        use update_glue::UpdateState as S;
        match &self.update.state {
            S::Idle => "idle".into(),
            S::Checking => "checking".into(),
            S::UpToDate => "up-to-date".into(),
            S::Available(r) => format!("available {}", r.version),
            S::Downloading { release, .. } => format!("downloading {}", release.version),
            S::Installing { release } => format!("installing {}", release.version),
            S::Ready { version, .. } => format!("ready {version}"),
            S::Error(f) => format!("error {:?}", f.kind).to_lowercase(),
        }
    }

    /// The first-start check after an update, as the timer runs it.
    pub fn show_whats_new_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.show_whats_new(true, window, cx)
    }

    /// The user's choice to restart by themselves: "Install and Restart" no longer restarts when the install is done.
    pub fn leave_restart_to_the_user_for_test(&mut self) {
        self.update.restart_when_ready = false;
    }

    /// Remember which version ran last, as the previous start did.
    pub fn set_last_run_for_test(&self, version: &str) {
        self.remember(super::update_glue::LAST_RUN, version);
    }

    /// The entries of the gear button's menu, in order.
    pub fn manage_menu_labels_for_test(&self) -> Vec<String> {
        self.manage_menu_entries().into_iter().map(|e| e.0).collect()
    }

    /// What the update dialog shows right now (`None`: closed).
    pub fn update_dialog_for_test(&self, cx: &App) -> Option<DialogView> {
        use update_glue::Body;
        let m = self.dialog_model(cx)?;
        Some(DialogView {
            title: m.title.to_string(),
            subtitle: m.subtitle.as_ref().map(|s| s.to_string()),
            text: m.text(),
            progress: match &m.body {
                Body::Progress { fraction, .. } => Some(*fraction),
                Body::Working(_) => Some(None),
                _ => None,
            },
            buttons: m.buttons.iter().map(|b| b.label.to_string()).collect(),
            primary: m.buttons.iter().find(|b| b.primary).map(|b| b.label.to_string()),
        })
    }

    /// Press the dialog button with this label (as a click would).
    pub fn press_update_button_for_test(&mut self, label: &str, window: &mut Window, cx: &mut Context<Self>) {
        let action =
            self.dialog_model(cx).and_then(|m| m.buttons.into_iter().find(|b| b.label == label)).unwrap_or_else(|| panic!("no “{label}” button")).action;
        self.update_action(action, window, cx);
    }

    /// Show the dialog in a window of its own, as on macOS (windows made by tests draw the card over the editor otherwise).
    pub fn use_update_window_for_test(&mut self) {
        self.update.native = true;
    }

    /// The platform's question "may the dialog's window close?", asked from outside any update like the real one.
    pub fn dialog_may_close_for_test(host: gpui::WindowHandle<Workbench>, cx: &mut App) -> bool {
        update_window_glue::dialog_may_close(host, cx)
    }

    /// The dialog's own window, while it is open.
    pub fn update_window_for_test(&self, cx: &App) -> Option<gpui::AnyWindowHandle> {
        self.update.window.filter(|w| update_glue::window_is_open(*w, cx)).map(Into::into)
    }

    /// Esc, as the dialog's own window sends it.
    pub fn update_escape_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_cmd(update_glue::UpdateCmd::Dismiss, window, cx);
    }

    /// The status bar item: (label, tooltip).
    pub fn update_status_for_test(&self) -> Option<(String, String)> {
        self.update_status_item().map(|i| (i.label.to_string(), i.tip.to_string()))
    }

    /// Puts the keyboard on the status bar's update button.
    pub fn focus_update_button_for_test(&self, window: &mut Window) {
        window.focus(&self.update.button_focus);
    }

    pub fn open_update_dialog_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_update_dialog(window, cx);
    }

    pub fn check_if_due_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.check_if_due(window, cx);
    }

    pub fn background_check_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_check(false, window, cx);
    }

    /// The first-run question; `false`: something was in the way.
    pub fn ask_update_policy_for_test(&mut self, window_active: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.ask_update_policy(window_active, window, cx)
    }

    pub fn schedule_update_checks_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.schedule_update_checks(window, cx);
    }

    /// What quitting does to a running update: the flag that says its thread is done.
    pub fn cancel_update_for_quit_for_test(&mut self) -> Option<Arc<std::sync::atomic::AtomicBool>> {
        self.cancel_update_for_quit()
    }

    /// Forget everything the updater knows (a new session of the same window).
    pub fn reset_update_for_test(&mut self) {
        self.update.run = None;
        self.update.state = update_glue::UpdateState::Idle;
        self.update.dialog = update_glue::Dialog::Closed;
    }

    /// Label of the dialog button that has the keyboard focus.
    pub fn focused_update_button_for_test(&self, window: &Window, cx: &App) -> Option<String> {
        let model = self.dialog_model(cx)?;
        let ix = self.update.focus.iter().position(|h| h.is_focused(window))?;
        model.buttons.get(ix).map(|b| b.label.to_string())
    }

    /// How many blocks the notes are drawn as, and the text of the last one.
    pub fn update_notes_for_test(&self) -> (usize, String) {
        let last = self.update.notes.last().map(|b| crate::markdown::plain_text(std::slice::from_ref(b))).unwrap_or_default();
        (self.update.notes.len(), last)
    }

    pub fn notes_focused_for_test(&self, window: &Window) -> bool {
        self.update.notes_focus.is_focused(window)
    }

    /// How far the release notes are scrolled (0 at the top, negative below it) and how far they can be.
    pub fn notes_scroll_for_test(&self) -> (f32, f32) {
        (f32::from(self.update.notes_scroll.offset().y), f32::from(self.update.notes_scroll.max_offset().height))
    }

    pub fn open_palette_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette("", window, cx);
    }

    pub fn state_value_for_test(&self, key: &str) -> Option<String> {
        self.persist.state.as_ref().and_then(|s| s.get(key))
    }

    pub fn set_state_value_for_test(&self, key: &str, value: &str) {
        self.persist.state.as_ref().expect("a state database").set(key, value).expect("state write");
    }

    /// Save As without the prompt: the write is only spawned, so a test can type before it completes.
    pub fn save_as_for_test(&mut self, from: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.save_as_to(from, name, window, cx);
    }

    pub fn has_state_for_test(&self) -> bool {
        self.persist.state.is_some()
    }

    /// (id, name) of every theme the picker offers.
    pub fn themes_for_test(&self) -> Vec<(String, String)> {
        self.themes.iter().map(|t| (t.id.clone(), t.name.clone())).collect()
    }

    pub fn clear_notice_for_test(&mut self) {
        self.dismiss_notice();
    }

    pub fn notice_for_test(&self) -> Option<(bool, String)> {
        match &self.notice() {
            Some(Notice::Info(m) | Notice::Warning(m)) => Some((false, m.to_string())),
            Some(Notice::Error(m)) => Some((true, m.to_string())),
            None => None,
        }
    }

    // --- extensions ---

    /// Installed extensions the view lists (after the search filter): (id, disabled).
    pub fn extensions_for_test(&self, cx: &App) -> Vec<(String, bool)> {
        let list = &self.cfg.exts.list;
        self.visible_extensions(cx).into_iter().map(|i| (list[i].manifest.id.to_string(), list[i].disabled)).collect()
    }

    pub fn set_extension_filter_for_test(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(f) = self.cfg.exts.filter.clone() {
            f.update(cx, |f, cx| f.set_text(text, cx));
        }
    }

    pub fn select_extension_for_test(&mut self, id: &str, cx: &mut Context<Self>) {
        self.select_extension(id, cx);
    }

    pub fn set_extension_enabled_for_test(&mut self, id: &str, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.set_extension_enabled(ext_manifest::ExtId::parse(id).unwrap(), enabled, window, cx);
    }

    /// Asks first (answer with `simulate_prompt_answer`).
    pub fn uninstall_extension_for_test(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.uninstall_extension(ext_manifest::ExtId::parse(id).unwrap(), window, cx);
    }

    pub fn roll_back_extension_for_test(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.roll_back_extension(ext_manifest::ExtId::parse(id).unwrap(), window, cx);
    }

    pub fn verify_extension_for_test(&mut self, id: &str, cx: &mut Context<Self>) {
        self.verify_extension(id, cx);
    }

    /// What the file dialog would hand over: a `.cyx` file (`file`) or a folder.
    pub fn review_extension_for_test(&mut self, path: &str, file: bool, window: &mut Window, cx: &mut Context<Self>) {
        let path = path.to_string();
        let source = if file { ext_core::Source::File { path } } else { ext_core::Source::Folder { path } };
        self.review_extension(source, window, cx);
    }

    /// The consent sheet on screen: (extension id, permission lines, the High-risk line, the button with the focus).
    pub fn consent_for_test(&self, window: &Window) -> Option<(String, Vec<String>, Option<String>, &'static str)> {
        let p = self.cfg.exts.pending.as_ref()?;
        let (install, cancel) = self.cfg.exts.consent_focus.as_ref()?;
        let focus = if install.is_focused(window) {
            "install"
        } else if cancel.is_focused(window) {
            "cancel"
        } else {
            ""
        };
        Some((p.manifest.id.to_string(), ext_glue::permission_lines(&p.manifest.permissions), ext_glue::high_risk_line(&p.manifest), focus))
    }

    pub fn install_extension_from_folder_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.install_extension_from_folder(&InstallExtensionFromFolder, window, cx);
    }

    /// A notification from extension `id`'s exthost (diagnostics, decorations, status items), as it arrives.
    pub fn extension_notify_for_test(&mut self, id: &str, n: ext_api::value::Notify, cx: &mut Context<Self>) {
        self.on_provider_notify(id, n, cx);
    }

    /// Every file's diagnostics from extensions.
    pub fn extension_problems_for_test(&self) -> std::collections::BTreeMap<String, Vec<crate::lsp::Diagnostic>> {
        self.extension_problems().map(|(p, d)| (p.clone(), d)).collect()
    }

    pub fn permission_lines_for_test(p: &ext_manifest::Permissions) -> Vec<String> {
        ext_glue::permission_lines(p)
    }

    pub fn high_risk_line_for_test(m: &ext_manifest::Manifest) -> Option<String> {
        ext_glue::high_risk_line(m)
    }

    pub fn review_registry_extension_for_test(&mut self, spec: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.review_registry_extension(spec.to_string(), None, window, cx);
    }

    /// The consent sheet's source line and its warnings.
    pub fn consent_source_for_test(&self) -> Option<(String, Vec<String>)> {
        let p = self.cfg.exts.pending.as_ref()?;
        Some((ext_glue::source_line(&p.source), p.warnings.clone()))
    }

    /// Type into the consent sheet's field for the extension id (native programs, §6.3); whether Install would act.
    pub fn type_consent_id_for_test(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if let Some(f) = self.cfg.exts.consent_typed.clone() {
            f.update(cx, |f, cx| f.set_text(text, cx));
        }
        self.consent_typed_ok(cx)
    }

    /// Whether the keyboard is in the consent sheet's id field.
    pub fn consent_typing_focused_for_test(&self, window: &Window, cx: &App) -> bool {
        self.cfg.exts.consent_typed.as_ref().is_some_and(|f| f.focus_handle(cx).is_focused(window))
    }

    pub fn answer_consent_for_test(&mut self, install: bool, window: &mut Window, cx: &mut Context<Self>) {
        if install {
            self.confirm_consent(window, cx);
        } else {
            self.cancel_consent(window, cx);
        }
    }

    // --- Market ---

    pub fn extensions_tab_for_test(&mut self, market: bool, window: &mut Window, cx: &mut Context<Self>) {
        let tab = if market { market_glue::ExtTab::Market } else { market_glue::ExtTab::Installed };
        self.set_extensions_tab(tab, window, cx);
    }

    pub fn refresh_extensions_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_extensions(window, cx);
    }

    pub fn market_search_for_test(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(f) = self.cfg.exts.market.search.clone() {
            f.update(cx, |f, cx| f.set_text(text, cx));
        }
    }

    /// The Market's results on screen (ids, best first) and its status line.
    pub fn market_for_test(&self) -> (Vec<String>, String) {
        let m = &self.cfg.exts.market;
        let ids = m.catalog.as_ref().map(|c| m.results.iter().map(|&i| c.item(i).id.to_string()).collect()).unwrap_or_default();
        (ids, market_view_glue::market_status(m).0)
    }

    pub fn market_cursor_for_test(&self) -> usize {
        self.cfg.exts.market.cursor
    }

    /// The Market page in front: (title, its lines as a screen reader gets them, the install button's label, README
    /// text or the error).
    pub fn market_page_for_test(&self) -> Option<(String, Vec<String>, Option<String>, Result<Option<String>, String>)> {
        let snap = self.a11y_extension_page()?;
        let readme = match &self.cfg.exts.market.page.as_ref()?.loaded {
            None => Ok(None),
            Some(Err(e)) => Err(e.clone()),
            Some(Ok(l)) => Ok(l.readme.as_deref().map(crate::markdown::plain_text)),
        };
        Some((snap.title, snap.lines, snap.install, readme))
    }

    pub fn open_market_row_for_test(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_market_row(ix, window, cx);
    }

    pub fn install_from_market_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.install_from_market(window, cx);
    }

    // --- Updates ---

    /// What the last update check found for `id`.
    pub fn extension_update_for_test(&self, id: &str) -> Option<crate::ext_updates::Status> {
        self.cfg.exts.updates.status.get(&ext_manifest::ExtId::parse(id).ok()?).cloned()
    }

    /// The list row's badge and the page's stop line of an installed extension.
    pub fn extension_state_for_test(&self, id: &str) -> Option<(&'static str, Option<String>)> {
        let e = self.cfg.exts.list.iter().find(|e| e.manifest.id.as_str() == id)?;
        Some((self.extension_badge(e), e.stopped.clone()))
    }

    pub fn check_extension_updates_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.check_extension_updates(window, cx);
    }

    pub fn update_extension_now_for_test(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.update_extension_now(ext_manifest::ExtId::parse(id).unwrap(), window, cx);
    }

    pub fn accept_extension_update_for_test(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.accept_extension_update(ext_manifest::ExtId::parse(id).unwrap(), window, cx);
    }

    pub fn set_extension_pre_release_for_test(&mut self, id: &str, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.set_extension_pre_release(ext_manifest::ExtId::parse(id).unwrap(), on, window, cx);
    }

    /// The detail page's extension: (id, version, contribution lines, permission lines, version a rollback goes to).
    pub fn extension_detail_for_test(&self) -> Option<(String, String, Vec<String>, Vec<String>, Option<String>)> {
        let e = self.selected_extension()?;
        let m = &e.manifest;
        Some((m.id.to_string(), m.version.to_string(), ext_glue::contribution_lines(m), ext_glue::permission_lines(&m.permissions), e.previous.clone()))
    }
}

/// What a test sees of the update dialog.
#[derive(Debug, PartialEq)]
pub struct DialogView {
    pub title: String,
    pub subtitle: Option<String>,
    /// Title and body text, one line each.
    pub text: String,
    /// `Some(None)`: working without a known end.
    pub progress: Option<Option<f32>>,
    pub buttons: Vec<String>,
    pub primary: Option<String>,
}

impl Workbench {
    #[cfg(unix)]
    pub fn install_cyx_link_for_test(target: &std::path::Path, dirs: &[std::path::PathBuf]) -> Result<std::path::PathBuf, String> {
        super::cyx_glue::install_link(target, "cyx", dirs)
    }

    #[cfg(unix)]
    pub fn install_command_link_for_test(target: &std::path::Path, name: &str, dirs: &[std::path::PathBuf]) -> Result<std::path::PathBuf, String> {
        super::cyx_glue::install_link(target, name, dirs)
    }
}

impl Workbench {
    /// What `create_extension` does once `cyx new` has finished.
    #[cfg(unix)]
    pub fn finish_create_extension_for_test(&mut self, ok: bool, stderr: &str, dir: std::path::PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        use std::os::unix::process::ExitStatusExt;
        let out = std::process::Output {
            status: std::process::ExitStatus::from_raw(if ok { 0 } else { 1 << 8 }),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        };
        self.finish_create_extension(Ok(out), dir, window, cx);
    }

    /// Gives the first file tree the keyboard the way a click on a row does (the pointer, not a key, moved it).
    pub fn focus_file_tree_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.roots.primary.read(cx).focus_handle(cx));
        ui::set_keyboard_focus(false, cx);
    }

    /// Whether one of the Explorer's file trees has the keyboard.
    pub fn file_tree_focused_for_test(&self, window: &Window, cx: &App) -> bool {
        self.all_trees().iter().any(|tree| tree.read(cx).focus_handle(cx).is_focused(window))
    }
}
