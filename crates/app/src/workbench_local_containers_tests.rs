use super::*;

#[test]
fn framed_logs_keep_recent_output_and_reject_partial_records() {
    let mut frames = Vec::new();
    for (stream, payload) in [(1u8, vec![b'a'; 65536]), (2, b"stderr".to_vec())] {
        frames.extend([stream, 0, 0, 0]);
        frames.extend((payload.len() as u32).to_be_bytes());
        frames.extend(payload);
    }
    let mut tail = LogTail::default();
    tail.append(frames.as_slice()).unwrap();
    assert_eq!(tail.offset, frames.len() as u64);
    let logs = tail.text;
    assert!(tail.truncated);
    assert!(logs.starts_with("[stdout] "));
    assert!(logs.ends_with("[stderr] stderr"));
    assert!(LogTail::default().append(&frames[..frames.len() - 1]).is_err());
}

#[test]
fn local_log_filters_combine_literal_search_with_plain_and_structured_severity() {
    let text = "[stdout] {\"level\":\"error\",\"msg\":\"job[2]\"}\nINFO job[2]\n[stderr] plain job[2]\nWARN job[3]\n";
    let tail = LogTail { text: text.to_owned(), ..Default::default() };
    assert_eq!(tail.filtered_text("JOB[2]", true), text.lines().next().unwrap());
    assert_eq!(tail.filtered_text("", true).lines().count(), 2);
    assert_eq!(tail.filtered_text("job[2]", false).lines().count(), 3);
    assert_eq!(tail.filtered_text("", false), text);
    assert_eq!(tail.filtered_text("absent", true), crate::i18n::t("No log lines match the current filters."));
}

// Consume the request headers before closing the connection so the client
// receives the response even when the guest uses QEMU user networking.
fn http_fixture(port: u16, file: &str) -> String {
    let handler = concat!(
        r#"printf '%s\n' '#!/bin/sh' 'while IFS= read -r h && [ "${#h}" -gt 1 ]; do :; done' "#,
        r#"'printf "HTTP/1.0 200 OK\r\nConnection: close\r\n\r\n"' "#,
    );
    format!("{handler}'cat {file}' >/tmp/serve; chmod +x /tmp/serve; nc -lk -p {port} -e /tmp/serve")
}

