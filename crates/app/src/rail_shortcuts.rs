//! Project search, pinned workspaces, reopening and external folder drops.
use super::*;

#[derive(Default)]
struct RecentlyClosed(Vec<(u64, ProjectKey)>);
impl gpui::Global for RecentlyClosed {}

impl Workbench {
    pub(in crate::workbench) fn search_projects(&mut self, _: &SearchProjects, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking() {
            return;
        }
        let mut projects = self.rail_projects(window, cx);
        let folders = &cx.global::<ProjectsOpen>().folders;
        projects.sort_by_key(|p| !folders.is_pinned(p.key.as_ref()));
        let mut aliases = Vec::new();
        let mut ids = Vec::new();
        let mut items = Vec::new();
        for p in projects {
            let folder = p.folder.and_then(|id| folders.folder(id)).map_or("", |f| f.name.as_str());
            let path = p.key.as_ref().map_or("", |k| k.1.as_str());
            let host = p.host.as_deref().unwrap_or_else(|| t("This computer"));
            let detail = format!("{host} · {path}");
            let display = p.host.as_ref().and_then(|h| folders.decoration(&project_folders::Target::Host(h.clone())).name).unwrap_or_default();
            aliases.push(format!("{} {display} {folder} {detail} {}", p.name, p.branch.as_deref().unwrap_or("")).into());
            let name = if folders.is_pinned(p.key.as_ref()) { format!("★ {}", p.name) } else { p.name };
            items.push(PickItem { label: name.into(), detail: Some(detail.into()), keys: None });
            ids.push(p.id);
        }
        let picker = cx.new(|cx| {
            Picker::new(vec![PickSource::List { prefix: "", items }], t("Search projects…"), "", None, cx).with_aliases(0, aliases).with_stacked_details()
        });
        self.show_overlay(picker, OverlayKind::GoToProject(ids), window, cx);
    }

    pub(in crate::workbench) fn toggle_project_pin(&mut self, _: &ToggleProjectPin, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.key_or_notice(cx) {
            self.rail_pin(key, cx);
        }
    }

    pub(super) fn rail_pin(&mut self, key: ProjectKey, cx: &mut Context<Self>) {
        let Some(store) = &self.persist.state else { return };
        let pin = !store.pinned_workspaces().contains(&key);
        match store.set_workspace_pinned(key.0.as_deref(), &key.1, pin) {
            Ok(()) => self.reload_recent(cx),
            Err(e) => {
                self.notify(NoticeSource::App, Notice::Error(tf("Could not save: {}", &[&e]).into()));
                cx.notify();
            }
        }
    }

    pub(super) fn remember_closed(&self, window: &Window, cx: &mut App) {
        let Some(key) = self.workspace_key(cx) else { return };
        let group = rail_groups::group_of(window.window_handle().window_id(), cx);
        let closed = &mut cx.default_global::<RecentlyClosed>().0;
        closed.retain(|(g, k)| *g != group || k != &key);
        if closed.len() >= MAX_PROJECTS {
            closed.remove(0);
        }
        closed.push((group, key));
    }

    pub(in crate::workbench) fn reopen_closed_project(&mut self, _: &ReopenClosedProject, window: &mut Window, cx: &mut Context<Self>) {
        let group = rail_groups::group_of(window.window_handle().window_id(), cx);
        let open = self.all_projects(window, cx);
        let closed = &mut cx.default_global::<RecentlyClosed>().0;
        let Some(index) = closed.iter().rposition(|(g, k)| *g == group && !open.iter().any(|p| p.key.as_ref() == Some(k))) else {
            self.notify(NoticeSource::App, Notice::Info(t("No closed project to reopen.").into()));
            return cx.notify();
        };
        let (_, (host, path)) = closed.remove(index);
        self.open_recent(state::RecentWorkspace { host, path, last_opened_at: state::now_ms() }, window, cx);
    }

    pub(super) fn rail_drop_paths(&mut self, paths: &[std::path::PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        let paths = paths.to_vec();
        cx.spawn_in(window, async move |this, cx| {
            let dirs = cx
                .background_executor()
                .spawn(async move {
                    let mut dirs = Vec::new();
                    for dir in paths.iter().filter_map(|path| path.canonicalize().ok()).filter(|p| p.is_dir()) {
                        let path = ui::local_path(&dir);
                        if !dirs.contains(&path) {
                            dirs.push(path);
                        }
                        if dirs.len() > MAX_PROJECTS {
                            break;
                        }
                    }
                    dirs
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                if dirs.is_empty() {
                    this.notify(NoticeSource::App, Notice::Info(t("Drop folders here to open projects.").into()));
                    return cx.notify();
                }
                let all = this.all_projects(window, cx);
                let new = dirs.iter().filter(|d| !all.iter().any(|p| matches!(&p.key,Some((None,path)) if path==*d))).count();
                if this.rail_projects(window, cx).len() + new > MAX_PROJECTS + usize::from(!this.holds_workspace(cx)) {
                    return this.list_is_full(cx);
                }
                for dir in dirs {
                    this.rail_open_path(&dir, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }
}
