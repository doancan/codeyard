use super::*;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Scan {
    page: usize,
    fixable_only: bool,
    open_description: Option<usize>,
    task: Option<gpui::Task<()>>,
    result: Option<Result<Reports, String>>,
}

#[derive(Clone)]
pub(super) enum ScanRequest {
    Run,
    Latest,
    Saved(PathBuf),
}

struct Reports {
    selected: usize,
    history: Vec<ReportEntry>,
    layers: Vec<String>,
    instructions: Vec<String>,
    matches_build_image: bool,
    fixable_count: usize,
    findings: Vec<Finding>,
}

#[derive(Deserialize)]
struct ReportEntry {
    path: PathBuf,
    sbom: Option<PathBuf>,
    created: String,
    summary: Option<ScanSummary>,
}

#[derive(Deserialize)]
struct ScanSummary {
    total: usize,
    fixable: usize,
    severities: std::collections::BTreeMap<String, usize>,
}

#[derive(Deserialize)]
struct Finding {
    vulnerability: Vulnerability,
    artifact: Package,
}

#[derive(Deserialize)]
struct Vulnerability {
    id: String,
    severity: String,
    description: Option<String>,
    #[serde(rename = "dataSource")]
    data_source: Option<String>,
    fix: Option<Fix>,
}

#[derive(Deserialize)]
struct Fix {
    versions: Option<Vec<String>>,
}

impl Vulnerability {
    fn fix_versions(&self) -> &[String] {
        self.fix.as_ref().and_then(|fix| fix.versions.as_deref()).unwrap_or_default()
    }

    fn advisory(&self) -> Option<reqwest::Url> {
        let url = reqwest::Url::parse(self.data_source.as_deref()?).ok()?;
        (url.scheme() == "https" && url.has_host() && url.username().is_empty() && url.password().is_none()).then_some(url)
    }
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    locations: Option<Vec<Location>>,
}

#[derive(Deserialize)]
struct Location {
    #[serde(rename = "layerID")]
    layer_id: Option<String>,
}

impl Package {
    fn layer_numbers(&self, layers: &[String]) -> Vec<usize> {
        let mut numbers: Vec<_> = self
            .locations
            .iter()
            .flatten()
            .filter_map(|loc| {
                let id = loc.layer_id.as_deref().filter(|id| !id.is_empty())?;
                let mut matches = layers.iter().enumerate().filter(|(_, digest)| digest.as_str() == id);
                let (index, _) = matches.next()?;
                matches.next().is_none().then_some(index + 1)
            })
            .collect();
        numbers.sort_unstable();
        numbers.dedup();
        numbers
    }
}

