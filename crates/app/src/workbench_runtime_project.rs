//! Project-scoped Compose actions. Container labels identify the project independently of the active editor.
use super::*;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Structure,
    Services,
    File,
    Logs,
}

#[derive(Deserialize)]
pub(super) struct Config {
    name: String,
    services: std::collections::BTreeMap<String, Service>,
    #[serde(skip)]
    files: Vec<PathBuf>,
}
#[derive(Deserialize)]
struct Service {
    image: Option<String>,
    #[serde(default)]
    depends_on: std::collections::BTreeMap<String, serde::de::IgnoredAny>,
}

impl Workbench {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn load_runtime_project(&mut self, name: Option<String>, files: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.require_trust(window, cx, move |w, _, cx| {
            let local = &mut w.remote.docker.local;
            local.config_task = Some(cx.spawn(async move |this, cx| {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let mut cmd = crate::docker::Command::docker(None, &[]);
                        cmd.program = std::env::current_exe()
                            .map_err(|e| e.to_string())?
                            .with_file_name("codeyard-runtime")
                            .canonicalize()
                            .map_err(|e| e.to_string())?
                            .with_file_name("codeyard-compose")
                            .to_string_lossy()
                            .into_owned();
                        cmd.cwd = files[0].parent().map(Path::to_path_buf);
                        for f in &files {
                            cmd.args.extend(["-f".into(), f.to_string_lossy().into_owned()]);
                        }
                        if let Some(name) = name {
                            cmd.args.extend(["-p".into(), name]);
                        }
                        cmd.args.extend(["config".into(), "--format".into(), "json".into()]);
                        let output = crate::docker::run(&cmd, &std::sync::atomic::AtomicBool::new(false), |_| {})?;
                        let mut config: Config = serde_json::from_str(&output).map_err(|e| e.to_string())?;
                        config.files = files;
                        Ok::<_, String>(config)
                    })
                    .await;
                this.update(cx, |w, cx| {
                    let local = &mut w.remote.docker.local;
                    match result {
                        Ok(config) => {
                            if local.project.as_ref().is_none_or(|(n, _)| n != &config.name) {
                                local.remember();
                            }
                            local.project = Some((config.name.clone(), Tab::Structure));
                            local.project_config = Some(config);
                        }
                        Err(err) => w.notify(NoticeSource::App, Notice::Error(err.into())),
                    }
                    cx.notify();
                })
                .ok();
            }));
        });
    }
    fn read_project_logs(&mut self, project: String, cx: &mut Context<Self>) {
        let local = &mut self.remote.docker.local;
        let members: Vec<_> =
            local.inventory.iter().flat_map(|i| &i.containers).filter(|r| r.project == project).map(|r| (r.name.clone(), r.id.clone())).collect();
        local.project_output = None;
        local.project_task = Some(cx.spawn(async move |this, cx| {
            let output = cx
                .background_executor()
                .spawn(async move {
                    let mut text = String::new();
                    let client = match engine_client() {
                        Ok(c) => c,
                        Err(err) => return err,
                    };
                    for (name, id) in members {
                        text.push_str(&format!("{name}\n"));
                        match read_log_tail(&client, &id, None) {
                            Ok(Some(tail)) => text.push_str(&tail.text),
                            Ok(_) => text.push_str(crate::i18n::t("No log output yet.")),
                            Err(err) => text.push_str(&err),
                        }
                        text.push('\n');
                    }
                    text
                })
                .await;
            this.update(cx, |w, cx| {
                w.remote.docker.local.project_output = Some((project, output));
                cx.notify();
            })
            .ok();
        }));
    }

    pub(super) fn runtime_project_view(&self, project: &str, tab: Tab, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let local = &self.remote.docker.local;
        let members: Vec<_> = local.inventory.iter().flat_map(|i| &i.containers).filter(|r| r.project == project).collect();
        let config = local.project_config.as_ref().filter(|c| c.name == project);
        let paths: Vec<_> = members
            .iter()
            .find(|r| !r.compose_files.is_empty())
            .map(|r| r.compose_files.iter().map(PathBuf::from).collect())
            .or_else(|| config.map(|c| c.files.clone()))
            .unwrap_or_default();
        let root = self.active_root(cx).and_then(|r| PathBuf::from(r).canonicalize().ok());
        let resolved: Option<Vec<_>> =
            paths.iter().map(|f| f.canonicalize().ok().filter(|f| f.is_file() && root.as_ref().is_some_and(|r| f.starts_with(r)))).collect();
        let mut page = div().flex_1().min_w_0().min_h_0().flex().flex_col().gap(px(12.)).p(px(18.));
        let back = crate::i18n::t("Back");
        page = page.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(control("project-back".into(), back, back.into(), false, p, cx, |w, _, cx| {
                    w.remote.docker.local.remember();
                    w.remote.docker.local.config_task = None;
                    w.remote.docker.local.project = None;
                    cx.notify();
                }))
                .child(div().text_size(px(18.)).font_weight(gpui::FontWeight::SEMIBOLD).child(project.to_owned())),
        );
        let mut tabs = div().flex().flex_wrap().gap(px(6.));
        for (target, label) in [
            (Tab::Structure, crate::i18n::t("Structure")),
            (Tab::Services, crate::i18n::t("Services")),
            (Tab::File, crate::i18n::t("Compose file")),
            (Tab::Logs, crate::i18n::t("Logs")),
        ] {
            let name = project.to_owned();
            tabs = tabs.child(control(format!("project-tab-{}", target as u8), label, label.into(), target == tab, p, cx, move |w, _, cx| {
                w.remote.docker.local.project = Some((name.clone(), target));
                if target == Tab::Logs {
                    w.read_project_logs(name.clone(), cx);
                }
                cx.notify();
            }));
        }
        page = page.child(tabs);
        let mut body = div().id("project-content").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(8.));
        match tab {
            Tab::Structure | Tab::Services => {
                #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                if let Some(files) = resolved.filter(|f| !f.is_empty()) {
                    let label = crate::i18n::t("Read saved Compose configuration");
                    let name = project.to_owned();
                    body = body.child(control("project-read-config".into(), label, label.into(), false, p, cx, move |w, win, cx| {
                        w.load_runtime_project(Some(name.clone()), files.clone(), win, cx)
                    }));
                }
                if let Some(config) = config {
                    for (name, svc) in &config.services {
                        if !members.iter().any(|r| &r.service == name) {
                            let mut item = div().p(px(9.)).bg(c(p.surface)).child(format!("{} · {}", name, crate::i18n::t("Not started")));
                            if let Some(image) = &svc.image {
                                item = item.child(image.clone());
                            }
                            if tab == Tab::Structure && !svc.depends_on.is_empty() {
                                item = item.child(crate::i18n::tf("Depends on {}", &[&svc.depends_on.keys().cloned().collect::<Vec<_>>().join(", ")]));
                            }
                            body = body.child(item);
                        }
                    }
                }
                for row in members {
                    let id = row.id.clone();
                    let name = if row.service.is_empty() { &row.name } else { &row.service };
                    let key = format!("project-service-{id}");
                    let mut details = div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(name.clone()))
                        .child(div().text_color(c(p.text_muted)).child(format!("{} · {}", row.detail, row.state_label())));
                    if tab == Tab::Structure && !row.depends_on.is_empty() {
                        details = details.child(crate::i18n::tf("Depends on {}", &[&row.depends_on.join(", ")]));
                    }
                    let item = div().id(SharedString::from(key.clone())).cursor_pointer().p(px(9.)).bg(c(p.surface)).child(details);
                    body = body.child(click_on(item, Control::button("Compose", key, row.name.clone(), |_, _| {}), cx, move |w, _, _, cx| {
                        w.remote.docker.local.remember();
                        w.remote.docker.local.overview = true;
                        w.local_request(Request::Logs(id.clone(), None), cx);
                    }));
                }
            }
            Tab::File => {
                if let Some(files) = resolved.filter(|f| !f.is_empty()) {
                    for file in &files {
                        let path = file.to_string_lossy().into_owned();
                        let edit = crate::i18n::t("Edit");
                        body = body.child(
                            div()
                                .flex()
                                .gap(px(9.))
                                .child(control(format!("project-file-{path}"), edit, path.clone(), false, p, cx, {
                                    let path = path.clone();
                                    move |w, win, cx| w.open_file(path.clone(), win, cx)
                                }))
                                .child(path),
                        );
                    }
                    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
                    {
                        let apply = crate::i18n::t("Apply saved Compose files");
                        let name = project.to_owned();
                        body = body.child(control("project-apply".into(), apply, apply.into(), true, p, cx, move |w, win, cx| {
                            let mut cmd = crate::docker::Command::docker(None, &["compose", "-p", &name]);
                            cmd.cwd = files[0].parent().map(Path::to_path_buf);
                            for path in &files {
                                cmd.args.extend(["-f".into(), path.to_string_lossy().into_owned()]);
                            }
                            cmd.args.extend(["up".into(), "-d".into()]);
                            w.require_trust(win, cx, move |w, win, cx| w.run_bundled_runtime(cmd, win, cx));
                        }));
                    }
                } else {
                    body = body.child(crate::i18n::t("Open the folder containing this project's Compose files."));
                }
            }
            Tab::Logs => {
                let label = crate::i18n::t("Refresh");
                let name = project.to_owned();
                body = body
                    .child(control("project-refresh-logs".into(), label, label.into(), false, p, cx, move |w, _, cx| w.read_project_logs(name.clone(), cx)));
                let text = local.project_output.as_ref().filter(|(n, _)| n == project).map(|(_, s)| s.as_str()).unwrap_or(crate::i18n::t("Loading…"));
                body = body.child(div().font_family(ui::MONO_FONT).text_size(px(11.)).child(text.to_owned()));
            }
        }
        page.child(body)
    }
}
