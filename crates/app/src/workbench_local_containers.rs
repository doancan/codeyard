//! Local runtime inventory. Opening the page only reads from the private engine socket.
use super::*;
#[path = "workbench_runtime_batch.rs"]
mod batch;
#[path = "workbench_runtime_builds.rs"]
mod builds;
#[path = "workbench_runtime_cluster.rs"]
mod cluster;
#[path = "workbench_runtime_domains.rs"]
mod domains;
#[path = "workbench_runtime_image.rs"]
mod image_detail;
#[path = "workbench_runtime_login.rs"]
mod login;
#[path = "workbench_runtime_panes.rs"]
mod panes;
#[path = "workbench_runtime_project.rs"]
mod project;
#[path = "workbench_runtime_pull.rs"]
mod pull;
#[path = "workbench_runtime_registries.rs"]
mod registries;
#[path = "workbench_runtime_scan.rs"]
mod scan;
#[path = "workbench_runtime_usb.rs"]
mod usb;
#[path = "workbench_runtime_vm_settings.rs"]
mod vm_settings;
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
    Builds,
    Kubernetes,
    Usb,
}

impl Section {
    fn glyph(self) -> &'static str {
        match self {
            Self::Containers => "runtime-cube",
            Self::Compose | Self::Images | Self::Builds => "runtime-stack",
            Self::Volumes => "runtime-volume",
            Self::Usb => "plug",
            Self::Networks | Self::Kubernetes => "runtime-network",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Containers => crate::i18n::t("Containers"),
            Self::Compose => "Compose",
            Self::Images => crate::i18n::t("Images"),
            Self::Volumes => crate::i18n::t("Volumes"),
            Self::Networks => crate::i18n::t("Networks"),
            Self::Builds => crate::i18n::t("Builds"),
            Self::Kubernetes => "Kubernetes",
            Self::Usb => "USB",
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
    #[serde(default)]
    finder_available: bool,
    #[serde(rename = "ClusterID")]
    cluster_id: Option<String>,
    containers: Vec<Row>,
    images: Vec<Row>,
    volumes: Vec<Row>,
    networks: Vec<Row>,
    #[serde(default)]
    builds: Vec<builds::Build>,
    build_history_error: Option<String>,
    default_builder: Option<String>,
    builder_setting_error: Option<String>,
    build_cache_bytes: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Row {
    #[serde(default, rename = "USBTarget")]
    usb_target: bool,
    #[serde(default, rename = "USBPorts")]
    usb_ports: Vec<String>,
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
    compose_files: Vec<String>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    ports: Vec<String>,
    #[serde(default)]
    mounts: Vec<String>,
    allocated_bytes: Option<u64>,
    memory_bytes: Option<u64>,
    #[serde(default, rename = "OOMKilled")]
    oom_killed: bool,
    #[serde(default)]
    supports_exec: bool,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    bundled: bool,
    #[serde(default)]
    command: Vec<String>,
    #[serde(default)]
    working_dir: String,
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
        if self.paused {
            return crate::i18n::t("Paused").into();
        }
        if self.oom_killed {
            return crate::i18n::t("Killed by the memory limit").into();
        }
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
    image: Option<String>,
    section: Section,
    detail: Option<(String, bool)>,
    project: Option<(String, project::Tab)>,
}

#[derive(Default)]
pub struct Local {
    domains: Option<domains::Form>,
    login: login::Preference,
    vm_settings: Option<vm_settings::Form>,
    registries: Option<registries::Form>,
    usb: usb::Panel,
    cluster_pods: Option<(String, String)>,
    pull: pull::Pull,
    build_security: Option<String>,
    build_layers: Option<String>,
    build_log: Option<(String, builds::Log)>,
    scans: std::collections::HashMap<String, scan::Scan>,
    image_history: Option<image_detail::History>,
    panes: panes::Panes,
    image: Option<String>,
    project: Option<(String, project::Tab)>,
    project_config: Option<project::Config>,
    config_task: Option<gpui::Task<()>>,
    project_output: Option<(String, String)>,
    project_task: Option<gpui::Task<()>>,
    form: Option<CreateForm>,
    inventory: Option<Inventory>,
    checked: bool,
    section: Section,
    navigation: u64,
    folded: Option<bool>,
    selected: std::collections::HashSet<String>,
    samples: std::collections::HashMap<String, std::collections::VecDeque<(Option<f64>, u64)>>,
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
    log_search: Option<(Entity<TextField>, gpui::Subscription)>,
    log_problems: bool,
    paused: bool,
    last_update: Option<std::time::Instant>,
    error: Option<String>,
    working: bool,
    task: Option<gpui::Task<()>>,
    timer: Option<gpui::Task<()>>,
}

impl Local {
    fn location(&self) -> Location {
        Location {
            image: self.image.clone(),
            section: self.section,
            project: self.project.clone(),
            detail: self.logs.as_ref().map(|(id, _)| (id.clone(), self.overview)),
        }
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
    memory: Entity<TextField>,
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
            let (pair, protocol) = pair.rsplit_once('/').unwrap_or((&pair, "tcp"));
            if !matches!(protocol, "tcp" | "udp") {
                return Err(crate::i18n::t("Use tcp or udp for the port protocol.").into());
            }
            let Some((host, guest)) = pair.split_once(':').and_then(|(h, g)| Some((port(h)?, port(g)?))) else {
                return Err(crate::i18n::t("Enter ports as HOST:CONTAINER.").into());
            };
            ports.entry(format!("{guest}/{protocol}")).or_default().push(serde_json::json!({"HostIp":"127.0.0.1", "HostPort":host.to_string()}));
        }
        let env = words(&self.env)?;
        if env.iter().any(|entry| !entry.split_once('=').is_some_and(|(key, _)| !key.is_empty())) {
            return Err(crate::i18n::t("Enter environment variables as KEY=value.").into());
        }
        let mut body =
            serde_json::json!({"Image":image, "Cmd":words(&self.command)?, "Env":env, "HostConfig":{"PortBindings":ports, "Binds":words(&self.mounts)?}});
        let limit = self.memory.read(cx).text().trim();
        if !limit.is_empty() {
            let bytes = limit
                .parse::<i64>()
                .ok()
                .filter(|n| *n >= 6)
                .and_then(|n| n.checked_mul(1 << 20))
                .ok_or_else(|| crate::i18n::t("Enter a whole memory limit of at least 6 MiB.").to_owned())?;
            body["HostConfig"]["Memory"] = bytes.into();
        }
        Ok(CreateSpec { image, name: self.name.read(cx).text().trim().into(), body })
    }
}

pub(super) enum Request {
    Refresh,
    Cluster(cluster::Action),
    Usb { id: String, port: String, attach: bool },
    Batch(Vec<batch::Item>),
    ClearBuildCache,
    BuildLog(String),
    SetBuilder(&'static str),
    ImageHistory(String),
    RemoveImage(String, String),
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
    fn filtered_text(&self, query: &str, problems: bool) -> String {
        if self.text.is_empty() {
            return crate::i18n::t("No log output yet.").to_owned();
        }
        if query.is_empty() && !problems {
            return self.text.clone();
        }
        let lines = crate::container_logs::parse_local(&self.text);
        let visible = crate::container_logs::visible(&lines, query, problems);
        if visible.is_empty() {
            return crate::i18n::t("No log lines match the current filters.").to_owned();
        }
        visible.into_iter().map(|line| line.full.as_str()).collect::<Vec<_>>().join("\n")
    }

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
    build_log: Option<(String, builds::Log)>,
    cluster_pods: Option<(String, String)>,
    image_history: Option<image_detail::History>,
    inventory: Result<Option<Inventory>, String>,
    logs: Option<(String, LogTail)>,
    action_error: Option<String>,
}

fn runtime_socket() -> Result<std::path::PathBuf, String> {
    let root = std::env::var_os("CODEYARD_RUNTIME_STORE")
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::data_dir().map(|p| p.join("Codeyard/runtime")))
        .ok_or("Missing runtime directory")?;
    Ok(root.join("docker.sock"))
}

fn engine_client() -> Result<Client, String> {
    Client::builder().no_proxy().unix_socket(runtime_socket()?).timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())
}

