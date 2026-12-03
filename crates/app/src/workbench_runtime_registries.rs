use super::*;

#[derive(Clone, serde::Serialize, Deserialize)]
struct Settings {
    #[serde(rename = "registry-mirrors")]
    mirrors: Vec<String>,
    #[serde(rename = "insecure-registries")]
    insecure: Vec<String>,
}

#[derive(Default)]
pub(super) struct Form {
    pub(super) fields: Option<[Entity<TextField>; 2]>,
    saved: Option<Settings>,
    error: Option<String>,
    task: Option<gpui::Task<()>>,
}

fn request(change: Option<(Settings, Settings)>) -> Result<Settings, String> {
    let socket = runtime_socket()?.with_file_name("web.sock");
    let client = Client::builder().no_proxy().unix_socket(socket).timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
    let url = format!("{ENGINE}/registries");
    let req = match change {
        Some((previous, settings)) => client.put(url).json(&serde_json::json!({"previous":previous,"settings":settings})),
        None => client.get(url),
    };
    response(req.send())?.json().map_err(|e| e.to_string())
}

impl Workbench {
    fn registry_request(&mut self, change: Option<(Settings, Settings)>, cx: &mut Context<Self>) {
        let form = self.remote.docker.local.registries.get_or_insert_with(Default::default);
        if form.task.is_some() {
            return;
        }
        form.error = None;
        form.task = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { request(change) }).await;
            this.update(cx, |w, cx| {
                let Some(form) = &mut w.remote.docker.local.registries else { return };
                form.task = None;
                match result {
                    Ok(settings) => {
                        let fields = form.fields.get_or_insert_with(|| {
                            ["https://cache.example.org", "registry.lan:5000, 10.0.0.0/8"].map(|hint| cx.new(|cx| TextField::new(hint, cx).with_tab_stop()))
                        });
                        for (field, list) in fields.iter().zip([&settings.mirrors, &settings.insecure]) {
                            field.update(cx, |f, cx| f.set_text(&list.join(", "), cx));
                        }
                        form.saved = Some(settings);
                    }
                    Err(error) => form.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn registry_controls(&self, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        use crate::i18n::t;
        let title = t("Registry settings");
        let mut panel = div().flex().flex_col().gap(px(8.)).p(px(8.));
        let Some(form) = &self.remote.docker.local.registries else {
            return panel.child(control("registries-open".into(), title, title.into(), false, p, cx, |w, _, cx| w.registry_request(None, cx)));
        };
        panel = panel.child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title));
        if form.task.is_some() {
            return panel.child(t("Working…"));
        }
        if let Some(error) = &form.error {
            panel = panel.child(div().debug_selector(|| "registries-error".into()).text_color(c(p.warning)).child(error.clone()));
        }
        let mut buttons = div().flex().flex_wrap().gap(px(8.));
        if let (Some(previous), Some(fields)) = (&form.saved, &form.fields) {
            for (label, field) in [t("Registry mirrors (in order)"), t("Registries allowed to use unverified TLS or HTTP")].into_iter().zip(fields) {
                panel = panel.child(label).child(div().border_1().border_color(c(p.border)).rounded(px(4.)).p(px(4.)).child(field.clone()));
            }
            panel = panel.child(t("Separate entries with commas."));
            let previous = previous.clone();
            let fields = fields.clone();
            let apply = t("Apply");
            buttons = buttons.child(control("registries-apply".into(), apply, apply.into(), true, p, cx, move |w, _, cx| {
                let [mirrors, insecure] =
                    fields.each_ref().map(|f| f.read(cx).text().split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned).collect());
                w.registry_request(Some((previous.clone(), Settings { mirrors, insecure })), cx);
            }));
        } else {
            let retry = t("Retry");
            buttons = buttons.child(control("registries-retry".into(), retry, retry.into(), false, p, cx, |w, _, cx| w.registry_request(None, cx)));
        }
        let close = t("Close");
        panel.child(buttons.child(control("registries-close".into(), close, close.into(), false, p, cx, |w, _, cx| {
            w.remote.docker.local.registries = None;
            cx.notify();
        })))
    }
}
