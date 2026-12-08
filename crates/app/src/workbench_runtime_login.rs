use super::*;

#[derive(Default)]
pub(super) struct Preference {
    enabled: Option<bool>,
    error: Option<String>,
    task: Option<gpui::Task<()>>,
}

fn preference(change: Option<bool>) -> Result<bool, String> {
    let mut command = std::process::Command::new(host::codeyard_runtime_helper("codeyard-runtime-engine"));
    command.arg("start-at-login");
    if let Some(enabled) = change {
        command.arg(if enabled { "enable" } else { "disable" });
    }
    let output = command.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    if let Some(enabled) = change {
        return Ok(enabled);
    }
    match output.stdout.trim_ascii() {
        b"enabled" => Ok(true),
        b"disabled" => Ok(false),
        _ => Err(crate::i18n::t("Could not read the runtime sign-in preference.").into()),
    }
}

impl Workbench {
    pub(crate) fn runtime_login_request(&mut self, change: Option<bool>, cx: &mut Context<Self>) {
        let login = &mut self.remote.docker.local.login;
        if login.task.is_some() {
            return;
        }
        let work = cx.background_executor().spawn(async move { preference(change) });
        login.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |w, cx| {
                let login = &mut w.remote.docker.local.login;
                login.task = None;
                match result {
                    Ok(value) => {
                        login.enabled = Some(value);
                        login.error = None;
                    }
                    Err(err) => {
                        login.enabled = None;
                        login.error = Some(err);
                    }
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(super) fn runtime_login_control(&self, p: &Palette, cx: &Context<Self>) -> gpui::Div {
        let login = &self.remote.docker.local.login;
        let mut row = div().flex().flex_wrap().gap(px(8.)).p(px(8.));
        if login.task.is_some() {
            return row.child(crate::i18n::t("Working…"));
        }
        if let Some(err) = &login.error {
            row = row.child(div().text_color(c(p.warning)).child(err.clone()));
        }
        let (id, label, change) = match login.enabled {
            Some(false) => ("runtime-login-enable", crate::i18n::t("Start runtime at sign-in"), Some(true)),
            Some(true) => ("runtime-login-disable", crate::i18n::t("Disable runtime startup at sign-in"), Some(false)),
            None => ("runtime-login-read", crate::i18n::t("Read runtime sign-in preference"), None),
        };
        row.child(control(id.into(), label, label.into(), false, p, cx, move |w, _, cx| w.runtime_login_request(change, cx)))
    }
}
