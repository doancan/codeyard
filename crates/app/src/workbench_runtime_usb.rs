use super::*;

#[derive(Default)]
pub(super) struct Panel {
    pub(super) devices: Option<Vec<Device>>,
    selected: Option<String>,
    error: Option<String>,
    scan: Option<gpui::Task<()>>,
}

#[derive(Deserialize, Clone)]
pub(super) struct Device {
    pub(super) id: String,
    name: String,
    #[serde(rename = "vendorID")]
    vendor: String,
    #[serde(rename = "productID")]
    product: String,
    #[serde(default)]
    attachable: bool,
}

fn devices() -> Result<Vec<Device>, String> {
    let output =
        std::process::Command::new(host::codeyard_runtime_helper("codeyard-runtime")).args(["usb", "list", "--json"]).output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

impl Workbench {
    pub(super) fn read_usb_devices(&mut self, cx: &mut Context<Self>) {
        let panel = &mut self.remote.docker.local.usb;
        if panel.scan.is_some() {
            return;
        }
        let work = cx.background_executor().spawn(async { devices() });
        panel.scan = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |w, cx| {
                let panel = &mut w.remote.docker.local.usb;
                match result {
                    Ok(rows) => {
                        panel.devices = Some(rows);
                        panel.error = None;
                    }
                    Err(err) => {
                        panel.error = Some(err);
                        panel.devices = None;
                    }
                }
                panel.scan = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn usb_view(&self, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let local = &self.remote.docker.local;
        let panel = &local.usb;
        let mut page = div().flex().flex_col().gap(px(8.));
        let refresh = crate::i18n::t("Refresh devices");
        page = page.child(control("usb-refresh".into(), refresh, refresh.into(), false, p, cx, |w, _, cx| w.read_usb_devices(cx)));
        if let Some(err) = &panel.error {
            return page.child(div().text_color(c(p.warning)).child(err.clone()));
        }
        let Some(devices) = &panel.devices else {
            return page.child(crate::i18n::t("Loading…"));
        };
        let containers = local.inventory.as_ref().map(|data| data.containers.as_slice()).unwrap_or_default();
        // A peripheral may have been unplugged while its QEMU device is still
        // assigned. Keep the detach action reachable in that case.
        let missing = containers.iter().flat_map(|row| &row.usb_ports).filter(|port| !devices.iter().any(|device| &device.id == *port)).map(|port| Device {
            id: port.clone(),
            name: crate::i18n::t("Disconnected USB device").into(),
            vendor: String::new(),
            product: String::new(),
            attachable: false,
        });
        let mut devices = devices.iter().cloned().chain(missing);
        let query = self.remote.docker.monitor.browser.query.trim().to_lowercase();
        let mut count = 0;
        for device in &mut devices {
            let owner = containers.iter().find(|c| c.usb_ports.contains(&device.id));
            let details = if device.vendor.is_empty() { device.id.clone() } else { format!("{} · {}:{}", device.id, device.vendor, device.product) };
            if !format!("{} {} {}", device.name, details, owner.map_or("", |r| &r.name)).to_lowercase().contains(&query) {
                continue;
            }
            count += 1;
            let port = device.id.clone();
            let key = format!("usb-device-{port}");
            let mut row = div()
                .debug_selector(move || key.clone())
                .border_b_1()
                .border_color(c(p.border))
                .py(px(8.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(if device.name.is_empty() {
                    crate::i18n::t("USB device").to_owned()
                } else {
                    device.name.clone()
                }))
                .child(div().text_color(c(p.text_muted)).child(details));
            if let Some(owner) = owner {
                row = row.child(owner.name.clone());
                if !local.working {
                    let label = crate::i18n::t("Detach device");
                    let id = owner.id.clone();
                    row = row.child(control(format!("usb-detach-{port}"), label, label.into(), false, p, cx, move |w, _, cx| {
                        w.local_request(Request::Usb { id: id.clone(), port: port.clone(), attach: false }, cx)
                    }));
                }
            } else if device.attachable && !local.working && containers.iter().any(|r| r.usb_target) {
                if panel.selected.as_ref() == Some(&port) {
                    for target in containers.iter().filter(|r| r.usb_target) {
                        let id = target.id.clone();
                        let port = port.clone();
                        let label = crate::i18n::tf("Attach to {}", &[&target.name]);
                        row = row.child(div().flex().items_center().gap(px(8.)).child(target.name.clone()).child(control(
                            format!("usb-attach-{port}-{id}"),
                            crate::i18n::t("Attach"),
                            label,
                            false,
                            p,
                            cx,
                            move |w, _, cx| {
                                w.remote.docker.local.usb.selected = None;
                                w.local_request(Request::Usb { id: id.clone(), port: port.clone(), attach: true }, cx)
                            },
                        )));
                    }
                } else {
                    let label = crate::i18n::t("Attach device…");
                    row = row.child(control(format!("usb-select-{port}"), label, label.into(), false, p, cx, move |w, _, cx| {
                        w.remote.docker.local.usb.selected = Some(port.clone());
                        cx.notify();
                    }));
                }
            }
            page = page.child(row);
        }
        if count == 0 {
            page = page.child(if query.is_empty() { crate::i18n::t("No USB devices") } else { crate::i18n::t("No matches") });
        }
        page
    }
}
