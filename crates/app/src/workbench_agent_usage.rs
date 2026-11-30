//! Account-scoped usage snapshots for the Agents panel.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::agent_usage_snapshot::{CAPTURE_ARG, FILE_NAME, Remaining, Snapshot, Window as UsageWindow, valid_time};

use super::super::codex_store::{self, Usage};
use super::*;

const MAX_AGE: Duration = Duration::from_secs(120);

#[derive(Default)]
pub(super) struct UsageCache {
    entries: HashMap<PathBuf, (Instant, Usage)>,
    loading: HashMap<PathBuf, u64>,
    request: u64,
    versions: HashMap<PathBuf, u64>,
}

pub(super) fn status_line(project: &Project, profile: u32) -> Option<serde_json::Value> {
    let provider = project.provider;
    if provider == Provider::Codex {
        return None;
    }
    let home = project.profile(profile);
    if has_custom_status_line(project, &home) {
        return None;
    }
    crate::fsutil::create_private_dir(&home).ok()?;
    let exe = std::env::current_exe().ok()?;
    let output = home.canonicalize().ok()?.join(FILE_NAME);
    let command = format!("{} {CAPTURE_ARG} {} {}", shell_argument(&exe)?, provider.key(), shell_argument(&output)?);
    Some(if provider == Provider::Antigravity {
        serde_json::json!({"type":"command","command":command,"stack_with_default":true})
    } else {
        serde_json::json!({"type":"command","command":command})
    })
}

fn has_custom_status_line(project: &Project, home: &Path) -> bool {
    if project.provider == Provider::Antigravity {
        return dirs::home_dir().is_some_and(|home| settings_have_status_line(&home.join(".gemini/antigravity-cli/settings.json")));
    }
    let settings = [home.join("settings.json"), project.folder.join(".claude/settings.json"), project.folder.join(".claude/settings.local.json")];
    settings.iter().any(|path| settings_have_status_line(path))
}

fn settings_have_status_line(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else { return false };
    // Comments or unusual formatting in an existing file should not cause us to replace a user's command.
    text.contains("\"statusLine\"")
}

fn shell_argument(path: &Path) -> Option<String> {
    path.to_str()?;
    let path = crate::ui::local_path(path);
    if cfg!(windows) && path.contains(['%', '!', '^', '$', '`']) {
        return None;
    }
    crate::terminal_paste::quote_path(&path, cfg!(windows))
}

fn window_label(window: &UsageWindow) -> String {
    let usage = match window.remaining {
        Remaining::Percent(percent) => tf("{}% left", &[&percent]),
        Remaining::Units(amount) => tf("{} left", &[&amount]),
    };
    if let Some(bucket) = &window.bucket {
        return format!("{bucket} · {usage}");
    }
    let Some(minutes) = window.duration_minutes else { return usage };
    let duration = if minutes.is_multiple_of(1440) {
        tf("{}d", &[&(minutes / 1440)])
    } else if minutes.is_multiple_of(60) {
        tf("{}h", &[&(minutes / 60)])
    } else {
        tf("{}m", &[&minutes])
    };
    format!("{duration} · {usage}")
}

fn display_time(time: i64) -> Option<String> {
    valid_time(time).then(|| crate::http_client::format_datetime(time, "iso")[..16].replace('T', " "))
}

impl UsageCache {
    pub(super) fn label(&self, home: &Path, for_menu: bool) -> Option<String> {
        if self.loading.contains_key(home) {
            return Some(t("Checking usage…").to_owned());
        }
        let (_, usage) = self.entries.get(home)?;
        Some(match usage {
            Usage::SignInRequired => t("Sign in to view usage").to_owned(),
            Usage::Unavailable => t("Usage unavailable").to_owned(),
            Usage::Available(snapshot) => {
                let mut label = snapshot.windows.iter().take(2).map(window_label).collect::<Vec<_>>().join("  |  ");
                if snapshot.windows.len() > 2 {
                    label.push_str(&format!("  +{}", snapshot.windows.len() - 2));
                }
                if for_menu && let Some(time) = display_time(snapshot.captured_at) {
                    label.push_str(&format!("  ·  {time} UTC"));
                }
                label
            }
        })
    }

    pub(super) fn detail(&self, home: &Path) -> Option<String> {
        let (_, Usage::Available(snapshot)) = self.entries.get(home)? else { return None };
        let mut lines = snapshot
            .windows
            .iter()
            .map(|window| {
                let label = window_label(window);
                window.resets_at.and_then(display_time).map_or_else(|| label.clone(), |time| tf("{0} · resets {1} UTC", &[&label, &time]))
            })
            .collect::<Vec<_>>();
        if let Some(time) = display_time(snapshot.captured_at) {
            lines.push(tf("Last updated {} UTC", &[&time]));
        }
        Some(lines.join("\n"))
    }

    pub(super) fn invalidate(&mut self, home: &Path) {
        self.entries.remove(home);
        self.loading.remove(home);
        let version = self.versions.entry(home.to_path_buf()).or_default();
        *version = version.wrapping_add(1);
        let _ = std::fs::remove_file(home.join(FILE_NAME));
    }

    fn remember_snapshot(&mut self, home: PathBuf, snapshot: Snapshot) {
        if self.entries.get(&home).is_some_and(|(_, usage)| matches!(usage, Usage::Available(current) if current.captured_at > snapshot.captured_at)) {
            return;
        }
        self.entries.insert(home, (Instant::now(), Usage::Available(snapshot)));
    }
}

