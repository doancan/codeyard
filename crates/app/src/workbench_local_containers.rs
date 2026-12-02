//! Local runtime inventory. Opening the page only reads from the private engine socket.
use super::*;
use crate::a11y_controls::{Control, click_on};
use crate::input::TextField;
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
    fn glyph(self) -> &'static str {
        match self {
            Self::Containers => "runtime-cube",
            Self::Compose | Self::Images => "runtime-stack",
            Self::Volumes => "runtime-volume",
            Self::Networks => "runtime-network",
        }
    }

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

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum InventoryColumn {
    #[default]
    Name,
    State,
    Ports,
    Size,
    Created,
}
impl InventoryColumn {
    fn label(self) -> &'static str {
        match self {
            Self::Name => crate::i18n::t("Name"),
            Self::State => crate::i18n::t("Status"),
            Self::Ports => crate::i18n::t("Ports"),
            Self::Size => crate::i18n::t("Disk size"),
            Self::Created => crate::i18n::t("Created"),
        }
    }
    fn compare(self, a: &Row, b: &Row) -> std::cmp::Ordering {
        match self {
            Self::Name => a.name.cmp(&b.name),
            Self::State => a.state.cmp(&b.state),
            Self::Ports => a.ports.cmp(&b.ports),
            Self::Size => a.allocated_bytes.cmp(&b.allocated_bytes),
            Self::Created => a.created.cmp(&b.created),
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
    exit_code: Option<i32>,
    #[serde(default)]
    created: String,
    project: String,
    #[serde(default)]
    service: String,
    #[serde(default)]
    ports: Vec<String>,
    #[serde(default)]
    mounts: Vec<String>,
    allocated_bytes: Option<u64>,
    memory_bytes: Option<u64>,
    #[serde(default)]
    supports_exec: bool,
    #[serde(rename = "CPUPercent")]
    cpu_percent: Option<f64>,
    #[serde(default)]
    used_by: Vec<String>,
}

impl Row {
    fn web_url(&self, port: u16) -> String {
        let dns_label =
            |s: &str| !s.is_empty() && s.len() <= 63 && !s.starts_with('-') && !s.ends_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if dns_label(&self.service) && dns_label(&self.project) {
            format!("http://{}.{}.localhost:{port}", self.service, self.project)
        } else {
            format!("http://127.0.0.1:{port}")
        }
    }

    fn usage(&self) -> Option<String> {
        let memory = self.memory_bytes?;
        let ram = format!("{:.1} MiB RAM", memory as f64 / 1_048_576.0);
        Some(match self.cpu_percent {
            Some(cpu) => format!("{cpu:.1}% CPU · {ram}"),
            None => ram,
        })
    }

    fn state_label(&self) -> String {
        match (self.state.as_str(), self.exit_code) {
            ("created", _) => crate::i18n::t("Not started").into(),
            ("exited", Some(0)) => crate::i18n::t("Completed (exit 0)").into(),
            ("exited", Some(code)) => crate::i18n::tf("Exited with code {}", &[&code]),
            _ => super::container_browser_glue::state_label(&self.state),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Location {
    section: Section,
    detail: Option<(String, bool)>,
}

#[derive(Default)]
pub struct Local {
    form: Option<CreateForm>,
    inventory: Option<Inventory>,
    checked: bool,
    section: Section,
    navigation: u64,
    folded: Option<bool>,
    sort: InventoryColumn,
    descending: bool,
    width: std::rc::Rc<std::cell::Cell<gpui::Pixels>>,
    overview: bool,
    back: Vec<Location>,
    forward: Vec<Location>,
    running_filter: Option<bool>,
    collapsed_projects: std::collections::HashSet<String>,
    linked_container: Option<String>,
    logs: Option<(String, LogTail)>,
    paused: bool,
    last_update: Option<std::time::Instant>,
    error: Option<String>,
    working: bool,
    task: Option<gpui::Task<()>>,
    timer: Option<gpui::Task<()>>,
}

impl Local {
    fn location(&self) -> Location {
        Location { section: self.section, detail: self.logs.as_ref().map(|(id, _)| (id.clone(), self.overview)) }
    }
    fn remember(&mut self) {
        let current = self.location();
        if self.back.last() != Some(&current) {
            if self.back.len() == 64 {
                self.back.remove(0);
            }
            self.back.push(current);
        }
        self.forward.clear();
    }
}

struct CreateForm {
    image: Entity<TextField>,
    command: Entity<TextField>,
    name: Entity<TextField>,
    ports: Entity<TextField>,
    env: Entity<TextField>,
    mounts: Entity<TextField>,
}

pub(super) struct CreateSpec {
    image: String,
    name: String,
    body: serde_json::Value,
}

impl CreateForm {
    fn spec(&self, cx: &App) -> Result<CreateSpec, String> {
        let image = self.image.read(cx).text().trim().to_owned();
        if image.is_empty() {
            return Err(crate::i18n::t("Enter an image and valid arguments.").into());
        }
        let words = |field: &Entity<TextField>| shell_words::split(field.read(cx).text()).map_err(|e| e.to_string());
        let mut ports = std::collections::BTreeMap::<String, Vec<serde_json::Value>>::new();
        for pair in words(&self.ports)? {
            let port = |s: &str| s.parse::<u16>().ok().filter(|&n| n != 0);
            let Some((host, guest)) = pair.split_once(':').and_then(|(h, g)| Some((port(h)?, port(g)?))) else {
                return Err(crate::i18n::t("Enter ports as HOST:CONTAINER.").into());
            };
            ports.entry(format!("{guest}/tcp")).or_default().push(serde_json::json!({"HostIp":"127.0.0.1", "HostPort":host.to_string()}));
        }
        let env = words(&self.env)?;
        if env.iter().any(|entry| !entry.split_once('=').is_some_and(|(key, _)| !key.is_empty())) {
            return Err(crate::i18n::t("Enter environment variables as KEY=value.").into());
        }
        let body =
            serde_json::json!({"Image":image, "Cmd":words(&self.command)?, "Env":env, "HostConfig":{"PortBindings":ports, "Binds":words(&self.mounts)?}});
        Ok(CreateSpec { image, name: self.name.read(cx).text().trim().into(), body })
    }
}

pub(super) enum Request {
    Refresh,
    Boot,
    Project(String, &'static str),
    Create(CreateSpec),
    Start(String),
    Stop(String),
    Logs(String, Option<LogTail>),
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

#[derive(Clone, Default)]
pub(super) struct LogTail {
    bytes: std::collections::VecDeque<(u8, u8)>,
    truncated: bool,
    offset: u64,
    text: String,
}

impl LogTail {
    fn append(&mut self, mut stream: impl Read) -> Result<(), String> {
        let initial = self.offset;
        let recent = &mut self.bytes;
        let mut header = [0u8; 8];
        let mut bytes = [0u8; 8192];
        while stream.read(&mut header[..1]).map_err(|e| e.to_string())? != 0 {
            stream.read_exact(&mut header[1..]).map_err(|e| e.to_string())?;
            let mut remaining = u32::from_be_bytes(header[4..].try_into().unwrap()) as usize;
            self.offset += 8 + remaining as u64;
            while remaining > 0 {
                let count = remaining.min(bytes.len());
                stream.read_exact(&mut bytes[..count]).map_err(|e| e.to_string())?;
                recent.extend(bytes[..count].iter().map(|byte| (header[0], *byte)));
                self.truncated |= recent.len() > 65536;
                recent.drain(..recent.len().saturating_sub(65536));
                remaining -= count;
            }
        }
        if self.offset != initial {
            self.text.clear();
            for run in recent.make_contiguous().chunk_by(|a, b| a.0 == b.0) {
                if !self.text.is_empty() && !self.text.ends_with('\n') {
                    self.text.push('\n');
                }
                self.text.push_str(if run[0].0 == 2 { "[stderr] " } else { "[stdout] " });
                let bytes: Vec<_> = run.iter().map(|(_, byte)| *byte).collect();
                self.text.push_str(&crate::container_logs::clean(&String::from_utf8_lossy(&bytes)));
            }
        }
        Ok(())
    }
}

struct Snapshot {
    inventory: Result<Option<Inventory>, String>,
    logs: Option<(String, LogTail)>,
    start_error: Option<String>,
}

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
        return Ok(Snapshot { inventory: Ok(None), logs: None, start_error: None });
    }
    let client = Client::builder().no_proxy().unix_socket(socket).timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
    let mut logs = None;
    let mut start_error = None;
    match action {
        Request::Refresh | Request::Boot => {}
        Request::Project(project, action) => {
            // Compose can start and stop existing services by project label alone.
            let directory = tempfile::tempdir().map_err(|e| e.to_string())?;
            let helper = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("codeyard-runtime");
            let output = std::process::Command::new(helper)
                .args(["compose", "--project-name", &project, action])
                .env_remove("COMPOSE_FILE")
                .env("COMPOSE_DISABLE_ENV_FILE", "1")
                .current_dir(directory.path())
                .output()
                .map_err(|e| e.to_string())?;
            if !output.status.success() {
                return Err(String::from_utf8_lossy(&output.stderr).into_owned());
            }
        }
        Request::Start(id) => {
            response(client.post(format!("{ENGINE}/containers/{id}/start")).send())?;
        }
        Request::Stop(id) => {
            response(client.post(format!("{ENGINE}/containers/{id}/stop")).send())?;
        }
        Request::Logs(id, previous) => {
            let mut tail = previous.unwrap_or_default();
            let res =
                client.get(format!("{ENGINE}/containers/{id}/logs?stdout=1&stderr=1&codeyard-offset={}", tail.offset)).send().map_err(|e| e.to_string())?;
            if res.status() != reqwest::StatusCode::NOT_FOUND {
                let res = response(Ok(res))?;
                let start = res.headers().get("X-Codeyard-Log-Offset").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok());
                if start != Some(tail.offset) {
                    tail = LogTail::default();
                }
                tail.append(res)?;
                logs = Some((id, tail));
            }
        }
        Request::Create(spec) => {
            let image = &spec.image;
            let create = || client.post(format!("{ENGINE}/containers/create")).query(&[("name", &spec.name)]).json(&spec.body).send();
            let mut res = create().map_err(|e| e.to_string())?;
            if res.status() == reqwest::StatusCode::NOT_FOUND {
                response(client.post(format!("{ENGINE}/images/create")).query(&[("fromImage", image)]).timeout(Duration::from_secs(300)).send())?;
                res = create().map_err(|e| e.to_string())?;
            }
            let created = response(Ok(res))?.json::<serde_json::Value>().map_err(|e| e.to_string())?;
            let id = created["Id"].as_str().ok_or("Missing container ID")?;
            if let Err(error) = response(client.post(format!("{ENGINE}/containers/{id}/start")).send()) {
                let name = if spec.name.is_empty() { id } else { &spec.name };
                start_error = Some(crate::i18n::tf("Container {} was created. Check its status and retry Start if needed. {}", &[&name, &error]));
            }
        }
    }
    let inventory =
        response(client.get(format!("{ENGINE}/codeyard/inventory")).send()).and_then(|res| res.json::<Inventory>().map(Some).map_err(|e| e.to_string()));
    Ok(Snapshot { inventory, logs, start_error })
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
        .when(active, |d| d.bg(c(0x0d6efd)).text_color(c(0xffffff)))
        .debug_selector({
            let id = id.clone();
            move || id.clone()
        });
    click_on(el, Control::button(crate::i18n::t("Containers"), id, accessible, |_, _| {}), cx, move |w, _, window, cx| act(w, window, cx))
}

fn icon_action(
    id: String,
    glyph: &'static str,
    label: String,
    color: u32,
    p: &Palette,
    cx: &Context<Workbench>,
    act: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let selector = id.clone();
    let tip = label.clone();
    let el = div()
        .id(SharedString::from(id.clone()))
        .debug_selector(move || selector.clone())
        .size(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|d| d.bg(c(p.surface_hover)))
        .child(icon(glyph, 15., color))
        .tooltip(move |_, cx| cx.new(|_| Tooltip(tip.clone().into())).into());
    click_on(el, Control::button(crate::i18n::t("Containers"), id, label, |_, _| {}), cx, move |w, _, win, cx| act(w, win, cx))
}

impl Workbench {
    fn runtime_history(&mut self, forward: bool, cx: &mut Context<Self>) {
        let local = &mut self.remote.docker.local;
        let current = local.location();
        let (source, dest) = if forward { (&mut local.forward, &mut local.back) } else { (&mut local.back, &mut local.forward) };
        let Some(target) = source.pop() else { return };
        dest.push(current);
        local.navigation += 1;
        local.section = target.section;
        local.logs = None;
        local.form = None;
        local.running_filter = None;
        if let Some((id, overview)) = target.detail
            && local.inventory.as_ref().is_some_and(|i| i.containers.iter().any(|r| r.id == id))
        {
            local.overview = overview;
            self.local_request(Request::Logs(id, None), cx);
        }
        cx.notify();
    }

    fn open_create_form(&mut self, image: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut field = |hint: &str| cx.new(|cx| TextField::new(hint, cx).with_tab_stop());
        let form = CreateForm {
            image: field("alpine"),
            command: field("echo hello"),
            name: field("web"),
            ports: field("8080:80"),
            env: field("MODE=dev"),
            mounts: field("records:/data"),
        };
        form.image.update(cx, |f, cx| f.set_text(image, cx));
        window.focus(&form.image.focus_handle(cx));
        self.remote.docker.local.form = Some(form);
        cx.notify();
    }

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
        if let Request::Logs(id, None) = &action
            && local.logs.as_ref().is_none_or(|(current, _)| current != id)
        {
            local.paused = false;
        }
        let creating = matches!(action, Request::Create(_));
        let navigation = local.navigation;
        local.working = !refresh && !matches!(action, Request::Logs(_, Some(_)));
        let work = cx.background_executor().spawn(async move { request(action) });
        local.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Snapshot { start_error: Some(message), .. }) = &result {
                    this.notify(NoticeSource::App, Notice::Error(message.clone().into()));
                }
                let local = &mut this.remote.docker.local;
                local.working = false;
                local.checked = true;
                let refreshed = result.and_then(|snapshot| {
                    if creating {
                        local.form = None;
                        if local.navigation == navigation {
                            local.logs = None;
                            local.section = Section::Containers;
                        }
                    }
                    snapshot.inventory.map(|inventory| (inventory, snapshot.logs))
                });
                match refreshed {
                    Ok((inventory, logs)) => {
                        if inventory.is_some() {
                            local.last_update = Some(std::time::Instant::now());
                        }
                        local.inventory = inventory;
                        if (!refresh && local.navigation == navigation) || local.inventory.is_none() {
                            local.logs = logs;
                        }
                        if local.logs.as_ref().is_some_and(|(id, _)| !local.inventory.as_ref().is_some_and(|i| i.containers.iter().any(|r| &r.id == id))) {
                            local.logs = None;
                        }
                        local.error = None;
                    }
                    Err(error) => local.error = Some(error),
                }
                if let Some(id) = local.linked_container.take()
                    && let Some(row) = local.inventory.as_ref().and_then(|inventory| inventory.containers.iter().find(|r| r.id == id))
                {
                    local.section = if row.project.is_empty() { Section::Containers } else { Section::Compose };
                    this.local_request(Request::Logs(id, None), cx);
                    return;
                }
                let interval = if local.logs.is_some() { 1 } else { 4 };
                local.timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(interval)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.tabs.page_active && matches!(this.tabs.page, Some(Page::Containers)) {
                            let action = this
                                .remote
                                .docker
                                .local
                                .logs
                                .as_ref()
                                .filter(|_| !this.remote.docker.local.paused)
                                .map_or(Request::Refresh, |(id, tail)| Request::Logs(id.clone(), Some(tail.clone())));
                            this.local_request(action, cx);
                        }
                    });
                }));
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn local_container_view(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let light = ui::luminance_is_light(p.bg);
        let (bg, side, panel, raised, line, ink, muted) = if light {
            (0xf5f7fa, 0xedf0f5, 0xffffff, 0xf3f5f9, 0xdde3eb, 0x0f1419, 0x5e6773)
        } else {
            (0x0f1419, 0x121920, 0x171d24, 0x1e252d, 0x2a313a, 0xf2f0eb, 0x98a1ac)
        };
        let p =
            &Palette { bg, surface: panel, surface_active: raised, surface_hover: raised, border: line, text: ink, text_muted: muted, accent: 0x0d6efd, ..*p };
        let observed = self.remote.docker.local.width.clone();
        let entity = cx.entity().downgrade();
        let width = observed.get();
        let narrow = width > px(0.) && width < px(700.);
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
        let folded = local.folded.unwrap_or(narrow);
        let listing = local.form.is_none() && local.logs.is_none();
        let containers = matches!(section, Section::Containers | Section::Compose);
        let mut strip = div().h(px(44.)).flex_none().px(px(12.)).flex().items_center().gap(px(8.)).bg(c(side)).border_b_1().border_color(c(line)).child(
            icon_action("runtime-sidebar".into(), "panel-left", crate::i18n::t("Toggle Sidebar").into(), muted, p, cx, move |w, _, cx| {
                w.remote.docker.local.folded = Some(!folded);
                cx.notify();
            }),
        );
        for (forward, glyph, label, enabled) in [
            (false, "chevron-left", crate::i18n::t("Back"), !local.back.is_empty()),
            (true, "chevron-right", crate::i18n::t("Forward"), !local.forward.is_empty()),
        ] {
            if enabled && !local.working {
                strip = strip.child(icon_action(format!("runtime-history-{forward}"), glyph, label.into(), muted, p, cx, move |w, _, cx| {
                    w.runtime_history(forward, cx)
                }));
            } else {
                strip = strip.child(div().size(px(28.)).flex().items_center().justify_center().opacity(0.4).child(icon(glyph, 15., muted)));
            }
        }
        strip = strip.child(div().flex_1());
        if listing && let Some(field) = self.remote.docker.monitor.browser.field.clone() {
            strip = strip.child(div().w(px(290.)).min_w_0().child(super::container_monitor_glue::search_field("runtime-search", field, p, cx)));
        }
        strip = strip.child(icon_action("container-tools".into(), "sliders", crate::i18n::t("Container actions…").into(), muted, p, cx, |w, win, cx| {
            w.open_container_tools(win, cx)
        }));
        let title = if local.form.is_some() { crate::i18n::t("Run image…") } else { section.label() };
        let mut head = div()
            .min_h(px(62.))
            .px(px(18.))
            .py(px(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(div().flex_1().text_size(px(18.)).font_weight(gpui::FontWeight::SEMIBOLD).child(title));
        if listing
            && containers
            && let Some(data) = &local.inventory
        {
            let mut filters = div().flex().p(px(2.)).rounded(px(7.)).border_1().border_color(c(line)).bg(c(panel));
            for (filter, label) in [(None, crate::i18n::t("All")), (Some(true), crate::i18n::t("Running")), (Some(false), crate::i18n::t("Stopped"))] {
                let count = data
                    .containers
                    .iter()
                    .filter(|row| (section == Section::Containers) == row.project.is_empty() && filter.is_none_or(|r| r == (row.state == "running")))
                    .count();
                let key = format!("runtime-filter-{filter:?}");
                let el = div()
                    .id(SharedString::from(key.clone()))
                    .rounded(px(5.))
                    .px(px(7.))
                    .py(px(3.))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .when(filter == local.running_filter, |d| d.bg(c(raised)))
                    .child(label)
                    .child(div().text_color(c(muted)).child(count.to_string()));
                filters = filters.child(click_on(
                    el,
                    Control::button(crate::i18n::t("Containers"), key, label, |_, _| {}).selected(filter == local.running_filter),
                    cx,
                    move |w, _, _, cx| {
                        w.remote.docker.local.running_filter = filter;
                        cx.notify();
                    },
                ));
            }
            head = head.child(filters);
        }
        if listing && !local.working {
            if section == Section::Compose {
                let label = crate::i18n::t("Start workspace Compose project");
                head = head.child(control("runtime-compose-up".into(), label, label.into(), true, p, cx, |w, win, cx| w.run_container_tool(7, win, cx)));
            } else {
                let label = crate::i18n::t("Run image…");
                head = head.child(control("runtime-run".into(), label, label.into(), true, p, cx, |w, window, cx| {
                    w.open_create_form("alpine", window, cx);
                }));
            }
        }
        let mut tabs = div()
            .w(px(if folded { 48. } else { 212. }))
            .flex_none()
            .h_full()
            .px(px(if folded { 5. } else { 12. }))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .bg(c(side))
            .border_r_1()
            .border_color(c(line));
        if !folded {
            tabs = tabs.child(div().px(px(8.)).py(px(5.)).text_size(px(11.)).text_color(c(muted)).font_weight(gpui::FontWeight::SEMIBOLD).child("DOCKER"));
        }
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
                .h(px(31.))
                .px(px(8.))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(9.))
                .rounded(px(7.))
                .border_1()
                .border_color(c(if section == tab { line } else { side }))
                .when(section == tab, |d| d.bg(c(raised)))
                .text_color(c(if section == tab { ink } else { muted }))
                .hover(|d| d.bg(c(raised)))
                .child(icon(tab.glyph(), 17., if section == tab { if light { 0x0d6efd } else { 0x6ea8fe } } else { muted }))
                .when(!folded, |d| d.child(div().flex_1().child(tab.label())).when_some(count, |d, n| d.child(div().text_color(c(muted)).child(n.to_string()))))
                .tooltip(move |_, cx| cx.new(|_| Tooltip(tab.label().into())).into());
            tabs = tabs.child(click_on(
                el,
                Control::button(crate::i18n::t("Containers"), key, tab.label().to_string(), |_, _| {}).selected(tab == section),
                cx,
                move |w, _, _, cx| {
                    if w.remote.docker.local.section != tab || w.remote.docker.local.logs.is_some() {
                        w.remote.docker.local.remember();
                    }
                    w.remote.docker.local.form = None;
                    w.remote.docker.local.section = tab;
                    w.remote.docker.local.running_filter = None;
                    w.remote.docker.local.sort = InventoryColumn::Name;
                    w.remote.docker.local.descending = false;
                    w.remote.docker.local.navigation += 1;
                    w.remote.docker.local.logs = None;
                    cx.notify();
                },
            ));
        }
        let state_color = if local.error.is_some() {
            p.warning
        } else if online {
            0x3fb68b
        } else {
            muted
        };
        let dot = || div().size(px(8.)).flex_none().rounded_full().bg(c(state_color));
        let mut engine =
            div().flex().flex_col().gap(px(8.)).rounded(px(12.)).border_1().border_color(c(line)).bg(c(panel)).p(px(if folded { 8. } else { 12. })).child(
                div().flex().flex_wrap().items_center().gap(px(6.)).child(dot()).when(!folded, |d| {
                    d.child(div().flex_1().font_weight(gpui::FontWeight::SEMIBOLD).child("Codeyard Runtime")).child(div().text_color(c(muted)).child(status))
                }),
            );
        if !folded && let Some(data) = &local.inventory {
            let running = data.containers.iter().filter(|r| r.state == "running").count();
            engine = engine.child(div().flex().child(div().flex_1().text_color(c(muted)).child(crate::i18n::t("Running"))).child(running.to_string()));
            if let Some(bytes) = data.containers.iter().filter_map(|r| r.memory_bytes).reduce(u64::saturating_add) {
                engine = engine.child(
                    div()
                        .flex()
                        .child(div().flex_1().text_color(c(muted)).child(crate::i18n::t("Memory")))
                        .child(format!("{:.1} MiB", bytes as f64 / 1048576.)),
                );
            }
        }
        if !online && local.checked && !local.working {
            let label = crate::i18n::t("Start runtime");
            engine = if folded {
                engine.child(icon_action("runtime-boot".into(), "play", label.into(), p.accent, p, cx, |w, _, cx| w.local_request(Request::Boot, cx)))
            } else {
                engine.child(control("runtime-boot".into(), label, label.into(), true, p, cx, |w, _, cx| w.local_request(Request::Boot, cx)))
            };
        }
        tabs = tabs.child(div().flex_1()).child(engine);
        let footer = div()
            .h(px(25.))
            .flex_none()
            .px(px(12.))
            .border_t_1()
            .border_color(c(line))
            .bg(c(side))
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size(px(11.))
            .text_color(c(muted))
            .child(dot())
            .child("Codeyard Runtime")
            .child(status)
            .child(div().flex_1())
            .when_some(local.last_update, |d, last| d.child(crate::i18n::tf("Last updated {} s ago", &[&last.elapsed().as_secs()])));
        let shell = |content: gpui::Div| {
            div()
                .id("container-dashboard")
                .debug_selector(|| "container-dashboard".into())
                .size_full()
                .min_w_0()
                .flex()
                .flex_col()
                .bg(c(bg))
                .text_color(c(ink))
                .text_size(px(12.))
                .relative()
                .child(
                    gpui::canvas(
                        move |bounds, _, cx| {
                            if observed.replace(bounds.size.width) != bounds.size.width {
                                cx.defer(move |cx| {
                                    entity.update(cx, |_, cx| cx.notify()).ok();
                                });
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .child(strip)
                .child(div().flex_1().min_h_0().flex().child(tabs).child(content))
                .child(footer)
                .into_any_element()
        };
        let mut view = div().flex_1().min_w_0().min_h_0().flex().flex_col().child(head);
        if let Some(error) = &local.error {
            view = view.child(div().px(px(16.)).py(px(8.)).text_color(c(p.warning)).child(error.clone()));
        }
        let mut list = div().id("runtime-inventory").flex_1().min_h_0().overflow_y_scroll().px(px(18.)).pb(px(16.));
        if let Some(form) = &local.form {
            for (id, label, field) in [
                ("runtime-image", crate::i18n::t("Image"), &form.image),
                ("runtime-command", crate::i18n::t("Command"), &form.command),
                ("runtime-name", crate::i18n::t("Name"), &form.name),
                ("runtime-ports", crate::i18n::t("Ports"), &form.ports),
                ("runtime-env", crate::i18n::t("Environment variables"), &form.env),
                ("runtime-mounts", crate::i18n::t("Mounts"), &form.mounts),
            ] {
                let focus = field.focus_handle(cx);
                let semantic = Control::new(crate::i18n::t("Containers"), id, accesskit::Role::TextInput, label)
                    .focus(focus.clone())
                    .on_press(move |win, _| win.focus(&focus));
                list = list.child(
                    div()
                        .relative()
                        .max_w(px(620.))
                        .py(px(5.))
                        .child(crate::a11y_controls::control(semantic))
                        .child(div().pb(px(3.)).font_weight(gpui::FontWeight::SEMIBOLD).child(label))
                        .child(div().border_1().border_color(c(line)).rounded(px(6.)).bg(c(panel)).px(px(8.)).py(px(4.)).child(field.clone())),
                );
            }
            if !local.working {
                let run = crate::i18n::t("Run");
                let cancel = crate::i18n::t("Cancel");
                let buttons = div()
                    .flex()
                    .gap(px(8.))
                    .py(px(8.))
                    .child(control("runtime-create".into(), run, run.into(), true, p, cx, |w, _, cx| {
                        if let Some(form) = &w.remote.docker.local.form {
                            match form.spec(cx) {
                                Ok(spec) => w.local_request(Request::Create(spec), cx),
                                Err(message) => w.notify(NoticeSource::App, Notice::Error(message.into())),
                            }
                        }
                    }))
                    .child(control("runtime-create-cancel".into(), cancel, cancel.into(), false, p, cx, |w, _, cx| {
                        w.remote.docker.local.form = None;
                        cx.notify();
                    }));
                list = list.child(buttons);
            }
            return shell(view.child(list));
        }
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
                    w.remote.docker.local.remember();
                    w.remote.docker.local.navigation += 1;
                    w.remote.docker.local.logs = None;
                    cx.notify()
                },
            ));
            if !row.project.is_empty() {
                crumb = crumb.child(icon("chevron-right", 12., p.text_muted)).child(row.project.clone());
            }
            view = div().min_w_0().min_h_0().flex_1().flex().flex_col().child(
                div()
                    .min_h(px(62.))
                    .px(px(18.))
                    .flex()
                    .items_center()
                    .child(crumb.child(icon("chevron-right", 12., muted)).child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(row.name.clone()))),
            );
            if let Some(error) = &local.error {
                view = view.child(div().px(px(18.)).text_color(c(p.warning)).child(error.clone()));
            }
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .pb(px(10.))
                    .child(div().size(px(40.)).flex().items_center().justify_center().bg(c(raised)).rounded(px(10.)).child(icon("runtime-cube", 21., muted)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(div().text_size(px(18.)).font_weight(gpui::FontWeight::SEMIBOLD).child(row.name.clone()))
                            .child(div().text_color(c(muted)).child(row.detail.clone())),
                    )
                    .child(div().text_color(c(if row.state == "running" { p.success } else { muted })).child(row.state_label())),
            );
            let mut detail_tabs = div().flex().flex_wrap().items_center().gap(px(5.)).pb(px(8.)).border_b_1().border_color(c(line));
            for (overview, label) in [(true, crate::i18n::t("Overview")), (false, crate::i18n::t("Logs"))] {
                detail_tabs = detail_tabs.child(control(
                    format!("runtime-detail-{overview}"),
                    label,
                    label.into(),
                    local.overview == overview,
                    p,
                    cx,
                    move |w, _, cx| {
                        w.remote.docker.local.overview = overview;
                        cx.notify();
                    },
                ));
            }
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
            if row.supports_exec {
                let terminal_id = id.clone();
                let label = crate::i18n::t("Terminal");
                detail_tabs = detail_tabs.child(control("runtime-terminal".into(), label, label.into(), false, p, cx, move |w, win, cx| {
                    if let Ok(exe) = std::env::current_exe() {
                        let launch = crate::terminal::Launch {
                            shell: Some(exe.with_file_name("codeyard-runtime").to_string_lossy().into_owned()),
                            args: Some(vec!["exec".into(), "-it".into(), terminal_id.clone(), "/bin/sh".into()]),
                            ..Default::default()
                        };
                        w.new_terminal_launch(None, launch, win, cx);
                    }
                }));
                let alias = format!("container-runtime:codeyard/{id}");
                let label = crate::i18n::t("Open files");
                detail_tabs = detail_tabs.child(control("runtime-files".into(), label, label.into(), false, p, cx, move |w, win, cx| {
                    if !w.refuse_if_dirty(cx) {
                        w.connect(alias.clone(), win, cx);
                    }
                }));
            }
            if !row.ports.is_empty() {
                for port in &row.ports {
                    metadata = metadata.child(port.clone());
                    if row.state == "running"
                        && let Some(number) = port.strip_prefix("127.0.0.1:").and_then(|p| p.split_once(" → ")).and_then(|(p, _)| p.parse::<u16>().ok())
                    {
                        let url = row.web_url(number);
                        metadata = metadata.child(control(
                            format!("runtime-open-{number}"),
                            crate::i18n::t("Open in browser"),
                            url.clone(),
                            false,
                            p,
                            cx,
                            move |_, _, cx| cx.open_url(&url),
                        ));
                    }
                }
            }
            metadata = metadata.children(row.mounts.iter().cloned());
            if let Some(usage) = row.usage() {
                metadata = metadata.child(usage);
            }
            list = list.child(detail_tabs);
            if local.overview {
                let mut facts = div().flex().flex_col().mt(px(12.)).rounded(px(8.)).p(px(12.)).bg(c(panel)).border_1().border_color(c(line));
                for (label, value) in [
                    (crate::i18n::t("Image"), row.detail.clone()),
                    (crate::i18n::t("Container ID"), id.clone()),
                    (crate::i18n::t("Ports"), row.ports.join(", ")),
                    (crate::i18n::t("Mounts"), row.mounts.join(", ")),
                    (crate::i18n::t("Disk size"), row.allocated_bytes.map(|b| format!("{:.1} MiB", b as f64 / 1048576.)).unwrap_or_default()),
                ] {
                    if !value.is_empty() {
                        facts = facts.child(
                            div()
                                .py(px(4.))
                                .flex()
                                .gap(px(10.))
                                .child(div().w(px(112.)).text_color(c(muted)).child(label))
                                .child(div().min_w_0().flex_1().font_family(ui::MONO_FONT).child(value)),
                        );
                    }
                }
                return shell(view.child(list.child(facts).child(metadata)));
            }

            let pause = if local.paused { crate::i18n::t("Resume log updates") } else { crate::i18n::t("Pause log updates") };
            list = list.child(control("runtime-log-follow".into(), pause, pause.into(), local.paused, p, cx, |w, _, cx| {
                let local = &mut w.remote.docker.local;
                local.paused = !local.paused;
                if local.paused {
                    local.navigation += 1;
                } else if let Some((id, tail)) = &local.logs {
                    let action = Request::Logs(id.clone(), Some(tail.clone()));
                    w.local_request(action, cx);
                }
                cx.notify();
            }));
            if logs.truncated {
                list = list.child(crate::i18n::t("Showing the latest 64 KiB of output."));
            }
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
                    move |w, _, cx| w.local_request(Request::Logs(identifier.clone(), None), cx),
                )))
                .child(
                    div()
                        .p(px(12.))
                        .border_1()
                        .border_color(c(line))
                        .rounded(px(8.))
                        .bg(c(p.surface))
                        .font_family(ui::MONO_FONT)
                        .text_size(px(11.))
                        .child(if logs.text.is_empty() { crate::i18n::t("No log output yet.").to_owned() } else { logs.text.clone() }),
                );
        } else if let Some(data) = &local.inventory {
            let rows = match section {
                Section::Containers | Section::Compose => &data.containers,
                Section::Images => &data.images,
                Section::Volumes => &data.volumes,
                Section::Networks => &data.networks,
            };
            let query = self.remote.docker.monitor.browser.query.trim().to_lowercase();
            let compact = narrow || (width > px(0.) && width < px(950.) && !folded);
            let cell = |value: String, w: f32| div().w(px(w)).min_w_0().truncate().child(value);
            let mut columns = div()
                .px(px(10.))
                .h(px(30.))
                .flex()
                .items_center()
                .gap(px(8.))
                .bg(c(raised))
                .border_b_1()
                .border_color(c(line))
                .text_size(px(11.))
                .text_color(c(muted));
            let show_created = containers && width >= px(if folded { 730. } else { 950. });
            for (column, width, visible) in [
                (InventoryColumn::Name, 0., true),
                (InventoryColumn::State, 96., containers),
                (InventoryColumn::Ports, 112., containers && !compact),
                (InventoryColumn::Size, 68., !compact),
                (InventoryColumn::Created, 88., show_created),
            ] {
                if !visible {
                    continue;
                }
                let label = column.label();
                let key = format!("runtime-sort-{}", column as u8);
                let el = div()
                    .id(SharedString::from(key.clone()))
                    .debug_selector({
                        let key = key.clone();
                        move || key.clone()
                    })
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .when_else(width == 0., |d| d.flex_1().min_w_0(), |d| d.w(px(width)))
                    .child(label)
                    .when(local.sort == column, |d| d.child(icon(if local.descending { "chevron-down" } else { "chevron-up" }, 10., muted)));
                columns = columns.child(click_on(el, Control::button(crate::i18n::t("Containers"), key, label, |_, _| {}), cx, move |w, _, _, cx| {
                    let local = &mut w.remote.docker.local;
                    local.descending =
                        if local.sort == column { !local.descending } else { matches!(column, InventoryColumn::Size | InventoryColumn::Created) };
                    local.sort = column;
                    cx.notify();
                }));
            }
            if containers || section == Section::Images {
                columns = columns.child(cell(crate::i18n::t("Actions").into(), 64.));
            }
            let mut table = div().border_1().border_color(c(line)).rounded(px(9.)).overflow_hidden().child(columns);
            let mut previous = "";
            let mut count = 0;
            let mut visible: Vec<_> = rows
                .iter()
                .filter(|r| match section {
                    Section::Containers => r.project.is_empty(),
                    Section::Compose => !r.project.is_empty(),
                    _ => true,
                })
                .filter(|r| !containers || local.running_filter.is_none_or(|running| running == (r.state == "running")))
                .filter(|r| query.is_empty() || [&r.name, &r.detail, &r.project].iter().any(|s| s.to_lowercase().contains(&query)))
                .collect();
            visible.sort_by(|a, b| {
                let group = if section == Section::Compose { a.project.cmp(&b.project) } else { std::cmp::Ordering::Equal };
                group
                    .then_with(|| {
                        let order = local.sort.compare(a, b);
                        if local.descending { order.reverse() } else { order }
                    })
                    .then_with(|| a.name.cmp(&b.name))
            });
            for row in visible {
                if section == Section::Compose && previous != row.project {
                    previous = &row.project;
                    let project = row.project.clone();
                    let collapsed = local.collapsed_projects.contains(&project);
                    let collapse = if collapsed { crate::i18n::t("Expand") } else { crate::i18n::t("Collapse") };
                    let members = data.containers.iter().filter(|r| r.project == row.project);
                    let total = members.clone().count();
                    let running = members.filter(|r| r.state == "running").count();
                    let mut group = div()
                        .min_h(px(42.))
                        .px(px(6.))
                        .bg(c(panel))
                        .border_b_1()
                        .border_color(c(line))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon_action(
                            format!("runtime-fold-{project}"),
                            if collapsed { "chevron-right" } else { "chevron-down" },
                            format!("{collapse} {project}"),
                            muted,
                            p,
                            cx,
                            move |w, _, cx| {
                                let hidden = &mut w.remote.docker.local.collapsed_projects;
                                if !hidden.remove(&project) {
                                    hidden.insert(project.clone());
                                }
                                cx.notify();
                            },
                        ))
                        .child(icon("runtime-stack", 18., muted))
                        .child(
                            div()
                                .flex_1()
                                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(previous.to_owned()))
                                .child(div().text_size(px(11.)).text_color(c(muted)).child(crate::i18n::tf("{} of {} running", &[&running, &total]))),
                        );
                    if !local.working {
                        for (action, label) in [("start", crate::i18n::t("Start")), ("stop", crate::i18n::t("Stop"))] {
                            let project = row.project.clone();
                            if (action == "start" && running == total) || (action == "stop" && running == 0) {
                                continue;
                            }
                            group = group.child(icon_action(
                                format!("runtime-project-{action}-{project}"),
                                if action == "start" { "play" } else { "square" },
                                format!("{label} {project}"),
                                if action == "start" { p.success } else { p.danger },
                                p,
                                cx,
                                move |w, _, cx| w.local_request(Request::Project(project.clone(), action), cx),
                            ));
                        }
                    }
                    table = table.child(group);
                }
                count += 1;
                if section == Section::Compose && local.collapsed_projects.contains(&row.project) {
                    continue;
                }
                let tile = div()
                    .size(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(c(line))
                    .bg(c(raised))
                    .child(icon(if containers { "runtime-cube" } else { section.glyph() }, 16., muted));
                let mut name =
                    div().flex_1().min_w_0().flex().items_center().gap(px(8.)).when(section == Section::Compose, |d| d.pl(px(15.))).child(tile).child(
                        div()
                            .min_w_0()
                            .child(div().truncate().font_weight(gpui::FontWeight::SEMIBOLD).child(row.name.clone()))
                            .child(div().truncate().text_size(px(11.)).text_color(c(muted)).child(row.detail.clone())),
                    );
                if !row.used_by.is_empty() {
                    name =
                        name.child(div().truncate().text_size(px(11.)).text_color(c(muted)).child(crate::i18n::tf("Used by {}", &[&row.used_by.join(", ")])));
                }
                let name = if containers && !local.working {
                    let id = row.id.clone();
                    let key = format!("runtime-inspect-{id}");
                    click_on(
                        name.id(SharedString::from(key.clone()))
                            .debug_selector({
                                let key = key.clone();
                                move || key.clone()
                            })
                            .cursor_pointer(),
                        Control::button(crate::i18n::t("Containers"), key, row.name.clone(), |_, _| {}),
                        cx,
                        move |w, _, _, cx| {
                            w.remote.docker.local.remember();
                            w.remote.docker.local.overview = true;
                            w.local_request(Request::Logs(id.clone(), None), cx);
                        },
                    )
                    .into_any_element()
                } else {
                    name.into_any_element()
                };
                let mut entry = div()
                    .min_h(px(44.))
                    .px(px(10.))
                    .py(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(c(line))
                    .bg(c(panel))
                    .hover(|d| d.bg(c(raised)))
                    .child(name);
                let running = row.state == "running";
                if containers {
                    entry = entry.child(
                        div()
                            .w(px(96.))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(div().size(px(6.)).flex_none().rounded_full().bg(c(if running {
                                0x3fb68b
                            } else if row.exit_code.is_some_and(|e| e != 0) {
                                p.warning
                            } else {
                                muted
                            })))
                            .child(div().truncate().child(row.state_label())),
                    );
                    if !compact {
                        entry = entry.child(cell(if row.ports.is_empty() { "—".into() } else { row.ports.join(", ") }, 112.));
                    }
                }
                if !compact {
                    entry = entry.child(cell(row.allocated_bytes.map_or_else(|| "—".into(), |v| format!("{:.1} MiB", v as f64 / 1048576.)), 68.));
                }
                if show_created {
                    entry = entry.child(cell(row.created.get(..10).unwrap_or("—").to_owned(), 88.));
                }
                let mut actions = div().w(px(64.)).flex().justify_end().items_center().gap(px(3.));
                if section == Section::Images && !local.working {
                    let name = row.name.clone();
                    actions = actions.child(icon_action(
                        format!("runtime-image-{name}"),
                        "play",
                        format!("{} {name}", crate::i18n::t("Run")),
                        p.success,
                        p,
                        cx,
                        move |w, win, cx| w.open_create_form(&name, win, cx),
                    ));
                }
                if containers && !local.working {
                    let id = row.id.clone();
                    let action = if running { crate::i18n::t("Stop") } else { crate::i18n::t("Start") };
                    actions = actions.child(icon_action(
                        format!("runtime-toggle-{id}"),
                        if running { "square" } else { "play" },
                        format!("{action} {}", row.name),
                        if running { p.danger } else { p.success },
                        p,
                        cx,
                        move |w, _, cx| w.local_request(if running { Request::Stop(id.clone()) } else { Request::Start(id.clone()) }, cx),
                    ));
                    let id = row.id.clone();
                    actions = actions.child(icon_action(
                        format!("runtime-logs-{id}"),
                        "list",
                        format!("{} · {}", row.name, crate::i18n::t("Logs")),
                        muted,
                        p,
                        cx,
                        move |w, _, cx| {
                            w.remote.docker.local.remember();
                            w.remote.docker.local.overview = false;
                            w.local_request(Request::Logs(id.clone(), None), cx)
                        },
                    ));
                }
                table = table.child(entry.when(containers || section == Section::Images, |d| d.child(actions)));
            }
            if count > 0 {
                list = list.child(table);
            }
            if count == 0 {
                let message = if !query.is_empty() || (containers && local.running_filter.is_some()) {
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
                list = list.child(
                    div()
                        .min_h(px(180.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .child(icon(section.glyph(), 32., muted))
                        .child(div().text_color(c(muted)).child(message)),
                );
            }
        } else if local.checked && local.error.is_none() {
            list = list.child(crate::i18n::t("Start the local runtime to view its resources."));
        }
        shell(view.child(list))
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
        let mut tail = LogTail::default();
        tail.append(frames.as_slice()).unwrap();
        assert_eq!(tail.offset, frames.len() as u64);
        let logs = tail.text;
        assert!(tail.truncated);
        assert!(logs.starts_with("[stdout] "));
        assert!(logs.ends_with("[stderr] stderr"));
        assert!(LogTail::default().append(&frames[..frames.len() - 1]).is_err());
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
        press(cx, "runtime-history-false");
        assert!(wb.read_with(cx, |w, _| w.remote.docker.local.section == Section::Containers));
        press(cx, "runtime-history-true");
        assert!(wb.read_with(cx, |w, _| w.remote.docker.local.section == Section::Images));
        press(cx, "runtime-image-alpine:3.22.8");
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        wb.update(cx, |w, cx| {
            let form = w.remote.docker.local.form.as_ref().unwrap();
            form.name.update(cx, |f,cx| f.set_text("panel-web",cx));
            form.env.update(cx, |f,cx| f.set_text("WEB_MARK=panel-http",cx));
            form.mounts.update(cx, |f,cx| f.set_text("panel-data:/data",cx));
            form.ports.update(cx, |f,cx| f.set_text(&format!("{port}:80"),cx));
            form.command.update(cx, |field, cx| {
                field.set_text("sh -c 'echo $WEB_MARK >/data/index.html; (printf \"HTTP/1.0 200 OK\\r\\n\\r\\n\"; cat /data/index.html) | nc -l -p 80 >/dev/null & echo panel-file >/tmp/panel.txt; echo panel-verified; sleep 3; echo live-verified; sleep 180'", cx)
            });
        });
        press(cx, "runtime-create");
        crate::qa_integration_tests::wait_secs(cx, 15, "created container", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().is_some_and(|i| i.containers.len() == 1))
        });
        let id = wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().containers[0].id.clone());
        let label = format!("runtime-toggle-{id}");
        wb.read_with(cx, |w, _| {
            let local = &w.remote.docker.local;
            assert!(local.form.is_none());
            assert_eq!(local.inventory.as_ref().unwrap().containers[0].state, "created");
        });
        press(cx, "runtime-sort-0");
        assert!(wb.read_with(cx, |w, _| w.remote.docker.local.descending));
        cx.simulate_resize(gpui::size(px(650.), px(650.)));
        for _ in 0..2 {
            cx.update(|window, cx| window.draw(cx).clear());
            cx.run_until_parked();
        }
        let width = wb.read_with(cx, |w, _| w.remote.docker.local.width.get());
        assert!(width > px(0.) && width < px(700.), "panel measured {width:?}");
        assert!(cx.debug_bounds("runtime-tab-0").unwrap().size.width < px(65.), "sidebar should show icons at compact widths");
        press(cx, &format!("runtime-inspect-{id}"));
        crate::qa_integration_tests::wait_secs(cx, 5, "container overview", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.overview && w.remote.docker.local.logs.is_some())
        });
        press(cx, "runtime-back");
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        cx.run_until_parked();
        drop(listener);
        press(cx, &label);
        crate::qa_integration_tests::wait_secs(cx, 15, "retry started the original container", |cx| {
            wb.read_with(cx, |w, _| {
                let rows = &w.remote.docker.local.inventory.as_ref().unwrap().containers;
                rows.len() == 1 && rows[0].id == id && rows[0].state == "running"
            })
        });
        // The Engine reports a running VM before the guest has emitted its first log.
        crate::qa_integration_tests::wait_secs(
            cx,
            15,
            "guest output",
            |_| matches!(request(Request::Logs(id.clone(), None)),Ok(Snapshot{logs: Some((_,s)),..}) if s.text.contains("panel-verified")),
        );
        assert_eq!(reqwest::blocking::get(format!("http://127.0.0.1:{port}")).unwrap().text().unwrap().trim(), "panel-http");
        press(cx, &format!("runtime-logs-{id}"));
        crate::qa_integration_tests::wait_secs(cx, 5, "container logs", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.logs.as_ref().is_some_and(|(_, s)| s.text.contains("panel-verified")))
        });
        crate::qa_integration_tests::wait_secs(cx, 10, "automatic log update", |cx| {
            cx.executor().advance_clock(Duration::from_secs(1));
            wb.read_with(cx, |w, _| w.remote.docker.local.logs.as_ref().is_some_and(|(_, s)| s.text.contains("live-verified")))
        });
        press(cx, "runtime-log-follow");
        assert!(wb.read_with(cx, |w, _| w.remote.docker.local.paused));
        press(cx, "runtime-log-follow");
        crate::qa_integration_tests::wait_secs(cx, 5, "resumed log stream", |cx| {
            wb.read_with(cx, |w, _| {
                let local = &w.remote.docker.local;
                !local.paused && local.logs.as_ref().is_some_and(|(_, t)| t.text.matches("live-verified").count() == 1)
            })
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
        press(cx, &format!("runtime-logs-{id}"));
        crate::qa_integration_tests::wait_secs(cx, 10, "terminal available", |cx| cx.debug_bounds("runtime-terminal").is_some());
        press(cx, "runtime-terminal");
        let terminal = wb.read_with(cx, |w, _| w.terminals.last().unwrap().clone());
        crate::qa_integration_tests::type_line(cx, "cat /tmp/panel.txt");
        crate::qa_integration_tests::wait_secs(cx, 15, "shell inside selected container", |cx| {
            terminal.read_with(cx, |t, _| t.screen_text().lines().any(|l| l.trim() == "panel-file"))
        });
        wb.update(cx, |w, cx| {
            w.chrome.panel_open = false;
            cx.notify();
        });
        press(cx, "runtime-files");
        crate::qa_integration_tests::wait_secs(cx, 90, "container filesystem connected", |cx| {
            wb.read_with(cx, |w, _| {
                if let Conn::Failed { message, .. } = &w.remote.conn {
                    panic!("container connection failed: {message}");
                }
                matches!(&w.remote.conn, Conn::Connected{alias} if alias==&format!("container-runtime:codeyard/{id}"))
            })
        });
        wb.update_in(cx, |w, win, cx| w.open_file_in_root("/tmp/panel.txt".into(), win, cx));
        crate::qa_integration_tests::wait_secs(cx, 15, "container file opened", |cx| {
            wb.read_with(cx, |w, cx| w.active_editor().is_some_and(|ed| ed.read(cx).text() == "panel-file\n"))
        });
        let client = Client::builder().unix_socket(store.join("docker.sock")).build().unwrap();
        response(client.post(format!("{ENGINE}/containers/{id}/stop")).send()).unwrap();
        response(client.delete(format!("{ENGINE}/containers/{id}")).send()).unwrap();
        let runtime = std::env::current_exe().unwrap().with_file_name("codeyard-runtime");
        let out = std::process::Command::new(runtime).args(["run", "-v", "panel-data:/data:ro", "alpine", "cat", "/data/index.html"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.stdout, b"panel-http\n");
    }
}
