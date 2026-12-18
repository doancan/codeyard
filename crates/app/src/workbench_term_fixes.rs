//! Quick fixes for the terminals' failed commands (*Terminal: Show Quick Fixes*, the light bulb on the mark): the rules are in
//! `terminal_fixes`; this gives them what they need (the host's system and program names) and acts on a pick, which types
//! the fix at the prompt or shows the Ports view. Nothing runs on its own.

use std::sync::Arc;

use gpui::WeakEntity;

use super::term_history_glue::TerminalPick;
use super::*;
use crate::terminal_fixes::{self, Failure, Fix, FixAction};

/// Longest wait for the host's program names.
const PROGRAMS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// After a failed or timed out listing the host is asked again no sooner than this: the fixes that need the names go without
/// meanwhile, and a host that was only slow or briefly gone is not written off for the session.
const PROGRAMS_RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// The program names in `PATH` on `host`, read by a shell there (`None` when it fails).
fn list_programs(host: &dyn Host, windows: bool) -> Option<Vec<String>> {
    let output = if windows {
        let script = "$env:Path -split ';' | Where-Object { $_ } | ForEach-Object { Get-ChildItem -LiteralPath $_ -File -Name -ErrorAction SilentlyContinue }";
        host.exec("powershell", &["-NoProfile", "-NonInteractive", "-Command", script], None, None)
    } else {
        host.exec("/bin/sh", &["-c", "IFS=:; for d in $PATH; do [ -d \"$d\" ] && ls -1 \"$d\"; done 2>/dev/null"], None, None)
    };
    match output {
        Ok(o) => Some(terminal_fixes::program_names(&o.stdout_str(), windows)),
        // Quick fixes are a help, not worth a notice: the other rules still work.
        Err(e) => {
            eprintln!("could not list the programs on the host for quick fixes: {e}");
            None
        }
    }
}

/// The program names in the host's `PATH`, for "command not found" fixes, by host label.
#[derive(Default)]
enum Programs {
    #[default]
    Unknown,
    Loading(String),
    Known(String, Arc<Vec<String>>),
    /// The listing failed or took too long at this time: tried again after `PROGRAMS_RETRY_AFTER`.
    Failed(String, std::time::Instant),
}

/// What a failure can do with the program names it finds.
#[derive(Debug, PartialEq, Eq)]
enum Lookup {
    /// The names to use (none while a failed listing waits to be retried).
    Names(Arc<Vec<String>>),
    /// Being read: the failure waits for them.
    Wait,
    /// Not read for this host (or its retry is due): read them now.
    Read,
}

impl Programs {
    fn lookup(&self, label: &str, now: std::time::Instant) -> Lookup {
        match self {
            Programs::Known(at, names) if at == label => Lookup::Names(names.clone()),
            Programs::Loading(at) if at == label => Lookup::Wait,
            Programs::Failed(at, since) if at == label && now.duration_since(*since) < PROGRAMS_RETRY_AFTER => Lookup::Names(Arc::default()),
            _ => Lookup::Read,
        }
    }
}

#[derive(Default)]
pub(super) struct TermFixesState {
    programs: Programs,
    /// Failures that wait for the program names.
    waiting: Vec<(WeakEntity<TerminalView>, i64, Failure)>,
}

impl Workbench {
    /// *Terminal: Show Quick Fixes*: the fixes for the terminal's last failed command.
    pub(super) fn show_terminal_quick_fixes(&mut self, _: &ShowTerminalQuickFixes, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(term) = self.history_target(window, cx) {
            self.quick_fixes_of(term, window, cx);
        }
    }

    /// The light bulb of `term` was clicked, or the command asked for its fixes.
    pub(super) fn quick_fixes_of(&mut self, term: Entity<TerminalView>, window: &mut Window, cx: &mut Context<Self>) {
        let fixes = term.read(cx).quick_fixes().map(<[Fix]>::to_vec).unwrap_or_default();
        if fixes.is_empty() {
            self.notify(NoticeSource::Terminal, Notice::Info(crate::i18n::t("No quick fixes for the last command.").into()));
            return cx.notify();
        }
        let items = fixes.iter().map(|f| PickItem { label: f.label().into(), detail: Some(f.reason.text().into()), keys: None }).collect();
        self.show_terminal_pick(items, crate::i18n::t("Quick fixes"), TerminalPick::Fixes(term.downgrade(), fixes), window, cx);
    }