#[gpui::test]
#[ignore = "requires packaged runtime helpers and a disposable CODEYARD_RUNTIME_STORE"]
fn local_dashboard_operates_a_real_container(cx: &mut gpui::TestAppContext) {
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").expect("set a disposable runtime store"));
    assert!(!store.join("docker.sock").exists());
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    crate::qa_integration_tests::wait_secs(cx, 5, "offline state", |cx| cx.debug_bounds("runtime-boot").is_some());
    assert!(!store.join("docker.sock").exists());
    let press = |cx: &mut gpui::VisualTestContext, id: &str| {
        let button = cx.debug_bounds(Box::leak(id.to_owned().into_boxed_str())).unwrap_or_else(|| panic!("missing {id}")).center();
        cx.simulate_click(button, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-boot");
    crate::qa_integration_tests::wait_secs(cx, 15, "engine started", |cx| wb.read_with(cx, |w, _| w.remote.docker.local.inventory.is_some()));
    press(cx, "runtime-tab-2");
    assert!(cx.debug_bounds("runtime-image-alpine:3.22.8").is_some());
    press(cx, "runtime-history-false");
    assert!(wb.read_with(cx, |w, _| w.remote.docker.local.section == Section::Containers));
    press(cx, "runtime-history-true");
    assert!(wb.read_with(cx, |w, _| w.remote.docker.local.section == Section::Images));
    press(cx, "image-inspect-alpine:3.22.8");
    assert_eq!(wb.read_with(cx, |w, _| w.remote.docker.local.image.clone()).as_deref(), Some("alpine:3.22.8"));
    press(cx, "image-history");
    crate::qa_integration_tests::wait_secs(cx, 10, "image history displayed", |cx| cx.debug_bounds("image-history-result").is_some());
    press(cx, "image-run");
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let downloads_dir = crate::workbench::transfer::downloads_dir().unwrap();
    std::fs::create_dir_all(&downloads_dir).unwrap();
    let target = tempfile::Builder::new().prefix("codeyard-panel-").suffix(".bin").tempfile_in(&downloads_dir).unwrap();
    let filename = target.path().file_name().unwrap().to_str().unwrap();
    std::fs::write(target.path(), b"existing").unwrap();
    wb.update(cx, |w, cx| {
        let form = w.remote.docker.local.form.as_ref().unwrap();
        form.name.update(cx, |f, cx| f.set_text("panel-web", cx));
        form.memory.update(cx, |f, cx| f.set_text("64", cx));
        form.env.update(cx, |f, cx| f.set_text("WEB_MARK=panel-http", cx));
        form.mounts.update(cx, |f, cx| f.set_text("panel-data:/data", cx));
        form.ports.update(cx, |f, cx| f.set_text(&format!("{port}:80"), cx));
        form.command.update(cx, |field, cx| {
            let server = http_fixture(80, "/data/index.html");
            let script = format!(
                "echo \"$WEB_MARK\" >/data/index.html; {server} & echo panel-file >/tmp/panel.txt; printf '\\000\\377' >/tmp/{filename}; echo panel-verified; echo WARN slow-request >&2; sleep 3; echo live-verified; sleep 180"
            );
            field.set_text(&shell_words::join(["sh", "-c", &script]), cx)
        });
    });
    press(cx, "runtime-create");
    crate::qa_integration_tests::wait_secs(cx, 15, "created container", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().is_some_and(|i| i.containers.len() == 1))
    });
    let id = wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().containers[0].id.clone());
    let label = format!("runtime-toggle-{id}");
    wb.read_with(cx, |w, _| {
        let local = &w.remote.docker.local;
        assert!(local.form.is_none());
        let failed = &local.inventory.as_ref().unwrap().containers[0];
        assert_eq!(failed.state, "exited");
        assert_eq!(failed.exit_code, Some(125));
    });
    press(cx, "runtime-sort-0");
    assert!(wb.read_with(cx, |w, _| w.remote.docker.local.descending));
    cx.simulate_resize(gpui::size(px(650.), px(650.)));
    for _ in 0..2 {
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }
    let width = wb.read_with(cx, |w, _| w.remote.docker.local.width.get());
    assert!(width > px(0.) && width < px(700.), "panel measured {width:?}");
    assert!(cx.debug_bounds("runtime-tab-0").unwrap().size.width < px(65.), "sidebar should show icons at compact widths");
    press(cx, &format!("runtime-inspect-{id}"));
    crate::qa_integration_tests::wait_secs(cx, 5, "container overview", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.overview && w.remote.docker.local.logs.is_some())
    });
    press(cx, "runtime-back");
    cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    cx.run_until_parked();
    drop(listener);
    press(cx, &label);
    crate::qa_integration_tests::wait_secs(cx, 15, "retry started the original container", |cx| {
        wb.read_with(cx, |w, _| {
            let rows = &w.remote.docker.local.inventory.as_ref().unwrap().containers;
            rows.len() == 1 && rows[0].id == id && rows[0].state == "running"
        })
    });
    // The Engine reports a running VM before the guest has emitted its first log.
    crate::qa_integration_tests::wait_secs(
        cx,
        15,
        "guest output",
        |_| matches!(request(Request::Logs(id.clone(), None)),Ok(Snapshot{logs: Some((_,s)),..}) if s.text.contains("panel-verified")),
    );
    let http = Client::builder().no_proxy().timeout(Duration::from_secs(2)).build().unwrap();
    crate::qa_integration_tests::wait_secs(cx, 15, "HTTP service ready on its published port", |_| {
        http.get(format!("http://127.0.0.1:{port}")).send().and_then(|r| r.text()).is_ok_and(|body| body.trim() == "panel-http")
    });
    press(cx, &format!("runtime-logs-{id}"));
    crate::qa_integration_tests::wait_secs(cx, 5, "container logs", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.logs.as_ref().is_some_and(|(_, s)| s.text.contains("panel-verified")))
    });
    crate::qa_integration_tests::wait_secs(cx, 10, "automatic log update", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        wb.read_with(cx, |w, _| w.remote.docker.local.logs.as_ref().is_some_and(|(_, s)| s.text.contains("live-verified")))
    });
    press(cx, "runtime-log-level");
    press(cx, "runtime-log-search");
    cx.simulate_input("SLOW");
    cx.run_until_parked();
    wb.read_with(cx, |w, cx| {
        let local = &w.remote.docker.local;
        let query = local.log_search.as_ref().unwrap().0.read(cx).text();
        let tail = &local.logs.as_ref().unwrap().1;
        assert_eq!(query, "SLOW");
        assert!(local.log_problems);
        assert_eq!(tail.filtered_text(query, local.log_problems), "[stderr] WARN slow-request");
        assert!(tail.text.contains("panel-verified"));
    });
    press(cx, "runtime-log-follow");
    assert!(wb.read_with(cx, |w, _| w.remote.docker.local.paused));
    press(cx, "runtime-log-follow");
    crate::qa_integration_tests::wait_secs(cx, 5, "resumed log stream", |cx| {
        wb.read_with(cx, |w, _| {
            let local = &w.remote.docker.local;
            !local.paused && local.logs.as_ref().is_some_and(|(_, t)| t.text.matches("live-verified").count() == 1)
        })
    });
    press(cx, "runtime-back");
    press(cx, &label);
    crate::qa_integration_tests::wait_secs(cx, 20, "container stopped", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().containers[0].state == "exited")
    });
    press(cx, &label);
    crate::qa_integration_tests::wait_secs(cx, 15, "container restarted", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().containers[0].state == "running")
    });
    press(cx, &format!("runtime-logs-{id}"));
    crate::qa_integration_tests::wait_secs(cx, 10, "terminal available", |cx| cx.debug_bounds("runtime-terminal").is_some());
    press(cx, "runtime-terminal");
    let terminal = wb.read_with(cx, |w, _| w.remote.docker.local.panes.terminal.as_ref().unwrap().clone());
    crate::qa_integration_tests::type_line(cx, "cat /tmp/panel.txt");
    crate::qa_integration_tests::wait_secs(cx, 15, "shell inside selected container", |cx| {
        terminal.read_with(cx, |t, _| t.screen_text().lines().any(|l| l.trim() == "panel-file"))
    });
    wb.update(cx, |w, cx| {
        w.chrome.panel_open = false;
        cx.notify();
    });
    press(cx, "runtime-file-tab");
    crate::qa_integration_tests::wait_secs(cx, 30, "container directory loaded", |cx| {
        wb.read_with(cx, |w, _| {
            if let Some(error) = w.remote.docker.local.panes.file_error() {
                panic!("container file browser: {error}");
            }
        });
        cx.debug_bounds("runtime-file-/tmp").is_some()
    });
    press(cx, "runtime-file-/tmp");
    crate::qa_integration_tests::wait_secs(cx, 30, "container directory loaded", |cx| {
        wb.read_with(cx, |w, _| {
            if let Some(error) = w.remote.docker.local.panes.file_error() {
                panic!("container file browser: {error}");
            }
        });
        cx.debug_bounds("runtime-file-/tmp/panel.txt").is_some()
    });
    let downloads = tempfile::tempdir().unwrap();
    press(cx, "runtime-download-/tmp/panel.txt");
    cx.simulate_path_selection(Some(vec![downloads.path().to_owned()]));
    crate::qa_integration_tests::wait_secs(cx, 15, "download from selected container", |_| {
        std::fs::read(downloads.path().join("panel.txt")).is_ok_and(|bytes| bytes == b"panel-file\n")
    });
    crate::qa_integration_tests::wait_secs(cx, 10, "previous transfer finished", |cx| {
        cx.executor().advance_clock(Duration::from_millis(300));
        wb.read_with(cx, |w, _| w.remote.transfer.is_none())
    });
    let save = format!("runtime-save-downloads-/tmp/{filename}");
    press(cx, &save);
    crate::qa_integration_tests::wait_secs(cx, 10, "replace prompt", |cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert_eq!(std::fs::read(target.path()).unwrap(), b"existing");
    press(cx, &save);
    crate::qa_integration_tests::wait_secs(cx, 10, "replace prompt", |cx| cx.has_pending_prompt());
    cx.simulate_prompt_answer("Replace");
    crate::qa_integration_tests::wait_secs(cx, 15, "binary file in Downloads", |_| std::fs::read(target.path()).is_ok_and(|bytes| bytes == [0, 255]));
    press(cx, "runtime-file-/tmp/panel.txt");
    crate::qa_integration_tests::wait_secs(cx, 10, "embedded file preview", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.panes.preview_text() == Some("panel-file\n"))
    });
    if cfg!(target_os = "macos") && std::env::var_os("CODEYARD_FINDER_DIR").is_some() {
        press(cx, "runtime-reveal");
        crate::qa_integration_tests::wait_secs(cx, 15, "selected container file revealed", |cx| {
            cx.revealed_path().is_some_and(|p| p.ends_with(format!("@{id}/tmp/panel.txt")) && std::fs::read(p).is_ok_and(|b| b == b"panel-file\n"))
        });
    } else {
        assert!(cx.debug_bounds("runtime-reveal").is_none());
    }
    press(cx, "runtime-files");
    crate::qa_integration_tests::wait_secs(cx, 90, "container filesystem connected", |cx| {
        wb.read_with(cx, |w, _| {
            if let Conn::Failed { message, .. } = &w.remote.conn {
                panic!("container connection failed: {message}");
            }
            matches!(&w.remote.conn, Conn::Connected{alias} if alias==&format!("container-runtime:codeyard/{id}"))
        })
    });
    wb.update_in(cx, |w, win, cx| w.open_file_in_root("/tmp/panel.txt".into(), win, cx));
    crate::qa_integration_tests::wait_secs(cx, 15, "container file opened", |cx| {
        wb.read_with(cx, |w, cx| w.active_editor().is_some_and(|ed| ed.read(cx).text() == "panel-file\n"))
    });
    let client = Client::builder().unix_socket(store.join("docker.sock")).build().unwrap();
    response(client.post(format!("{ENGINE}/containers/{id}/stop")).send()).unwrap();
    response(client.delete(format!("{ENGINE}/containers/{id}")).send()).unwrap();
    let runtime = host::codeyard_runtime_helper("codeyard-runtime");
    let out = std::process::Command::new(runtime).args(["run", "-v", "panel-data:/data:ro", "alpine", "cat", "/data/index.html"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(out.stdout, b"panel-http\n");
}
#[gpui::test]
#[ignore = "requires packaged runtime helpers and a disposable CODEYARD_RUNTIME_STORE"]
fn runtime_project_and_batch_controls_use_the_selected_project(cx: &mut gpui::TestAppContext) {
    let _language = crate::i18n::LangGuard::set("en");
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    assert!(!store.join("docker.sock").exists());
    let project = tempfile::tempdir().unwrap();
    let root = project.path().canonicalize().unwrap();
    let file = root.join("compose.yaml");
    let initial = "name: panelproject\nservices:\n  db:\n    image: alpine\n    command: [sh, -c, 'echo panel-db; sleep 180']\n";
    std::fs::write(&file, initial).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    crate::qa_workbench_tests::open(&wb, &root, cx);
    wb.update_in(cx, |w, win, cx| {
        cx.global_mut::<Settings>().docker_enabled = true;
        w.trust_roots(&[root.to_string_lossy().into_owned()], "panelproject", win, cx);
        w.open_container_dashboard(cx);
    });
    let press = |cx: &mut gpui::VisualTestContext, key: &str| {
        let selector = &*Box::leak(key.to_owned().into_boxed_str());
        crate::qa_integration_tests::wait_secs(cx, 5, "runtime control visible", |cx| cx.debug_bounds(selector).is_some());
        let button = cx.debug_bounds(selector).unwrap().center();
        cx.simulate_click(button, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-boot");
    crate::qa_integration_tests::wait_secs(cx, 15, "runtime online", |cx| wb.read_with(cx, |w, _| w.remote.docker.local.inventory.is_some()));
    press(cx, "runtime-tab-1");
    press(cx, "runtime-workspace-project");
    crate::qa_integration_tests::wait_secs(cx, 10, "unstarted project loaded", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.project.as_ref().is_some_and(|(n, _)| n == "panelproject"))
    });
    press(cx, "project-tab-2");
    press(cx, &format!("project-file-{}", file.display()));
    crate::qa_integration_tests::wait_secs(cx, 5, "compose source opened", |cx| {
        wb.read_with(cx, |w, cx| w.active_editor().is_some_and(|e| e.read(cx).text() == initial))
    });
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input(&format!("{initial}  api:\n    image: alpine\n    depends_on: [db]\n    command: [sh, -c, 'echo panel-api; sleep 180']\n"));
    cx.simulate_keystrokes("cmd-s");
    cx.run_until_parked();
    assert!(std::fs::read_to_string(&file).unwrap().contains("depends_on"));
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    press(cx, "project-apply");
    let wait_count = |cx: &mut gpui::VisualTestContext, wanted: usize| {
        crate::qa_integration_tests::wait_secs(cx, 45, "project has expected running services", |cx| {
            cx.executor().advance_clock(Duration::from_secs(4));
            wb.read_with(cx, |w, _| {
                w.remote
                    .docker
                    .local
                    .inventory
                    .as_ref()
                    .is_some_and(|i| i.containers.iter().filter(|r| r.project == "panelproject" && r.state == "running").count() == wanted)
            })
        });
    };
    wait_count(cx, 2);
    wb.update(cx, |w, cx| {
        w.chrome.panel_open = false;
        cx.notify();
    });
    // The Logs tab reads a snapshot. Wait for the guests to write their first
    // lines, since a dedicated guest can still be booting after Compose starts.
    let members = wb.read_with(cx, |w, _| {
        w.remote
            .docker
            .local
            .inventory
            .as_ref()
            .unwrap()
            .containers
            .iter()
            .filter(|row| row.project == "panelproject")
            .map(|row| (row.id.clone(), format!("panel-{}", row.service)))
            .collect::<Vec<_>>()
    });
    let client = engine_client().unwrap();
    crate::qa_integration_tests::wait_secs(cx, 30, "Compose workloads emitted output", |_| {
        members.iter().all(|(id, marker)| read_log_tail(&client, id, None).ok().flatten().is_some_and(|tail| tail.text.contains(marker)))
    });
    press(cx, "project-tab-3");
    crate::qa_integration_tests::wait_secs(cx, 10, "logs from both services", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.project_output.as_ref().is_some_and(|(_, s)| s.contains("panel-api") && s.contains("panel-db")))
    });
    press(cx, "project-back");
    let started = |id: &str| -> String {
        let state: serde_json::Value = client.get(format!("{ENGINE}/containers/{id}/json")).send().unwrap().error_for_status().unwrap().json().unwrap();
        state["State"]["StartedAt"].as_str().unwrap().to_owned()
    };
    let before: Vec<_> = members.iter().map(|(id, _)| (id, started(id))).collect();
    press(cx, "runtime-project-restart-panelproject");
    crate::qa_integration_tests::wait_secs(cx, 45, "both Compose services restarted with their original IDs", |cx| {
        wb.read_with(cx, |w, _| !w.remote.docker.local.working) && before.iter().all(|(id, old)| started(id) != *old)
    });
    let ids = wb.read_with(cx, |w, _| {
        let data = w.remote.docker.local.inventory.as_ref().unwrap();
        assert_eq!(data.containers.iter().find(|r| r.service == "api").unwrap().depends_on, ["db"]);
        data.containers.iter().map(|r| r.id.clone()).collect::<Vec<_>>()
    });
    for id in &ids {
        press(cx, &format!("runtime-select-{id}"));
    }
    press(cx, "runtime-batch-1");
    cx.simulate_prompt_answer("Stop selected");
    wait_count(cx, 0);
    press(cx, "runtime-batch-2");
    cx.simulate_prompt_answer("Cancel");
    assert_eq!(wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().containers.len()), 2);
    press(cx, "runtime-batch-2");
    cx.simulate_prompt_answer("Delete selected");
    crate::qa_integration_tests::wait_secs(cx, 15, "selected containers removed", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().containers.is_empty())
    });
    press(cx, "runtime-tab-4");
    press(cx, "runtime-batch-4");
    cx.simulate_prompt_answer("Clean up unused networks");
    crate::qa_integration_tests::wait_secs(cx, 10, "only the default network remains", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().networks.iter().all(|n| n.name == "bridge"))
    });
}