fn verified_layer_instructions(encoded: &str, image_id: &str, layers: &[String]) -> Option<Vec<String>> {
    #[derive(Deserialize)]
    struct Config {
        rootfs: RootFs,
        #[serde(default)]
        history: Vec<Step>,
    }
    #[derive(Deserialize)]
    struct RootFs {
        diff_ids: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Step {
        #[serde(default)]
        empty_layer: bool,
        #[serde(default)]
        created_by: String,
    }

    let raw = crate::texttools::base64_decode(encoded)?;
    if image_id.strip_prefix("sha256:")? != crate::update::sha256_hex(raw.as_bytes()) {
        return None;
    }
    let config: Config = serde_json::from_str(&raw).ok()?;
    if config.rootfs.diff_ids != layers {
        return None;
    }
    let instructions: Vec<_> = config.history.into_iter().filter(|step| !step.empty_layer).map(|step| step.created_by).collect();
    Some(if instructions.len() == layers.len() { instructions } else { Vec::new() })
}

fn severity_rank(level: &str) -> usize {
    match level {
        "Critical" => 0,
        "High" => 1,
        "Medium" => 2,
        "Low" => 3,
        "Negligible" => 4,
        _ => 5,
    }
}

fn reports(id: &str, request: ScanRequest) -> Result<Reports, String> {
    let helper = host::codeyard_runtime_helper("codeyard-runtime-engine");
    let invoke = |args: &[&str]| {
        let out = std::process::Command::new(&helper).args(args).output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(out.stdout) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    };
    if matches!(request, ScanRequest::Run) {
        invoke(&["scan", id])?;
    }
    let history: Vec<ReportEntry> = serde_json::from_slice(&invoke(&["scan", "--history", "--json", id])?).map_err(|e| e.to_string())?;
    let mut findings = Vec::new();
    let mut layers = Vec::new();
    let mut instructions = Vec::new();
    let mut matches_build_image = false;
    let selected = match request {
        ScanRequest::Saved(path) => {
            history.iter().position(|entry| entry.path == path).ok_or_else(|| crate::i18n::t("This scan is no longer available.").to_owned())?
        }
        _ => 0,
    };
    if let Some(entry) = history.get(selected) {
        #[derive(Deserialize)]
        struct Report {
            matches: Vec<Finding>,
            source: Option<serde_json::Value>,
        }
        let file = std::fs::File::open(&entry.path).map_err(|e| e.to_string())?;
        let report: Report = serde_json::from_reader(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
        if let Some(target) = report.source.as_ref().and_then(|s| s.get("target"))
            && let Some(config_id) = target["imageID"].as_str()
            && let Some(entries) = target["layers"].as_array()
        {
            let digests: Vec<_> = entries.iter().map(|entry| entry["digest"].as_str().unwrap_or_default().to_owned()).collect();
            let verified = target["config"].as_str().and_then(|raw| verified_layer_instructions(raw, config_id, &digests));
            matches_build_image = config_id == id;
            // The bundled runtime ID can differ from the exported config ID.
            // In that case only use layer evidence verified inside this report.
            if matches_build_image || verified.is_some() {
                layers = digests;
                instructions = verified.unwrap_or_default();
            }
        }
        findings = report.matches;
        findings.sort_by_key(|f| severity_rank(&f.vulnerability.severity));
    }
    let fixable_count = findings.iter().filter(|f| !f.vulnerability.fix_versions().is_empty()).count();
    Ok(Reports { selected, history, layers, instructions, matches_build_image, fixable_count, findings })
}

fn download_sbom(source: &Path) -> io::Result<PathBuf> {
    let downloads = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
        .ok_or_else(|| io::Error::other(crate::i18n::t("Downloads folder unavailable")))?;
    let scan = source.parent().and_then(Path::file_name).and_then(|s| s.to_str()).ok_or_else(|| io::Error::other("Missing scan identifier"))?;
    let mut input = std::fs::File::open(source)?;
    std::fs::create_dir_all(&downloads)?;
    let mut staged = tempfile::NamedTempFile::new_in(&downloads)?;
    io::copy(&mut input, &mut staged)?;
    for n in 1_u64.. {
        let name = if n == 1 { format!("scan-{scan}.cdx.json") } else { format!("scan-{scan} ({n}).cdx.json") };
        let destination = downloads.join(name);
        match staged.persist_noclobber(&destination) {
            Ok(_) => return Ok(destination),
            Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => staged = err.file,
            Err(err) => return Err(err.error),
        }
    }
    Err(io::Error::other("No available SBOM filename"))
}

impl Workbench {
    pub(super) fn load_scan(&mut self, id: String, request: ScanRequest, cx: &mut Context<Self>) {
        let scan = self.remote.docker.local.scans.entry(id.clone()).or_default();
        if scan.task.is_some() {
            return;
        }
        let work = cx.background_executor().spawn({
            let id = id.clone();
            async move { reports(&id, request) }
        });
        scan.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |w, cx| {
                let scan = w.remote.docker.local.scans.entry(id).or_default();
                scan.page = 0;
                scan.open_description = None;
                scan.result = Some(result);
                scan.task = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn runtime_scan_view(&self, id: &str, surface: &'static str, base_layers: Option<usize>, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let mut view = div().flex().flex_col().gap(px(6.));
        let scan = self.remote.docker.local.scans.get(id);
        if scan.is_some_and(|s| s.task.is_some()) {
            return view.child(crate::i18n::t("Loading scan results…"));
        }
        let mut actions = div().flex().flex_wrap().gap(px(8.));
        for (key, label, request) in
            [("image-scan", crate::i18n::t("Scan image"), ScanRequest::Run), ("scan-history", crate::i18n::t("Scan history"), ScanRequest::Latest)]
        {
            let id = id.to_owned();
            actions = actions.child(control(key.into(), label, label.into(), false, p, cx, move |w, _, cx| w.load_scan(id.clone(), request.clone(), cx)));
        }
        view = view.child(actions);
        let Some(scan) = scan else { return view };
        let Some(result) = &scan.result else { return view };
        let data = match result {
            Ok(data) => data,
            Err(err) => return view.child(div().text_color(c(p.warning)).child(err.clone())),
        };
        if data.history.is_empty() {
            return view.child(crate::i18n::t("No scans yet."));
        }
        let summary = if data.selected == 0 {
            crate::i18n::tf("Latest scan · {} matches", &[&data.findings.len()])
        } else if data.findings.len() == 1 {
            crate::i18n::tf("Scan from {} · 1 match", &[&data.history[data.selected].created])
        } else {
            crate::i18n::tf("Scan from {} · {} matches", &[&data.history[data.selected].created, &data.findings.len()])
        };
        view =
            view.child(div().relative().child(summary.clone()).child(crate::a11y_controls::said(surface, "scan-summary", accesskit::Role::Heading, summary)));
        const PAGE_SIZE: usize = 5;
        let count = if scan.fixable_only { data.fixable_count } else { data.findings.len() };
        let start = scan.page * PAGE_SIZE;
        let mut paging = div().flex().flex_wrap().gap(px(8.));
        let filter_id = id.to_owned();
        let label = crate::i18n::t("With a fix");
        paging = paging.child(control("scan-fixable".into(), label, label.into(), scan.fixable_only, p, cx, move |w, _, cx| {
            if let Some(scan) = w.remote.docker.local.scans.get_mut(&filter_id) {
                scan.fixable_only = !scan.fixable_only;
                scan.page = 0;
                scan.open_description = None;
                cx.notify();
            }
        }));
        for (key, label, page) in [
            ("scan-prev", crate::i18n::t("Previous page"), scan.page.checked_sub(1)),
            ("scan-next", crate::i18n::t("Next page"), (start + PAGE_SIZE < count).then_some(scan.page + 1)),
        ] {
            if let Some(page) = page {
                let id = id.to_owned();
                paging = paging.child(control(key.into(), label, label.into(), false, p, cx, move |w, _, cx| {
                    if let Some(scan) = w.remote.docker.local.scans.get_mut(&id) {
                        scan.page = page;
                        scan.open_description = None;
                        cx.notify();
                    }
                }));
            }
        }
        let end = (start + PAGE_SIZE).min(count);
        let first = (start + 1).min(count);
        let range = crate::i18n::tf("{}–{} of {} matches", &[&first, &end, &count]);
        view = view.child(paging.child(div().relative().child(range.clone()).child(crate::a11y_controls::said(
            surface,
            "scan-range",
            accesskit::Role::Label,
            range,
        ))));
        for (i, f) in data.findings.iter().filter(|f| !scan.fixable_only || !f.vulnerability.fix_versions().is_empty()).skip(start).take(PAGE_SIZE).enumerate()
        {
            let mut package = format!("{} {}", f.artifact.name, f.artifact.version);
            let versions = f.vulnerability.fix_versions();
            if !versions.is_empty() {
                package.push_str(" · ");
                package.push_str(&crate::i18n::tf("Fixed in {}", &[&versions.join(", ")]));
            }
            for number in f.artifact.layer_numbers(&data.layers) {
                package.push_str(" · ");
                package.push_str(&crate::i18n::tf("Layer {}", &[&number]));
                if let Some(base) = base_layers.filter(|&n| data.matches_build_image && n <= data.layers.len()) {
                    package.push_str(" · ");
                    package.push_str(if number <= base { crate::i18n::t("From the base image") } else { crate::i18n::t("Added by this build") });
                }
                if let Some(instruction) = data.instructions.get(number - 1).filter(|cmd| !cmd.trim().is_empty()) {
                    package.push_str(" · ");
                    package.push_str(instruction);
                }
            }
            let text = format!("{} · {} · {package}", f.vulnerability.severity, f.vulnerability.id);
            let key = format!("scan-match-{i}");
            let mut row = div().flex().flex_wrap().gap(px(6.));
            if let Some(url) = f.vulnerability.advisory() {
                let selector = format!("scan-advisory-{i}");
                let link = div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .cursor_pointer()
                    .text_color(c(p.accent))
                    .underline()
                    .child(f.vulnerability.id.clone());
                let link = click_on(link, Control::new(surface, key, accesskit::Role::Link, text), cx, move |_, _, _, cx| cx.open_url(url.as_str()));
                row = row.child(f.vulnerability.severity.clone()).child(link).child(package);
            } else {
                row = row.child(div().relative().child(text.clone()).child(crate::a11y_controls::said(surface, key, accesskit::Role::Label, text)));
            }
            if let Some(description) = f.vulnerability.description.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let expanded = scan.open_description == Some(i);
                let label = crate::i18n::t("Description");
                let selector = format!("scan-description-{i}");
                let action =
                    Control::new(surface, selector.clone(), accesskit::Role::Button, format!("{label} · {} · {}", f.vulnerability.id, f.artifact.name))
                        .expanded(expanded);
                let button =
                    super::super::container_monitor_glue::button(SharedString::from(selector.clone()), label, p).debug_selector(move || selector.clone());
                let id = id.to_owned();
                row = row.child(click_on(button, action, cx, move |w, _, _, cx| {
                    if let Some(scan) = w.remote.docker.local.scans.get_mut(&id) {
                        scan.open_description = (!expanded).then_some(i);
                        cx.notify();
                    }
                }));
                if expanded {
                    let content = div().relative().child(description.to_owned()).child(crate::a11y_controls::said(
                        surface,
                        format!("scan-description-text-{i}"),
                        accesskit::Role::Label,
                        description.to_owned(),
                    ));
                    view = view.child(row).child(content);
                    continue;
                }
            }
            view = view.child(row);
        }
        for (i, entry) in data.history.iter().enumerate() {
            let mut row = div().flex().flex_wrap().gap(px(8.));
            if data.history.len() > 1 {
                let selected = data.selected == i;
                let label = if selected { crate::i18n::t("Showing findings") } else { crate::i18n::t("View findings") };
                let path = entry.path.clone();
                let image_id = id.to_owned();
                row = row.child(control(format!("view-findings-{i}"), label, format!("{label} {}", entry.created), selected, p, cx, move |w, _, cx| {
                    if !selected {
                        w.load_scan(image_id.clone(), ScanRequest::Saved(path.clone()), cx);
                    }
                }));
            }
            for (key, label, path) in
                [("open-scan", crate::i18n::t("Open scan report"), Some(&entry.path)), ("open-sbom", crate::i18n::t("Open SBOM"), entry.sbom.as_ref())]
            {
                let Some(path) = path.cloned() else { continue };
                let accessible = format!("{label} {}", entry.created);
                row = row.child(control(format!("{key}-{i}"), label, accessible, false, p, cx, move |w, win, cx| match host::try_local() {
                    Ok(local) => w.open_file_on(Arc::new(local), path.to_string_lossy().into_owned(), win, cx),
                    Err(err) => w.notify(NoticeSource::App, Notice::Error(err.to_string().into())),
                }));
            }
            if let Some(path) = entry.sbom.clone() {
                let label = crate::i18n::t("Save SBOM to Downloads");
                row = row.child(control(format!("download-sbom-{i}"), label, format!("{label} {}", entry.created), false, p, cx, move |_, _, cx| {
                    let path = path.clone();
                    let save = cx.background_executor().spawn(async move { download_sbom(&path) });
                    cx.spawn(async move |this, cx| {
                        let notice = match save.await {
                            Ok(path) => Notice::Info(crate::i18n::tf("SBOM saved to {}", &[&path.display()]).into()),
                            Err(err) => Notice::Error(err.to_string().into()),
                        };
                        this.update(cx, |w, _| w.notify(NoticeSource::App, notice)).ok();
                    })
                    .detach();
                }));
            }
            let mut summary = entry.created.clone();
            if let Some(counts) = &entry.summary {
                let mut levels: Vec<_> = counts.severities.iter().collect();
                levels.sort_by_key(|(name, _)| severity_rank(name));
                summary.push_str(" · ");
                summary.push_str(&crate::i18n::tf("{} matches · {} with a fix", &[&counts.total, &counts.fixable]));
                for (level, n) in levels {
                    summary.push_str(&format!(" · {level} {n}"));
                }
            }
            view = view.child(row.child(div().relative().child(summary.clone()).child(crate::a11y_controls::said(
                surface,
                format!("scan-history-summary-{i}"),
                accesskit::Role::Label,
                summary,
            ))));
        }
        view
    }
}

#[cfg(test)]
mod tests {
    use super::Vulnerability;

    #[test]
    fn only_https_advisories_become_links() {
        for source in
            [None, Some(""), Some("not a URL"), Some("file:///tmp/report"), Some("http://example.org/advisory"), Some("https://user@example.org/item")]
        {
            let finding: Vulnerability = serde_json::from_value(serde_json::json!({"id": "test", "severity": "Low", "dataSource": source})).unwrap();
            assert!(finding.advisory().is_none());
        }
        let older: Vulnerability = serde_json::from_str(r#"{"id":"test","severity":"Low"}"#).unwrap();
        assert!(older.advisory().is_none());
        let finding: Vulnerability = serde_json::from_str(r#"{"id":"test","severity":"Low","dataSource":"https://example.org/advisory"}"#).unwrap();
        assert_eq!(finding.advisory().unwrap().as_str(), "https://example.org/advisory");
    }
}