    pub(super) fn chose_quick_fix(&mut self, term: WeakEntity<TerminalView>, fixes: Vec<Fix>, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match fixes.get(index).map(|f| &f.action) {
            Some(FixAction::Type(text)) => {
                if let Some(term) = term.upgrade() {
                    self.type_at_terminal_prompt(&term, text.as_str(), window, cx);
                }
            }
            Some(FixAction::ShowPorts) => self.open_ports_view(cx),
            None => {}
        }
    }

    fn open_ports_view(&mut self, cx: &mut Context<Self>) {
        self.chrome.panel_open = true;
        self.chrome.bottom = Bottom::Ports;
        cx.notify();
    }

    /// A terminal's command failed: find its fixes and give them to the terminal (its light bulb). "Command not found"
    /// needs the host's program names; the first failure reads them in the background and the fixes follow.
    pub(super) fn terminal_failed(&mut self, term: &Entity<TerminalView>, mark: i64, failure: Failure, cx: &mut Context<Self>) {
        let host = self.remote.host.clone();
        let label = host.label();
        let programs = match self.persist.term_fixes.programs.lookup(&label, std::time::Instant::now()) {
            Lookup::Names(names) => Some(names),
            Lookup::Wait => None,
            Lookup::Read => {
                self.load_program_names(host, label, cx);
                None
            }
        };
        if programs.is_none() {
            self.persist.term_fixes.waiting.push((term.downgrade(), mark, failure.clone()));
        }
        self.give_fixes(term, mark, &failure, programs.as_deref().map_or(&[], Vec::as_slice), cx);
    }

    fn give_fixes(&self, term: &Entity<TerminalView>, mark: i64, failure: &Failure, programs: &[String], cx: &mut Context<Self>) {
        let info = self.remote.host.info();
        let context = terminal_fixes::Context { platform: terminal_fixes::Platform::from_os(&info.os), remote: self.remote.host.is_remote(), programs };
        let fixes = terminal_fixes::fixes(failure, context);
        term.update(cx, |t, cx| t.set_quick_fixes(mark, fixes, cx));
    }

