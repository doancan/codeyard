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

#[derive(Deserialize)]
struct DnsStatus {
    #[serde(rename = "Port")]
    port: u16,
    #[serde(rename = "Error")]
    error: String,
    #[serde(rename = "AliasCA")]
    ca: String,
}

#[derive(Clone, Copy)]
enum Change {
    Load,
    Router([u16; 2]),
    Dns(u16),
    #[cfg(target_os = "macos")]
    Trust {
        zone: &'static str,
        install: bool,
    },
}

#[derive(Default)]
pub(super) struct Form {
    pub(super) fields: Option<[Entity<TextField>; 2]>,
    status: Option<Status>,
    dns: Option<DnsStatus>,
    pub(super) dns_field: Option<Entity<TextField>>,
    error: Option<String>,
    notice: Option<String>,
    task: Option<gpui::Task<()>>,
}

fn domain_client() -> Result<Client, String> {
    let socket = runtime_socket()?.with_file_name("web.sock");
    Client::builder().no_proxy().unix_socket(socket).timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())
}

fn router_status(client: &Client, change: Change) -> Result<Status, String> {
    let url = format!("{ENGINE}/domains");
    let req = match change {
        Change::Router([http, https]) => client.put(url).json(&serde_json::json!({"HTTP":http,"HTTPS":https})),
        _ => client.get(url),
    };
    response(req.send())?.json().map_err(|e| e.to_string())
}

fn dns_status(client: &Client, change: Change) -> Result<DnsStatus, String> {
    let url = format!("{ENGINE}/domains/dns");
    let req = match change {
        Change::Dns(port) => client.put(url).json(&port),
        _ => client.get(url),
    };
    response(req.send())?.json().map_err(|e| e.to_string())
}