#[gpui::test]
#[ignore = "requires packaged runtime helpers and a disposable CODEYARD_RUNTIME_STORE"]
fn compose_project_removal_preserves_volume_and_other_project(cx: &mut gpui::TestAppContext) {
    let _language = crate::i18n::LangGuard::set("en");
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    assert!(!store.join("docker.sock").exists());
    let runtime = host::codeyard_runtime_helper("codeyard-runtime");
    let run = |args: &[&str]| {
        let output = std::process::Command::new(&runtime).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("compose.yaml");
    std::fs::write(&file, "services:\n  web:\n    image: alpine\n    command: [sleep, '180']\n    volumes: [data:/data]\nvolumes:\n  data: {}\n").unwrap();
    for name in ["removeproject", "otherproject"] {
        run(&["compose", "-f", file.to_str().unwrap(), "-p", name, "up", "-d"]);
    }
    run(&["exec", "removeproject-web-1", "sh", "-c", "echo retained >/data/marker"]);
    let client = engine_client().unwrap();
    let inspect = |resource: &str| client.get(format!("{ENGINE}/{resource}")).send().unwrap();
    let other: serde_json::Value = inspect("containers/otherproject-web-1/json").json().unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    wb.update(cx, |w, cx| {
        cx.global_mut::<Settings>().docker_enabled = true;
        w.open_container_dashboard(cx);
    });
    let press = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        crate::qa_integration_tests::wait_secs(cx, 15, selector, |cx| cx.debug_bounds(selector).is_some());
        let center = cx.debug_bounds(selector).unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-1");
    press(cx, "runtime-project-down-removeproject");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(inspect("containers/removeproject-web-1/json").status().is_success());
    assert!(inspect("networks/removeproject_default").status().is_success());
    press(cx, "runtime-project-down-removeproject");
    cx.simulate_prompt_answer("Remove project");
    crate::qa_integration_tests::wait_secs(cx, 60, "selected project resources removed", |cx| {
        wb.read_with(cx, |w, _| {
            w.remote
                .docker
                .local
                .inventory
                .as_ref()
                .is_some_and(|i| !i.containers.iter().any(|c| c.project == "removeproject") && !i.networks.iter().any(|n| n.name == "removeproject_default"))
        })
    });
    assert_eq!(inspect("containers/removeproject-web-1/json").status().as_u16(), 404);
    assert_eq!(inspect("networks/removeproject_default").status().as_u16(), 404);
    let after: serde_json::Value = inspect("containers/otherproject-web-1/json").json().unwrap();
    assert_eq!(after["Id"], other["Id"]);
    assert_eq!(after["State"]["StartedAt"], other["State"]["StartedAt"]);
    assert_eq!(after["State"]["Running"], true);
    assert!(inspect("networks/otherproject_default").status().is_success());
    assert_eq!(run(&["run", "--rm", "-v", "removeproject_data:/data:ro", "alpine", "cat", "/data/marker"]), "retained\n");
}

#[gpui::test]
fn untagged_image_actions_follow_container_usage(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let id = format!("sha256:{}", "a".repeat(64));
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| {
        w.tabs.page = Some(Page::Containers);
        w.tabs.page_active = true;
        let local = &mut w.remote.docker.local;
        local.section = Section::Images;
        local.image = Some(id.clone());
        let row = serde_json::from_value(serde_json::json!({
            "ID": id, "Name": id, "Detail":"linux/arm64", "Project":"", "State":"", "UsedBy":["web"]
        }))
        .unwrap();
        local.inventory = Some(Inventory { images: vec![row], ..Default::default() });
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("image-run").is_some());
    assert!(cx.debug_bounds("image-pull").is_none());
    assert!(cx.debug_bounds("image-remove").is_none());
    wb.update(cx, |w, cx| {
        w.remote.docker.local.inventory.as_mut().unwrap().images[0].used_by.clear();
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("image-remove").is_some());
}

#[gpui::test]
#[ignore = "requires runtime helpers, Docker CLI and a disposable CODEYARD_RUNTIME_STORE"]
fn cleanup_rechecks_untagged_images_after_preview(cx: &mut gpui::TestAppContext) {
    let _language = crate::i18n::LangGuard::set("en");
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    assert!(!store.exists());
    request(Request::Boot).unwrap();
    let docker = |args: &[&str]| {
        let out = std::process::Command::new("docker").arg("-H").arg(format!("unix://{}/docker.sock", store.display())).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let source = docker(&["run", "-d", "--label", "io.codeyard.runtime=shared", "alpine", "sleep", "180"]);
    let snapshot = |version: &str| {
        docker(&["exec", &source, "sh", "-c", "echo \"$0\" >/version", version]);
        docker(&["commit", &source, "snapshot:current"])
    };
    let held = snapshot("held");
    let holder = docker(&["create", &held, "true"]);
    let retagged = snapshot("retagged");
    let unused = snapshot("unused");
    let current = snapshot("current");
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    wb.update(cx, |w, cx| {
        cx.global_mut::<Settings>().docker_enabled = true;
        w.open_container_dashboard(cx);
        w.remote.docker.local.section = Section::Images;
    });
    let button = "runtime-batch-5";
    crate::qa_integration_tests::wait_secs(cx, 15, "image cleanup available", |cx| cx.debug_bounds(button).is_some());
    let press = |cx: &mut gpui::VisualTestContext| {
        let center = cx.debug_bounds(button).unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx);
    let (_, preview) = cx.pending_prompt().expect("cleanup preview");
    assert!(preview.contains(&unused) && preview.contains(&retagged));
    assert!(!preview.contains(&held) && !preview.contains(&current));
    cx.simulate_prompt_answer("Cancel");
    assert_eq!(docker(&["image", "inspect", "-f", "{{.Id}}", &unused]), unused);
    press(cx);
    docker(&["tag", &retagged, "snapshot:keep"]);
    cx.simulate_prompt_answer("Clean up untagged images");
    crate::qa_integration_tests::wait_secs(cx, 15, "batch result refreshed", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().is_some_and(|data| data.images.iter().all(|r| r.id != unused)))
    });
    let remaining = wb.read_with(cx, |w, _| {
        w.remote
            .docker
            .local
            .inventory
            .as_ref()
            .unwrap()
            .images
            .iter()
            .filter(|row| row.name == row.id && row.used_by.is_empty())
            .map(|row| row.id.clone())
            .collect::<Vec<_>>()
    });
    assert!(remaining.is_empty(), "unexpected cleanup candidates {remaining:?}; held={held} retagged={retagged} current={current}");

    assert_eq!(docker(&["image", "inspect", "-f", "{{.Id}}", "snapshot:keep"]), retagged);
    assert_eq!(docker(&["image", "inspect", "-f", "{{.Id}}", "snapshot:current"]), current);
    assert_eq!(docker(&["inspect", "-f", "{{.Image}}", &holder]), held);
    assert_eq!(docker(&["run", "--rm", "--network", "none", &held, "cat", "/version"]), "held");

    let reference = wb.read_with(cx, |w, _| {
        w.remote.docker.local.inventory.as_ref().unwrap().images.iter().find(|row| row.name.ends_with("snapshot:keep")).unwrap().name.clone()
    });
    let press = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        let center = cx.debug_bounds(selector).unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, Box::leak(format!("image-inspect-{reference}").into_boxed_str()));
    press(cx, "image-remove");
    let (_, detail) = cx.pending_prompt().expect("image removal confirmation");
    assert!(detail.contains(&reference));
    docker(&["tag", &current, &reference]);
    cx.simulate_prompt_answer("Remove image");
    crate::qa_integration_tests::wait_secs(cx, 10, "stale removal rejected", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.error.as_deref().is_some_and(|error| error.contains("image reference changed")))
    });
    assert_eq!(docker(&["image", "inspect", "-f", "{{.Id}}", &reference]), current);
}

