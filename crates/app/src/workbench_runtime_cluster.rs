use super::*;

pub(in super::super) enum Action {
    Start,
    Stop,
    Delete,
    Pods(String),
}

impl Action {
    pub(super) fn execute(&self) -> Result<String, String> {
        let args: &[&str] = match self {
            Self::Start => &["start"],
            Self::Stop => &["stop"],
            Self::Delete => &["delete"],
            Self::Pods(_) => &["kubectl", "--request-timeout=15s", "get", "pods", "--all-namespaces"],
        };
        let out =
            std::process::Command::new(host::codeyard_runtime_helper("codeyard-runtime-engine")).arg("k8s").args(args).output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
    }
}

impl Workbench {
    pub(super) fn cluster_view(&self, data: &Inventory, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let local = &self.remote.docker.local;
        let cluster = data.cluster_id.as_ref().and_then(|id| data.containers.iter().find(|r| &r.id == id));
        let mut view = div().flex().flex_col().gap(px(10.));
        if let Some(row) = cluster {
            view = view.child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(row.name.clone())).child(row.state_label());
        } else {
            view = view.child(crate::i18n::t("No local cluster"));
        }
        if local.working {
            return view.child(crate::i18n::t("Working…"));
        }
        let config = runtime_socket().ok().map(|s| s.with_file_name("kubernetes").join("kubeconfig")).filter(|p| p.is_file());
        let running = cluster.is_some_and(|row| row.state == "running");
        let mut buttons = div().flex().flex_wrap().gap(px(8.));
        if running {
            let stop = crate::i18n::t("Stop cluster");
            buttons =
                buttons.child(control("cluster-stop".into(), stop, stop.into(), false, p, cx, |w, _, cx| w.local_request(Request::Cluster(Action::Stop), cx)));
        }
        if !running || config.is_none() {
            let start = if running { crate::i18n::t("Finish cluster setup") } else { crate::i18n::t("Start cluster") };
            buttons = buttons
                .child(control("cluster-start".into(), start, start.into(), true, p, cx, |w, _, cx| w.local_request(Request::Cluster(Action::Start), cx)));
        }
        if let Some(row) = cluster {
            if running {
                let pods = crate::i18n::t("Show pods");
                let id = row.id.clone();
                buttons = buttons.child(control("cluster-pods".into(), pods, pods.into(), false, p, cx, move |w, _, cx| {
                    w.local_request(Request::Cluster(Action::Pods(id.clone())), cx)
                }));
            }
            if let Some(config) = config {
                let copy = crate::i18n::t("Copy kubeconfig path");
                buttons = buttons.child(control("cluster-config".into(), copy, copy.into(), false, p, cx, move |_, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(config.display().to_string()))
                }));
            }
            let delete = crate::i18n::t("Delete cluster");
            let name = row.name.clone();
            buttons = buttons.child(control("cluster-delete".into(), delete, delete.into(), false, p, cx, move |_, win, cx| {
                let answer = crate::questions::file_batch(delete, &name, delete, true).ask(win, cx);
                cx.spawn(async move |this, cx| {
                    if answer.await == Some(0) {
                        this.update(cx, |w, cx| w.local_request(Request::Cluster(Action::Delete), cx)).ok();
                    }
                })
                .detach();
            }));
        }
        view = view.child(buttons);
        if running
            && let Some((id, pods)) = &local.cluster_pods
            && data.cluster_id.as_ref() == Some(id)
        {
            view = view.child(div().debug_selector(|| "cluster-pod-list".into()).font_family(ui::MONO_FONT).child(if pods.is_empty() {
                crate::i18n::t("No pods").to_owned()
            } else {
                pods.clone()
            }));
        }
        view
    }
}
