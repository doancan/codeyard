use super::*;

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "HTTP")]
    http: u16,
    #[serde(rename = "HTTPS")]
    https: u16,
    #[serde(rename = "CA")]
    ca: String,
    #[serde(rename = "Error")]
    error: String,
}

#[derive(Default)]
pub(super) struct Form {
    pub(super) fields: Option<[Entity<TextField>; 2]>,
    status: Option<Status>,
    error: Option<String>,
    task: Option<gpui::Task<()>>,
}

fn request(ports: Option<[u16; 2]>) -> Result<Status, String> {
    let socket = runtime_socket()?.with_file_name("web.sock");
    let client = Client::builder().no_proxy().unix_socket(socket).timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
    let url = format!("{ENGINE}/domains");
    let req = match ports {
        Some([http, https]) => client.put(url).json(&serde_json::json!({"HTTP":http,"HTTPS":https})),
        None => client.get(url),
    };
    response(req.send())?.json().map_err(|e| e.to_string())
}

impl Workbench {
    fn domain_request(&mut self, ports: Option<[u16; 2]>, cx: &mut Context<Self>) {
        let form = self.remote.docker.local.domains.get_or_insert_with(Default::default);
        if form.task.is_some() {
            return;
        }
        form.error = None;
        form.task = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { request(ports) }).await;
            this.update(cx, |w, cx| {
                let Some(form) = &mut w.remote.docker.local.domains else { return };
                form.task = None;
                match result {
                    Ok(status) => {
                        let values = if status.http == 0 { [80, 443] } else { [status.http, status.https] };
                        let fields = form.fields.get_or_insert_with(|| {
                            [crate::i18n::t("HTTP port"), crate::i18n::t("HTTPS port")].map(|label| cx.new(|cx| TextField::new(label, cx).with_tab_stop()))
                        });
                        for (field, value) in fields.iter().zip(values) {
                            field.update(cx, |f, cx| f.set_text(&value.to_string(), cx));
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

    pub(super) fn domain_controls(&self, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        use crate::i18n::t;
        let title = t("Local domains");
        let mut panel = div().flex().flex_col().gap(px(8.)).p(px(8.));
        let Some(form) = &self.remote.docker.local.domains else {
            return panel.child(control("domains-open".into(), title, title.into(), false, p, cx, |w, _, cx| w.domain_request(None, cx)));
        };
        panel = panel.child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title));
        if form.task.is_some() {
            return panel.child(t("Working…"));
        }
        if let Some(error) = &form.error {
            panel = panel.child(div().debug_selector(|| "domains-error".into()).text_color(c(p.warning)).child(error.clone()));
        }
        let mut buttons = div().flex().flex_wrap().gap(px(8.));
        if let (Some(status), Some(fields)) = (&form.status, &form.fields) {
            if !status.error.is_empty() {
                panel = panel.child(div().text_color(c(p.warning)).child(status.error.clone()));
            }
            let enabled = status.http != 0;
            let state = if enabled { format!("{} · HTTP {} · HTTPS {}", t("Enabled"), status.http, status.https) } else { t("Disabled").to_owned() };
            let selector = if enabled { "domains-enabled" } else { "domains-disabled" };
            panel = panel.child(div().debug_selector(move || selector.into()).child(state));
            let mut inputs = div().flex().flex_wrap().gap(px(12.));
            for (label, field) in [t("HTTP port"), t("HTTPS port")].into_iter().zip(fields) {
                inputs = inputs.child(
                    div()
                        .w(px(120.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(label)
                        .child(div().border_1().border_color(c(p.border)).rounded(px(4.)).p(px(4.)).child(field.clone())),
                );
            }
            panel = panel.child(inputs);
            let fields = fields.clone();
            let apply = t("Apply");
            buttons = buttons.child(control("domains-apply".into(), apply, apply.into(), true, p, cx, move |w, _, cx| {
                let parsed = fields.each_ref().map(|f| f.read(cx).text().trim().parse::<u16>());
                if let [Ok(http), Ok(https)] = parsed
                    && http > 0
                    && https > 0
                    && http != https
                {
                    w.domain_request(Some([http, https]), cx);
                } else if let Some(form) = &mut w.remote.docker.local.domains {
                    form.error = Some(t("Choose two different ports between 1 and 65535.").into());
                    cx.notify();
                }
            }));
            if enabled {
                let disable = t("Disable");
                buttons = buttons.child(control("domains-off".into(), disable, disable.into(), false, p, cx, |w, _, cx| w.domain_request(Some([0, 0]), cx)));
                let copy = t("Copy CA certificate path");
                let ca = status.ca.clone();
                buttons = buttons.child(control("domains-ca".into(), copy, copy.into(), false, p, cx, move |_, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(ca.clone()))
                }));
            }
        } else {
            let retry = t("Retry");
            buttons = buttons.child(control("domains-retry".into(), retry, retry.into(), false, p, cx, |w, _, cx| w.domain_request(None, cx)));
        }
        let close = t("Close");
        panel.child(buttons.child(control("domains-close".into(), close, close.into(), false, p, cx, |w, _, cx| {
            w.remote.docker.local.domains = None;
            cx.notify();
        })))
    }
}