#[gpui::test]
#[ignore = "requires packaged runtime helpers, docker CLI and a disposable CODEYARD_RUNTIME_STORE"]
fn local_https_opens_an_unpublished_service(cx: &mut gpui::TestAppContext) {
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    assert!(!store.join("docker.sock").exists());
    let engine = host::codeyard_runtime_helper("codeyard-runtime-engine");
    assert!(std::process::Command::new(&engine).arg("start").status().unwrap().success());
    let output = std::process::Command::new("docker")
        .args([
            "-H",
            &format!("unix://{}/docker.sock", store.display()),
            "run",
            "-d",
            "--name",
            "ui-web",
            "--expose",
            "8080",
            "alpine",
            "sh",
            "-ec",
            &format!("echo ui-web >/tmp/body; {}", http_fixture(8080, "/tmp/body")),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let id = String::from_utf8(output.stdout).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    let inspect = Box::leak(format!("runtime-inspect-{}", id.trim()).into_boxed_str());
    for button in [&*inspect, "runtime-https-8080/tcp"] {
        crate::qa_integration_tests::wait_secs(cx, 15, "container control visible", |cx| cx.debug_bounds(button).is_some());
        let center = cx.debug_bounds(button).unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::none());
        cx.run_until_parked();
    }
    crate::qa_integration_tests::wait_secs(cx, 10, "local HTTPS URL opened", |cx| cx.opened_url().is_some());
    let url = cx.opened_url().unwrap();
    let port = url.strip_prefix("https://ui-web.localhost:").unwrap().parse::<u16>().unwrap();
    let response = std::process::Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--retry",
            "6",
            "--retry-max-time",
            "30",
            "--max-time",
            "5",
            "--noproxy",
            "*",
            "--resolve",
            &format!("ui-web.localhost:{port}:127.0.0.1"),
            "--cacert",
        ])
        .arg(store.join("https-ca/ca.pem"))
        .arg(url)
        .output()
        .unwrap();
    assert!(response.status.success(), "{}", String::from_utf8_lossy(&response.stderr));
    assert_eq!(response.stdout, b"ui-web\n");
    let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        crate::qa_integration_tests::wait_secs(cx, 15, "domain router control", |cx| cx.debug_bounds(id).is_some());
        let center = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-4");
    press(cx, "domains-open");
    crate::qa_integration_tests::wait_secs(cx, 15, "router settings loaded", |cx| cx.debug_bounds("domains-apply").is_some());
    let plain = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let secure = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let ports = [plain.local_addr().unwrap().port(), secure.local_addr().unwrap().port()];
    drop(plain);
    wb.update(cx, |w, cx| {
        let fields = w.remote.docker.local.domains.as_ref().unwrap().fields.as_ref().unwrap();
        for (field, port) in fields.iter().zip(ports) {
            field.update(cx, |f, cx| f.set_text(&port.to_string(), cx));
        }
    });
    press(cx, "domains-apply");
    crate::qa_integration_tests::wait_secs(cx, 15, "occupied port reported", |cx| cx.debug_bounds("domains-error").is_some());
    drop(secure);
    press(cx, "domains-apply");
    press(cx, "domains-close");
    press(cx, "domains-open");
    crate::qa_integration_tests::wait_secs(cx, 15, "active router reloaded", |cx| cx.debug_bounds("domains-ca").is_some());
    let res = std::process::Command::new("curl")
        .args(["-fsS", "--max-time", "5", "--noproxy", "*", "--cacert"])
        .arg(store.join("https-ca/ca.pem"))
        .args(["--resolve", &format!("ui-web.localhost:{}:127.0.0.1", ports[1]), &format!("https://ui-web.localhost:{}/", ports[1])])
        .output()
        .unwrap();
    assert!(res.status.success(), "{}", String::from_utf8_lossy(&res.stderr));
    assert_eq!(res.stdout, b"ui-web\n");
    #[cfg(target_os = "macos")]
    {
        let ca = store.join("https-ca/ca.pem");
        let saved = ca.with_extension("saved");
        std::fs::rename(&ca, &saved).unwrap();
        press(cx, "domains-trust-localhost");
        crate::qa_integration_tests::wait_secs(cx, 15, "missing certificate reported", |cx| cx.debug_bounds("domains-error").is_some());
        std::fs::rename(&saved, &ca).unwrap();
        if std::env::var("CODEYARD_TEST_PANEL_KEYCHAIN").as_deref() == Ok("1") {
            test_panel_keychain(cx, &ca, ports[1], PanelTrustZone::Localhost, press);
        }
    }
    let occupied = std::net::UdpSocket::bind(("127.0.0.1", 0)).unwrap();
    let dns_port = occupied.local_addr().unwrap().port();
    wb.update(cx, |w, cx| {
        let field = w.remote.docker.local.domains.as_ref().unwrap().dns_field.as_ref().unwrap();
        field.update(cx, |f, cx| f.set_text(&dns_port.to_string(), cx));
    });
    press(cx, "domains-dns-apply");
    crate::qa_integration_tests::wait_secs(cx, 15, "occupied DNS port reported", |cx| cx.debug_bounds("domains-error").is_some());
    drop(occupied);
    press(cx, "domains-dns-apply");
    press(cx, "domains-dns-ca");
    let alias_ca = cx.read_from_clipboard().and_then(|item| item.text()).unwrap();
    assert_eq!(std::path::Path::new(&alias_ca), store.join("https-codeyard-local-ca/ca.pem"));
    let alias = std::process::Command::new("curl")
        .args([
            "-fsS",
            "--noproxy",
            "*",
            "--max-time",
            "5",
            "--cacert",
            &alias_ca,
            "--resolve",
            &format!("ui-web.codeyard.local:{}:127.0.0.1", ports[1]),
            &format!("https://ui-web.codeyard.local:{}/", ports[1]),
        ])
        .output()
        .unwrap();
    assert!(alias.status.success(), "{}", String::from_utf8_lossy(&alias.stderr));
    assert_eq!(alias.stdout, b"ui-web\n");
    #[cfg(target_os = "macos")]
    if std::env::var("CODEYARD_TEST_PANEL_KEYCHAIN").as_deref() == Ok("codeyard.local") {
        test_panel_keychain(cx, std::path::Path::new(&alias_ca), ports[1], PanelTrustZone::Alias, press);
    }
    press(cx, "domains-close");
    press(cx, "domains-open");
    press(cx, "domains-dns-off");
    crate::qa_integration_tests::wait_secs(cx, 15, "DNS listener released", |cx| {
        cx.debug_bounds("domains-dns-disabled").is_some() && std::net::TcpStream::connect(("127.0.0.1", dns_port)).is_err()
    });
    #[cfg(target_os = "macos")]
    {
        // Remove the disposable public certificate so the CLI returns before accessing the keychain.
        let cert = store.join("https-codeyard-local-ca/ca.pem");
        std::fs::remove_file(cert).unwrap();
        press(cx, "domains-untrust-codeyard.local");
        crate::qa_integration_tests::wait_secs(cx, 15, "alias certificate error reported", |cx| cx.debug_bounds("domains-error").is_some());
    }
    #[cfg(target_os = "linux")]
    assert!(cx.debug_bounds("domains-trust-localhost").is_none());
    assert!(std::net::TcpStream::connect(("127.0.0.1", ports[1])).is_ok());
    press(cx, "domains-off");
    crate::qa_integration_tests::wait_secs(cx, 15, "router ports released", |cx| {
        cx.debug_bounds("domains-disabled").is_some() && std::net::TcpStream::connect(("127.0.0.1", ports[0])).is_err()
    });
    assert!(std::net::TcpStream::connect(("127.0.0.1", ports[0])).is_err());
    assert!(std::process::Command::new(engine).arg("shutdown").status().unwrap().success());
}

#[cfg(target_os = "macos")]
enum PanelTrustZone {
    Localhost,
    Alias,
}

#[cfg(target_os = "macos")]
fn test_panel_keychain(
    cx: &mut gpui::VisualTestContext,
    ca: &std::path::Path,
    port: u16,
    zone: PanelTrustZone,
    press: impl Fn(&mut gpui::VisualTestContext, &'static str),
) {
    use std::process::Command;
    // Whoever runs this has asked for their own keychain to be changed. macOS looks for it in the home, which is a scratch one.
    let user = String::from_utf8(Command::new("/usr/bin/id").arg("-P").output().unwrap().stdout).unwrap();
    let keychains = std::path::Path::new(user.trim_end().rsplit(':').nth(1).unwrap()).join("Library/Keychains");
    std::fs::create_dir_all(test_home::home().join("Library")).unwrap();
    std::os::unix::fs::symlink(keychains, test_home::home().join("Library/Keychains")).unwrap();
    let (host, trust, untrust) = match zone {
        PanelTrustZone::Localhost => ("ui-web.localhost", "domains-trust-localhost", "domains-untrust-localhost"),
        PanelTrustZone::Alias => ("ui-web.codeyard.local", "domains-trust-codeyard.local", "domains-untrust-codeyard.local"),
    };
    let probe = |hostname: &str| {
        let mut curl = Command::new("/usr/bin/curl");
        curl.arg("-q");
        if hostname == "ui-web.codeyard.local" {
            curl.args(["--resolve", &format!("{hostname}:{port}:127.0.0.1")]);
        }
        curl.env_remove("CURL_CA_BUNDLE")
            .env_remove("SSL_CERT_FILE")
            .env_remove("SSL_CERT_DIR")
            .args(["-fsS", "--max-time", "5", "--noproxy", "*", &format!("https://{hostname}:{port}/")])
            .output()
            .unwrap()
    };
    assert_eq!(probe(host).status.code(), Some(60));
    let out = Command::new("/usr/bin/openssl").args(["x509", "-noout", "-fingerprint", "-sha256", "-in"]).arg(ca).output().unwrap();
    assert!(out.status.success());
    let digest = String::from_utf8(out.stdout).unwrap().trim().split_once('=').unwrap().1.replace(':', "");
    let out = Command::new("/usr/bin/security").args(["default-keychain", "-d", "user"]).output().unwrap();
    assert!(out.status.success());
    let keychain = String::from_utf8(out.stdout).unwrap().trim().trim_matches('"').to_owned();
    eprintln!("Panel trust test: {host}, CA SHA-256 {digest}");
    let exercise = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        press(cx, trust);
        crate::qa_integration_tests::wait_secs(cx, 240, "trust added in Keychain", |cx| cx.debug_bounds("domains-trust-success").is_some());
        let trusted = probe(host);
        assert!(trusted.status.success(), "{}", String::from_utf8_lossy(&trusted.stderr));
        assert_eq!(trusted.stdout, b"ui-web\n");
        if matches!(zone, PanelTrustZone::Alias) {
            assert_eq!(probe("ui-web.localhost").status.code(), Some(60));
        }
        press(cx, untrust);
        crate::qa_integration_tests::wait_secs(cx, 240, "trust removed in Keychain", |cx| cx.debug_bounds("domains-trust-success").is_some());
        assert_eq!(probe(host).status.code(), Some(60));
    }));
    let out = Command::new("/usr/bin/security").args(["find-certificate", "-a", "-Z", &keychain]).output().unwrap();
    assert!(out.status.success());
    if String::from_utf8_lossy(&out.stdout).to_ascii_uppercase().contains(&digest.to_ascii_uppercase()) {
        assert!(Command::new("/usr/bin/security").args(["delete-certificate", "-t", "-Z", &digest, &keychain]).status().unwrap().success());
    }
    if let Err(panic) = exercise {
        std::panic::resume_unwind(panic);
    }
}