impl Workbench {
    pub(super) fn refresh_selected_agent_usage(&mut self, cx: &mut Context<Self>) {
        let state = &self.chrome.agents;
        let Some(project) = state.project.as_ref() else { return };
        if project.provider == Provider::Codex {
            let profile = state.profile;
            self.refresh_codex_usage(profile..profile + 1, false, cx);
        } else {
            let homes = (0..state.profile_count).map(|profile| project.profile(profile)).collect::<Vec<_>>();
            self.load_usage_snapshots(homes, cx);
        }
    }

    pub(super) fn load_single_agent_usage(&mut self, home: PathBuf, cx: &mut Context<Self>) {
        self.load_usage_snapshots(vec![home], cx);
    }

    fn load_usage_snapshots(&mut self, homes: Vec<PathBuf>, cx: &mut Context<Self>) {
        let cache = &self.chrome.agents.usage;
        let homes = homes
            .into_iter()
            .map(|home| {
                let version = cache.versions.get(&home).copied().unwrap_or_default();
                (home, version)
            })
            .collect::<Vec<_>>();
        let read = cx.background_executor().spawn(async move {
            homes.into_iter().filter_map(|(home, version)| Snapshot::read(&home.join(FILE_NAME)).map(|snapshot| (home, version, snapshot))).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = read.await;
            if results.is_empty() {
                return;
            }
            this.update(cx, |this, cx| {
                let cache = &mut this.chrome.agents.usage;
                for (home, version, snapshot) in results {
                    if cache.versions.get(&home).copied().unwrap_or_default() == version {
                        cache.remember_snapshot(home, snapshot);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(in crate::workbench) fn refresh_agent_account_usage(&mut self, cx: &mut Context<Self>) {
        let count = self.chrome.agents.profile_count;
        self.refresh_codex_usage(0..count, true, cx);
    }

    fn refresh_codex_usage(&mut self, profiles: std::ops::Range<u32>, force: bool, cx: &mut Context<Self>) {
        let state = &mut self.chrome.agents;
        let Some(project) = state.project.as_ref().filter(|project| project.provider == Provider::Codex) else { return };
        let folder = project.folder.clone();
        state.usage.request = state.usage.request.wrapping_add(1);
        let request = state.usage.request;
        let homes: Vec<_> = profiles
            .map(|profile| project.profile(profile))
            .filter(|home| {
                if state.usage.loading.contains_key(home) || (!force && state.usage.entries.get(home).is_some_and(|(updated, _)| updated.elapsed() < MAX_AGE)) {
                    return false;
                }
                state.usage.loading.insert(home.clone(), request);
                true
            })
            .collect();
        if homes.is_empty() {
            return;
        }

        cx.spawn(async move |this, cx| {
            for batch in homes.chunks(3) {
                let queries = batch.iter().cloned().map(|home| {
                    let folder = folder.clone();
                    cx.background_executor().spawn(async move {
                        let usage = codex_store::usage(&home, &folder).unwrap_or(Usage::Unavailable);
                        (home, usage)
                    })
                });
                let results = futures::future::join_all(queries).await;
                if this
                    .update(cx, |this, cx| {
                        let cache = &mut this.chrome.agents.usage;
                        for (home, usage) in results {
                            if cache.loading.get(&home) != Some(&request) {
                                continue;
                            }
                            cache.loading.remove(&home);
                            if let (Usage::Unavailable, Some((_, Usage::Available(snapshot)))) = (&usage, cache.entries.get(&home)) {
                                cache.entries.insert(home, (Instant::now(), Usage::Available(snapshot.clone())));
                            } else {
                                cache.entries.insert(home, (Instant::now(), usage));
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
#[gpui::test]
fn usage_snapshots_load_under_their_original_profiles(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    let data = crate::qa_workbench_tests::fresh("agent-usage-data");
    let folder = crate::qa_workbench_tests::fresh("agent-usage-project");
    let project = Project::new(&data, &folder, Provider::Claude).expect("project");
    let profiles = [project.profile(0), project.profile(1)];
    for (home, remaining) in profiles.iter().zip([15, 72]) {
        std::fs::create_dir_all(home).expect("profile folder");
        let sample = Snapshot {
            captured_at: 1795600000,
            windows: vec![UsageWindow { remaining: Remaining::Percent(remaining), duration_minutes: Some(300), bucket: None, resets_at: Some(1795610000) }],
        };
        crate::fsutil::write_private(&home.join(FILE_NAME), serde_json::to_vec(&sample).expect("serialize sample")).expect("saved quota snapshot");
    }
    wb.update(cx, |wb, cx| {
        wb.set_data_dir(data);
        wb.chrome.agents.chosen_folder = Some(folder);
        wb.open_agents(cx);
    });
    cx.run_until_parked();
    wb.read_with(cx, |wb, _| {
        let usage = &wb.chrome.agents.usage;
        assert_eq!(usage.label(&profiles[0], false).as_deref(), Some("5h · 15% left"));
        assert_eq!(usage.label(&profiles[1], false).as_deref(), Some("5h · 72% left"));
        assert!(usage.label(&profiles[1], true).unwrap().contains(" UTC"));
        assert!(usage.detail(&profiles[0]).unwrap().contains("Last updated"));
    });
}