pub(crate) fn shutdown_on_quit() -> Result<(), String> {
    if !runtime_socket()?.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    // The engine acknowledges before it stops the workloads. GPUI gives quit futures only 100 ms.
    response(engine_client()?.post(format!("{ENGINE}/codeyard/shutdown")).timeout(Duration::from_secs(1)).send())?;
    Ok(())
}

fn read_log_tail(client: &Client, id: &str, previous: Option<LogTail>) -> Result<Option<LogTail>, String> {
    let mut tail = previous.unwrap_or_default();
    let res = client.get(format!("{ENGINE}/containers/{id}/logs?stdout=1&stderr=1&codeyard-offset={}", tail.offset)).send().map_err(|e| e.to_string())?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let res = response(Ok(res))?;
    let start = res.headers().get("X-Codeyard-Log-Offset").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok());
    if start != Some(tail.offset) {
        tail = LogTail::default();
    }
    tail.append(res)?;
    Ok(Some(tail))
}
#[path = "workbench_runtime_request.rs"]
mod transport;
#[cfg(test)]
use transport::request;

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
        local.config_task = None;
        local.selected.clear();
        local.section = target.section;
        local.project = target.project;
        local.image = target.image.filter(|name| local.inventory.as_ref().is_some_and(|inventory| inventory.images.iter().any(|row| &row.name == name)));
        local.panes = Default::default();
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
            memory: field("128"),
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
        local.panes = Default::default();
        local.logs = None;
        local.section = Section::Containers;
        local.project = None;
        local.config_task = None;
        local.selected.clear();
        local.image = None;
        local.linked_container = (!id.is_empty()).then(|| id.to_owned());
        self.show_containers(cx);
    }

    pub(crate) fn local_runtime_page(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.remote.docker.local.inventory.is_none() && !host::codeyard_runtime_helper("codeyard-runtime-engine").is_file() {
            return false;
        }
        !self.remote.host.is_remote() && self.remote.docker.monitor.host.is_none() && matches!(self.remote.conn, Conn::Local)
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
        let listing = local.form.is_none() && local.logs.is_none() && local.project.is_none() && local.image.is_none();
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
        if listing
            && section != Section::Kubernetes
            && let Some(field) = self.remote.docker.monitor.browser.field.clone()
        {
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
            .child(div().flex_1().text_size(px(text::XL.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(title));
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
                if let Some(file) = self.active_root(cx).and_then(|r| {
                    ["compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"]
                        .iter()
                        .map(|f| std::path::Path::new(&r).join(f))
                        .find(|f| f.is_file())
                }) {
                    let label = crate::i18n::t("Open workspace Compose project");
                    head = head.child(control("runtime-workspace-project".into(), label, label.into(), false, p, cx, move |w, win, cx| {
                        w.load_runtime_project(None, vec![file.clone()], win, cx)
                    }));
                }
                let label = crate::i18n::t("Start workspace Compose project");
                head = head.child(control("runtime-compose-up".into(), label, label.into(), true, p, cx, |w, win, cx| w.run_container_tool(7, win, cx)));
            } else if !matches!(section, Section::Builds | Section::Kubernetes | Section::Usb) {
                if section == Section::Images && local.inventory.is_some() && local.pull.task.is_none() && local.pull.reference.is_none() {
                    let label = crate::i18n::t("Pull image…");
                    head = head.child(control("pull-open".into(), label, label.into(), true, p, cx, |w, win, cx| {
                        let field = cx.new(|cx| TextField::new("registry/repository:tag", cx).with_tab_stop());
                        win.focus(&field.focus_handle(cx));
                        w.remote.docker.local.pull.reference = Some(field);
                        cx.notify();
                    }));
                }
                let label = crate::i18n::t("Run image…");
                head = head.child(control("runtime-run".into(), label, label.into(), true, p, cx, |w, window, cx| {
                    w.open_create_form("alpine", window, cx);
                }));
            }
        }
        if listing
            && !local.working
            && let Some(data) = &local.inventory
        {
            head = self.runtime_batch_controls(head, section, data, p, cx);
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
            tabs =
                tabs.child(div().px(px(8.)).py(px(5.)).text_size(px(text::XXS.0)).text_color(c(muted)).font_weight(gpui::FontWeight::SEMIBOLD).child("DOCKER")); // i18n-keep: product name
        }
        for tab in
            [Section::Containers, Section::Compose, Section::Images, Section::Volumes, Section::Networks, Section::Builds, Section::Kubernetes, Section::Usb]
        {
            let key = format!("runtime-tab-{}", tab as usize);
            let count = if tab == Section::Usb {
                local.usb.devices.as_ref().map(Vec::len)
            } else {
                local.inventory.as_ref().map(|i| match tab {
                    Section::Containers => i.containers.iter().filter(|c| c.project.is_empty()).count(),
                    Section::Compose => {
                        i.containers.iter().filter(|c| !c.project.is_empty()).map(|c| &c.project).collect::<std::collections::HashSet<_>>().len()
                    }
                    Section::Images => i.images.len(),
                    Section::Volumes => i.volumes.len(),
                    Section::Networks => i.networks.len(),
                    Section::Builds => i.builds.len(),
                    Section::Kubernetes => usize::from(i.cluster_id.is_some()),
                    Section::Usb => unreachable!(),
                })
            };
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
                    if w.remote.docker.local.section != tab
                        || w.remote.docker.local.logs.is_some()
                        || w.remote.docker.local.project.is_some()
                        || w.remote.docker.local.image.is_some()
                    {
                        w.remote.docker.local.remember();
                    }
                    w.remote.docker.local.form = None;
                    w.remote.docker.local.selected.clear();
                    w.remote.docker.local.config_task = None;
                    w.remote.docker.local.domains = None;
                    w.remote.docker.local.vm_settings = None;
                    w.remote.docker.local.registries = None;
                    w.remote.docker.local.section = tab;
                    w.remote.docker.local.image = None;
                    w.remote.docker.local.project = None;
                    w.remote.docker.local.running_filter = None;
                    w.remote.docker.local.sort = InventoryColumn::Name;
                    w.remote.docker.local.descending = false;
                    w.remote.docker.local.navigation += 1;
                    w.remote.docker.local.panes = Default::default();
                    w.remote.docker.local.logs = None;
                    if tab == Section::Usb {
                        w.read_usb_devices(cx);
                    }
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
                    d.child(div().flex_1().font_weight(gpui::FontWeight::SEMIBOLD).child("Codeyard Runtime")).child(div().text_color(c(muted)).child(status)) // i18n-keep: product name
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
                        .child(format!("{:.1} MiB", bytes as f64 / 1048576.)), // i18n-keep: standard binary unit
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
            .text_size(px(text::XXS.0))
            .text_color(c(muted))
            .child(dot())
            .child("Codeyard Runtime") // i18n-keep: product name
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
                .text_size(px(text::XS.0))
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
        if let Some(row) = local.image.as_ref().and_then(|n| local.inventory.as_ref()?.images.iter().find(|r| &r.name == n))
            && section == Section::Images
            && local.form.is_none()
        {
            return shell(self.runtime_image_view(row, p, cx));
        }
        if let Some((name, tab)) = &local.project
            && local.logs.is_none()
            && local.form.is_none()
        {
            return shell(self.runtime_project_view(name, *tab, p, cx));
        }
        let mut view = div().flex_1().min_w_0().min_h_0().flex().flex_col().child(head);
        if listing && section == Section::Images && (local.pull.reference.is_some() || local.pull.status.is_some()) {
            view = view.child(self.pull_controls(p, cx).px(px(18.)).py(px(6.)));
        }
        if let Some(error) = &local.error {
            view = view.child(div().px(px(16.)).py(px(8.)).text_color(c(p.warning)).child(error.clone()));
        }
        let mut list = div().id("runtime-inventory").flex_1().min_h_0().overflow_y_scroll().px(px(18.)).pb(px(16.));
        if listing && section == Section::Containers {
            list = list.child(self.runtime_login_control(p, cx));
        }
        if listing && section == Section::Usb {
            return shell(view.child(list.child(self.usb_view(p, cx))));
        }
        if let Some(form) = &local.form {
            for (id, label, field) in [
                ("runtime-image", crate::i18n::t("Image"), &form.image),
                ("runtime-command", crate::i18n::t("Command"), &form.command),
                ("runtime-name", crate::i18n::t("Name"), &form.name),
                ("runtime-ports", crate::i18n::t("Ports"), &form.ports),
                ("runtime-memory", crate::i18n::t("Memory limit (MiB)"), &form.memory),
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
                    w.remote.docker.local.panes = Default::default();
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
                            .child(div().text_size(px(text::XL.0)).font_weight(gpui::FontWeight::SEMIBOLD).child(row.name.clone()))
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
                    local.panes.active.is_none() && local.overview == overview,
                    p,
                    cx,
                    move |w, _, cx| {
                        w.remote.docker.local.panes.active = None;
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
                detail_tabs = detail_tabs.child(control(
                    "runtime-terminal".into(),
                    label,
                    label.into(),
                    local.panes.active == Some(panes::Tab::Terminal),
                    p,
                    cx,
                    move |w, win, cx| w.runtime_terminal_tab(&terminal_id, win, cx),
                ));
                let file_id = id.clone();
                let label = crate::i18n::t("Files");
                detail_tabs = detail_tabs.child(control(
                    "runtime-file-tab".into(),
                    label,
                    label.into(),
                    local.panes.active == Some(panes::Tab::Files),
                    p,
                    cx,
                    move |w, _, cx| w.runtime_files_tab(&file_id, "/".into(), true, cx),
                ));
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
                        && !port.ends_with("/udp")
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
                    if row.state == "running" && port.ends_with("/tcp") {
                        let selector = match port.split_once(" → ") {
                            Some((host, _)) => host.strip_prefix("127.0.0.1:"),
                            None => Some(port.as_str()),
                        };
                        if let Some(selector) = selector {
                            let selector = selector.to_owned();
                            let cid = id.clone();
                            let https = crate::i18n::t("Open local HTTPS");
                            metadata = metadata.child(control(
                                format!("runtime-https-{selector}"),
                                https,
                                format!("{https} {selector}"),
                                false,
                                p,
                                cx,
                                move |w, _, cx| w.open_runtime_https(cid.clone(), selector.clone(), cx),
                            ));
                        }
                    }
                }
            }
            metadata = metadata.children(row.mounts.iter().cloned());
            if let Some(usage) = row.usage() {
                metadata = metadata.child(usage);
            }
            list = list.child(detail_tabs);
            if local.panes.id == *id && row.supports_exec {
                match local.panes.active {
                    Some(panes::Tab::Terminal) => {
                        if let Some(t) = &local.panes.terminal {
                            return shell(view.child(list.flex().flex_col().child(div().flex_1().min_h(px(180.)).child(t.clone()))));
                        }
                    }
                    Some(panes::Tab::Files) => return shell(view.child(list.child(self.runtime_file_browser(id, p, cx)))),
                    None => {}
                }
            }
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
                if let Some(history) = local.samples.get(id) {
                    for (label, cpu) in [(crate::i18n::t("CPU history"), true), (crate::i18n::t("Memory history"), false)] {
                        let values: Vec<_> = history.iter().map(|(pct, bytes)| if cpu { *pct } else { Some(*bytes as f64 / 1048576.) }).collect();
                        let peak = values.iter().flatten().copied().fold(0.0, f64::max);
                        if values.iter().all(Option::is_none) {
                            continue;
                        }
                        let unit = if cpu { "%" } else { " MiB" };
                        let mut graph = div().flex().items_end().gap(px(1.)).h(px(30.));
                        for value in values {
                            graph = graph.child(div().w(px(3.)).h(px(value.map_or(0., |v| 1. + 28. * (v / peak.max(0.01)) as f32))).bg(c(p.accent)));
                        }
                        facts = facts.child(div().mt(px(8.)).child(format!("{label} · {} {peak:.1}{unit}", crate::i18n::t("Peak"))).child(graph));
                    }
                }
                return shell(view.child(list.child(facts).child(metadata)));
            }

            if let Some((field, _)) = &local.log_search {
                list = list.child(super::container_monitor_glue::search_field("runtime-log-search", field.clone(), p, cx));
            }
            let level = if local.log_problems { crate::i18n::t("Errors and warnings") } else { crate::i18n::t("All levels") };
            let level_filter = control("runtime-log-level".into(), level, level.into(), local.log_problems, p, cx, |w, _, cx| {
                let local = &mut w.remote.docker.local;
                local.log_problems = !local.log_problems;
                cx.notify();
            });
            let pause = if local.paused { crate::i18n::t("Resume log updates") } else { crate::i18n::t("Pause log updates") };
            list = list.child(div().flex().flex_wrap().gap(px(6.)).child(level_filter).child(control(
                "runtime-log-follow".into(),
                pause,
                pause.into(),
                local.paused,
                p,
                cx,
                |w, _, cx| {
                    let local = &mut w.remote.docker.local;
                    local.paused = !local.paused;
                    if local.paused {
                        local.navigation += 1;
                    } else if let Some((id, tail)) = &local.logs {
                        let action = Request::Logs(id.clone(), Some(tail.clone()));
                        w.local_request(action, cx);
                    }
                    cx.notify();
                },
            )));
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
                        .text_size(px(text::XXS.0))
                        .child(logs.filtered_text(local.log_search.as_ref().map_or("", |(f, _)| f.read(cx).text()), local.log_problems)),
                );
        } else if let Some(data) = &local.inventory {
            let rows = match section {
                Section::Containers => {
                    list = list.child(self.vm_controls(p, cx));
                    &data.containers
                }
                Section::Compose => &data.containers,
                Section::Images => {
                    list = list.child(self.registry_controls(p, cx));
                    &data.images
                }
                Section::Volumes => &data.volumes,
                Section::Networks => {
                    list = list.child(self.domain_controls(p, cx));
                    &data.networks
                }
                Section::Usb => return shell(view.child(list.child(self.usb_view(p, cx)))),
                Section::Kubernetes => return shell(view.child(list.child(self.cluster_view(data, p, cx)))),
                Section::Builds => return shell(view.child(list.child(builds::history(self, data, &self.remote.docker.monitor.browser.query, p, cx)))),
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
                .text_size(px(text::XXS.0))
                .text_color(c(muted));
            if containers {
                columns = columns.child(div().w(px(28.)).flex_none());
            }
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
                                .child({
                                    let project = previous.to_owned();
                                    let key = format!("runtime-open-project-{project}");
                                    click_on(
                                        div()
                                            .id(SharedString::from(key.clone()))
                                            .cursor_pointer()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(project.clone()),
                                        Control::button("Compose", key, project.clone(), |_, _| {}),
                                        cx,
                                        move |w, _, _, cx| {
                                            let local = &mut w.remote.docker.local;
                                            local.remember();
                                            local.config_task = None;
                                            local.project = Some((project.clone(), project::Tab::Structure));
                                            cx.notify();
                                        },
                                    )
                                })
                                .child(div().text_size(px(text::XXS.0)).text_color(c(muted)).child(crate::i18n::tf("{} of {} running", &[&running, &total]))),
                        );
                    if !local.working {
                        for (action, label, icon, color, visible) in [
                            ("start", crate::i18n::t("Start"), "play", p.success, running < total),
                            ("restart", crate::i18n::t("Restart"), "refresh-cw", muted, running > 0),
                            ("stop", crate::i18n::t("Stop"), "square", p.danger, running > 0),
                        ] {
                            let project = row.project.clone();
                            if !visible {
                                continue;
                            }
                            group = group.child(icon_action(
                                format!("runtime-project-{action}-{project}"),
                                icon,
                                format!("{label} {project}"),
                                color,
                                p,
                                cx,
                                move |w, _, cx| w.local_request(Request::Project(project.clone(), action), cx),
                            ));
                        }
                        let project = row.project.clone();
                        let label = crate::i18n::t("Remove project");
                        group = group.child(icon_action(
                            format!("runtime-project-down-{project}"),
                            "trash",
                            format!("{label} {project}"),
                            p.danger,
                            p,
                            cx,
                            move |_, win, cx| {
                                let detail = crate::i18n::tf("Remove the containers and project networks for {}? Named volumes are kept.", &[&project]);
                                let answer = crate::questions::file_batch(label, &detail, label, true).ask(win, cx);
                                let project = project.clone();
                                cx.spawn(async move |this, cx| {
                                    if answer.await == Some(0) {
                                        this.update(cx, |w, cx| w.local_request(Request::Project(project, "down"), cx)).ok();
                                    }
                                })
                                .detach();
                            },
                        ));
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
                            .child(div().truncate().text_size(px(text::XXS.0)).text_color(c(muted)).child(row.detail.clone())),
                    );
                if !row.used_by.is_empty() {
                    name = name.child(
                        div().truncate().text_size(px(text::XXS.0)).text_color(c(muted)).child(crate::i18n::tf("Used by {}", &[&row.used_by.join(", ")])),
                    );
                }
                let name = if section == Section::Images {
                    image_detail::image_link(name, row, format!("image-inspect-{}", row.name), cx)
                } else if containers && !local.working {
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
                    .when(containers, |d| {
                        let id = row.id.clone();
                        let selected = local.selected.contains(&id);
                        d.child(icon_action(
                            format!("runtime-select-{id}"),
                            if selected { "check" } else { "square" },
                            format!("{} {}", crate::i18n::t("Select"), row.name),
                            if selected { p.accent } else { muted },
                            p,
                            cx,
                            move |w, _, cx| {
                                let set = &mut w.remote.docker.local.selected;
                                if !set.remove(&id) {
                                    set.insert(id.clone());
                                }
                                cx.notify();
                            },
                        ))
                    })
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
                        Section::Builds => crate::i18n::t("No builds yet."),
                        Section::Kubernetes => crate::i18n::t("No local cluster"),
                        Section::Usb => crate::i18n::t("No USB devices"),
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
#[path = "workbench_local_containers_tests.rs"]
mod tests;