#[gpui::test]
#[ignore = "requires a disposable runtime store and CODEYARD_TEST_PULL_IMAGE pointing to a paced test registry with Linux arm64 Alpine"]
fn registry_image_pull_can_be_cancelled_and_retried(cx: &mut gpui::TestAppContext) {
    let _language = crate::i18n::LangGuard::set("en");
    let reference = std::env::var("CODEYARD_TEST_PULL_IMAGE").unwrap();
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    assert!(!store.exists());
    request(Request::Boot).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        crate::qa_integration_tests::wait_secs(cx, 10, id, |cx| cx.debug_bounds(id).is_some());
        let button = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(button, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-2");
    let start = |cx: &mut gpui::VisualTestContext| {
        press(cx, "pull-open");
        cx.simulate_input(&reference);
        press(cx, "pull-submit");
    };
    start(cx);
    crate::qa_integration_tests::wait_secs_describing(
        cx,
        20,
        "live download byte count",
        |cx| wb.read_with(cx, |w, _| format!("{:?}", w.remote.docker.local.pull.status)),
        |cx| wb.read_with(cx, |w, _| w.remote.docker.local.pull.status.as_deref().is_some_and(|text| text.contains("Downloading") && text.contains("MiB"))),
    );
    press(cx, "pull-cancel");
    crate::qa_integration_tests::wait_secs(cx, 10, "pull cancellation", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.pull.status.as_deref().is_some_and(|text| text.ends_with("Cancelled")))
    });
    let client = engine_client().unwrap();
    assert_eq!(client.get(format!("{ENGINE}/images/{reference}/json")).send().unwrap().status(), reqwest::StatusCode::NOT_FOUND);
    start(cx);
    crate::qa_integration_tests::wait_secs(cx, 60, "downloaded image in inventory", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().is_some_and(|data| data.images.iter().any(|row| row.name == reference)))
    });
    let output = std::process::Command::new(host::codeyard_runtime_helper("codeyard-runtime"))
        .args(["run", "--rm", &reference, "echo", "panel-pull-verified"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, b"panel-pull-verified\n");
}

#[gpui::test]
#[ignore = "requires packaged runtime helpers and a disposable CODEYARD_RUNTIME_STORE"]
fn builds_page_shows_persisted_success_and_failure(cx: &mut gpui::TestAppContext) {
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    assert!(!store.exists());
    let dir = tempfile::tempdir().unwrap();
    let engine = host::codeyard_runtime_helper("codeyard-runtime-engine");
    let build = |source| {
        std::fs::write(dir.path().join("Dockerfile"), source).unwrap();
        std::process::Command::new(&engine).args(["build-native", "-t", "history-ui:local"]).arg(dir.path()).output().unwrap()
    };
    let result = build("FROM scratch AS skipped\nCOPY unused /unused\nFROM alpine:3.22.8\nRUN printf native-success\nCMD [\"echo\",\"history-verified\"]\n");
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let image = String::from_utf8(result.stdout).unwrap();
    assert!(String::from_utf8_lossy(&result.stderr).contains("native-success"));
    let failure = build("FROM alpine:3.22.8\nRUN printf native-failure >&2; exit 7\n");
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("native-failure"));
    assert!(std::process::Command::new(&engine).arg("shutdown").status().unwrap().success());
    request(Request::Boot).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    crate::qa_integration_tests::wait_secs(cx, 10, "history loaded", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().is_some_and(|i| i.builds.len() == 2))
    });
    let press = |cx: &mut gpui::VisualTestContext, key: &'static str| {
        let at = cx.debug_bounds(key).unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-5");
    let selected = |cx: &mut gpui::VisualTestContext, label: &str| {
        cx.update(|window, app| crate::a11y_controls::snapshot(window, app).iter().any(|node| node.label == label && node.toggled == Some(true)))
    };
    assert!(selected(cx, "BuildKit"));
    press(cx, "builder-native");
    crate::qa_integration_tests::wait_secs(cx, 10, "Native selected", |cx| selected(cx, "Native"));
    let runtime = host::codeyard_runtime_helper("codeyard-runtime");
    let status = std::process::Command::new(&runtime).args(["builder", "status"]).output().unwrap();
    assert!(status.status.success());
    assert_eq!(status.stdout, b"native\n");
    assert!(std::process::Command::new(&runtime).args(["builder", "use", "buildkit"]).status().unwrap().success());
    wb.update(cx, |w, cx| w.local_request(Request::Refresh, cx));
    crate::qa_integration_tests::wait_secs(cx, 10, "CLI selection shown", |cx| selected(cx, "BuildKit"));
    let rows = wb.read_with(cx, |w, _| {
        let rows = &w.remote.docker.local.inventory.as_ref().unwrap().builds;
        assert_eq!(rows[0].state, "failed");
        assert_eq!(rows[1].state, "succeeded");
        assert_eq!(rows[1].image_id, image.trim());
        rows.iter().map(|r| format!("build-record-{}", r.id)).collect::<Vec<_>>()
    });
    for row in rows {
        assert!(cx.debug_bounds(Box::leak(row.into_boxed_str())).is_some());
    }
    for (index, needle) in [(0, "native-failure"), (1, "native-success")] {
        let id = wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().builds[index].id.clone());
        let key: &'static str = Box::leak(format!("build-log-{id}").into_boxed_str());
        press(cx, key);
        crate::qa_integration_tests::wait_secs(cx, 10, "native build log", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.build_log.as_ref().is_some_and(|(loaded, _)| loaded == &id))
        });
        assert!(cx.debug_bounds("build-log-output").is_some());
        wb.read_with(cx, |w, _| {
            let output = &w.remote.docker.local.build_log.as_ref().unwrap().1.output;
            assert!(output.lines().any(|line| line == needle), "{output}");
            assert!(!output.contains("skipped"));
            if index == 0 {
                assert!(output.contains("line 2: RUN printf native-failure") && output.contains("command exited with status 7"), "{output}");
            } else {
                assert!(output.contains("line 3: FROM alpine:3.22.8") && output.contains("line 5: CMD"), "{output}");
            }
        });
        press(cx, key);
    }
    let failed = wb.read_with(cx, |w, _| format!("build-security-{}", w.remote.docker.local.inventory.as_ref().unwrap().builds[0].id));
    press(cx, Box::leak(failed.into_boxed_str()));
    assert!(cx.debug_bounds("build-without-output").is_some());
    let image_link = wb.read_with(cx, |w, _| format!("build-image-{}", w.remote.docker.local.inventory.as_ref().unwrap().builds[1].id));
    press(cx, Box::leak(image_link.into_boxed_str()));
    assert!(wb.read_with(cx, |w, _| w.remote.docker.local.image.as_deref() == Some("index.docker.io/library/history-ui:local")));
    let output = std::process::Command::new(engine).args(["run", "--rm", image.trim()]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, b"history-verified\n");
}

#[gpui::test]
#[ignore = "requires packaged runtime helpers, Docker CLI, Grype database and a disposable runtime store"]
fn build_security_scans_the_original_output_after_retag(cx: &mut gpui::TestAppContext) {
    check_retagged_build(cx, false);
}

#[gpui::test]
#[ignore = "requires packaged runtime helpers, Docker CLI and a disposable runtime store"]
fn legacy_build_layers_follow_local_image_id(cx: &mut gpui::TestAppContext) {
    check_retagged_build(cx, true);
}

