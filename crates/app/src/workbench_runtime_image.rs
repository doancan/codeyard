use super::*;

pub(super) struct History {
    pub(super) id: String,
    pub(super) steps: Vec<HistoryStep>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct HistoryStep {
    created_by: String,
    comment: String,
    size: u64,
}

pub(super) fn image_link(content: gpui::Div, row: &Row, key: String, cx: &Context<Workbench>) -> AnyElement {
    let name = row.name.clone();
    let el = content
        .id(SharedString::from(key.clone()))
        .debug_selector({
            let key = key.clone();
            move || key.clone()
        })
        .cursor_pointer();
    click_on(el, Control::button(crate::i18n::t("Images"), key, name.clone(), |_, _| {}), cx, move |w, _, _, cx| {
        let local = &mut w.remote.docker.local;
        local.remember();
        local.section = Section::Images;
        local.image = Some(name.clone());
        cx.notify();
    })
    .into_any_element()
}

impl Workbench {
    pub(super) fn runtime_image_view(&self, row: &Row, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let local = &self.remote.docker.local;
        let name = &row.name;
        let back = crate::i18n::t("Images");
        let mut page = div().id("runtime-image-detail").min_w_0().flex_1().overflow_y_scroll().p(px(18.)).flex().flex_col().gap(px(12.));
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(control("image-back".into(), back, back.into(), false, p, cx, |w, _, cx| {
                w.remote.docker.local.remember();
                w.remote.docker.local.image = None;
                cx.notify();
            }))
            .child(icon("chevron-right", 14., p.text_muted))
            .child(div().text_size(px(text::XL.0)).child(name.clone()));
        let mut facts = div().rounded(px(8.)).bg(c(p.surface)).p(px(12.)).flex().flex_col().gap(px(6.));
        for (label, value) in [
            (crate::i18n::t("Image ID"), row.id.clone()),
            (crate::i18n::t("Platform"), row.detail.clone()),
            (crate::i18n::t("Command"), shell_words::join(&row.command)),
            (crate::i18n::t("Working directory"), row.working_dir.clone()),
            (crate::i18n::t("Disk size"), row.allocated_bytes.map(|n| format!("{:.1} MiB", n as f64 / 1048576.)).unwrap_or_default()),
            (crate::i18n::t("Containers"), row.used_by.join(", ")),
        ] {
            if !value.is_empty() {
                facts = facts.child(
                    div().flex().gap(px(8.)).child(div().w(px(112.)).text_color(c(p.text_muted)).child(label)).child(div().min_w_0().flex_1().child(value)),
                );
            }
        }
        page = page.child(header).child(facts);
        if local.pull.status.is_some() {
            page = page.child(self.pull_controls(p, cx));
        }
        if let Some(err) = &local.error {
            page = page.child(div().text_color(c(p.warning)).child(err.clone()));
        }
        if local.working {
            return div().flex_1().min_w_0().flex().child(page.child(crate::i18n::t("Working…")));
        }
        let run = crate::i18n::t("Run image…");
        let mut actions = div().flex().flex_wrap().gap(px(8.)).child(control("image-run".into(), run, run.into(), true, p, cx, {
            let name = name.clone();
            move |w, win, cx| w.open_create_form(&name, win, cx)
        }));
        if !row.bundled && name != "alpine:3.22.8" {
            if name != &row.id && local.pull.task.is_none() {
                let pull = crate::i18n::t("Pull again");
                actions = actions.child(control("image-pull".into(), pull, pull.into(), false, p, cx, {
                    let name = name.clone();
                    let platform = row.detail.clone();
                    move |w, _, cx| w.start_image_pull(name.clone(), platform.clone(), cx)
                }));
            }
            if row.used_by.is_empty() {
                let remove = crate::i18n::t("Remove image");
                let name = name.clone();
                let id = row.id.clone();
                actions = actions.child(control("image-remove".into(), remove, remove.into(), false, p, cx, move |_, win, cx| {
                    let answer = crate::questions::file_batch(remove, &name, remove, true).ask(win, cx);
                    let request = Request::RemoveImage(name.clone(), id.clone());
                    cx.spawn(async move |this, cx| {
                        if answer.await == Some(0) {
                            this.update(cx, |w, cx| w.local_request(request, cx)).ok();
                        }
                    })
                    .detach();
                }));
            }
        }
        let mut counts =
            local.inventory.iter().flat_map(|data| &data.builds).filter(|build| build.image_id == row.id).filter_map(|build| build.base_layer_count);
        let base_layers = counts.next().filter(|first| counts.all(|n| n == *first));
        page = page.child(actions).child(self.runtime_scan_view(&row.id, crate::i18n::t("Images"), base_layers, p, cx));
        let label = crate::i18n::t("Image history");
        if let Some(history) = local.image_history.as_ref().filter(|h| h.id == row.id) {
            let mut list = div().debug_selector(|| "image-history-result".into()).flex().flex_col().gap(px(6.)).child(label);
            if history.steps.is_empty() {
                list = list.child(crate::i18n::t("This image has no recorded history."));
            }
            for step in &history.steps {
                let mut description = div().min_w_0().flex_1().flex().flex_col();
                if !step.created_by.is_empty() {
                    description = description.child(step.created_by.clone());
                }
                if !step.comment.is_empty() {
                    description = description.child(div().text_color(c(p.text_muted)).child(step.comment.clone()));
                }
                list = list.child(div().flex().gap(px(8.)).child(description).child(crate::http_client::human_size(step.size)));
            }
            page = page.child(list);
        } else {
            let id = row.id.clone();
            page = page.child(control("image-history".into(), label, label.into(), false, p, cx, move |w, _, cx| {
                w.local_request(Request::ImageHistory(id.clone()), cx)
            }));
        }
        div().flex_1().min_w_0().flex().child(page)
    }
}
