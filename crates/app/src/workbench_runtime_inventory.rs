//! Local runtime inventory: the engine's answer (containers, images, volumes, networks, builds) and its columns.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum InventoryColumn {
    #[default]
    Name,
    State,
    Ports,
    Size,
    Created,
}
impl InventoryColumn {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Name => crate::i18n::t("Name"),
            Self::State => crate::i18n::t("Status"),
            Self::Ports => crate::i18n::t("Ports"),
            Self::Size => crate::i18n::t("Disk size"),
            Self::Created => crate::i18n::t("Created"),
        }
    }
    pub(super) fn compare(self, a: &Row, b: &Row) -> std::cmp::Ordering {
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
pub(super) struct Inventory {
    #[serde(default)]
    pub(super) finder_available: bool,
    #[serde(rename = "ClusterID")]
    pub(super) cluster_id: Option<String>,
    pub(super) containers: Vec<Row>,
    pub(super) images: Vec<Row>,
    pub(super) volumes: Vec<Row>,
    pub(super) networks: Vec<Row>,
    #[serde(default)]
    pub(super) builds: Vec<builds::Build>,
    pub(super) build_history_error: Option<String>,
    pub(super) default_builder: Option<String>,
    pub(super) builder_setting_error: Option<String>,
    pub(super) build_cache_bytes: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Row {
    #[serde(default, rename = "USBTarget")]
    pub(super) usb_target: bool,
    #[serde(default, rename = "USBPorts")]
    pub(super) usb_ports: Vec<String>,
    #[serde(rename = "ID")]
    pub(super) id: String,
    pub(super) name: String,
    pub(super) detail: String,
    pub(super) state: String,
    pub(super) exit_code: Option<i32>,
    #[serde(default)]
    pub(super) created: String,
    pub(super) project: String,
    #[serde(default)]
    pub(super) service: String,
    #[serde(default)]
    pub(super) compose_files: Vec<String>,
    #[serde(default)]
    pub(super) depends_on: Vec<String>,
    #[serde(default)]
    pub(super) ports: Vec<String>,
    #[serde(default)]
    pub(super) mounts: Vec<String>,
    pub(super) allocated_bytes: Option<u64>,
    pub(super) memory_bytes: Option<u64>,
    #[serde(default, rename = "OOMKilled")]
    pub(super) oom_killed: bool,
    #[serde(default)]
    pub(super) supports_exec: bool,
    #[serde(default)]
    pub(super) paused: bool,
    #[serde(default)]
    pub(super) bundled: bool,
    #[serde(default)]
    pub(super) command: Vec<String>,
    #[serde(default)]
    pub(super) working_dir: String,
    #[serde(rename = "CPUPercent")]
    pub(super) cpu_percent: Option<f64>,
    #[serde(default)]
    pub(super) used_by: Vec<String>,
}

impl Row {
    pub(super) fn web_url(&self, port: u16) -> String {
        let dns_label =
            |s: &str| !s.is_empty() && s.len() <= 63 && !s.starts_with('-') && !s.ends_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if dns_label(&self.service) && dns_label(&self.project) {
            format!("http://{}.{}.localhost:{port}", self.service, self.project)
        } else {
            format!("http://127.0.0.1:{port}")
        }
    }

    pub(super) fn usage(&self) -> Option<String> {
        let memory = self.memory_bytes?;
        let ram = format!("{:.1} MiB RAM", memory as f64 / 1_048_576.0);
        Some(match self.cpu_percent {
            Some(cpu) => format!("{cpu:.1}% CPU · {ram}"),
            None => ram,
        })
    }

    pub(super) fn state_label(&self) -> String {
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
            _ => super::super::container_browser_glue::state_label(&self.state),
        }
    }
}
