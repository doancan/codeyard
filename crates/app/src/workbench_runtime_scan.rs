use super::*;
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Scan {
    task: Option<gpui::Task<()>>,
    result: Option<Result<Reports, String>>,
}

struct Reports {
    history: Vec<ReportEntry>,
    match_count: usize,
    findings: Vec<Finding>,
}

#[derive(Deserialize)]
struct ReportEntry {
    path: PathBuf,
    created: String,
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
    #[serde(rename = "dataSource")]
    data_source: Option<String>,
}

impl Vulnerability {
    fn advisory(&self) -> Option<reqwest::Url> {
        let url = reqwest::Url::parse(self.data_source.as_deref()?).ok()?;
        (url.scheme() == "https" && url.has_host() && url.username().is_empty() && url.password().is_none()).then_some(url)
    }
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
}

fn reports(id: &str, run: bool) -> Result<Reports, String> {
    let helper = host::codeyard_runtime_helper("codeyard-runtime-engine");
    let invoke = |args: &[&str]| {
        let out = std::process::Command::new(&helper).args(args).output().map_err(|e| e.to_string())?;
        if out.status.success() { Ok(out.stdout) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
    };
    if run {
        invoke(&["scan", id])?;
    }
    let history: Vec<ReportEntry> = serde_json::from_slice(&invoke(&["scan", "--history", "--json", id])?).map_err(|e| e.to_string())?;
    let mut findings = Vec::new();
    if let Some(latest) = history.first() {
        #[derive(Deserialize)]
        struct Report {
            matches: Vec<Finding>,
        }
        let file = std::fs::File::open(&latest.path).map_err(|e| e.to_string())?;
        let report: Report = serde_json::from_reader(std::io::BufReader::new(file)).map_err(|e| e.to_string())?;
        findings = report.matches;
        findings.sort_by_key(|f| match f.vulnerability.severity.as_str() {
            "Critical" => 0,
            "High" => 1,
            "Medium" => 2,
            "Low" => 3,
            "Negligible" => 4,
            _ => 5,
        });
    }
    let match_count = findings.len();
    findings.truncate(5);
    Ok(Reports { history, match_count, findings })
}

impl Workbench {
    pub(super) fn load_scan(&mut self, id: String, run: bool, cx: &mut Context<Self>) {
        let scan = self.remote.docker.local.scans.entry(id.clone()).or_default();
        if scan.task.is_some() {
            return;
        }
        let work = cx.background_executor().spawn({
            let id = id.clone();
            async move { reports(&id, run) }
        });
        scan.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |w, cx| {
                let scan = w.remote.docker.local.scans.entry(id).or_default();
                scan.result = Some(result);
                scan.task = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn runtime_scan_view(&self, id: &str, surface: &'static str, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let mut view = div().flex().flex_col().gap(px(6.));
        let scan = self.remote.docker.local.scans.get(id);
        if scan.is_some_and(|s| s.task.is_some()) {
            return view.child(crate::i18n::t("Loading scan results…"));
        }
        let mut actions = div().flex().flex_wrap().gap(px(8.));
        for (key, label, run) in [("image-scan", crate::i18n::t("Scan image"), true), ("scan-history", crate::i18n::t("Scan history"), false)] {
            let id = id.to_owned();
            actions = actions.child(control(key.into(), label, label.into(), false, p, cx, move |w, _, cx| w.load_scan(id.clone(), run, cx)));
        }
        view = view.child(actions);
        let Some(result) = scan.and_then(|s| s.result.as_ref()) else { return view };
        let data = match result {
            Ok(data) => data,
            Err(err) => return view.child(div().text_color(c(p.warning)).child(err.clone())),
        };
        if data.history.is_empty() {
            return view.child(crate::i18n::t("No scans yet."));
        }
        let summary = crate::i18n::tf("Latest scan · {} matches", &[&data.match_count]);
        view =
            view.child(div().relative().child(summary.clone()).child(crate::a11y_controls::said(surface, "scan-summary", accesskit::Role::Heading, summary)));
        for (i, f) in data.findings.iter().enumerate() {
            let text = format!("{} · {} · {} {}", f.vulnerability.severity, f.vulnerability.id, f.artifact.name, f.artifact.version);
            let key = format!("scan-match-{i}");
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
                view = view.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(f.vulnerability.severity.clone())
                        .child(link)
                        .child(format!("{} {}", f.artifact.name, f.artifact.version)),
                );
            } else {
                view = view.child(div().relative().child(text.clone()).child(crate::a11y_controls::said(surface, key, accesskit::Role::Label, text)));
            }
        }
        for (i, entry) in data.history.iter().enumerate() {
            let label = crate::i18n::t("Open scan report");
            let accessible = format!("{label} {}", entry.created);
            let path = entry.path.clone();
            let button = control(format!("open-scan-{i}"), label, accessible, false, p, cx, move |w, win, cx| match host::try_local() {
                Ok(local) => w.open_file_on(Arc::new(local), path.to_string_lossy().into_owned(), win, cx),
                Err(err) => w.notify(NoticeSource::App, Notice::Error(err.to_string().into())),
            });
            view = view.child(div().flex().flex_wrap().gap(px(8.)).child(button).child(entry.created.clone()));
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
