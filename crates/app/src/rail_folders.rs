//! The person's folders and order in the projects list, from the palette (every action has a command, ACCESSIBILITY.md) and
//! from a folder's header (a double click renames it in place): New Folder, Rename and Delete Folder, Move Folder Up/Down,
//! Move to Folder, Move Project Up/Down and *Notify When Waiting*. The commands act on this window's project; the model is
//! `project_folders.rs`, kept by `Workbench::edit_folders`.

use super::project_folders::{MAX_FOLDERS, ProjectKey, clean_name};
use super::*;
use crate::input::{FieldEvent, TextField};

/// What a row of a folder picker does.
#[derive(Clone, Debug)]
pub(in crate::workbench) enum FolderPick {
    Rename(u64),
    Appearance(super::project_folders::Target, super::rail_appearance::Change),
    Delete(u64),
    MoveUp(u64),
    MoveDown(u64),
    /// Put this window's project in a folder (`None`: back in its host's group).
    PutIn(Option<u64>),
    /// A new folder, with this window's project in it.
    NewWith,
    Mute(Mute),
    /// Fold or unfold a folder, or a host's group.
    FoldFolder(u64),
    FoldHost(Option<String>),
    /// A host's group one place up or down.
    HostUp(Option<String>),
    HostDown(Option<String>),
    /// `terminal.systemNotifications`.
    Mode(super::rail_notify::NotifyMode),
}

/// How long a click on a folder's header waits for a second one before it folds.
const DOUBLE_CLICK: std::time::Duration = std::time::Duration::from_millis(300);

/// The palette command that brings the last deleted group back (the label `run_notice_action` finds it by).
const UNDO_DELETE: &str = "Projects: Undo Delete Group";

/// The group deleted last and its place, for Undo.
#[derive(Default)]
struct DeletedGroup(Option<(usize, super::project_folders::Folder)>);
impl gpui::Global for DeletedGroup {}

/// A folder's name being edited in its header.
pub(in crate::workbench) struct Renaming {
    pub(super) id: u64,
    pub(super) field: Entity<TextField>,
    _subs: Vec<gpui::Subscription>,
}

impl Workbench {
    /// What the folders know this window's project by (`Project::key`).
    pub(in crate::workbench) fn rail_key_here(&self, cx: &App) -> Option<ProjectKey> {
        self.workspace_key(cx).map(|(_, path)| (self.conn_alias(), path))
    }

    /// This window's project's key, or a notice that a window without a folder has none to move.
    pub(in crate::workbench) fn key_or_notice(&mut self, cx: &mut Context<Self>) -> Option<ProjectKey> {
        let key = self.rail_key_here(cx);
        if key.is_none() {
            self.notify(NoticeSource::App, Notice::Info(t("Open a folder first: a window without one cannot be moved in the list.").into()));
            cx.notify();
        }
        key
    }

    pub(in crate::workbench) fn rail_folders(&self, cx: &mut App) -> Vec<(u64, String)> {
        self.load_projects_state(cx);
        cx.global::<ProjectsOpen>().folders.folders.iter().map(|f| (f.id, f.name.clone())).collect()
    }

