//! "Debug: Attach to Process…" and `${command:pickProcess}`: the processes of the workspace host (local or over SSH) in a
//! picker, then an `lldb` attach to the one chosen, or the pid put into the launch configuration that asked for it.

use std::sync::Arc;

use gpui::{Context, SharedString, Window};
use host::Host;

use super::super::super::*;
use crate::debug_config::LaunchConfig;
use crate::debug_config::process_list::{self, Process};
use crate::rust_toolchain::probe;

const USERS_AND_COMMAND_LINES: &[&str] = &["-A", "-ww", "-o", "pid=", "-o", "user=", "-o", "args="];
const PROGRAM_NAMES: &[&str] = &["-A", "-ww", "-o", "pid=", "-o", "comm="];

/// Runs a listing command on the host and returns what it printed; an answer that is too slow, or an error, says why.
fn print_of(host: &Arc<dyn Host>, program: &'static str, args: &'static [&'static str]) -> Result<String, String> {
    let host = host.clone();
    match probe::within(probe::LIMIT * 2, move |cancel| host.exec_cancellable(program, args, None, None, cancel)) {
        None => Err(crate::i18n::tf("{} did not answer in time", &[&program])),
        Some(Err(error)) => Err(error.to_string()),
        Some(Ok(output)) if output.ok() => Ok(output.stdout_str()),
        Some(Ok(output)) => {
            let reason = output.stderr_str().lines().next().unwrap_or_default().trim().to_string();
            Err(if reason.is_empty() { crate::i18n::tf("{0} failed with exit code {1}", &[&program, &output.code.unwrap_or(-1)]) } else { reason })
        }
    }
}

/// The processes of the host: `ps` on macOS and Linux (also on an SSH server), `tasklist` (through `cmd`, which makes it print UTF-8) where there is no `ps`.
fn read_processes(host: &Arc<dyn Host>, workspace_target: Option<&str>) -> Result<Vec<Process>, String> {
    let found = match print_of(host, "ps", USERS_AND_COMMAND_LINES) {
        // Without the names the command lines still say what each program is.
        Ok(users_and_commands) => process_list::parse_ps(&users_and_commands, &print_of(host, "ps", PROGRAM_NAMES).unwrap_or_default()),
        Err(ps_error) => process_list::parse_tasklist_csv(&print_of(host, "cmd", process_list::TASKLIST_UTF8).map_err(|_| ps_error)?),
    };
    Ok(process_list::listed(found, (!host.is_remote()).then(std::process::id), workspace_target))
}

/// The rows of the picker: the program's name, then the pid, the user and the command line; typing also matches those.
fn rows(processes: &[Process]) -> (Vec<PickItem>, Vec<SharedString>) {
    let items = processes
        .iter()
        .map(|p| PickItem { label: p.name.clone().into(), detail: Some(format!("{} · {} · {}", p.pid, p.user, p.command).into()), keys: None })
        .collect();
    let searchable = processes.iter().map(|p| format!("{} {} {}", p.pid, p.user, p.command).into()).collect();
    (items, searchable)
}

impl Workbench {
    /// "Debug: Attach to Process…".
    pub(in crate::workbench) fn attach_to_process(&mut self, _: &super::super::AttachToProcess, window: &mut Window, cx: &mut Context<Self>) {
        self.require_trust(window, cx, |this, window, cx| this.pick_process(None, window, cx));
    }

    /// Lists the host's processes in the background, then offers them. `then` is the configuration waiting for the pid.
    pub(super) fn pick_process(&mut self, then: Option<LaunchConfig>, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.remote.host.clone();
        let target = self.active_root(cx).map(|root| ui::join(&root, "target"));
        let listing = cx.background_executor().spawn(async move { read_processes(&host, target.as_deref()) });
        cx.spawn_in(window, async move |this, cx| {
            let listing = listing.await;
            this.update_in(cx, |this, window, cx| match listing {
                Ok(processes) => this.show_processes(processes, then, window, cx),
                Err(why) => this.say(crate::i18n::tf("Could not list the processes: {}", &[&why]), cx),
            })
            .ok();
        })
        .detach();
    }

    fn show_processes(&mut self, processes: Vec<Process>, then: Option<LaunchConfig>, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let (items, searchable) = rows(&processes);
        let picker = cx.new(|cx| {
            Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Select a process to attach to"), "", None, cx)
                .with_aliases(0, searchable)
                .with_stacked_details()
                .with_empty_message(crate::i18n::t("No processes match"))
        });
        self.show_overlay(picker, OverlayKind::AttachProcess { processes, then: then.map(Box::new) }, window, cx);
    }

    /// A row was chosen: an `lldb` attach to it, or the pid goes into the configuration that asked and it starts.
    pub(in crate::workbench) fn attach_chosen(&mut self, process: Process, then: Option<Box<LaunchConfig>>, window: &mut Window, cx: &mut Context<Self>) {
        match then {
            None => self.start_debug(process_list::attach_config(&process), cx),
            Some(mut config) => {
                process_list::substitute_pid(&mut config, process.pid);
                self.launch_with_inputs(*config, window, cx);
            }
        }
    }
}
