//! Local runtime inventory. Opening the page only reads from the private engine socket.
use super::*;
use crate::a11y_controls::{Control, click_on};
use reqwest::blocking::Client;
use serde::Deserialize;
use std::io::Read;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Containers,
    Compose,
    Images,
    Volumes,
    Networks,
}

impl Section {
    fn label(self) -> &'static str {
        match self {
            Self::Containers => crate::i18n::t("Containers"),
            Self::Compose => "Compose",
            Self::Images => crate::i18n::t("Images"),
            Self::Volumes => crate::i18n::t("Volumes"),
            Self::Networks => crate::i18n::t("Networks"),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Inventory {
    containers: Vec<Row>,
    images: Vec<Row>,
    volumes: Vec<Row>,
    networks: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Row {
    #[serde(rename = "ID")]
    id: String,
    name: String,
    detail: String,
    state: String,
    project: String,
    #[serde(default)]
    ports: Vec<String>,
}

#[derive(Default)]
pub struct Local {
    inventory: Option<Inventory>,
    checked: bool,
    section: Section,
    navigation: u64,
    linked_container: Option<String>,
    logs: Option<(String, String)>,
    error: Option<String>,
    working: bool,
    task: Option<gpui::Task<()>>,
    timer: Option<gpui::Task<()>>,
}

pub(super) enum Request {
    Refresh,
    Boot,
    Create(Vec<String>),
    Start(String),
    Stop(String),
    Logs(String),
}

const ENGINE: &str = "http://localhost";

fn response(result: reqwest::Result<reqwest::blocking::Response>) -> Result<reqwest::blocking::Response, String> {
    let res = result.map_err(|e| e.to_string())?;
    if res.status().is_success() || res.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(res);
    }
    let status = res.status();
    let detail = res.json::<serde_json::Value>().ok().and_then(|v| v["message"].as_str().map(String::from)).unwrap_or_default();
    Err(format!("{status} {detail}"))
}

fn recent_logs(mut stream: impl Read) -> Result<String, String> {
    let mut recent = std::collections::VecDeque::new();
    let mut header = [0u8; 8];
    let mut bytes = [0u8; 8192];
    while stream.read(&mut header[..1]).map_err(|e| e.to_string())? != 0 {
        stream.read_exact(&mut header[1..]).map_err(|e| e.to_string())?;
        let mut remaining = u32::from_be_bytes(header[4..].try_into().unwrap()) as usize;
        while remaining > 0 {
            let count = remaining.min(bytes.len());
            stream.read_exact(&mut bytes[..count]).map_err(|e| e.to_string())?;
            recent.extend(&bytes[..count]);
            recent.drain(..recent.len().saturating_sub(65536));
            remaining -= count;
        }
    }
    Ok(crate::container_logs::clean(&String::from_utf8_lossy(recent.make_contiguous())))
}

type Snapshot = (Option<Inventory>, Option<(String, String)>);

fn request(action: Request) -> Result<Snapshot, String> {
    let root = std::env::var_os("CODEYARD_RUNTIME_STORE")
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::data_dir().map(|p| p.join("Codeyard/runtime")))
        .ok_or("Missing runtime directory")?;
    let socket = root.join("docker.sock");
    if matches!(action, Request::Boot | Request::Create(_)) {
        let helper = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("codeyard-runtime-engine");
        let out = std::process::Command::new(helper).arg("start").output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
    }
    if matches!(action, Request::Refresh) && !socket.try_exists().map_err(|e| e.to_string())? {
        return Ok((None, None));
    }
    let client = Client::builder().no_proxy().unix_socket(socket).timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
    let mut logs = None;
    match action {
        Request::Refresh | Request::Boot => {}
        Request::Start(id) => {
            response(client.post(format!("{ENGINE}/containers/{id}/start")).send())?;
        }
        Request::Stop(id) => {
            response(client.post(format!("{ENGINE}/containers/{id}/stop")).send())?;
        }
        Request::Logs(id) => {
            let res = response(client.get(format!("{ENGINE}/containers/{id}/logs?stdout=1&stderr=1")).send())?;
            logs = Some((id, recent_logs(res)?));
        }
        Request::Create(args) => {
            let (image, cmd) = args.split_first().ok_or("Missing image name")?;
            let body = serde_json::json!({"Image":image,"Cmd":cmd});
            let create = || client.post(format!("{ENGINE}/containers/create")).json(&body).send();
            let mut res = create().map_err(|e| e.to_string())?;
            if res.status() == reqwest::StatusCode::NOT_FOUND {
                response(client.post(format!("{ENGINE}/images/create")).query(&[("fromImage", image)]).timeout(Duration::from_secs(300)).send())?;
                res = create().map_err(|e| e.to_string())?;
            }
            let created = response(Ok(res))?.json::<serde_json::Value>().map_err(|e| e.to_string())?;
            let id = created["Id"].as_str().ok_or("Missing container ID")?;
            response(client.post(format!("{ENGINE}/containers/{id}/start")).send())?;
        }
    }
    let data = response(client.get(format!("{ENGINE}/codeyard/inventory")).send())?.json().map_err(|e| e.to_string())?;
    Ok((Some(data), logs))
}

fn control(
    id: String,
    label: &'static str,
    accessible: String,
    active: bool,
    p: &Palette,
    cx: &Context<Workbench>,
    act: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let el = super::container_monitor_glue::button(SharedString::from(id.clone()), label, p)
        .when(active, |d| d.bg(c(p.surface_active)).text_color(c(p.accent)))
        .debug_selector({
            let id = id.clone();
            move || id.clone()
        });
    click_on(el, Control::button(crate::i18n::t("Containers"), id, accessible, |_, _| {}), cx, move |w, _, window, cx| act(w, window, cx))
}

impl Workbench {
    pub(crate) fn open_runtime_link(&mut self, id: &str, cx: &mut Context<Self>) {
        let local = &mut self.remote.docker.local;
        local.navigation += 1;
        local.logs = None;
        local.section = Section::Containers;
        local.linked_container = (!id.is_empty()).then(|| id.to_owned());
        self.show_containers(cx);
    }