    pub(in crate::workbench) fn show_folder_picker(
        &mut self,
        items: Vec<PickItem>,
        picks: Vec<FolderPick>,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], placeholder, "", None, cx));
        self.show_overlay(picker, OverlayKind::ProjectFolders(picks), window, cx);
    }

    /// A picker of the folders, each row doing `make(id)`; a notice when there is none.
    fn pick_folder(&mut self, make: fn(u64) -> FolderPick, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let folders = self.rail_folders(cx);
        if folders.is_empty() {
            self.notify(NoticeSource::App, Notice::Info(t("There is no group yet; Projects: New Group… makes one.").into()));
            return cx.notify();
        }
        let items = folders.iter().map(|(_, name)| PickItem { label: name.clone().into(), detail: None, keys: None }).collect();
        let picks = folders.iter().map(|(id, _)| make(*id)).collect();
        self.show_folder_picker(items, picks, placeholder, window, cx);
    }

    /// "Projects: New Group…": a folder of your own, above the host groups.
    pub(in crate::workbench) fn new_project_folder(&mut self, _: &NewProjectFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.ask_folder_name(None, None, window, cx);
    }

    pub(in crate::workbench) fn ask_folder_name(&mut self, rename: Option<u64>, put: Option<ProjectKey>, window: &mut Window, cx: &mut Context<Self>) {
        if rename.is_none() && self.rail_folders(cx).len() >= MAX_FOLDERS {
            self.notify(NoticeSource::App, Notice::Info(tf("The list holds up to {} groups.", &[&MAX_FOLDERS]).into()));
            return cx.notify();
        }
        let name = rename.and_then(|id| self.rail_folders(cx).into_iter().find(|(f, _)| *f == id)).map(|(_, n)| n).unwrap_or_default();
        let verb = if rename.is_some() { t("Rename to") } else { t("Create group") };
        self.show_input(InputPurpose::ProjectFolder { rename, put }, verb, t("Name of the group"), &name, window, cx);
    }

    /// The name typed for a new folder (with `put` in it) or for folder `rename`.
    pub(in crate::workbench) fn finish_folder_input(
        &mut self,
        rename: Option<u64>,
        put: Option<ProjectKey>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(name) = clean_name(&name) else {
            self.notify(NoticeSource::App, Notice::Error(t("A group needs a name.").into()));
            return cx.notify();
        };
        let open = self.open_keys(window, cx);
        self.edit_folders(cx, |f| match rename {
            Some(id) => f.rename(id, &name),
            None => {
                let id = f.create(&name);
                if let Some(key) = put {
                    f.put(key, Some(id), &open);
                }
            }
        });
    }

    pub(in crate::workbench) fn rename_project_folder(&mut self, _: &RenameProjectFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder(FolderPick::Rename, t("Rename which group?"), window, cx);
    }

    pub(in crate::workbench) fn delete_project_folder(&mut self, _: &DeleteProjectFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder(FolderPick::Delete, t("Delete which group? Its projects go back to their hosts."), window, cx);
    }

    pub(in crate::workbench) fn move_project_folder_up(&mut self, _: &MoveProjectFolderUp, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder(FolderPick::MoveUp, t("Move which group up?"), window, cx);
    }

    pub(in crate::workbench) fn move_project_folder_down(&mut self, _: &MoveProjectFolderDown, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_folder(FolderPick::MoveDown, t("Move which group down?"), window, cx);
    }

    /// "Projects: Move to Group…": this project into a folder, a new one, or back to its host's group.
    pub(in crate::workbench) fn move_project_to_folder(&mut self, _: &MoveProjectToFolder, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.key_or_notice(cx) else { return };
        let folders = self.rail_folders(cx);
        let here = cx.global::<ProjectsOpen>().folders.folder_of(&key);
        let mut items: Vec<PickItem> = Vec::new();
        let mut picks = Vec::new();
        for (id, name) in folders {
            let detail = (here == Some(id)).then(|| t("This project is here").into());
            items.push(PickItem { label: name.into(), detail, keys: None });
            picks.push(FolderPick::PutIn(Some(id)));
        }
        items.push(PickItem { label: t("New Group…").into(), detail: None, keys: None });
        picks.push(FolderPick::NewWith);
        if here.is_some() {
            items.push(PickItem { label: t("Remove from Group").into(), detail: Some(t("Back to its host's group").into()), keys: None });
            picks.push(FolderPick::PutIn(None));
        }
        self.show_folder_picker(items, picks, t("Move this project to…"), window, cx);
    }

    pub(in crate::workbench) fn move_project_up(&mut self, _: &MoveProjectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.move_project_by(-1, window, cx);
    }

    pub(in crate::workbench) fn move_project_down(&mut self, _: &MoveProjectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.move_project_by(1, window, cx);
    }

    /// This project one place up or down among the ones shown next to it (in its folder, or its host's group).
    fn move_project_by(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.key_or_notice(cx) else { return };
        self.move_key_by(&key, step, window, cx);
    }

    /// Project `key` (this one or another, from the list's menu or keys) `step` places among the ones shown next to it.
    pub(in crate::workbench) fn move_key_by(&mut self, key: &ProjectKey, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_keys(window, cx);
        self.edit_folders(cx, |f| f.move_shown(key, step, &open));
    }

    /// Project `key` into folder `to`, or back in its host's group (`None`).
    pub(in crate::workbench) fn put_key(&mut self, key: ProjectKey, to: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_keys(window, cx);
        self.edit_folders(cx, |f| f.put(key, to, &open));
    }

    /// Project `key`'s *Notify When Waiting*.
    pub(in crate::workbench) fn mute_key(&mut self, key: ProjectKey, mute: Mute, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.open_keys(window, cx);
        self.edit_folders(cx, |f| f.set_mute(key, mute, &open));
    }

    /// The keys of the open projects, in the order they were opened.
    pub(in crate::workbench) fn open_keys(&self, window: &Window, cx: &mut App) -> Vec<ProjectKey> {
        let mut projects = self.rail_projects(window, cx);
        projects.sort_by_key(|p| p.opened);
        projects.into_iter().filter_map(|p| p.key).collect()
    }

    /// "Projects: Notify When Waiting…": whether this project's calls for you post a banner, chime and bounce out of sight.
    pub(in crate::workbench) fn project_notify_when_waiting(&mut self, _: &ProjectNotifyWhenWaiting, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.key_or_notice(cx) else { return };
        self.load_projects_state(cx);
        let now = cx.global::<ProjectsOpen>().folders.mute_of(&key);
        let choices = [
            (Mute::Default, t("Default"), t("As Terminal: System Notifications says")),
            (Mute::On, t("On"), t("Whenever the project is out of sight")),
            (Mute::Off, t("Off"), t("Never; its colour in the list still shows")),
        ];
        let items = choices
            .iter()
            .map(|(mute, label, detail)| {
                let detail = if *mute == now { format!("{detail} · {}", t("current")) } else { detail.to_string() };
                PickItem { label: (*label).into(), detail: Some(detail.into()), keys: None }
            })
            .collect();
        let picks = choices.iter().map(|(mute, ..)| FolderPick::Mute(*mute)).collect();
        self.show_folder_picker(items, picks, t("Notify when this project waits"), window, cx);
    }

    /// A row of a folder picker was chosen.
    /// Delete group `id`: its projects go back to their hosts' groups, and a notice says so with Undo.
    pub(in crate::workbench) fn delete_group(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((at, folder)) = self.edit_folders(cx, |f| f.delete(id)) else { return };
        let message = tf("Deleted the group “{}”; its projects are back in their hosts' groups.", &[&folder.name]);
        cx.set_global(DeletedGroup(Some((at, folder))));
        self.notify_with(
            Notification::new(Severity::Info, NoticeSource::App, message)
                .action(NoticeAction::Command(notifications_glue::model::Action { label: crate::i18n::tr("Undo"), command: UNDO_DELETE }))
                .id("projects-deleted-group"),
        );
        cx.notify();
    }

    /// "Projects: Undo Delete Group": the group deleted last is back where it was, with its projects.
    pub(in crate::workbench) fn undo_delete_project_folder(&mut self, _: &UndoDeleteProjectFolder, _: &mut Window, cx: &mut Context<Self>) {
        let Some((at, folder)) = cx.try_global::<DeletedGroup>().and_then(|d| d.0.clone()) else {
            self.notify(NoticeSource::App, Notice::Info(t("No deleted group to bring back.").into()));
            return cx.notify();
        };
        cx.set_global(DeletedGroup(None));
        self.edit_folders(cx, |f| f.restore(at, folder));
        self.dismiss_notice_id("projects-deleted-group");
        cx.notify();
    }

    pub(in crate::workbench) fn rail_folder_pick(&mut self, pick: FolderPick, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.rail_key_here(cx);
        match pick {
            FolderPick::Appearance(target, change) => self.change_appearance(target, change, window, cx),
            FolderPick::Rename(id) => self.ask_folder_name(Some(id), None, window, cx),
            FolderPick::Delete(id) => self.delete_group(id, cx),
            FolderPick::MoveUp(id) => drop(self.edit_folders(cx, |f| f.move_folder(id, -1))),
            FolderPick::MoveDown(id) => drop(self.edit_folders(cx, |f| f.move_folder(id, 1))),
            FolderPick::NewWith => self.ask_folder_name(None, key, window, cx),
            FolderPick::PutIn(to) => {
                if let Some(key) = key {
                    self.put_key(key, to, window, cx);
                }
            }
            FolderPick::Mute(mute) => {
                if let Some(key) = key {
                    self.mute_key(key, mute, window, cx);
                }
            }
            FolderPick::FoldFolder(id) => self.edit_folders(cx, |f| f.toggle_folder(id)),
            FolderPick::FoldHost(host) => self.edit_folders(cx, |f| f.toggle_host(host)),
            FolderPick::HostUp(host) => self.move_host_by(&host, -1, window, cx),
            FolderPick::HostDown(host) => self.move_host_by(&host, 1, window, cx),
            FolderPick::Mode(mode) => self.write_setting("terminal.systemNotifications", serde_json::Value::from(mode.as_str()), window, cx),
        }
    }

    /// A click on folder `id`'s header folds or unfolds it once it is sure to be no double click (which renames it instead).
    pub(in crate::workbench) fn fold_folder_later(&mut self, id: u64, cx: &mut Context<Self>) {
        // Another folder's click that was waiting folds now.
        if let Some((other, _)) = self.chrome.rail.fold_later.take().filter(|(other, _)| *other != id) {
            self.edit_folders(cx, |f| f.toggle_folder(other));
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DOUBLE_CLICK).await;
            this.update(cx, |this, cx| {
                if this.chrome.rail.fold_later.take().is_some_and(|(at, _)| at == id) {
                    this.edit_folders(cx, |f| f.toggle_folder(id));
                }
            })
            .ok();
        });
        self.chrome.rail.fold_later = Some((id, task));
    }

    /// A double click on folder `id`'s header: its name becomes a field there. Return, or leaving the field, keeps the new name
    /// (one that cleans to nothing keeps the old); Escape keeps the old.
    pub(in crate::workbench) fn start_folder_rename(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, name)) = self.rail_folders(cx).into_iter().find(|(f, _)| *f == id) else { return };
        if cx.global::<ProjectsOpen>().layout.icons {
            self.toggle_project_icons(&ToggleProjectIcons, window, cx);
        }
        let field = cx.new(|cx| {
            let mut field = TextField::new(t("Name of the group"), cx);
            field.set_text(&name, cx);
            field
        });
        // Return and Escape give the keyboard back to where it was (leaving the field already took it elsewhere).
        let before = window.focused(cx);
        let submit = cx.subscribe_in(&field, window, move |this, field, event: &FieldEvent, window, cx| {
            let name = match event {
                FieldEvent::Submit | FieldEvent::SubmitAtCursor { .. } => Some(field.read(cx).text().to_string()),
                FieldEvent::Escape => None,
                FieldEvent::Changed => return,
            };
            this.end_folder_rename(name, cx);
            let back = before.clone().unwrap_or_else(|| this.focus_handle(cx));
            window.focus(&back);
        });
        let focus = field.read(cx).focus_handle(cx);
        let blur = cx.on_focus_out(&focus, window, |this, _, _, cx| {
            let name = this.chrome.rail.renaming.as_ref().map(|r| r.field.read(cx).text().to_string());
            this.end_folder_rename(name, cx);
        });
        window.focus(&focus);
        self.chrome.rail.renaming = Some(Renaming { id, field, _subs: vec![submit, blur] });
        cx.notify();
    }

    /// The in-place rename ends, with the name to keep (`None`: as it was).
    fn end_folder_rename(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        let Some(renaming) = self.chrome.rail.renaming.take() else { return };
        if let Some(name) = name {
            self.edit_folders(cx, |f| f.rename(renaming.id, &name));
        }
        cx.notify();
    }
}