impl Workbench {
    fn domain_request(&mut self, change: Change, cx: &mut Context<Self>) {
        let form = self.remote.docker.local.domains.get_or_insert_with(Default::default);
        if form.task.is_some() {
            return;
        }
        form.error = None;
        form.notice = None;
        form.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    #[cfg(target_os = "macos")]
                    if let Change::Trust { zone, install } = change {
                        let output = std::process::Command::new(host::codeyard_runtime_helper("codeyard-runtime-engine"))
                            .args(["domains", if install { "trust" } else { "untrust" }, zone])
                            .output()
                            .map_err(|e| e.to_string())?;
                        if !output.status.success() {
                            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
                        }
                        return Ok((None, None));
                    }
                    let client = domain_client()?;
                    Ok::<_, String>((
                        (!matches!(change, Change::Dns(_))).then(|| router_status(&client, change)),
                        (!matches!(change, Change::Router(_))).then(|| dns_status(&client, change)),
                    ))
                })
                .await;
            this.update(cx, |w, cx| {
                let Some(form) = &mut w.remote.docker.local.domains else { return };
                form.task = None;
                let (router, dns) = match result {
                    Ok(statuses) => statuses,
                    Err(error) => {
                        form.error = Some(error);
                        cx.notify();
                        return;
                    }
                };
                #[cfg(target_os = "macos")]
                if let Change::Trust { zone, install } = change {
                    let message = if install { crate::i18n::t("HTTPS trust added") } else { crate::i18n::t("HTTPS trust removed") };
                    form.notice = Some(format!("{zone} · {message}"));
                }
                if let Some(result) = router {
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
                }
                if let Some(result) = dns {
                    match result {
                        Ok(status) => {
                            let field = form.dns_field.get_or_insert_with(|| cx.new(|cx| TextField::new(crate::i18n::t("DNS port"), cx).with_tab_stop()));
                            let port = if status.port == 0 { 1053 } else { status.port };
                            field.update(cx, |f, cx| f.set_text(&port.to_string(), cx));
                            form.dns = Some(status);
                        }
                        Err(error) => form.error = Some(error),
                    }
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
            return panel.child(control("domains-open".into(), title, title.into(), false, p, cx, |w, _, cx| w.domain_request(Change::Load, cx)));
        };
        panel = panel.child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title));
        if form.task.is_some() {
            return panel.child(t("Working…"));
        }
        if let Some(error) = &form.error {
            panel = panel.child(div().debug_selector(|| "domains-error".into()).text_color(c(p.warning)).child(error.clone()));
        }
        if let Some(notice) = &form.notice {
            panel = panel.child(div().debug_selector(|| "domains-trust-success".into()).child(notice.clone()));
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
                    w.domain_request(Change::Router([http, https]), cx);
                } else if let Some(form) = &mut w.remote.docker.local.domains {
                    form.error = Some(t("Choose two different ports between 1 and 65535.").into());
                    cx.notify();
                }
            }));
            if enabled {
                let disable = t("Disable");
                buttons = buttons
                    .child(control("domains-off".into(), disable, disable.into(), false, p, cx, |w, _, cx| w.domain_request(Change::Router([0, 0]), cx)));
                let copy = t("Copy CA certificate path");
                let ca = status.ca.clone();
                buttons = buttons.child(control("domains-ca".into(), copy, copy.into(), false, p, cx, move |_, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(ca.clone()))
                }));
            }
            #[cfg(target_os = "macos")]
            {
                buttons = trust_controls(buttons, "localhost", enabled, p, cx);
            }
        } else {
            let retry = t("Retry");
            buttons = buttons.child(control("domains-retry".into(), retry, retry.into(), false, p, cx, |w, _, cx| w.domain_request(Change::Load, cx)));
        }
        panel = panel.child(buttons);
        if let (Some(dns), Some(field)) = (&form.dns, &form.dns_field) {
            let active = dns.port != 0;
            let state = if active { format!("DNS · {}", dns.port) } else { t("DNS disabled").to_owned() };
            let selector = if active { "domains-dns-enabled" } else { "domains-dns-disabled" };
            panel = panel.child(div().debug_selector(move || selector.into()).child(state));
            if !dns.error.is_empty() {
                panel = panel.child(div().text_color(c(p.warning)).child(dns.error.clone()));
            }
            panel = panel.child(t("DNS port")).child(div().w(px(120.)).border_1().border_color(c(p.border)).rounded(px(4.)).p(px(4.)).child(field.clone()));
            let field = field.clone();
            let apply = t("Apply DNS port");
            let mut controls =
                div().flex().flex_wrap().gap(px(8.)).child(control("domains-dns-apply".into(), apply, apply.into(), true, p, cx, move |w, _, cx| {
                    if let Ok(port @ 1..) = field.read(cx).text().trim().parse::<u16>() {
                        w.domain_request(Change::Dns(port), cx);
                    } else if let Some(form) = &mut w.remote.docker.local.domains {
                        form.error = Some(t("Choose a DNS port between 1 and 65535.").into());
                        cx.notify();
                    }
                }));
            if active {
                let off = t("Disable DNS");
                controls = controls.child(control("domains-dns-off".into(), off, off.into(), false, p, cx, |w, _, cx| w.domain_request(Change::Dns(0), cx)));
                let copy = t("Copy .codeyard.local CA path");
                let ca = dns.ca.clone();
                controls = controls.child(control("domains-dns-ca".into(), copy, copy.into(), false, p, cx, move |_, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(ca.clone()))
                }));
            }
            #[cfg(target_os = "macos")]
            {
                controls = trust_controls(controls, "codeyard.local", active, p, cx);
            }
            panel = panel.child(controls);
        }
        let close = t("Close");
        panel.child(control("domains-close".into(), close, close.into(), false, p, cx, |w, _, cx| {
            w.remote.docker.local.domains = None;
            cx.notify();
        }))
    }
}

#[cfg(target_os = "macos")]
fn trust_controls(mut row: gpui::Div, zone: &'static str, enabled: bool, p: &Palette, cx: &Context<Workbench>) -> gpui::Div {
    use crate::i18n::t;
    for (install, label) in [(true, t("Trust HTTPS certificate")), (false, t("Remove HTTPS trust"))] {
        if install && !enabled {
            continue;
        }
        let action = if install { "trust" } else { "untrust" };
        row = row.child(control(format!("domains-{action}-{zone}"), label, format!("{zone} · {label}"), false, p, cx, move |w, _, cx| {
            w.domain_request(Change::Trust { zone, install }, cx);
        }));
    }
    row
}