    pub(crate) fn local_runtime_page(&self) -> bool {
        !self.remote.host.is_remote() && self.remote.docker.monitor.host.is_none() && matches!(self.remote.conn, Conn::Local)
    }

    pub(super) fn local_request(&mut self, action: Request, cx: &mut Context<Self>) {
        if !cx.global::<Settings>().docker_enabled || !self.local_runtime_page() || self.remote.docker.local.working {
            return;
        }
        let local = &mut self.remote.docker.local;
        local.timer = None;
        let refresh = matches!(action, Request::Refresh);
        let creating = matches!(action, Request::Create(_));
        let navigation = local.navigation;
        local.working = !refresh;
        let work = cx.background_executor().spawn(async move { request(action) });
        local.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let local = &mut this.remote.docker.local;
                local.working = false;
                local.checked = true;
                match result {
                    Ok((inventory, logs)) => {
                        local.inventory = inventory;
                        if (!refresh && local.navigation == navigation) || local.inventory.is_none() {
                            local.logs = logs;
                        }
                        if local.logs.as_ref().is_some_and(|(id, _)| !local.inventory.as_ref().is_some_and(|i| i.containers.iter().any(|r| &r.id == id))) {
                            local.logs = None;
                        }
                        if creating {
                            local.section = Section::Containers;
                        }
                        local.error = None;
                    }
                    Err(e) => local.error = Some(e),
                }
                if let Some(id) = local.linked_container.take()
                    && let Some(row) = local.inventory.as_ref().and_then(|inventory| inventory.containers.iter().find(|r| r.id == id))
                {
                    local.section = if row.project.is_empty() { Section::Containers } else { Section::Compose };
                    this.local_request(Request::Logs(id), cx);
                    return;
                }
                local.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(4)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.tabs.page_active && matches!(this.tabs.page, Some(Page::Containers)) {
                            this.local_request(Request::Refresh, cx);
                        }
                    });
                }));
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn local_container_view(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let local = &self.remote.docker.local;
        let online = local.inventory.is_some();
        let section = local.section;
        let status = if local.working {
            crate::i18n::t("Working…")
        } else if local.error.is_some() {
            crate::i18n::t("Check runtime")
        } else if online {
            crate::i18n::t("Running")
        } else if local.checked {
            crate::i18n::t("Stopped")
        } else {
            crate::i18n::t("Loading…")
        };
        let mut head = div().flex().flex_wrap().items_center().gap(px(8.)).child(
            div()
                .flex_1()
                .min_w(px(160.))
                .child(div().text_size(px(text::XL.0)).font_weight(gpui::FontWeight::SEMIBOLD).child("Codeyard Runtime")) // i18n-keep: product name
                .child(div().text_size(px(text::XS.0)).text_color(c(if online { p.success } else { p.text_muted })).child(status)),
        );
        if !local.working {
            if section == Section::Compose {
                let label = crate::i18n::t("Start Compose Project");
                head = head.child(control("runtime-compose-up".into(), label, label.into(), true, p, cx, |w, win, cx| w.run_container_tool(7, win, cx)));
            } else {
                let label = crate::i18n::t("Run image…");
                head = head.child(control("runtime-run".into(), label, label.into(), true, p, cx, |w, window, cx| {
                    w.show_input(InputPurpose::LocalRuntimeImage, crate::i18n::t("Run"), crate::i18n::t("Image and command"), "alpine echo hello", window, cx);
                }));
            }
            if !online && local.checked {
                let label = crate::i18n::t("Start runtime");
                head = head.child(control("runtime-boot".into(), label, label.into(), false, p, cx, |w, _, cx| w.local_request(Request::Boot, cx)));
            }
        }
        let label = crate::i18n::t("Container actions…");
        head = head.child(control("container-tools".into(), label, label.into(), false, p, cx, |w, win, cx| w.open_container_tools(win, cx)));
        let mut tabs = div().flex().flex_wrap().gap(px(4.));
        for tab in [Section::Containers, Section::Compose, Section::Images, Section::Volumes, Section::Networks] {
            let key = format!("runtime-tab-{}", tab as usize);
            let count = local.inventory.as_ref().map(|i| match tab {
                Section::Containers => i.containers.iter().filter(|c| c.project.is_empty()).count(),
                Section::Compose => i.containers.iter().filter(|c| !c.project.is_empty()).map(|c| &c.project).collect::<std::collections::HashSet<_>>().len(),
                Section::Images => i.images.len(),
                Section::Volumes => i.volumes.len(),
                Section::Networks => i.networks.len(),
            });
            let el = div()
                .id(SharedString::from(key.clone()))
                .debug_selector({
                    let k = key.clone();
                    move || k.clone()
                })
                .cursor_pointer()
                .px(px(9.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .border_b_2()
                .border_color(c(if section == tab { p.accent } else { p.border }))
                .text_color(c(if section == tab { p.text } else { p.text_muted }))
                .text_size(px(text::SM.0))
                .hover(|s| s.bg(c(p.surface_hover)))
                .child(tab.label())
                .when_some(count, |d, n| d.child(div().text_size(px(text::XS.0)).child(n.to_string())));
            tabs = tabs.child(click_on(
                el,
                Control::button(crate::i18n::t("Containers"), key, tab.label().to_string(), |_, _| {}).selected(tab == section),
                cx,
                move |w, _, _, cx| {
                    w.remote.docker.local.section = tab;
                    w.remote.docker.local.navigation += 1;
                    w.remote.docker.local.logs = None;
                    cx.notify();
                },
            ));
        }
        let mut view = div()
            .id("container-dashboard")
            .debug_selector(|| "container-dashboard".into())
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(c(p.bg))
            .text_color(c(p.text))
            .child(div().p(px(16.)).flex().flex_col().gap(px(14.)).border_b_1().border_color(c(p.border)).child(head).child(tabs));
        if let Some(error) = &local.error {
            view = view.child(div().px(px(16.)).py(px(8.)).text_color(c(p.warning)).child(error.clone()));
        }
        let mut list = div().id("runtime-inventory").flex_1().min_h_0().overflow_y_scroll().p(px(16.));
        if let Some((id, logs)) = &local.logs
            && let Some(row) = local.inventory.as_ref().and_then(|i| i.containers.iter().find(|r| r.id == *id))
        {
            let back = section.label();
            let mut crumb = div().flex().flex_wrap().gap(px(6.)).items_center().text_size(px(text::SM.0)).child(control(
                "runtime-back".into(),
                back,
                crate::i18n::tf("Back to {}", &[&back]),
                false,
                p,
                cx,
                |w, _, cx| {
                    w.remote.docker.local.navigation += 1;
                    w.remote.docker.local.logs = None;
                    cx.notify()
                },
            ));
            if !row.project.is_empty() {
                crumb = crumb.child(icon("chevron-right", 12., p.text_muted)).child(row.project.clone());
            }
            list = list
                .child(crumb.child(icon("chevron-right", 12., p.text_muted)).child(row.name.clone()))
                .child(div().mt(px(16.)).text_size(px(text::XL.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(row.name.clone()))
                .child(div().py(px(8.)).text_size(px(text::SM.0)).text_color(c(p.text_muted)).child(format!(
                    "{} · {}",
                    row.detail,
                    super::container_browser_glue::state_label(&row.state)
                )));
            let copy = crate::i18n::t("Copy container ID");
            let identifier = id.clone();
            let mut metadata = div().flex().flex_wrap().items_center().gap(px(8.)).child(control(
                "runtime-copy-id".into(),
                copy,
                copy.into(),
                false,
                p,
                cx,
                move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(identifier.clone())),
            ));
            if !row.ports.is_empty() {
                metadata = metadata.child(row.ports.join(" · "));
            }
            list = list.child(metadata);
            let again = crate::i18n::t("Refresh");
            let identifier = id.clone();
            list = list
                .child(div().mt(px(20.)).py(px(6.)).flex().gap(px(12.)).items_center().child(crate::i18n::t("Logs")).child(control(
                    "runtime-refresh-logs".into(),
                    again,
                    again.into(),
                    false,
                    p,
                    cx,
                    move |w, _, cx| w.local_request(Request::Logs(identifier.clone()), cx),
                )))
                .child(div().p(px(12.)).rounded(px(4.)).bg(c(p.surface)).text_size(px(text::SM.0)).child(if logs.is_empty() {
                    crate::i18n::t("No log output yet.").to_owned()
                } else {
                    logs.clone()
                }));
        } else if let Some(data) = &local.inventory {
            let rows = match section {
                Section::Containers | Section::Compose => &data.containers,
                Section::Images => &data.images,
                Section::Volumes => &data.volumes,
                Section::Networks => &data.networks,
            };
            let query = self.remote.docker.monitor.browser.query.trim().to_lowercase();
            if let Some(field) = self.remote.docker.monitor.browser.field.clone() {
                view = view.child(div().px(px(16.)).pt(px(12.)).max_w(px(520.)).child(super::container_monitor_glue::search_field(
                    "runtime-search",
                    field,
                    p,
                    cx,
                )));
            }
            let mut previous = "";
            let mut count = 0;
            for row in rows
                .iter()
                .filter(|r| match section {
                    Section::Containers => r.project.is_empty(),
                    Section::Compose => !r.project.is_empty(),
                    _ => true,
                })
                .filter(|r| query.is_empty() || [&r.name, &r.detail, &r.project].iter().any(|s| s.to_lowercase().contains(&query)))
            {
                if section == Section::Compose && previous != row.project {
                    previous = &row.project;
                    list = list.child(div().py(px(8.)).text_size(px(text::SM.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(previous.to_owned()));
                }
                count += 1;
                let glyph = match section {
                    Section::Containers | Section::Compose => "container",
                    Section::Images => "blocks",
                    Section::Volumes => "file-data",
                    Section::Networks => "git-branch",
                };
                let mut line = div()
                    .child(icon(glyph, 16., p.text_muted))
                    .min_h(px(50.))
                    .py(px(6.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(c(p.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(130.))
                            .child(div().text_size(px(text::SM.0)).child(row.name.clone()))
                            .child(div().text_size(px(text::XS.0)).text_color(c(p.text_muted)).child(row.detail.clone())),
                    );
                if !row.ports.is_empty() {
                    line = line.child(div().text_size(px(text::XS.0)).text_color(c(p.text_muted)).child(row.ports.join(" · ")));
                }
                if section == Section::Images && !local.working {
                    let name = row.name.clone();
                    let label = crate::i18n::t("Run");
                    line = line.child(control(format!("runtime-image-{}", row.name), label, format!("{label} {name}"), false, p, cx, move |w, win, cx| {
                        w.show_input(InputPurpose::LocalRuntimeImage, label, crate::i18n::t("Image and command"), &name, win, cx);
                    }));
                }
                if !row.state.is_empty() {
                    let running = row.state == "running";
                    line = line.child(
                        div()
                            .text_size(px(text::XS.0))
                            .text_color(c(if running { p.success } else { p.text_muted }))
                            .child(super::container_browser_glue::state_label(&row.state)),
                    );
                    if !local.working {
                        let label = if running { crate::i18n::t("Stop") } else { crate::i18n::t("Start") };
                        let id = row.id.clone();
                        line = line.child(control(format!("runtime-toggle-{id}"), label, format!("{} {}", label, row.name), false, p, cx, move |w, _, cx| {
                            w.local_request(if running { Request::Stop(id.clone()) } else { Request::Start(id.clone()) }, cx)
                        }));
                        let (id, name) = (row.id.clone(), row.name.clone());
                        let label = crate::i18n::t("Logs");
                        line = line.child(control(format!("runtime-logs-{id}"), label, format!("{} · {}", name, label), false, p, cx, move |w, _, cx| {
                            w.local_request(Request::Logs(id.clone()), cx)
                        }));
                    }
                }
                list = list.child(line);
            }
            if count == 0 {
                let message = if !query.is_empty() {
                    crate::i18n::t("No matches")
                } else {
                    match section {
                        Section::Containers => crate::i18n::t("No standalone containers. Run an image to create one."),
                        Section::Compose => crate::i18n::t("No Compose services. Open a project with a Compose file to start its services."),
                        Section::Images => crate::i18n::t("No images"),
                        Section::Volumes => crate::i18n::t("No named volumes"),
                        Section::Networks => crate::i18n::t("No project networks"),
                    }
                };
                list = list.child(div().text_color(c(p.text_muted)).child(message));
            }
        } else if local.checked && local.error.is_none() {
            list = list.child(crate::i18n::t("Start the local runtime to view its resources."));
        }
        view.child(list).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framed_logs_keep_recent_output_and_reject_partial_records() {
        let mut frames = Vec::new();
        for (stream, payload) in [(1u8, vec![b'a'; 65536]), (2, b"stderr".to_vec())] {
            frames.extend([stream, 0, 0, 0]);
            frames.extend((payload.len() as u32).to_be_bytes());
            frames.extend(payload);
        }
        let logs = recent_logs(frames.as_slice()).unwrap();
        assert_eq!(logs.len(), 65536);
        assert!(logs.ends_with("stderr"));
        assert!(recent_logs(&frames[..frames.len() - 1]).is_err());
    }

    #[gpui::test]
    #[ignore = "requires packaged runtime helpers beside the test executable and a disposable CODEYARD_RUNTIME_STORE"]
    fn local_dashboard_operates_a_real_container(cx: &mut gpui::TestAppContext) {
        let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").expect("set a disposable runtime store"));
        assert!(!store.join("docker.sock").exists());
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
        wb.update(cx, |w, cx| w.open_container_dashboard(cx));
        crate::qa_integration_tests::wait_secs(cx, 5, "offline state", |cx| cx.debug_bounds("runtime-boot").is_some());
        assert!(!store.join("docker.sock").exists());
        let press = |cx: &mut gpui::VisualTestContext, id: &str| {
            let button = cx.debug_bounds(Box::leak(id.to_owned().into_boxed_str())).unwrap_or_else(|| panic!("missing {id}")).center();
            cx.simulate_click(button, gpui::Modifiers::none());
            cx.run_until_parked();
        };
        press(cx, "runtime-boot");
        crate::qa_integration_tests::wait_secs(cx, 15, "engine started", |cx| wb.read_with(cx, |w, _| w.remote.docker.local.inventory.is_some()));
        press(cx, "runtime-tab-2");
        assert!(cx.debug_bounds("runtime-image-alpine:3.22.8").is_some());
        press(cx, "runtime-image-alpine:3.22.8");
        wb.update_in(cx, |w, win, cx| {
            w.close_overlay(win, cx);
            w.finish_input(InputPurpose::LocalRuntimeImage, "alpine sh -c 'echo panel-verified; sleep 90'".into(), win, cx);
        });
        crate::qa_integration_tests::wait_secs(cx, 15, "created container", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().is_some_and(|i| i.containers.len() == 1))
        });
        let id = wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().containers[0].id.clone());
        let label = format!("runtime-toggle-{id}");
        // The Engine reports a running VM before the guest has emitted its first log.
        crate::qa_integration_tests::wait_secs(
            cx,
            15,
            "guest output",
            |_| matches!(request(Request::Logs(id.clone())),Ok((_,Some((_,s)))) if s.contains("panel-verified")),
        );
        press(cx, &format!("runtime-logs-{id}"));
        crate::qa_integration_tests::wait_secs(cx, 5, "container logs", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.logs.as_ref().is_some_and(|(_, s)| s.contains("panel-verified")))
        });
        press(cx, "runtime-back");
        press(cx, &label);
        crate::qa_integration_tests::wait_secs(cx, 20, "container stopped", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().containers[0].state == "exited")
        });
        press(cx, &label);
        crate::qa_integration_tests::wait_secs(cx, 15, "container restarted", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().containers[0].state == "running")
        });
    }
}
