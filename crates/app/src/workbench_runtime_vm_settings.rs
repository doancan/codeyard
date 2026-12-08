use super::*;
use crate::i18n::{t, tf};

#[derive(Clone, Copy, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Size {
    cpus: u32,
    #[serde(rename = "memoryMiB")]
    memory_mib: u64,
    #[serde(default, rename = "swapMiB")]
    swap_mib: u64,
    #[serde(default, rename = "diskGiB")]
    disk_gib: u64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Capacity {
    cpus: u32,
    memory_bytes: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    saved: Size,
    next_boot: Size,
    running: Option<Capacity>,
}

enum Change {
    Read,
    Set(Size, Size),
    Reset(Size),
}

#[derive(Default)]
pub(super) struct Form {
    pub(super) fields: Option<[Entity<TextField>; 4]>,
    status: Option<Status>,
    error: Option<String>,
    task: Option<gpui::Task<()>>,
}

fn request(change: Change) -> Result<Status, String> {
    let client = Client::builder()
        .no_proxy()
        .unix_socket(runtime_socket()?.with_file_name("web.sock"))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("{ENGINE}/vm-settings");
    let req = match change {
        Change::Read => client.get(url),
        Change::Set(previous, settings) => client.put(url).json(&serde_json::json!({ "previous":previous,"settings":settings })),
        Change::Reset(previous) => client.delete(url).json(&serde_json::json!({ "previous":previous })),
    };
    response(req.send())?.json().map_err(|e| e.to_string())
}

impl Workbench {
    fn vm_request(&mut self, change: Change, cx: &mut Context<Self>) {
        let form = self.remote.docker.local.vm_settings.get_or_insert_with(Default::default);
        if form.task.is_some() {
            return;
        }
        form.error = None;
        form.task = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { request(change) }).await;
            this.update(cx, |w, cx| {
                let Some(form) = &mut w.remote.docker.local.vm_settings else { return };
                form.task = None;
                match result {
                    Ok(status) => {
                        let fields =
                            form.fields.get_or_insert_with(|| ["1", "1024", "0", "2"].map(|hint| cx.new(|cx| TextField::new(hint, cx).with_tab_stop())));
                        for (field, value) in fields.iter().zip([
                            status.saved.cpus.to_string(),
                            status.saved.memory_mib.to_string(),
                            status.saved.swap_mib.to_string(),
                            status.saved.disk_gib.max(2).to_string(),
                        ]) {
                            field.update(cx, |f, cx| f.set_text(&value, cx));
                        }
                        form.status = Some(status);
                    }
                    Err(error) => form.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn vm_controls(&self, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let title = t("VM resources");
        let mut panel = div().flex().flex_col().gap(px(8.)).p(px(8.));
        let Some(form) = &self.remote.docker.local.vm_settings else {
            return panel.child(control("vm-open".into(), title, title.into(), false, p, cx, |w, _, cx| w.vm_request(Change::Read, cx)));
        };
        panel = panel.child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title));
        if form.task.is_some() {
            return panel.child(t("Working…"));
        }
        if let Some(error) = &form.error {
            panel = panel.child(div().debug_selector(|| "vm-error".into()).text_color(c(p.warning)).child(error.clone()));
        }
        let mut buttons = div().flex().flex_wrap().gap(px(8.));
        if let (Some(status), Some(fields)) = (&form.status, &form.fields) {
            panel = panel
                .child(match &status.running {
                    Some(size) => tf("Shared VM at boot · {} vCPU, {} MiB usable", &[&size.cpus.to_string(), &(size.memory_bytes >> 20).to_string()]),
                    None => t("No shared VM capacity reported").to_owned(),
                })
                .child(tf(
                    "Next VM boot · {} vCPU, {} MiB RAM, {} MiB swap, {} GiB minimum root disk",
                    &[
                        &status.next_boot.cpus.to_string(),
                        &status.next_boot.memory_mib.to_string(),
                        &status.next_boot.swap_mib.to_string(),
                        &status.next_boot.disk_gib.max(2).to_string(),
                    ],
                ));
            for (label, field) in
                [t("Saved vCPU count"), t("Saved memory (MiB)"), t("Swap (MiB, 0 disables)"), t("Minimum root disk (GiB)")].into_iter().zip(fields)
            {
                panel = panel.child(label).child(div().border_1().border_color(c(p.border)).rounded(px(4.)).p(px(4.)).child(field.clone()));
            }
            let previous = status.saved;
            let fields = fields.clone();
            buttons = buttons
                .child(control("vm-apply".into(), t("Apply"), t("Apply").into(), true, p, cx, move |w, _, cx| {
                    let cpus = fields[0].read(cx).text().trim().parse();
                    let memory = fields[1].read(cx).text().trim().parse();
                    let swap = fields[2].read(cx).text().trim().parse();
                    let disk = fields[3].read(cx).text().trim().parse();
                    if let (Ok(cpus), Ok(memory_mib), Ok(swap_mib), Ok(disk_gib)) = (cpus, memory, swap, disk) {
                        w.vm_request(Change::Set(previous, Size { cpus, memory_mib, swap_mib, disk_gib }), cx);
                    } else if let Some(form) = &mut w.remote.docker.local.vm_settings {
                        form.error = Some(t("Enter whole numbers for VM resources.").into());
                        cx.notify();
                    }
                }))
                .child(control("vm-reset".into(), t("Restore defaults"), t("Restore defaults").into(), false, p, cx, move |w, _, cx| {
                    w.vm_request(Change::Reset(previous), cx)
                }));
        }
        panel.child(
            buttons.child(control("vm-refresh".into(), t("Reload"), t("Reload").into(), false, p, cx, |w, _, cx| w.vm_request(Change::Read, cx))).child(
                control("vm-close".into(), t("Close"), t("Close").into(), false, p, cx, |w, _, cx| {
                    w.remote.docker.local.vm_settings = None;
                    cx.notify();
                }),
            ),
        )
    }
}