fn check_retagged_build(cx: &mut gpui::TestAppContext, legacy: bool) {
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    assert!(!store.exists());
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("package.json"), r#"{"name":"lodash","version":"4.17.15"}"#).unwrap();
    std::fs::write(
        dir.path().join("Dockerfile"),
        "FROM alpine:3.22.8\nLABEL source=fixture\nCOPY package.json /app/node_modules/lodash/package.json\nLABEL purpose=build-security\n",
    )
    .unwrap();
    let engine = host::codeyard_runtime_helper("codeyard-runtime-engine");
    let build = std::process::Command::new(engine).args(["build-native", "-t", "security:local"]).arg(dir.path()).output().unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let id = String::from_utf8(build.stdout).unwrap().trim().to_owned();
    if legacy {
        let path = store.join("build-history.json");
        let mut records: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(records[0].as_object_mut().unwrap().remove("Layers").is_some());
        assert_eq!(records[0].as_object_mut().unwrap().remove("BaseLayerCount"), Some(1.into()));
        std::fs::write(path, serde_json::to_vec(&records).unwrap()).unwrap();
    }
    request(Request::Boot).unwrap();
    let docker = |args: &[&str]| {
        let out = std::process::Command::new("docker")
            .arg("--host")
            .arg(format!("unix://{}/docker.sock", store.display()))
            .env_remove("DOCKER_CONTEXT")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    docker(&["tag", &id, "original:local"]);
    docker(&["tag", "alpine:3.22.8", "security:local"]);
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    crate::qa_integration_tests::wait_secs(cx, 15, "build loaded", |cx| wb.read_with(cx, |w, _| w.remote.docker.local.inventory.is_some()));
    let press = |cx: &mut gpui::VisualTestContext, key: &'static str| {
        let at = cx.debug_bounds(key).unwrap_or_else(|| panic!("missing {key}")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-5");
    let record = wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().builds[0].id.clone());
    // Read the stored OCI manifest independently of the build-history inventory.
    let (manifest, config) = std::fs::read_dir(store.join("images"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "oci"))
        .find_map(|entry| {
            let path = entry.path();
            let index: serde_json::Value = serde_json::from_slice(&std::fs::read(path.join("index.json")).unwrap()).unwrap();
            let digest = index["manifests"][0]["digest"].as_str().unwrap().strip_prefix("sha256:").unwrap();
            let data: serde_json::Value = serde_json::from_slice(&std::fs::read(path.join("blobs/sha256").join(digest)).unwrap()).unwrap();
            (data["config"]["digest"] == id).then(|| {
                let config: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(path.join("blobs/sha256").join(id.trim_start_matches("sha256:"))).unwrap()).unwrap();
                (data, config)
            })
        })
        .unwrap();
    let layers = manifest["layers"].as_array().unwrap();
    assert_eq!(layers.len(), 2);
    let check_layers = |cx: &mut gpui::VisualTestContext| {
        let labels = cx.update(|win, app| crate::a11y_controls::snapshot(win, app).into_iter().map(|node| node.label).collect::<Vec<_>>());
        for (i, layer) in layers.iter().enumerate() {
            let text = format!("{} · {} B · {}", i + 1, layer["size"].as_u64().unwrap(), layer["digest"].as_str().unwrap());
            let expected = match (legacy, i) {
                (true, _) => text,
                (false, 0) => format!("From the base image · {text}"),
                (false, _) => format!("Added by this build · {text}"),
            };
            assert!(labels.contains(&expected), "missing layer {expected}");
        }
    };
    let layer_button: &'static str = Box::leak(format!("build-layers-{record}").into_boxed_str());
    press(cx, layer_button);
    check_layers(cx);
    press(cx, layer_button);
    if legacy {
        docker(&["rmi", "original:local"]);
        wb.update(cx, |w, cx| w.local_request(Request::Refresh, cx));
        crate::qa_integration_tests::wait_secs(cx, 15, "original removed and legacy layers unavailable", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().is_some_and(|i| i.builds.len() == 1 && i.images.iter().all(|r| r.id != id)))
                && cx.update(|win, app| crate::a11y_controls::snapshot(win, app).iter().all(|c| !c.label.starts_with("Image layers")))
        });
        return;
    }
    press(cx, Box::leak(format!("build-security-{record}").into_boxed_str()));
    crate::qa_integration_tests::wait_secs(cx, 15, "scan control", |cx| cx.debug_bounds("image-scan").is_some());
    press(cx, "image-scan");
    crate::qa_integration_tests::wait_secs(cx, 120, "real scan report on the build", |cx| cx.debug_bounds("open-scan-0").is_some());
    let scanned: Vec<_> = std::fs::read_dir(store.join("scans")).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(scanned, [std::ffi::OsString::from(id.trim_start_matches("sha256:"))]);
    let folder = store.join("scans").join(&scanned[0]);
    let file = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap().path().join("report.json");
    let report: serde_json::Value = serde_json::from_reader(std::fs::File::open(file).unwrap()).unwrap();
    // Older releases stored one JSON file per scan. Give the older result
    // a distinct package so changing only the heading cannot pass this test.
    let old =
        serde_json::json!({"matches":[{"vulnerability":{"id":"historical-advisory","severity":"Low"},"artifact":{"name":"previous-package","version":"1"}}]});
    std::fs::write(folder.join("20200101T000000.000000000Z-legacy.json"), old.to_string()).unwrap();
    press(cx, "scan-history");
    crate::qa_integration_tests::wait_secs(cx, 10, "both scans listed", |cx| cx.debug_bounds("view-findings-1").is_some());
    press(cx, "view-findings-1");
    crate::qa_integration_tests::wait_secs(cx, 10, "older scan and its finding selected", |cx| {
        cx.update(|w, a| {
            let nodes = crate::a11y_controls::snapshot(w, a);
            nodes.iter().any(|n| n.label == "Scan from 2020-01-01 00:00:00.000 UTC · 1 match")
                && nodes.iter().any(|n| n.label == "Low · historical-advisory · previous-package 1")
        })
    });
    press(cx, "view-findings-0");
    let latest_heading = format!("Latest scan · {} matches", report["matches"].as_array().unwrap().len());
    crate::qa_integration_tests::wait_secs(cx, 10, "latest findings restored", |cx| {
        cx.update(|w, a| {
            let nodes = crate::a11y_controls::snapshot(w, a);
            nodes.iter().any(|n| n.label == latest_heading) && nodes.iter().all(|n| !n.label.contains("previous-package"))
        })
    });
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
    let severity = ["Critical", "High", "Medium", "Low", "Negligible"];
    let first = report["matches"]
        .as_array()
        .unwrap()
        .iter()
        .min_by_key(|m| severity.iter().position(|&s| m["vulnerability"]["severity"] == s).unwrap_or(severity.len()));
    if let Some(address) = first.and_then(|m| m["vulnerability"]["dataSource"].as_str()).filter(|s| s.starts_with("https://")) {
        press(cx, "scan-advisory-0");
        assert_eq!(cx.opened_url().as_deref(), Some(address));
    } else {
        assert!(cx.debug_bounds("scan-advisory-0").is_none());
    }
    let layer_labels = |cx: &mut gpui::VisualTestContext| {
        cx.update(|win, app| {
            crate::a11y_controls::snapshot(win, app).into_iter().map(|n| n.label).filter(|label| label.contains(" · Layer ")).collect::<Vec<_>>()
        })
    };
    let build_labels = layer_labels(cx);
    assert!(!build_labels.is_empty());
    press(cx, Box::leak(format!("build-image-{record}").into_boxed_str()));
    assert!(cx.debug_bounds("image-back").is_some());
    assert_eq!(layer_labels(cx), build_labels);
    press(cx, "image-back");
    press(cx, "runtime-tab-5");
    let matches = report["matches"].as_array().unwrap();
    let fixable = matches.iter().filter(|m| m["vulnerability"]["fix"]["versions"].as_array().is_some_and(|v| !v.is_empty())).count();
    let mut expected = format!(" · {} matches · {fixable} with a fix", matches.len());
    for level in severity.iter().chain(["Unknown"].iter()) {
        let count = matches.iter().filter(|m| m["vulnerability"]["severity"] == *level).count();
        if count > 0 {
            expected.push_str(&format!(" · {level} {count}"));
        }
    }
    assert!(cx.update(|w, a| crate::a11y_controls::snapshot(w, a).iter().any(|n| n.label.ends_with(&expected))));
    let diff_ids = config["rootfs"]["diff_ids"].as_array().unwrap();
    let mut observed_layers = std::collections::BTreeSet::new();
    let mut checked_description = false;
    for fixable_only in [false, true] {
        if fixable_only {
            press(cx, "scan-fixable");
        }
        let mut visible =
            matches.iter().filter(|m| !fixable_only || m["vulnerability"]["fix"]["versions"].as_array().is_some_and(|v| !v.is_empty())).collect::<Vec<_>>();
        visible.sort_by_key(|m| severity.iter().position(|&s| m["vulnerability"]["severity"] == s).unwrap_or(severity.len()));
        let count = visible.len();
        let mut start = 0;
        loop {
            let end = (start + 5).min(count);
            let labels = cx.update(|window, app| crate::a11y_controls::snapshot(window, app).into_iter().map(|node| node.label).collect::<Vec<_>>());
            assert!(labels.contains(&format!("{}–{end} of {count} matches", (start + 1).min(count))));
            for (i, m) in visible[start..end].iter().enumerate() {
                let description = m["vulnerability"]["description"].as_str().map(str::trim).filter(|s| !s.is_empty());
                let selector: &'static str = Box::leak(format!("scan-description-{i}").into_boxed_str());
                let name = format!("Description · {} · {}", m["vulnerability"]["id"].as_str().unwrap(), m["artifact"]["name"].as_str().unwrap());
                assert_eq!(labels.contains(&name), description.is_some(), "description control for {name}, page starts at {start}");
                if let Some(description) = description.filter(|_| !checked_description) {
                    let shown =
                        |cx: &mut gpui::VisualTestContext| cx.update(|w, a| crate::a11y_controls::snapshot(w, a).iter().any(|n| n.label == description));
                    assert!(!shown(cx));
                    press(cx, selector);
                    assert!(shown(cx));
                    press(cx, selector);
                    assert!(!shown(cx));
                    checked_description = true;
                }
                let field = |object: &str, key: &str| m[object][key].as_str().unwrap();
                let mut expected = format!(
                    "{} · {} · {} {}",
                    field("vulnerability", "severity"),
                    field("vulnerability", "id"),
                    field("artifact", "name"),
                    field("artifact", "version")
                );
                if let Some(versions) = m["vulnerability"]["fix"]["versions"].as_array().filter(|v| !v.is_empty()) {
                    expected.push_str(" · Fixed in ");
                    expected.push_str(&versions.iter().map(|v| v.as_str().unwrap()).collect::<Vec<_>>().join(", "));
                }
                let locations = m["artifact"]["locations"].as_array().unwrap();
                for (i, diff_id) in diff_ids.iter().enumerate() {
                    if locations.iter().any(|loc| loc["layerID"] == *diff_id) {
                        observed_layers.insert(i);
                        let origin = if i == 0 { "From the base image" } else { "Added by this build" };
                        expected.push_str(&format!(" · Layer {} · {origin}", i + 1));
                        if i == 1 {
                            expected.push_str(" · COPY package.json /app/node_modules/lodash/package.json");
                        }
                    }
                }
                assert!(labels.contains(&expected), "missing {expected}");
            }
            if end == count {
                break;
            }
            press(cx, "scan-next");
            start = end;
        }
        if start > 0 {
            press(cx, "scan-prev");
        }
    }
    assert!(checked_description);
    assert_eq!(observed_layers.into_iter().collect::<Vec<_>>(), [0, 1]);
    docker(&["rmi", "original:local"]);
    wb.update(cx, |w, cx| w.local_request(Request::Refresh, cx));
    crate::qa_integration_tests::wait_secs_describing(
        cx,
        15,
        "removed output shown",
        |cx| {
            wb.read_with(cx, |w, _| {
                let local = &w.remote.docker.local;
                format!(
                    "error={:?}, expanded={:?}, images={:?}",
                    local.error,
                    local.build_security,
                    local.inventory.as_ref().map(|i| i.images.iter().map(|r| &r.name).collect::<Vec<_>>())
                )
            })
        },
        |cx| cx.debug_bounds("build-output-removed").is_some(),
    );
    press(cx, layer_button);
    check_layers(cx);
    press(cx, "runtime-tab-2");
    press(cx, "image-inspect-alpine:3.22.8");
    press(cx, "image-scan");
    crate::qa_integration_tests::wait_secs(cx, 120, "bundled Alpine scan report", |cx| cx.debug_bounds("open-scan-0").is_some());
    let bundled_id = wb.read_with(cx, |w, _| w.remote.docker.local.inventory.as_ref().unwrap().images.iter().find(|row| row.bundled).unwrap().id.clone());
    let dir = store.join("scans").join(bundled_id.trim_start_matches("sha256:"));
    let scan_dir = std::fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
    let report: serde_json::Value = serde_json::from_reader(std::fs::File::open(scan_dir.join("report.json")).unwrap()).unwrap();
    let target = &report["source"]["target"];
    assert_ne!(target["imageID"].as_str().unwrap(), bundled_id);
    let digest = &target["layers"][0]["digest"];
    assert!(report["matches"].as_array().unwrap().iter().any(|m| m["artifact"]["locations"][0]["layerID"] == *digest));
    let labels = layer_labels(cx);
    assert!(!labels.is_empty());
    assert!(labels.iter().all(|s| s.ends_with(" · Layer 1")));
    let sbom = std::fs::read(scan_dir.join("sbom.cdx.json")).unwrap();
    let scan_name = scan_dir.file_name().unwrap().to_str().unwrap();
    let downloads = dirs::download_dir().unwrap_or_else(|| dirs::home_dir().unwrap().join("Downloads"));
    let first = downloads.join(format!("scan-{scan_name}.cdx.json"));
    let second = downloads.join(format!("scan-{scan_name} (2).cdx.json"));
    assert!(!first.exists() && !second.exists());
    for path in [&first, &second] {
        press(cx, "download-sbom-0");
        crate::qa_integration_tests::wait_secs(cx, 10, "selected SBOM saved in Downloads", |_| std::fs::read(path).is_ok_and(|contents| contents == sbom));
    }
    assert_eq!(std::fs::read(&first).unwrap(), sbom);
    std::fs::remove_file(first).unwrap();
    std::fs::remove_file(second).unwrap();
    press(cx, "open-sbom-0");
    crate::qa_integration_tests::wait_secs(cx, 10, "bundled Alpine SBOM opened in editor", |cx| {
        wb.read_with(cx, |w, cx| {
            w.active_editor().is_some_and(|e| {
                serde_json::from_str::<serde_json::Value>(&e.read(cx).text()).ok().is_some_and(|bom| {
                    bom["bomFormat"] == "CycloneDX" && bom["components"].as_array().is_some_and(|items| items.iter().any(|c| c["name"] == "busybox"))
                })
            })
        })
    });
}

