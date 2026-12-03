use super::*;

pub(super) fn request(action: Request) -> Result<Snapshot, String> {
    let socket = runtime_socket()?;
    if matches!(action, Request::Boot | Request::Create(_)) {
        let helper = host::codeyard_runtime_helper("codeyard-runtime-engine");
        let mut launch = std::process::Command::new(helper);
        // Preserve cold starts, including installations with an older runtime. Only
        // an explicit Start click releases a stop recorded by the engine CLI.
        if matches!(action, Request::Boot) && socket.with_file_name("engine-stopped.json").try_exists().map_err(|e| e.to_string())? {
            launch.arg("engine");
        }
        let out = launch.arg("start").output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
    }
    if matches!(action, Request::Refresh) && !socket.try_exists().map_err(|e| e.to_string())? {
        return Ok(Snapshot { build_log: None, cluster_pods: None, inventory: Ok(None), image_history: None, logs: None, action_error: None });
    }
    let client = engine_client()?;
    let mut build_log = None;
    let mut cluster_pods = None;
    let mut image_history = None;
    let mut logs = None;
    let mut action_error = None;
    match action {
        Request::Refresh | Request::Boot => {}
        Request::Usb { id, port, attach } => {
            action_error = response(
                client
                    .post(format!("{ENGINE}/containers/{id}/codeyard-usb"))
                    .query(&[("action", if attach { "attach" } else { "detach" }), ("port", &port)])
                    .send(),
            )
            .err();
        }
        Request::Cluster(action) => match action.execute() {
            Ok(output) => {
                if let cluster::Action::Pods(id) = action {
                    cluster_pods = Some((id, output));
                }
            }
            Err(err) => action_error = Some(err),
        },
        Request::Batch(items) => action_error = batch::execute(&client, items).err(),
        Request::ImageHistory(id) => {
            let steps = response(client.get(format!("{ENGINE}/images/{id}/history")).send())?.json().map_err(|e| e.to_string())?;
            image_history = Some(image_detail::History { id, steps });
        }
        Request::RemoveImage(name, id) => {
            response(client.delete(format!("{ENGINE}/images/{name}")).query(&[("expectedID", id)]).send())?;
        }
        Request::BuildLog(id) => {
            let result = response(client.get(format!("{ENGINE}/codeyard/build-log")).query(&[("id", &id)]).send())
                .and_then(|res| res.json::<builds::Log>().map_err(|e| e.to_string()));
            match result {
                Ok(log) => build_log = Some((id, log)),
                Err(err) => action_error = Some(err),
            }
        }
        Request::SetBuilder(name) => {
            let helper = host::codeyard_runtime_helper("codeyard-runtime-engine");
            let output = std::process::Command::new(helper).args(["builder", "use", name]).output().map_err(|e| e.to_string())?;
            if !output.status.success() {
                action_error = Some(String::from_utf8_lossy(&output.stderr).trim().to_owned());
            }
        }
        Request::ClearBuildCache => {
            response(client.delete(format!("{ENGINE}/codeyard/build-cache")).send())?;
        }
        Request::Project(project, action) => {
            // Compose can start and stop existing services by project label alone.
            let directory = tempfile::tempdir().map_err(|e| e.to_string())?;
            let helper = host::codeyard_runtime_helper("codeyard-runtime");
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
            logs = read_log_tail(&client, &id, previous)?.map(|tail| (id, tail));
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
                action_error = Some(crate::i18n::tf("Container {} was created. Check its status and retry Start if needed. {}", &[&name, &error]));
            }
        }
    }
    let inventory =
        response(client.get(format!("{ENGINE}/codeyard/inventory")).send()).and_then(|res| res.json::<Inventory>().map(Some).map_err(|e| e.to_string()));
    Ok(Snapshot { build_log, cluster_pods, inventory, logs, image_history, action_error })
}

impl Workbench {
    pub(in super::super) fn local_request(&mut self, action: Request, cx: &mut Context<Self>) {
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
            local.log_problems = false;
            let field = cx.new(|cx| TextField::new(crate::i18n::t("Search log messages or timestamps…"), cx).with_tab_stop());
            let subscription = cx.subscribe(&field, |_, _, event, cx| {
                if matches!(event, crate::input::FieldEvent::Changed) {
                    cx.notify();
                }
            });
            local.log_search = Some((field, subscription));
        }
        if matches!(action, Request::Cluster(_)) {
            local.cluster_pods = None;
        }
        let creating = matches!(action, Request::Create(_));
        let navigation = local.navigation;
        local.working = !refresh && !matches!(action, Request::Logs(_, Some(_)));
        let work = cx.background_executor().spawn(async move { request(action) });
        local.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Snapshot { action_error: Some(message), .. }) = &result {
                    this.notify(NoticeSource::App, Notice::Error(message.clone().into()));
                }
                let local = &mut this.remote.docker.local;
                local.working = false;
                local.checked = true;
                let refreshed = result.and_then(|snapshot| {
                    if creating {
                        local.form = None;
                        if local.navigation == navigation {
                            local.panes = Default::default();
                            local.logs = None;
                            local.image = None;
                            local.section = Section::Containers;
                        }
                    }
                    if let Some(log) = snapshot.build_log {
                        local.build_log = Some(log);
                    }
                    if let Some(pods) = snapshot.cluster_pods {
                        local.cluster_pods = Some(pods);
                    }
                    if let Some(history) = snapshot.image_history {
                        local.image_history = Some(history);
                    }
                    snapshot.inventory.map(|inventory| (inventory, snapshot.logs))
                });
                match refreshed {
                    Ok((inventory, logs)) => {
                        if inventory.is_some() {
                            local.last_update = Some(std::time::Instant::now());
                        }
                        if let Some(data) = &inventory {
                            local.selected.retain(|id| data.containers.iter().any(|r| &r.id == id));
                            local.samples.retain(|id, _| data.containers.iter().any(|r| &r.id == id));
                            for row in &data.containers {
                                if let Some(memory) = row.memory_bytes {
                                    let history = local.samples.entry(row.id.clone()).or_default();
                                    if history.len() == 60 {
                                        history.pop_front();
                                    }
                                    history.push_back((row.cpu_percent, memory));
                                }
                            }
                        }
                        if let Some(reference) = &local.image
                            && !inventory.as_ref().is_some_and(|i| i.images.iter().any(|r| &r.name == reference))
                        {
                            local.image = None;
                        }
                        local.inventory = inventory;
                        if (!refresh && local.navigation == navigation) || local.inventory.is_none() {
                            local.logs = logs;
                        }
                        if local.logs.as_ref().is_some_and(|(id, _)| !local.inventory.as_ref().is_some_and(|i| i.containers.iter().any(|r| &r.id == id))) {
                            local.panes = Default::default();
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
}
