use super::*;
use futures::channel::{mpsc, oneshot};
use futures::{FutureExt, StreamExt, select};

#[derive(Default)]
pub(super) struct Pull {
    pub(super) reference: Option<Entity<TextField>>,
    pub(super) status: Option<String>,
    cancel: Option<oneshot::Sender<()>>,
    pub(super) task: Option<gpui::Task<()>>,
}

#[derive(Deserialize)]
struct Message {
    status: Option<String>,
    error: Option<String>,
    id: Option<String>,
    #[serde(rename = "progressDetail")]
    progress: Option<Bytes>,
}

#[derive(Deserialize)]
struct Bytes {
    current: u64,
    total: u64,
}

async fn download(reference: &str, platform: &str, updates: mpsc::UnboundedSender<String>) -> Result<(), String> {
    let client = reqwest::Client::builder().no_proxy().unix_socket(runtime_socket()?).build().map_err(|e| e.to_string())?;
    let mut response = client
        .post(format!("{ENGINE}/images/create"))
        .query(&[("fromImage", reference), ("platform", platform), ("progress", "1")])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        let status = response.status();
        return Err(response
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|j| j["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| status.to_string()));
    }
    let mut pending = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        for part in chunk.split_inclusive(|&b| b == b'\n') {
            if pending.len() + part.len() > 128 * 1024 {
                return Err(crate::i18n::t("Invalid image pull response").into());
            }
            pending.extend_from_slice(part);
            if pending.last() != Some(&b'\n') {
                continue;
            }
            let message: Message = serde_json::from_slice(&pending).map_err(|e| e.to_string())?;
            pending.clear();
            if let Some(error) = message.error {
                return Err(error);
            }
            if message.status.as_deref() == Some("Image ready") && message.id.is_some() {
                return Ok(());
            }
            if let Some(status) = message.status {
                let mut text = match status.as_str() {
                    "Downloading" => crate::i18n::t("Downloading"),
                    "Extracting" => crate::i18n::t("Extracting"),
                    "Resolving" => crate::i18n::t("Resolving"),
                    other => other,
                }
                .to_owned();
                if let Some(bytes) = message.progress
                    && bytes.current > 0
                {
                    text.push_str(&format!(" · {:.1} MiB", bytes.current as f64 / 1048576.0));
                    if bytes.total > 0 {
                        text.push_str(&format!(" / {:.1} MiB", bytes.total as f64 / 1048576.0));
                    }
                }
                updates.unbounded_send(text).map_err(|e| e.to_string())?;
            }
        }
    }
    Err(crate::i18n::t("Image pull ended before completion").into())
}

impl Workbench {
    pub(super) fn start_image_pull(&mut self, reference: String, platform: String, cx: &mut Context<Self>) {
        let reference = reference.trim().to_owned();
        let pull = &mut self.remote.docker.local.pull;
        if reference.is_empty() || pull.task.is_some() {
            return;
        }
        let (cancel, cancelled) = oneshot::channel::<()>();
        let (updates, mut messages) = mpsc::unbounded();
        pull.reference = None;
        pull.cancel = Some(cancel);
        pull.status = Some(format!("{reference} · {}", crate::i18n::t("Resolving")));
        let image = reference.clone();
        // The network driver must keep polling while the UI handles clicks and
        // displays updates. Dropping the cancel sender also stops this worker.
        if let Err(error) = std::thread::Builder::new().name("image-pull".into()).spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string()).and_then(|rt| {
                rt.block_on(async {
                    select! {
                        result = download(&image, &platform, updates.clone()).fuse() => result.map(|_| crate::i18n::t("Image ready").to_owned()),
                        _ = cancelled.fuse() => Ok(crate::i18n::t("Cancelled").to_owned()),
                    }
                })
            });
            let _ = updates.unbounded_send(result.unwrap_or_else(|err| err));
        }) {
            pull.status = Some(error.to_string());
            pull.cancel = None;
            cx.notify();
            return;
        }
        pull.task = Some(cx.spawn(async move |this, cx| {
            while let Some(status) = messages.next().await {
                if this
                    .update(cx, |w, cx| {
                        w.remote.docker.local.pull.status = Some(format!("{reference} · {status}"));
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            this.update(cx, |w, cx| {
                let pull = &mut w.remote.docker.local.pull;
                pull.cancel = None;
                pull.task = None;
                w.local_request(Request::Refresh, cx);
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn pull_controls(&self, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let pull = &self.remote.docker.local.pull;
        let mut row = div().flex().flex_wrap().items_center().gap(px(8.));
        if let Some(field) = &pull.reference {
            let field = field.clone();
            let submit = crate::i18n::t("Pull image");
            let focus = field.focus_handle(cx);
            let input = Control::new(crate::i18n::t("Images"), "pull-reference", accesskit::Role::TextInput, crate::i18n::t("Image reference"))
                .focus(focus.clone())
                .on_press(move |window, _| window.focus(&focus));
            row = row
                .child(
                    div()
                        .relative()
                        .child(crate::a11y_controls::control(input))
                        .w(px(280.))
                        .border_1()
                        .border_color(c(p.border))
                        .rounded(px(4.))
                        .p(px(4.))
                        .child(field.clone()),
                )
                .child(control("pull-submit".into(), submit, submit.into(), true, p, cx, move |w, _, cx| {
                    w.start_image_pull(field.read(cx).text().to_owned(), String::new(), cx);
                }));
        } else if let Some(status) = &pull.status {
            row = row.child(status.clone());
        }
        if pull.reference.is_some() || pull.cancel.is_some() {
            let label = crate::i18n::t("Cancel");
            row = row.child(control("pull-cancel".into(), label, label.into(), false, p, cx, |w, _, cx| {
                let pull = &mut w.remote.docker.local.pull;
                pull.reference = None;
                if let Some(cancel) = pull.cancel.take() {
                    let _ = cancel.send(());
                }
                cx.notify();
            }));
        }
        row
    }
}
