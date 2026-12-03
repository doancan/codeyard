use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Build {
    #[serde(rename = "ID")]
    pub(super) id: String,
    builder: String,
    layers: Option<Vec<Layer>>,
    pub(super) base_layer_count: Option<usize>,
    #[serde(default)]
    has_log: bool,
    dockerfile: String,
    platform: String,
    pub(super) state: String,
    pub(super) tags: Option<Vec<String>>,
    finished: String,
    duration_ms: u64,
    #[serde(default, rename = "ImageID")]
    pub(super) image_id: String,
    #[serde(default)]
    error: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Layer {
    digest: String,
    size: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Log {
    pub(super) output: String,
    truncated: bool,
}

pub(super) fn history(workbench: &Workbench, data: &Inventory, query: &str, p: &Palette, cx: &Context<Workbench>) -> gpui::Div {
    let mut page = div().flex().flex_col().gap(px(8.));
    if data.default_builder.is_some() || data.builder_setting_error.is_some() {
        let mut choices = div().flex().items_center().flex_wrap().gap(px(8.)).child(crate::i18n::t("Default CLI builder"));
        for (name, label) in [("native", "Native"), ("buildkit", "BuildKit")] {
            let selected = data.default_builder.as_deref() == Some(name);
            let key = format!("builder-{name}");
            let button = super::super::container_monitor_glue::button(SharedString::from(key.clone()), label, p)
                .when(selected, |d| d.bg(c(0x0d6efd)).text_color(c(0xffffff)))
                .debug_selector({
                    let key = key.clone();
                    move || key.clone()
                });
            let action = Control::button(crate::i18n::t("Builds"), key, label, |_, _| {}).toggled(selected);
            choices = choices.child(click_on(button, action, cx, move |w, _, _, cx| w.local_request(Request::SetBuilder(name), cx)));
        }
        page = page.child(choices);
        if let Some(error) = &data.builder_setting_error {
            page = page.child(div().text_color(c(p.warning)).child(error.clone()));
        }
    }
    if let Some(error) = &data.build_history_error {
        return page.child(div().text_color(c(p.warning)).child(error.clone()));
    }
    let query = query.trim().to_lowercase();
    let mut count = 0;
    for build in &data.builds {
        let name = build.tags.as_deref().unwrap_or_default().join(", ");
        let state = match build.state.as_str() {
            "succeeded" => crate::i18n::t("Succeeded"),
            "failed" => crate::i18n::t("Failed"),
            "cancelled" => crate::i18n::t("Cancelled"),
            state => state,
        };
        if ![&name, &build.id, &build.image_id, &build.dockerfile, &build.platform, &build.builder, state, &build.error]
            .iter()
            .any(|s| s.to_lowercase().contains(&query))
        {
            continue;
        }
        count += 1;
        let title = if name.is_empty() { build.dockerfile.clone() } else { name };
        let key = format!("build-record-{}", build.id);
        let finished = build.finished.split('.').next().unwrap_or(&build.finished).trim_end_matches('Z').replace('T', " ");
        let mut row = div()
            .debug_selector(move || key.clone())
            .p(px(10.))
            .border_b_1()
            .border_color(c(p.border))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title.clone()))
                    .child(div().text_color(c(if build.state == "failed" { p.warning } else { p.text_muted })).child(state.to_owned())),
            )
            .child(div().text_color(c(p.text_muted)).child(format!(
                "{} · {} · {} · {finished} UTC · {:.1} s",
                build.builder,
                build.platform,
                build.dockerfile,
                build.duration_ms as f64 / 1000.0
            )));
        let output = data.images.iter().find(|image| image.id == build.image_id);
        if !build.image_id.is_empty() {
            if let Some(image) = output {
                row = row.child(image_detail::image_link(
                    div().text_color(c(p.accent)).child(build.image_id.clone()),
                    image,
                    format!("build-image-{}", build.id),
                    cx,
                ));
            } else {
                row = row.child(build.image_id.clone());
            }
        }
        if !build.error.is_empty() {
            row = row.child(div().text_color(c(p.warning)).child(build.error.clone()));
        }
        if let Some(layers) = &build.layers {
            let expanded = workbench.remote.docker.local.build_layers.as_ref() == Some(&build.id);
            let id = build.id.clone();
            let label = crate::i18n::t("Image layers");
            row = row.child(control(format!("build-layers-{id}"), label, format!("{label} · {title}"), expanded, p, cx, move |w, _, cx| {
                w.remote.docker.local.build_layers = (!expanded).then(|| id.clone());
                cx.notify();
            }));
            if expanded {
                if layers.is_empty() {
                    row = row.child(crate::i18n::t("This image has no filesystem layers."));
                }
                for (index, layer) in layers.iter().enumerate() {
                    let mut text = format!("{} · {} B · {}", index + 1, layer.size, layer.digest);
                    if let Some(count) = build.base_layer_count.filter(|&n| n <= layers.len()) {
                        let origin = if index < count { crate::i18n::t("From the base image") } else { crate::i18n::t("Added by this build") };
                        text = format!("{origin} · {text}");
                    }
                    row = row.child(div().relative().child(text.clone()).child(crate::a11y_controls::said(
                        crate::i18n::t("Builds"),
                        format!("layer-{}-{index}", build.id),
                        accesskit::Role::Label,
                        text,
                    )));
                }
            }
        }
        if build.has_log {
            let log = workbench.remote.docker.local.build_log.as_ref().filter(|(id, _)| id == &build.id);
            let expanded = log.is_some();
            let id = build.id.clone();
            let label = crate::i18n::t("Steps and logs");
            row = row.child(control(format!("build-log-{id}"), label, format!("{label} · {title}"), expanded, p, cx, move |w, _, cx| {
                if expanded {
                    w.remote.docker.local.build_log = None;
                    cx.notify();
                } else {
                    w.local_request(Request::BuildLog(id.clone()), cx);
                }
            }));
            if let Some((_, log)) = log {
                if log.truncated {
                    row = row.child(crate::i18n::t("Showing the last 128 KiB of build output."));
                }
                row = row.child(div().debug_selector(|| "build-log-output".into()).child(log.output.clone()));
            }
        }
        let expanded = workbench.remote.docker.local.build_security.as_ref() == Some(&build.id);
        let id = build.id.clone();
        let image_id = output.map(|image| image.id.clone());
        let label = crate::i18n::t("Security");
        row = row.child(control(format!("build-security-{id}"), label, format!("{label} · {title}"), expanded, p, cx, move |w, _, cx| {
            w.remote.docker.local.build_security = if expanded { None } else { Some(id.clone()) };
            cx.notify();
            if !expanded && let Some(image_id) = &image_id {
                w.load_scan(image_id.clone(), scan::ScanRequest::Latest, cx);
            }
        }));
        if expanded {
            if build.image_id.is_empty() {
                row = row.child(div().debug_selector(|| "build-without-output".to_owned()).child(crate::i18n::t("This build produced no image to scan.")));
            } else if output.is_some() {
                row = row.child(workbench.runtime_scan_view(&build.image_id, crate::i18n::t("Builds"), build.base_layer_count, p, cx));
            } else {
                row = row.child(
                    div().debug_selector(|| "build-output-removed".to_owned()).child(crate::i18n::t("The output image is no longer in the local store.")),
                );
            }
        }
        page = page.child(row);
    }
    if count == 0 {
        page = page.child(if query.is_empty() { crate::i18n::t("No builds yet.") } else { crate::i18n::t("No matches") });
    }
    page
}
