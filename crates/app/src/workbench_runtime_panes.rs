//! The terminal and filesystem here belong to the inspected container, independent of the editor workspace.
use super::*;

#[derive(Default)]
pub(super) struct Panes {
    pub(super) id: String,
    pub(super) active: Option<Tab>,
    pub(super) terminal: Option<Entity<crate::terminal::TerminalView>>,
    host: Option<std::sync::Arc<dyn host::Host>>,
    path: String,
    content: Option<Result<Content, String>>,
    task: Option<gpui::Task<()>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Terminal,
    Files,
}
enum Content {
    Directory(Vec<proto::DirEntry>),
    Text(String),
}
impl Panes {
    #[cfg(test)]
    pub(super) fn file_error(&self) -> Option<&str> {
        self.content.as_ref()?.as_ref().err().map(String::as_str)
    }
    #[cfg(test)]
    pub(super) fn preview_text(&self) -> Option<&str> {
        match self.content.as_ref()? {
            Ok(Content::Text(s)) => Some(s),
            _ => None,
        }
    }
    fn enter(&mut self, id: &str, tab: Tab) {
        if self.id != id {
            *self = Self { id: id.to_owned(), ..Self::default() };
        }
        self.active = Some(tab);
    }
}
impl Workbench {
    pub(super) fn runtime_terminal_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.remote.docker.local.panes.enter(id, Tab::Terminal);
        let panes = &mut self.remote.docker.local.panes;
        if panes.terminal.as_ref().is_none_or(|term| term.read(cx).has_exited()) {
            let launch = crate::terminal::Launch {
                shell: Some(host::codeyard_runtime_helper("codeyard-runtime").to_string_lossy().into_owned()),
                args: Some(vec!["exec".into(), "-it".into(), id.into(), "/bin/sh".into()]),
                ..Default::default()
            };
            let host = self.remote.host.clone();
            let term = cx.new(|cx| {
                cx.on_release(|term: &mut crate::terminal::TerminalView, _| term.kill()).detach();
                crate::terminal::TerminalView::new_with(host, None, launch, cx)
            });
            panes.terminal = Some(term.clone());
            self.adopt_terminal(&term, window, cx);
        }
        if let Some(term) = &self.remote.docker.local.panes.terminal {
            window.focus(&term.focus_handle(cx));
        }
        cx.notify();
    }
    pub(super) fn runtime_files_tab(&mut self, id: &str, path: String, dir: bool, cx: &mut Context<Self>) {
        let panes = &mut self.remote.docker.local.panes;
        panes.enter(id, Tab::Files);
        let bundle = self.remote.bundle.clone();
        let alias = format!("container-runtime:codeyard/{id}");
        let host = panes.host.clone();
        panes.path = path.clone();
        panes.content = None;
        panes.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let host = match host {
                        Some(host) => host,
                        None => std::sync::Arc::new(host::ssh::connect(&alias, &bundle, |_| {}).map_err(|e| e.to_string())?) as std::sync::Arc<dyn host::Host>,
                    };
                    let content = if dir {
                        host.read_dir(&path)
                            .map(|mut entries| {
                                entries.sort_by(|a, b| b.is_dir().cmp(&a.is_dir()).then_with(|| a.name.cmp(&b.name)));
                                Content::Directory(entries)
                            })
                            .map_err(|e| e.to_string())
                    } else {
                        host.read(&path).map_err(|e| e.to_string()).and_then(|(bytes, _)| {
                            if bytes.contains(&0) {
                                return Err(crate::i18n::t("Binary file").into());
                            }
                            String::from_utf8(bytes).map(Content::Text).map_err(|_| crate::i18n::t("Binary file").into())
                        })
                    };
                    Ok::<_, String>((host, content))
                })
                .await;
            this.update(cx, |w, cx| {
                let panes = &mut w.remote.docker.local.panes;
                match result {
                    Ok((host, content)) => {
                        panes.host = Some(host);
                        panes.content = Some(content);
                    }
                    Err(error) => panes.content = Some(Err(error)),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
    pub(super) fn runtime_file_browser(&self, id: &str, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let panes = &self.remote.docker.local.panes;
        let mut page = div().flex().flex_col().gap(px(4.)).min_h_0().p(px(8.));
        let mut bar = div().flex().items_center().gap(px(8.));
        if let Some(parent) = std::path::Path::new(&panes.path).parent() {
            let path = parent.to_string_lossy().into_owned();
            let id = id.to_owned();
            bar = bar.child(icon_action("runtime-file-up".into(), "chevron-left", crate::i18n::t("Parent folder").into(), p.text, p, cx, move |w, _, cx| {
                w.runtime_files_tab(&id, path.clone(), true, cx)
            }));
        }
        bar = bar.child(panes.path.clone());
        if self.remote.docker.local.inventory.as_ref().is_some_and(|inventory| inventory.finder_available) {
            let id = id.to_owned();
            let path = panes.path.clone();
            bar = bar.child(icon_action("runtime-reveal".into(), "folder-open", crate::i18n::t("Reveal in Finder").into(), p.text, p, cx, move |w, _, cx| {
                w.reveal_runtime_path(id.clone(), path.clone(), cx);
            }));
        }
        page = page.child(bar);
        match &panes.content {
            None => page.child(crate::i18n::t("Loading…")),
            Some(Err(e)) => page.child(div().text_color(c(p.warning)).child(e.clone())),
            Some(Ok(Content::Text(text))) => page.child(div().font_family(ui::MONO_FONT).child(text.clone())),
            Some(Ok(Content::Directory(entries))) => {
                for entry in entries {
                    let path = std::path::Path::new(&panes.path).join(&entry.name).to_string_lossy().into_owned();
                    let dir = entry.is_dir();
                    let id = id.to_owned();
                    let key = format!("runtime-file-{path}");
                    let el = div()
                        .id(SharedString::from(key.clone()))
                        .debug_selector({
                            let key = key.clone();
                            move || key.clone()
                        })
                        .flex()
                        .gap(px(6.))
                        .cursor_pointer()
                        .child(icon(if dir { "folder-open" } else { "file" }, 15., p.text_muted))
                        .child(entry.name.clone());
                    let mut row = div().flex().items_center().gap(px(6.));
                    if let Some(source) = panes.host.clone()
                        && entry.kind == proto::Kind::File
                    {
                        let alias = format!("container-runtime:codeyard/{id}");
                        let file = path.clone();
                        let quick_file = file.clone();
                        let quick_source = source.clone();
                        let quick_alias = alias.clone();
                        let label = format!("{} · {}", crate::i18n::t("Save to Downloads"), entry.name);
                        row = row.child(icon_action(format!("runtime-save-downloads-{path}"), "cloud-download", label, p.text, p, cx, move |w, win, cx| {
                            match crate::workbench::transfer::downloads_dir() {
                                Ok(local_dir) => w.begin(
                                    crate::workbench::transfer::Job::Download {
                                        alias: quick_alias.clone(),
                                        source: quick_source.clone(),
                                        remote: quick_file.clone(),
                                        is_dir: false,
                                        local_dir,
                                    },
                                    win,
                                    cx,
                                ),
                                Err(error) => {
                                    w.notify(NoticeSource::Files, Notice::Error(error.to_string().into()));
                                    cx.notify();
                                }
                            }
                        }));
                        let label = format!("{} · {}", crate::i18n::t("Download…"), entry.name);
                        row = row.child(icon_action(format!("runtime-download-{path}"), "folder-open", label, p.text, p, cx, move |w, win, cx| {
                            w.download_from(alias.clone(), source.clone(), file.clone(), false, win, cx);
                        }));
                    }
                    page = page.child(row.child(click_on(
                        el,
                        Control::button(crate::i18n::t("Files"), key, entry.name.clone(), |_, _| {}),
                        cx,
                        move |w, _, _, cx| w.runtime_files_tab(&id, path.clone(), dir, cx),
                    )));
                }
                page
            }
        }
    }
}

impl Workbench {
    fn reveal_runtime_path(&self, id: String, path: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    response(engine_client()?.get(format!("{ENGINE}/containers/{id}/codeyard-finder-path")).query(&[("path", path)]).send())?
                        .json::<std::path::PathBuf>()
                        .map_err(|e| e.to_string())
                })
                .await;
            this.update(cx, |w, cx| match result {
                Ok(target) => cx.reveal_path(&target),
                Err(err) => w.notify(NoticeSource::App, Notice::Error(err.into())),
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn open_runtime_https(&self, id: String, port: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let client = engine_client()?;
                    let res = response(client.post(format!("{ENGINE}/containers/{id}/codeyard-https")).query(&[("port", port)]).send())?;
                    #[derive(Deserialize)]
                    struct Link {
                        #[serde(rename = "URL")]
                        address: String,
                        #[serde(rename = "CA")]
                        ca: String,
                    }
                    res.json::<Link>().map(|link| (link.address, link.ca)).map_err(|e| e.to_string())
                })
                .await;
            this.update(cx, |w, cx| match result {
                Ok((url, ca)) => {
                    cx.open_url(&url);
                    w.notify(NoticeSource::App, Notice::Info(crate::i18n::tf("Local HTTPS certificate authority: {}", &[&ca]).into()));
                }
                Err(err) => w.notify(NoticeSource::App, Notice::Error(err.into())),
            })
            .ok();
        })
        .detach();
    }
}
