use super::*;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Start,
    Stop,
    RemoveContainer,
    RemoveVolume,
    RemoveNetwork,
    RemoveImage,
}

#[derive(Clone)]
pub(in crate::workbench) struct Item {
    action: Action,
    key: String,
    name: String,
}

pub(super) fn execute(client: &Client, items: Vec<Item>) -> Result<(), String> {
    let mut errors = Vec::new();
    for item in items {
        let key = &item.key;
        let req = match item.action {
            Action::Start => client.post(format!("{ENGINE}/containers/{key}/start")),
            Action::Stop => client.post(format!("{ENGINE}/containers/{key}/stop")),
            Action::RemoveContainer => client.delete(format!("{ENGINE}/containers/{key}")),
            Action::RemoveVolume => client.delete(format!("{ENGINE}/volumes/{key}")),
            Action::RemoveImage => client.delete(format!("{ENGINE}/images/{key}")).query(&[("expectedID", key)]),
            Action::RemoveNetwork => client.delete(format!("{ENGINE}/networks/{key}")),
        };
        if let Err(err) = response(req.send()) {
            errors.push(format!("{}: {err}", item.name));
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
}

impl Workbench {
    pub(super) fn runtime_batch_controls(&self, mut head: gpui::Div, section: Section, data: &Inventory, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        if section == Section::Images
            && let Some(bytes) = data.build_cache_bytes
        {
            let label = crate::i18n::t("Clear build cache");
            head = head.child(control("runtime-clean-build-cache".into(), label, label.into(), false, p, cx, move |_, win, cx| {
                let detail = crate::i18n::tf("Delete {} MiB of local BuildKit cache?", &[&format!("{:.1}", bytes as f64 / 1048576.)]);
                let answer = crate::questions::file_batch(label, &detail, label, true).ask(win, cx);
                cx.spawn(async move |this, cx| {
                    if answer.await == Some(0) {
                        this.update(cx, |w, cx| w.local_request(Request::ClearBuildCache, cx)).ok();
                    }
                })
                .detach();
            }));
        }
        let selected = &self.remote.docker.local.selected;
        let actions: &[Action] = match section {
            Section::Containers | Section::Compose if !selected.is_empty() => &[Action::Start, Action::Stop, Action::RemoveContainer],
            Section::Images => &[Action::RemoveImage],
            Section::Volumes => &[Action::RemoveVolume],
            Section::Networks => &[Action::RemoveNetwork],
            _ => return head,
        };
        for &action in actions {
            let (rows, label) = match action {
                Action::Start => (&data.containers, crate::i18n::t("Start selected")),
                Action::Stop => (&data.containers, crate::i18n::t("Stop selected")),
                Action::RemoveContainer => (&data.containers, crate::i18n::t("Delete selected")),
                Action::RemoveNetwork => (&data.networks, crate::i18n::t("Clean up unused networks")),
                Action::RemoveImage => (&data.images, crate::i18n::t("Clean up untagged images")),
                Action::RemoveVolume => (&data.volumes, crate::i18n::t("Clean up unused volumes")),
            };
            let items: Vec<_> = rows
                .iter()
                .filter(|r| match action {
                    Action::Start => selected.contains(&r.id) && r.state != "running",
                    Action::Stop => selected.contains(&r.id) && r.state == "running",
                    Action::RemoveContainer => selected.contains(&r.id) && r.state != "running",
                    Action::RemoveImage => r.name == r.id && !r.bundled && r.used_by.is_empty(),
                    Action::RemoveVolume => r.used_by.is_empty(),
                    Action::RemoveNetwork => r.used_by.is_empty() && r.name != "bridge",
                })
                .map(|r| Item { action, key: if matches!(action, Action::RemoveVolume) { r.name.clone() } else { r.id.clone() }, name: r.name.clone() })
                .collect();
            if items.is_empty() {
                continue;
            }
            let destructive = matches!(action, Action::RemoveContainer | Action::RemoveVolume | Action::RemoveNetwork | Action::RemoveImage);
            head = head.child(control(format!("runtime-batch-{}", action as u8), label, label.into(), false, p, cx, move |_, win, cx| {
                let items = items.clone();
                let mut names = items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>().join("\n");
                if matches!(action, Action::RemoveVolume) {
                    names.push_str("\n\n");
                    names.push_str(crate::i18n::t("All data in these volumes will be permanently deleted."));
                }
                let answer = crate::questions::file_batch(label, &names, label, destructive).ask(win, cx);
                cx.spawn(async move |this, cx| {
                    if answer.await == Some(0) {
                        this.update(cx, |w, cx| w.local_request(Request::Batch(items), cx)).ok();
                    }
                })
                .detach();
            }));
        }
        head
    }
}
