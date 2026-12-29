//! What the workbench does when an editor reports an event.

use super::*;

/// Editor events: refresh the UI and schedule a backup on change; save on onFocusChange.
pub(super) fn this_subscribe(wb: &mut Workbench, ed: &Entity<EditorView>, window: &mut Window, cx: &mut Context<Workbench>) {
    wb._subs.push(cx.subscribe_in(ed, window, |this, ed, ev: &EditorEvent, window, cx| {
        match ev {
            EditorEvent::Saved => {
                if let Some(server) = &this.chrome.web_preview.server
                    && ed.read(cx).uses_host(&this.remote.host)
                {
                    server.changed(&ed.read(cx).path);
                }
                if ed.read(cx).uses_host(&this.remote.host) {
                    this.note_file_written(&ed.read(cx).path.clone(), cx);
                }
                this.reload_snippets_if_edited(ed, cx);
                this.save_failure_resolved(ed, cx);
                this.refresh_git(200, cx);
                this.coverage_file_saved(ed, cx);
                this.rust_manifest_saved(ed, cx);
                this.continuous_file_saved(ed, window, cx);
                this.record_history(ed, window, cx);
            }
            EditorEvent::Overwrote(text) => return this.keep_overwritten(ed, text, cx),
            EditorEvent::SaveFailed(error) => return this.report_save_failed(ed, error, cx),
            EditorEvent::OpenLocation { path, line, col } => {
                // From an editor's own window: the same file moves there; another file opens in this window, in front.
                if this.reveal_in_editor_window(ed, path, *line, *col, cx) {
                    return;
                }
                if this.host_window_of(ed).is_some() {
                    this.leave_editor_window();
                    window.activate_window();
                }
                return this.open_location(path.clone(), *line, *col, window, cx);
            }
            EditorEvent::OpenLocationToSide { path, line, col } => {
                if this.host_window_of(ed).is_some() {
                    this.leave_editor_window();
                    window.activate_window();
                }
                return this.open_location_to_side(path.clone(), *line, *col, window, cx);
            }
            EditorEvent::Log(line) => {
                this.log_output(line.chars().take(2000).collect());
                cx.notify();
                return;
            }
            EditorEvent::Message(m) => {
                this.notify(NoticeSource::App, Notice::Info(m.clone().into()));
                cx.notify();
                return;
            }
            EditorEvent::ShowLocations { locs, what } => {
                let (locs, what) = (locs.clone(), *what);
                if let Some((_, handle)) = this.host_window_of(ed) {
                    return this.run_in_editor_window(handle, cx, move |this, window, cx| this.show_locations(locs, what, window, cx));
                }
                return this.show_locations(locs, what, window, cx);
            }
            EditorEvent::RunRunnable(runnable) => return this.run_server_runnable(ed.read(cx).path.clone(), runnable.clone(), window, cx),
            EditorEvent::DebugRunnable(runnable) => return this.debug_server_runnable(ed.read(cx).path.clone(), runnable.clone(), window, cx),
            EditorEvent::BreakpointsChanged => return this.on_breakpoints_changed(ed, cx),
            EditorEvent::BookmarksChanged => {
                this.save_bookmarks(ed, cx);
                cx.notify();
                return;
            }
            // From an editor's own window, the menu opens there (its position is in that window).
            EditorEvent::ContextMenu(position) => {
                let position = *position;
                if let Some((_, handle)) = this.host_window_of(ed) {
                    return this.run_in_editor_window(handle, cx, move |this, window, cx| this.open_editor_menu(position, window, cx));
                }
                return this.open_editor_menu(position, window, cx);
            }
            EditorEvent::OpenMergeEditor => return this.open_merge_editor(&OpenMergeEditor, window, cx),
            EditorEvent::SendRequest(line) => return this.send_request_at(Some(*line), window, cx),
            EditorEvent::RunAt(line) if ed.read(cx).language() == "Rust" => return this.run_mark_pressed(ed, *line, window, cx),
            EditorEvent::RunAt(line) => return this.test_mark_pressed(ed, *line, window, cx),
            EditorEvent::Extension(_) => return, // workbench_ext_lenses.rs
            EditorEvent::Cargo(choice) => return this.cargo_consent_chosen(*choice, window, cx),
            EditorEvent::Changed => {
                // The user moved on: what extensions were asked about the old text is cancelled.
                this.cancel_providers_about(&ed.read(cx).path.clone());
                // Breakpoints shift with edits: keep the store (used on close and saved) current.
                this.sync_breakpoints_from(ed, cx);
                this.note_edit(ed, cx);
                this.schedule_schema(ed, Duration::from_millis(600), cx);
            }
        }
        if ed.read(cx).is_dirty() && ed.read(cx).preview {
            ed.update(cx, |e, _| e.preview = false);
        }
        if ed.read(cx).is_dirty() || this.persist.backed_up.contains_key(&ed.read(cx).path) {
            this.schedule_backup(cx);
        }
        cx.notify();
    }));
    let weak = ed.downgrade();
    let focus = ed.focus_handle(cx);
    wb._subs.push(cx.on_blur(&focus, window, move |_, _, cx| {
        if cx.global::<Settings>().auto_save == AutoSave::OnFocusChange {
            weak.update(cx, |e, cx| e.autosave_now(cx)).ok();
        }
    }));
}