#[gpui::test]
#[ignore = "requires a disposable runtime store with the k3s image available"]
fn kubernetes_page_manages_a_real_cluster(cx: &mut gpui::TestAppContext) {
    let _language = crate::i18n::LangGuard::set("en");
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    assert!(!store.join("containers").exists());
    request(Request::Boot).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    let press = |cx: &mut gpui::VisualTestContext, key: &'static str| {
        crate::qa_integration_tests::wait_secs(cx, 150, key, |cx| cx.debug_bounds(key).is_some());
        let point = cx.debug_bounds(key).unwrap().center();
        cx.simulate_click(point, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-6");
    press(cx, "cluster-start");
    press(cx, "cluster-config");
    assert!(store.join("kubernetes/kubeconfig").is_file());
    let kubectl = |args: &[&str]| {
        let out = std::process::Command::new(host::codeyard_runtime_helper("codeyard-runtime-engine")).args(["k8s", "kubectl"]).args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    };
    kubectl(&["create", "configmap", "panel-state", "--from-literal=check=retained"]);
    kubectl(&["run", "panel-pod", "--image=busybox:1.37", "--restart=Never", "--command", "--", "sh", "-c", "echo panel-ready; sleep 240"]);
    kubectl(&["wait", "--for=condition=Ready", "pod/panel-pod", "--timeout=120s"]);
    assert_eq!(kubectl(&["logs", "panel-pod"]).trim(), "panel-ready");
    press(cx, "cluster-pods");
    crate::qa_integration_tests::wait_secs(cx, 20, "real pod listed", |cx| {
        wb.read_with(cx, |w, _| w.remote.docker.local.cluster_pods.as_ref().is_some_and(|(_, s)| s.contains("panel-pod")))
    });
    press(cx, "cluster-stop");
    press(cx, "cluster-start");
    press(cx, "cluster-config");
    assert_eq!(kubectl(&["get", "configmap", "panel-state", "-o", "jsonpath={.data.check}"]), "retained");
    press(cx, "cluster-delete");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    press(cx, "cluster-delete");
    cx.simulate_prompt_answer("Delete cluster");
    cx.run_until_parked();
    crate::qa_integration_tests::wait_secs(cx, 30, "cluster deleted", |cx| cx.debug_bounds("cluster-start").is_some());
    assert!(!store.join("kubernetes/kubeconfig").exists());
}

#[gpui::test]
#[ignore = "requires a packaged runtime and a disposable CODEYARD_RUNTIME_STORE"]
fn usb_page_lists_host_devices_with_the_engine_stopped(cx: &mut gpui::TestAppContext) {
    assert!(!runtime_socket().unwrap().exists());
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    let press = |cx: &mut gpui::VisualTestContext, key: &'static str| {
        crate::qa_integration_tests::wait_secs(cx, 10, key, |cx| cx.debug_bounds(key).is_some());
        let point = cx.debug_bounds(key).unwrap().center();
        cx.simulate_click(point, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-7");
    press(cx, "usb-refresh");
    crate::qa_integration_tests::wait_secs(cx, 10, "USB enumeration", |cx| wb.read_with(cx, |w, _| w.remote.docker.local.usb.devices.is_some()));
    let out = std::process::Command::new(host::codeyard_runtime_helper("codeyard-runtime")).args(["usb", "list", "--json"]).output().unwrap();
    let expected: Vec<usb::Device> = serde_json::from_slice(&out.stdout).unwrap();
    for device in expected {
        assert!(cx.debug_bounds(Box::leak(format!("usb-device-{}", device.id).into_boxed_str())).is_some());
    }
    assert!(!runtime_socket().unwrap().exists());
}

#[cfg(target_os = "linux")]
#[gpui::test]
#[ignore = "requires an explicitly designated disposable USB test peripheral and a dedicated Linux runtime"]
fn usb_page_attaches_and_releases_a_test_peripheral(cx: &mut gpui::TestAppContext) {
    let port = std::env::var("CODEYARD_TEST_USB_PORT").unwrap();
    let dev = std::path::Path::new("/sys/bus/usb/devices").join(&port);
    let vendor = std::fs::read_to_string(dev.join("idVendor")).unwrap();
    let product = std::fs::read_to_string(dev.join("idProduct")).unwrap();
    let engine = host::codeyard_runtime_helper("codeyard-runtime-engine");
    let run = |args: &[&str]| std::process::Command::new(&engine).args(args).output().unwrap();
    assert!(!runtime_socket().unwrap().exists());
    let out = run(&["run", "--dedicated", "-d", "--network", "none", "alpine", "sleep", "900"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let id = String::from_utf8(out.stdout).unwrap();
    let id = id.trim();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    crate::qa_integration_tests::wait_secs(cx, 90, "dedicated guest ready", |_| run(&["exec", id, "true"]).status.success());
    let descriptor = || {
        run(&[
            "exec",
            id,
            "sh",
            "-c",
            r#"for d in /sys/bus/usb/devices/*; do test "$(cat "$d/idVendor" 2>/dev/null)" = "$1" && test "$(cat "$d/idProduct")" = "$2" || continue; node=$(printf '/dev/bus/usb/%03d/%03d' "$(cat "$d/busnum")" "$(cat "$d/devnum")"); od -An -tx1 -N18 "$node"; exit $?; done; exit 1"#,
            "sh",
            vendor.trim(),
            product.trim(),
        ])
    };
    assert!(!descriptor().status.success());
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    let press = |cx: &mut gpui::VisualTestContext, key: String| {
        let key = &*Box::leak(key.into_boxed_str());
        crate::qa_integration_tests::wait_secs(cx, 15, key, |cx| cx.debug_bounds(key).is_some());
        let point = cx.debug_bounds(key).unwrap().center();
        cx.simulate_click(point, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-7".into());
    press(cx, format!("usb-select-{port}"));
    press(cx, format!("usb-attach-{port}-{id}"));
    crate::qa_integration_tests::wait_secs(cx, 15, "device descriptor in guest", |_| {
        let out = descriptor();
        out.status.success() && String::from_utf8_lossy(&out.stdout).split_whitespace().count() == 18
    });
    press(cx, format!("usb-detach-{port}"));
    crate::qa_integration_tests::wait_secs(cx, 15, "device released", |_| !descriptor().status.success());
    assert!(run(&["exec", id, "true"]).status.success());
}

#[gpui::test]
#[ignore = "requires disposable runtime store and authenticated self-signed CODEYARD_TEST_REGISTRY fixture"]
fn images_panel_configures_private_registry(cx: &mut gpui::TestAppContext) {
    let host = std::env::var("CODEYARD_TEST_REGISTRY").unwrap();
    let rule = std::env::var("CODEYARD_TEST_REGISTRY_RULE").unwrap_or_else(|_| host.clone());
    let password = std::env::var("CODEYARD_TEST_REGISTRY_PASSWORD").unwrap();
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    assert!(!store.join("daemon.json").exists());
    std::fs::create_dir_all(&store).unwrap();
    let settings = store.join("daemon.json");
    std::fs::write(&settings, br#"{"custom":{"keep":true}}"#).unwrap();
    request(Request::Boot).unwrap();
    let client = Client::builder().no_proxy().unix_socket(store.join("docker.sock")).timeout(Duration::from_secs(10)).build().unwrap();
    let login = || {
        client
            .post(format!("{ENGINE}/auth"))
            .json(&serde_json::json!({"serveraddress":host,"username":"fixture","password":password}))
            .send()
            .unwrap()
            .status()
            .is_success()
    };
    assert!(!login());
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        crate::qa_integration_tests::wait_secs(cx, 15, id, |cx| cx.debug_bounds(id).is_some());
        let center = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-2");
    press(cx, "registries-open");
    let edit = |cx: &mut gpui::VisualTestContext, value: &str| {
        crate::qa_integration_tests::wait_secs(cx, 15, "settings loaded", |cx| cx.debug_bounds("registries-apply").is_some());
        wb.update(cx, |w, cx| {
            let fields = w.remote.docker.local.registries.as_ref().unwrap().fields.as_ref().unwrap();
            fields[1].update(cx, |f, cx| f.set_text(value, cx));
        });
    };
    edit(cx, "https://invalid/path");
    press(cx, "registries-apply");
    crate::qa_integration_tests::wait_secs(cx, 15, "invalid entry", |cx| cx.debug_bounds("registries-error").is_some());
    assert!(!login());
    edit(cx, &rule);
    press(cx, "registries-apply");
    press(cx, "registries-close");
    press(cx, "registries-open");
    crate::qa_integration_tests::wait_secs(cx, 15, "settings reloaded", |cx| cx.debug_bounds("registries-apply").is_some());
    wb.update(cx, |w, cx| {
        let fields = w.remote.docker.local.registries.as_ref().unwrap().fields.as_ref().unwrap();
        assert_eq!(fields[1].read(cx).text(), rule.as_str());
    });
    assert!(login());
    edit(cx, "");
    press(cx, "registries-apply");
    press(cx, "registries-close");
    assert!(!login());
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&std::fs::read(settings).unwrap()).unwrap(), serde_json::json!({"custom":{"keep":true}}));
}

#[gpui::test]
#[ignore = "requires a disposable runtime store"]
fn containers_panel_updates_vm_resources(cx: &mut gpui::TestAppContext) {
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    let path = store.join("vm.json");
    assert!(!path.exists());
    request(Request::Boot).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        crate::qa_integration_tests::wait_secs(cx, 15, id, |cx| cx.debug_bounds(id).is_some());
        let center = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "vm-open");
    let edit = |cx: &mut gpui::VisualTestContext, value: &str| {
        crate::qa_integration_tests::wait_secs(cx, 15, "VM resources loaded", |cx| cx.debug_bounds("vm-apply").is_some());
        wb.update(cx, |w, cx| {
            let fields = w.remote.docker.local.vm_settings.as_ref().unwrap().fields.as_ref().unwrap();
            fields[1].update(cx, |f, cx| f.set_text(value, cx));
            fields[2].update(cx, |f, cx| f.set_text("64", cx));
            fields[3].update(cx, |f, cx| f.set_text("3", cx));
        });
    };
    edit(cx, "100");
    press(cx, "vm-apply");
    crate::qa_integration_tests::wait_secs(cx, 15, "resource validation", |cx| cx.debug_bounds("vm-error").is_some());
    assert!(!path.exists());
    edit(cx, "896");
    press(cx, "vm-apply");
    press(cx, "vm-close");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap(),
        serde_json::json!({"cpus":1,"memoryMiB":896,"swapMiB":64,"diskGiB":3})
    );
    press(cx, "vm-open");
    press(cx, "vm-reset");
    press(cx, "vm-close");
    assert!(!path.exists());
}

#[gpui::test]
#[ignore = "requires a stopped runtime and the bundled runtime engine beside the test binary"]
fn containers_panel_sets_runtime_start_at_login(cx: &mut gpui::TestAppContext) {
    let store = std::path::PathBuf::from(std::env::var_os("CODEYARD_RUNTIME_STORE").unwrap());
    let home = test_home::home();
    let entry = if cfg!(target_os = "macos") {
        home.join("Library/LaunchAgents/dev.codeyard.runtime.plist")
    } else {
        home.join(".config/autostart/dev.codeyard.runtime.desktop")
    };
    assert!(!entry.exists() && !store.join("docker.sock").exists());
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    let press = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        crate::qa_integration_tests::wait_secs(cx, 15, id, |cx| cx.debug_bounds(id).is_some());
        let center = cx.debug_bounds(id).unwrap().center();
        cx.simulate_click(center, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-login-enable");
    crate::qa_integration_tests::wait_secs(cx, 15, "entry installed", |_| entry.is_file());
    press(cx, "runtime-login-disable");
    crate::qa_integration_tests::wait_secs(cx, 15, "entry removed", |_| !entry.exists());
    assert!(!store.join("docker.sock").exists());
}

#[gpui::test]
#[ignore = "requires packaged BuildKit VM helpers and a disposable runtime store"]
fn buildkit_steps_and_logs_survive_restart(cx: &mut gpui::TestAppContext) {
    let runtime = host::codeyard_runtime_helper("codeyard-runtime");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("marker"), "verified").unwrap();
    std::fs::copy(runtime.with_file_name("guest").join("alpine.tar.gz"), dir.path().join("base.tar.gz")).unwrap();
    let mut captures = Vec::new();
    for (tag, file, success) in [("steps-ok:local", "marker", true), ("steps-failed:local", "missing", false)] {
        std::fs::write(dir.path().join("Dockerfile"), format!("FROM scratch\nADD base.tar.gz /\nCOPY {file} /result\nRUN cat /result\n")).unwrap();
        let out = std::process::Command::new(&runtime).args(["build", "--builder", "buildkit", "-t", tag]).arg(dir.path()).output().unwrap();
        let terminal = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.status.success(), success, "{terminal}");
        let step = terminal.lines().find(|s| s.starts_with('#') && s.contains(&format!("COPY {file} /result"))).unwrap().to_owned();
        captures.push((tag, step, terminal));
    }
    assert!(std::process::Command::new(&runtime).arg("shutdown").status().unwrap().success());
    request(Request::Boot).unwrap();
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.global_mut::<Settings>().docker_enabled = true);
    wb.update(cx, |w, cx| w.open_container_dashboard(cx));
    crate::qa_integration_tests::wait_secs(cx, 15, "build history", |cx| wb.read_with(cx, |w, _| w.remote.docker.local.inventory.is_some()));
    let press = |cx: &mut gpui::VisualTestContext, key| {
        let at = cx.debug_bounds(key).unwrap().center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    press(cx, "runtime-tab-5");
    for (tag, step, terminal) in captures.into_iter().rev() {
        let id = wb.read_with(cx, |w, _| {
            w.remote
                .docker
                .local
                .inventory
                .as_ref()
                .unwrap()
                .builds
                .iter()
                .find(|b| b.tags.as_ref().is_some_and(|tags| tags.iter().any(|t| t.ends_with(tag))))
                .unwrap()
                .id
                .clone()
        });
        let key: &'static str = Box::leak(format!("build-log-{id}").into_boxed_str());
        press(cx, key);
        crate::qa_integration_tests::wait_secs(cx, 15, "stored build output", |cx| {
            wb.read_with(cx, |w, _| w.remote.docker.local.build_log.as_ref().is_some_and(|(loaded, _)| loaded == &id))
        });
        assert!(cx.debug_bounds("build-log-output").is_some());
        wb.read_with(cx, |w, _| {
            let output = &w.remote.docker.local.build_log.as_ref().unwrap().1.output;
            assert!(output.lines().any(|line| line == step), "{output}");
            if tag == "steps-ok:local" {
                assert!(output.lines().any(|line| line.starts_with('#') && line.ends_with(" verified")), "{output}");
            } else {
                assert!(output.contains("ERROR"), "{output}");
            }
            for line in output.lines().filter(|l| l.starts_with('#')) {
                assert!(terminal.lines().any(|printed| printed == line), "missing terminal line {line}");
            }
        });
        press(cx, key);
    }
}