    fn load_program_names(&mut self, host: Arc<dyn Host>, label: String, cx: &mut Context<Self>) {
        self.persist.term_fixes.programs = Programs::Loading(label.clone());
        let windows = host.info().os == "windows";
        let job = cx.background_spawn(async move { list_programs(host.as_ref(), windows) });
        let timer = cx.background_executor().timer(PROGRAMS_TIMEOUT);
        cx.spawn(async move |this, cx| {
            let listed = match futures::future::select(job, timer).await {
                futures::future::Either::Left((names, _)) => names,
                // Too slow (a stuck file system on the host): the listing is not stopped, only left behind.
                futures::future::Either::Right(_) => {
                    eprintln!("listing the programs on the host for quick fixes took over {PROGRAMS_TIMEOUT:?}");
                    None
                }
            };
            this.update(cx, |wb, cx| {
                // A failed listing is not remembered as a host without programs: it is tried again after a while.
                let names = Arc::new(listed.clone().unwrap_or_default());
                wb.persist.term_fixes.programs = match listed {
                    Some(_) => Programs::Known(label, names.clone()),
                    None => Programs::Failed(label, std::time::Instant::now()),
                };
                for (term, mark, failure) in std::mem::take(&mut wb.persist.term_fixes.waiting) {
                    if let Some(term) = term.upgrade() {
                        wb.give_fixes(&term, mark, &failure, &names, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picker::Pick;

    /// A failed `git push` gets its fix on the terminal; picking it types the command, which waits for Enter.
    #[gpui::test]
    fn a_failure_gets_fixes_and_a_pick_types_one(cx: &mut gpui::TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let term = cx.new(TerminalView::input_probe);
        wb.update_in(cx, |wb, window, cx| {
            wb.terminals.push(term.clone());
            wb.select_terminal(wb.terminals.len() - 1, window, cx);
            // The program names are known: no shell is run on the host for them.
            wb.persist.term_fixes.programs = Programs::Known(wb.remote.host.label(), Arc::new(vec!["git".into()]));
        });
        term.update(cx, |t, _| t.feed_for_test(b"\x1b]133;A\x07$ \x1b]133;B\x07git push\r\n\x1b]133;C\x07fatal\r\n\x1b]133;D;128\x07\x1b]133;A\x07$ "));
        let failure = Failure { command: "gti push".into(), code: 127, tail: "zsh: command not found: gti".into() };
        wb.update_in(cx, |wb, window, cx| {
            wb.terminal_failed(&term, 0, failure, cx);
            assert_eq!(term.read(cx).quick_fixes().map(|f| f[0].label()), Some("git push".to_string()));
            wb.show_terminal_quick_fixes(&ShowTerminalQuickFixes, window, cx);
            assert!(matches!(wb.overlay.as_ref().map(|o| &o.kind), Some(OverlayKind::TerminalPick(TerminalPick::Fixes(..)))));
            wb.on_terminal_pick_event(&PickerEvent::Confirm(Pick::Item { source: 0, index: 0 }), window, cx);
        });
        assert_eq!(term.read_with(cx, |t, _| String::from_utf8_lossy(t.recorded_input()).into_owned()), "git push");
    }

    /// The light bulb on the failed command's dot opens its fixes when clicked.
    #[gpui::test]
    fn clicking_the_light_bulb_lists_the_fixes(cx: &mut gpui::TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let term = cx.new(TerminalView::input_probe);
        wb.update_in(cx, |wb, window, cx| {
            wb.adopt_terminal(&term, window, cx);
            wb.terminals.push(term.clone());
            wb.chrome.panel_open = true;
            wb.select_terminal(wb.terminals.len() - 1, window, cx);
            wb.persist.term_fixes.programs = Programs::Known(wb.remote.host.label(), Arc::new(vec!["git".into()]));
        });
        term.update(cx, |t, _| t.feed_for_test(b"\x1b]133;A\x07$ \x1b]133;B\x07gti\r\n\x1b]133;C\x07\x1b]133;D;127\x07\x1b]133;A\x07$ "));
        let failure = Failure { command: "gti".into(), code: 127, tail: "zsh: command not found: gti".into() };
        wb.update_in(cx, |wb, _, cx| wb.terminal_failed(&term, 0, failure, cx));
        cx.run_until_parked();
        let bulb = cx.debug_bounds("terminal-quick-fixes").expect("the light bulb is drawn");
        cx.simulate_click(bulb.center(), gpui::Modifiers::none());
        assert!(wb.read_with(cx, |wb, _| matches!(wb.overlay.as_ref().map(|o| &o.kind), Some(OverlayKind::TerminalPick(TerminalPick::Fixes(..))))));
    }

    /// The program names are read once per host; failures that came before them get their fixes when they arrive.
    #[gpui::test]
    fn failures_wait_for_the_program_names(cx: &mut gpui::TestAppContext) {
        let (wb, cx) = crate::qa_workbench_tests::setup(cx);
        let term = cx.new(TerminalView::input_probe);
        term.update(cx, |t, _| t.feed_for_test(b"\x1b]133;A\x07$ \x1b]133;B\x07gti\r\n\x1b]133;C\x07\x1b]133;D;127\x07"));
        wb.update_in(cx, |wb, _, cx| {
            let label = wb.remote.host.label();
            wb.persist.term_fixes.programs = Programs::Loading(label);
            let failure = Failure { command: "gti".into(), code: 127, tail: "bash: gti: command not found".into() };
            wb.terminal_failed(&term, 0, failure, cx);
            assert_eq!(wb.persist.term_fixes.waiting.len(), 1, "waits while the names load");
            assert_eq!(term.read(cx).quick_fixes(), None);
        });
    }

    /// A listing that failed or timed out is not a host without programs: the fixes go without the names for a minute, then it is read again.
    #[test]
    fn a_failed_listing_is_retried_after_a_backoff() {
        let now = std::time::Instant::now();
        let failed = Programs::Failed("host".into(), now);
        assert_eq!(failed.lookup("host", now + std::time::Duration::from_secs(5)), Lookup::Names(Arc::default()));
        assert_eq!(failed.lookup("host", now + PROGRAMS_RETRY_AFTER), Lookup::Read);
        assert_eq!(failed.lookup("other", now), Lookup::Read, "another host has its own listing");
        let known = Programs::Known("host".into(), Arc::new(vec!["git".into()]));
        assert_eq!(known.lookup("host", now + PROGRAMS_RETRY_AFTER * 10), Lookup::Names(Arc::new(vec!["git".into()])), "a listing that worked is kept");
        assert_eq!(Programs::Loading("host".into()).lookup("host", now), Lookup::Wait);
        assert_eq!(Programs::Unknown.lookup("host", now), Lookup::Read);
    }
}
