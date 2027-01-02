//! Workbench's port forwarding: while connected over SSH, scans the ports listening on the server
//! every few seconds; ports opened after connecting are forwarded
//! automatically (ones open from the start are only listed). The PORTS bottom panel.
//!
//! The forwards themselves live in [`ForwardSet`]; this file runs the ssh work it asks for, in order, on a background
//! thread and feeds the results back.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, SharedString, Window};
use host::forward::{FailKind, LocalBind, RemoteTarget};

use super::notifications_glue::model::{Action, Notification, Severity};
use super::{
    Conn, CopyForwardedAddress, ForwardPortPrompt, InputPurpose, LOCAL_AGENT_ALIAS, Notice, NoticeSource, OpenForwardedPort, OverlayKind, PickItem, PickSource,
    Picker, RetryFailedForwards, StopAllForwards, StopForwardingPort, ToggleAutoForward, Workbench,
};
use crate::port_forwards::{Effect, ForwardRequest, ForwardSet, ForwardState, OnForward, Origin, Protocol, failure_text, rule_for};
use crate::ports::{self, ListeningPort, ScanMethod};

#[path = "workbench_ports_view.rs"]
mod view;
pub use view::{PortMenuCmd, PortRow, PortSort, RowState, port_rows};

#[cfg(test)]
pub use crate::port_forwards::Forward;

/// Port forwarding state in the Workbench: the forwards, the ports listening on the server, the ports from the first
/// scan (not forwarded automatically), ports stopped on purpose, the scan and the manual entry field.
pub struct PortsState {
    pub set: ForwardSet,
    pub listening: Vec<ListeningPort>,
    pub baseline: Option<BTreeSet<u16>>,
    /// Stopped by the user: not forwarded automatically again on this connection.
    pub ignored: BTreeSet<u16>,
    /// Ports whose rule says to open the browser, waiting for their forward (opened once per connection).
    pub open_when_ready: BTreeSet<u16>,
    /// Ports forwarded automatically on this connection: one that comes back after its server restarted is forwarded
    /// again without a notice.
    pub auto_seen: BTreeSet<u16>,
    /// The project's saved forwards wait for the first scan, which tells where each port listens.
    pub restore_pending: bool,
    /// Automatic forwarding rests until then after one failed for a reason that would fail the next ones too (a
    /// refusing or dead connection): without it every new port on the server added one more failure.
    pub auto_paused_until: Option<Instant>,
    /// Why automatic forwarding is paused, shown above the list.
    pub auto_note: Option<SharedString>,
    pub method: Option<ScanMethod>,
    /// Why the last scan failed (the list shown is the one before).
    pub scan_error: Option<SharedString>,
    pub task: Option<gpui::Task<()>>,
    pub field: gpui::Entity<crate::input::TextField>,
    /// How the table is ordered (a click on a column header).
    pub sort: PortSort,
}

impl PortsState {
    pub fn new(field: gpui::Entity<crate::input::TextField>) -> Self {
        Self {
            set: ForwardSet::default(),
            listening: Vec::new(),
            baseline: None,
            ignored: BTreeSet::new(),
            open_when_ready: BTreeSet::new(),
            auto_seen: BTreeSet::new(),
            restore_pending: false,
            auto_paused_until: None,
            auto_note: None,
            method: None,
            scan_error: None,
            task: None,
            field,
            sort: PortSort::default(),
        }
    }
}

/// Scan interval while connected; after failed scans it backs off up to `SCAN_MAX`.
const SCAN_EVERY: Duration = Duration::from_secs(4);
const SCAN_MAX: Duration = Duration::from_secs(30);
/// A port that just showed up is looked at again after this, before it is forwarded: servers that live for a moment
/// (test runners, language servers, build tools) are gone by then and never cost a forward, a notice or a listener.
const CONFIRM_AFTER: Duration = Duration::from_millis(1200);
/// Automatic forwards held at once. More than this are listed and forwarded by hand: every forward is two listeners in
/// the shared ssh connection.
const MAX_AUTO_FORWARDS: usize = 32;
/// How long automatic forwarding rests after a failure that is not about one port.
const AUTO_PAUSE: Duration = Duration::from_secs(60);

/// One forward that failed to open, as the notices need it.
struct Failure {
    remote: u16,
    origin: Origin,
    kind: FailKind,
    why: String,
}

/// The notices for a batch of failed forwards. The user's own forwards each say what failed (a repeat of the same port
/// collapses into one entry with a counter); the automatic ones of a batch are one entry, named by the first few ports,
/// and every later batch is the same entry again: a server that opens dozens of ports must not fill the history.
fn failure_notices(failures: &[Failure]) -> Vec<Notification> {
    use crate::i18n::tf;
    let mut out: Vec<Notification> = failures
        .iter()
        .filter(|f| f.origin == Origin::User)
        .map(|f| {
            Notification::new(Severity::Error, NoticeSource::Remote, tf("Could not forward port {}: {}", &[&f.remote, &f.why]))
                .id(format!("ports:forward-failed:{}", f.remote))
        })
        .collect();
    let auto: Vec<&Failure> = failures.iter().filter(|f| f.origin == Origin::Auto).collect();
    if let Some(first) = auto.first() {
        let list = |n: usize| auto.iter().take(n).map(|f| f.remote.to_string()).collect::<Vec<_>>().join(", ");
        let message = match auto.len() {
            1 => tf("Could not forward port {}: {}", &[&first.remote, &first.why]),
            n => tf("Could not forward {} ports automatically: {}", &[&n, &first.why]),
        };
        let mut note = Notification::new(Severity::Warning, NoticeSource::Remote, message).id("ports:auto-forward-failed");
        if auto.len() > 1 {
            note = note.detail(tf("Ports: {}", &[&list(MAX_LISTED)]));
        }
        if matches!(first.kind, FailKind::MasterGone | FailKind::Rejected) {
            note = note.action(Action { label: "Remote: Reconnect", command: "Remote: Reconnect" });
        }
        out.push(note);
    }
    out
}

/// Ports named in the detail of a collapsed failure notice.
const MAX_LISTED: usize = 24;

/// Whether `failures` should pause automatic forwarding: a port that is merely busy here is that port's problem, anything
/// else (refused, connection gone, ssh error) is the connection's and repeats for the next port.
fn pauses_auto(failures: &[Failure]) -> bool {
    failures.iter().any(|f| f.origin == Origin::Auto && f.kind != FailKind::AddrInUse && f.kind != FailKind::Privileged)
}

impl Workbench {
    /// The connection port forwarding can use (ssh alias).
    pub(super) fn ssh_alias(&self) -> Option<String> {
        match &self.remote.conn {
            // Containers and WSL have no ssh connection to forward ports over.
            Conn::Connected { alias } if alias != LOCAL_AGENT_ALIAS && matches!(host::ssh::target_of(alias), host::ssh::Target::Ssh(_)) => Some(alias.clone()),
            _ => None,
        }
    }

    /// Runs the ssh work of `effects` in order on one background thread, then feeds the open results back.
    /// `quiet`: no success notice (forwards restored after a reconnect).
    pub(super) fn run_port_effects(&mut self, effects: Vec<Effect>, quiet: bool, cx: &mut Context<Self>) {
        if effects.is_empty() {
            return;
        }
        let work = cx.background_executor().spawn(async move {
            effects
                .into_iter()
                .filter_map(|e| match e {
                    Effect::Cancel { alias, spec } => {
                        // A connection that is gone took its forwards with it; any other failure leaves the local port listening.
                        if let Err(e) = host::forward::cancel(&alias, &spec)
                            && !matches!(e.kind, host::forward::FailKind::MasterGone | host::forward::FailKind::Unsupported)
                        {
                            crate::diagnostics::log::warn("ports", format_args!("could not cancel the forward {spec}: {}", e.message));
                        }
                        None
                    }
                    Effect::Open { id, seq, req } => Some((id, seq, req.alias.clone(), host::forward::open(&req))),
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = work.await;
            this.update(cx, |this, cx| {
                let mut more = Vec::new();
                let mut opened = Vec::new();
                let mut saved = Vec::new();
                let mut failures = Vec::new();
                for (id, seq, alias, result) in results {
                    if let Ok(o) = &result {
                        more.extend(this.ports.set.orphan_cancel(id, &alias, o));
                    }
                    let failed = result.as_ref().err().cloned();
                    more.extend(this.ports.set.on_result(id, seq, result));
                    // A change of the local port that failed: the forward is on its old port again.
                    if let Some(e) = this.ports.set.take_reverted(id) {
                        let why = failure_text(&e, None);
                        // The saved forward must not keep the visibility that could not be opened.
                        if let Some(remote) = this.ports.set.get(id).map(|f| f.remote) {
                            this.save_forward(remote);
                        }
                        let back = this.ports.set.get(id).map(|f| format!("{}:{}", bind_host(f.bind), f.wanted_local.unwrap_or_default())).unwrap_or_default();
                        this.notify(NoticeSource::Remote, Notice::Error(crate::i18n::tf("The forward was not changed: {}. Back on {}", &[&why, &back]).into()));
                        continue;
                    }
                    let Some(f) = this.ports.set.get(id) else { continue };
                    // A forward that fell back from a saved port keeps what was saved.
                    let (remote, user) = (f.remote, f.origin == Origin::User && (f.strict || f.wanted_local.is_none()));
                    match (&f.state, failed) {
                        (ForwardState::Active, _) => {
                            let local = f.local.unwrap_or(f.remote);
                            if this.ports.open_when_ready.remove(&f.remote)
                                && let Some(url) = f.protocol.url(local)
                            {
                                cx.open_url(&url);
                            }
                            opened.push((f.remote, local));
                            // Saved only once it works: a port that could not be opened must not be remembered.
                            if user {
                                saved.push(remote);
                            }
                        }
                        (ForwardState::Failed(_), Some(e)) => {
                            failures.push(Failure { remote: f.remote, origin: f.origin, kind: e.kind, why: failure_text(&e, f.wanted_local) });
                            // No browser tab for a forward that never opened.
                            this.ports.open_when_ready.remove(&remote);
                        }
                        _ => {}
                    }
                }
                for remote in saved {
                    this.save_forward(remote);
                }
                if pauses_auto(&failures) {
                    this.ports.auto_paused_until = Some(Instant::now() + AUTO_PAUSE);
                    this.ports.auto_note = Some(crate::i18n::t("Automatic forwarding is paused after a failure. Forward a port by hand, or reconnect.").into());
                }
                for note in failure_notices(&failures) {
                    this.notify_with(note);
                }
                if !quiet {
                    match opened.as_slice() {
                        [] => {}
                        [(remote, local)] if remote == local => {
                            this.notify(NoticeSource::Remote, Notice::Info(crate::i18n::tf("Port {} is forwarded: localhost:{}", &[remote, local]).into()))
                        }
                        [(remote, local)] => this.notify(
                            NoticeSource::Remote,
                            Notice::Info(crate::i18n::tf("Port {} is forwarded to localhost:{} ({} was busy here)", &[remote, local, remote]).into()),
                        ),
                        many => this.notify(NoticeSource::Remote, Notice::Info(crate::i18n::tf("{} ports are forwarded", &[&many.len()]).into())),
                    }
                }
                this.run_port_effects(more, true, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A connection was attached: forwards of another connection go, this connection's waiting ones come back; the
    /// scan starts.
    pub(super) fn attach_ports(&mut self, alias: &str, cx: &mut Context<Self>) {
        let effects = self.ports.set.on_attach(alias);
        self.run_port_effects(effects, true, cx);
        // Another server: what the last scan found there says nothing about this one.
        self.stop_ports();
        self.ports.ignored.clear();
        self.ports.open_when_ready.clear();
        self.ports.auto_seen.clear();
        self.start_ports(cx);
    }

    /// The connection dropped (it may come back): forwards wait, the scan stops.
    pub(super) fn ports_interrupted(&mut self) {
        // Standalone Windows forwards are independent of the main SSH session.
        // Stop only this window's forwards before marking them interrupted.
        #[cfg(windows)]
        for f in self.ports.set.iter().filter(|f| f.is_active()) {
            if let Some(spec) = &f.spec {
                let _ = host::forward::cancel(&f.alias, spec);
            }
        }
        self.ports.set.on_disconnected();
        self.ports.task = None;
    }

    /// The connection is back: waiting forwards open again and the scan restarts.
    pub(super) fn ports_reconnected(&mut self, cx: &mut Context<Self>) {
        let effects = self.ports.set.on_reconnected();
        self.run_port_effects(effects, true, cx);
        self.start_ports(cx);
    }

    /// Leaving the connection while it may stay open for other windows (disconnect, closing the window): cancel this
    /// window's forwards on a background thread, so closing never waits for ssh. Quitting closes the connections anyway.
    pub(super) fn cancel_all_forwards(&mut self) {
        let effects = self.ports.set.take_all_cancels();
        if effects.is_empty() {
            return;
        }
        std::thread::spawn(move || {
            for e in effects {
                if let Effect::Cancel { alias, spec } = e {
                    let _ = host::forward::cancel(&alias, &spec);
                }
            }
        });
    }

    /// Start the scan (after connecting or reconnecting).
    pub(super) fn start_ports(&mut self, cx: &mut Context<Self>) {
        if self.ssh_alias().is_none() {
            self.stop_ports();
            return;
        }
        self.ports.method = None; // the server may differ: probe again
        self.ports.task = Some(cx.spawn(async move |this, cx| {
            let mut wait = SCAN_EVERY;
            loop {
                let Ok((host, mut method)) = this.update(cx, |this, _| (this.remote.host.clone(), this.ports.method)) else { return };
                let (found, method) = cx
                    .background_executor()
                    .spawn(async move {
                        let found = ports::detect(host.as_ref(), &mut method);
                        (found, method)
                    })
                    .await;
                wait = if found.is_ok() { SCAN_EVERY } else { (wait * 2).min(SCAN_MAX) };
                let Ok(confirm) = this.update(cx, |this, cx| {
                    #[cfg(windows)]
                    {
                        let exited: Vec<_> = this
                            .ports
                            .set
                            .iter()
                            .filter(|f| f.is_active())
                            .filter_map(|f| {
                                let spec = f.spec.as_ref()?;
                                (!host::forward::is_alive(&f.alias, spec)).then(|| (f.id, spec.clone()))
                            })
                            .collect();
                        for (id, spec) in exited {
                            this.ports.set.process_exited(id, &spec);
                        }
                    }
                    this.ports.method = method;
                    this.on_ports(found, cx)
                }) else {
                    return;
                };
                // A port that just appeared is looked at again soon, not after a whole interval.
                cx.background_executor().timer(if confirm { CONFIRM_AFTER.min(wait) } else { wait }).await;
            }
        }));
    }

    pub(super) fn stop_ports(&mut self) {
        self.ports.task = None;
        self.ports.listening.clear();
        self.ports.baseline = None;
        self.ports.scan_error = None;
        self.ports.auto_paused_until = None;
        self.ports.auto_note = None;
        self.ports.restore_pending = false;
    }

    /// The line above the Ports list: a failed scan, or why automatic forwarding is not doing its work.
    pub(crate) fn ports_note(&self) -> Option<SharedString> {
        self.ports.scan_error.clone().or_else(|| self.ports.auto_note.clone())
    }

    /// Takes a scan's result. Returns whether a port is waiting to be confirmed by the next scan.
    fn on_ports(&mut self, found: Result<Vec<ListeningPort>, String>, cx: &mut Context<Self>) -> bool {
        let found = match found {
            Ok(found) => {
                self.ports.scan_error = None;
                found
            }
            Err(e) => {
                // Keep the last list: a failed scan is not "nothing is listening".
                self.ports.scan_error = Some(crate::i18n::tf("Could not list the server's ports: {}", &[&e]).into());
                // Without a scan the saved forwards still come back, aimed at `localhost`.
                if self.ports.restore_pending {
                    self.open_saved_forwards(cx);
                }
                cx.notify();
                return false;
            }
        };
        let numbers: BTreeSet<u16> = found.iter().map(|p| p.port).collect();
        if let Some(alias) = self.ssh_alias() {
            let closed = self.ports.set.drop_closed(&alias, &numbers);
            self.run_port_effects(closed, true, cx);
            // A browser waits only for a forward that still exists.
            let set = &self.ports.set;
            self.ports.open_when_ready.retain(|p| set.by_remote(&alias, *p).is_some());
        }
        let auto = cx.global::<crate::settings::Settings>().ports_auto_forward;
        let mut confirm = false;
        match &self.ports.baseline {
            // First scan: ports already open (database, ssh) are the baseline and never auto-forwarded.
            None => self.ports.baseline = Some(numbers.clone()),
            Some(base) if auto => {
                let alias = self.ssh_alias().unwrap_or_default();
                // Our own local forward ports: if the server is this machine they'd look like new ports and get
                // forwarded again in a chain.
                let ours = self.ports.set.used_locals();
                let rules = cx.global::<crate::settings::Settings>().ports_rules.clone();
                let wanted: Vec<&ListeningPort> = found
                    .iter()
                    .filter(|p| !base.contains(&p.port) && !self.ports.ignored.contains(&p.port) && ports::worth_forwarding(p.port))
                    .filter(|p| self.ports.set.by_remote(&alias, p.port).is_none() && !ours.contains(&p.port))
                    .filter(|p| rule_for(&rules, p.port).on_forward != Some(OnForward::Ignore))
                    .collect();
                // Seen by two scans in a row: a server that lives for a moment is never forwarded.
                let (confirmed, fresh): (Vec<_>, Vec<_>) = wanted.into_iter().partition(|p| self.ports.listening.iter().any(|seen| seen.port == p.port));
                confirm = !fresh.is_empty();
                if self.ports.auto_paused_until.is_some_and(|t| Instant::now() >= t) {
                    self.ports.auto_paused_until = None;
                    self.ports.auto_note = None;
                }
                let paused = self.ports.auto_paused_until.is_some();
                let held = self
                    .ports
                    .set
                    .iter()
                    .filter(|f| f.alias == alias && f.origin == Origin::Auto && matches!(f.state, ForwardState::Pending | ForwardState::Active))
                    .count();
                let room = MAX_AUTO_FORWARDS.saturating_sub(held);
                if !paused {
                    self.ports.auto_note = (confirmed.len() > room)
                        .then(|| crate::i18n::tf("Automatic forwarding stops at {} forwards: forward other ports by hand.", &[&MAX_AUTO_FORWARDS]).into());
                }
                let silent = self.forwards_silently(cx);
                let (mut loud, mut quiet) = (Vec::new(), Vec::new());
                for p in confirmed.into_iter().take(if paused { 0 } else { room }) {
                    let attrs = rule_for(&rules, p.port);
                    let on_forward = attrs.on_forward(!silent);
                    let mut r = ForwardRequest::user(&alias, p.port, ports::forward_target(&p.binds), self.port_bind(cx));
                    (r.origin, r.label, r.protocol) = (Origin::Auto, attrs.label, attrs.protocol);
                    let effects = self.ports.set.request(r).1;
                    let again = !self.ports.auto_seen.insert(p.port);
                    match on_forward {
                        OnForward::Silent => quiet.extend(effects),
                        _ if again => quiet.extend(effects),
                        OnForward::OpenBrowser => {
                            self.ports.open_when_ready.insert(p.port);
                            quiet.extend(effects);
                        }
                        _ => loud.extend(effects),
                    }
                }
                self.run_port_effects(loud, false, cx);
                self.run_port_effects(quiet, true, cx);
            }
            Some(_) => {}
        }
        if found != self.ports.listening {
            self.ports.listening = found;
            cx.notify();
        }
        if self.ports.restore_pending {
            self.open_saved_forwards(cx);
        }
        confirm
    }

    /// Whether a forward that opened says nothing (`ports.notifyForwards` off): the Ports tab lists it and the status bar counts
    /// it. One that failed always says so.
    fn forwards_silently(&self, cx: &App) -> bool {
        !cx.global::<crate::settings::Settings>().ports_notify_forwards
    }

    /// Local addresses new forwards listen on (`ports.localBind`).
    pub(super) fn port_bind(&self, cx: &App) -> LocalBind {
        cx.global::<crate::settings::Settings>().ports_local_bind
    }

    /// Forwards a server port (typed, clicked or detected); asking again for a forwarded port does nothing.
    pub fn forward_port(&mut self, remote: u16, cx: &mut Context<Self>) {
        self.forward_port_to(remote, None, cx);
    }

    /// Forwards a server port to exactly `local` (`None`: the same number when free, else another).
    fn forward_port_to(&mut self, remote: u16, local: Option<u16>, cx: &mut Context<Self>) {
        let Some(alias) = self.ssh_alias() else { return };
        self.ports.ignored.remove(&remote);
        // A port that is forwarded already: asking for another local port moves it, asking for the same one says so.
        if let (Some(local), Some(f)) = (local, self.ports.set.by_remote(&alias, remote)) {
            if f.is_active() && f.local == Some(local) {
                self.notify(NoticeSource::Remote, Notice::Info(crate::i18n::tf("Port {} is forwarded already: localhost:{}", &[&remote, &local]).into()));
                cx.notify();
            } else {
                self.finish_port_local(remote, local.to_string(), cx);
            }
            return;
        }
        let target = self.ports.listening.iter().find(|p| p.port == remote).map_or(RemoteTarget::Localhost, |p| ports::forward_target(&p.binds));
        let attrs = rule_for(&cx.global::<crate::settings::Settings>().ports_rules, remote);
        let mut r = ForwardRequest::user(&alias, remote, target, self.port_bind(cx));
        (r.label, r.protocol, r.wanted_local, r.strict) = (attrs.label, attrs.protocol, local, local.is_some());
        let (_, effects) = self.ports.set.request(r);
        self.run_port_effects(effects, self.forwards_silently(cx), cx);
        cx.notify();
    }

    /// Stops forwarding a server port; it is not forwarded automatically again on this connection.
    pub fn stop_forward(&mut self, remote: u16, cx: &mut Context<Self>) {
        let alias = self.ssh_alias().unwrap_or_default();
        let Some(id) = self.ports.set.by_remote(&alias, remote).map(|f| f.id) else { return };
        let effects = self.ports.set.stop(id);
        self.ports.ignored.insert(remote);
        self.ports.open_when_ready.remove(&remote);
        if let (Some(s), Some(ws)) = (self.persist.state.as_ref(), self.persist.workspace_id)
            && let Err(e) = s.delete_port_forward(ws, remote)
        {
            self.persist_failed(crate::workbench::notifications_glue::failures::Area::PortForwards, &e);
        }
        self.run_port_effects(effects, true, cx);
        cx.notify();
    }

    pub(super) fn retry_forward(&mut self, remote: u16, cx: &mut Context<Self>) {
        let alias = self.ssh_alias().unwrap_or_default();
        let Some(id) = self.ports.set.by_remote(&alias, remote).map(|f| f.id) else { return };
        let effects = self.ports.set.retry(id);
        self.run_port_effects(effects, self.forwards_silently(cx), cx);
        cx.notify();
    }

    /// "Ports: Open in Browser…", "Copy Local Address…" and "Stop Forwarding Port…": the forwarded ports that the action can
    /// use, to pick from. A message when there are none.
    fn pick_forwarded_port(&mut self, what: PortPick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(alias) = self.ssh_alias() else {
            self.notify(NoticeSource::Remote, Notice::Info(crate::i18n::t("Ports are forwarded while connected to an SSH host.").into()));
            return cx.notify();
        };
        let rows: Vec<_> = port_rows(&self.ports.set, &self.ports.listening, &alias)
            .into_iter()
            .filter(|r| r.origin.is_some())
            .filter(|r| match what {
                PortPick::OpenBrowser => r.url().is_some(),
                PortPick::CopyAddress => r.state == RowState::Active,
                PortPick::Stop => true,
            })
            .collect();
        if rows.is_empty() {
            let why = match what {
                PortPick::OpenBrowser => crate::i18n::t("No forwarded port has a page to open."),
                PortPick::CopyAddress => crate::i18n::t("No port is forwarded yet."),
                PortPick::Stop => crate::i18n::t("No port is forwarded."),
            };
            self.notify(NoticeSource::Remote, Notice::Info(why.into()));
            return cx.notify();
        }
        let items = rows
            .iter()
            .map(|r| {
                let at = r.address.clone().unwrap_or_default();
                let named = r.label.as_deref().map(|l| format!("  {l}")).unwrap_or_default();
                PickItem { label: format!("{}{}  {}", r.port, named, at).trim_end().to_string().into(), detail: r.process.clone().map(Into::into), keys: None }
            })
            .collect();
        let ports = rows.iter().map(|r| r.port).collect();
        if self.overlay.is_some() {
            self.close_overlay(window, cx);
        }
        let picker = cx.new(|cx| Picker::new(vec![PickSource::List { prefix: "", items }], crate::i18n::t("Forwarded port"), "", None, cx));
        self.show_overlay(picker, OverlayKind::PortPick { what, ports }, window, cx);
    }

    pub(super) fn open_forwarded_port(&mut self, _: &OpenForwardedPort, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_forwarded_port(PortPick::OpenBrowser, window, cx);
    }

    pub(super) fn copy_forwarded_address(&mut self, _: &CopyForwardedAddress, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_forwarded_port(PortPick::CopyAddress, window, cx);
    }

    pub(super) fn stop_forwarding_port(&mut self, _: &StopForwardingPort, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_forwarded_port(PortPick::Stop, window, cx);
    }

    /// The port picked from the list: the same action as the row's menu.
    pub(super) fn finish_port_pick(&mut self, what: PortPick, remote: u16, window: &mut Window, cx: &mut Context<Self>) {
        let cmd = match what {
            PortPick::OpenBrowser => PortMenuCmd::OpenBrowser,
            PortPick::CopyAddress => PortMenuCmd::CopyAddress,
            PortPick::Stop => PortMenuCmd::Stop,
        };
        self.run_port_menu(cmd, remote, window, cx);
    }

    /// `Ports: Forward a Port…`
    pub(super) fn forward_port_prompt(&mut self, _: &ForwardPortPrompt, window: &mut Window, cx: &mut Context<Self>) {
        if self.ssh_alias().is_none() {
            self.notify(NoticeSource::Remote, Notice::Info(crate::i18n::t("Ports are forwarded while connected to an SSH host.").into()));
            cx.notify();
            return;
        }
        self.show_input(InputPurpose::PortForward, crate::i18n::t("Forward Port"), crate::i18n::t("port, e.g. 3000 or 3000:8080"), "", window, cx);
    }

    /// `Ports: Stop All Forwards`: none of them is forwarded automatically again on this connection.
    pub(super) fn stop_all_forwards(&mut self, _: &StopAllForwards, _: &mut Window, cx: &mut Context<Self>) {
        let alias = self.ssh_alias().unwrap_or_default();
        let remotes: Vec<u16> = self.ports.set.iter().filter(|f| f.alias == alias).map(|f| f.remote).collect();
        for remote in remotes {
            self.stop_forward(remote, cx);
        }
    }

    /// `Ports: Retry Failed Forwards`: also lifts a pause of automatic forwarding.
    pub(super) fn retry_failed_forwards(&mut self, _: &RetryFailedForwards, _: &mut Window, cx: &mut Context<Self>) {
        let alias = self.ssh_alias().unwrap_or_default();
        self.ports.auto_paused_until = None;
        self.ports.auto_note = None;
        let failed: Vec<u16> = self.ports.set.iter().filter(|f| f.alias == alias && matches!(f.state, ForwardState::Failed(_))).map(|f| f.remote).collect();
        for remote in failed {
            self.retry_forward(remote, cx);
        }
        cx.notify();
    }

    /// `Ports: Toggle Automatic Forwarding` (`ports.autoForward`, saved in the settings file).
    pub(super) fn toggle_auto_forward(&mut self, _: &ToggleAutoForward, window: &mut Window, cx: &mut Context<Self>) {
        let on = !cx.global::<crate::settings::Settings>().ports_auto_forward;
        self.write_setting("ports.autoForward", serde_json::json!(on), window, cx);
        self.notify(
            NoticeSource::Remote,
            Notice::Info(
                if on {
                    crate::i18n::t("Ports opened on the server are forwarded automatically.")
                } else {
                    crate::i18n::t("Ports opened on the server are no longer forwarded automatically.")
                }
                .into(),
            ),
        );
        cx.notify();
    }

    /// Number of active forwards (status bar, panel tab).
    pub(super) fn active_forwards(&self) -> usize {
        self.ports.set.iter().filter(|f| f.is_active()).count()
    }

    /// Whether the first scan is done (baseline known; ports opened afterwards are forwarded).
    #[cfg(test)]
    pub fn ports_ready(&self) -> bool {
        self.ssh_alias().is_some() && self.ports.baseline.is_some()
    }

    #[cfg(test)]
    pub fn forwards(&self) -> Vec<Forward> {
        self.ports.set.active()
    }

    #[cfg(test)]
    pub fn submit_port_field_for_test(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        self.submit_port_field(text, cx)
    }

    #[cfg(test)]
    pub fn forward_label_for_test(&self, remote: u16) -> Option<String> {
        self.ports.set.get(self.forward_id(remote)?)?.label.clone()
    }

    /// The ports a *Ports: …* pick lists, in order (test).
    #[cfg(test)]
    pub fn port_pick_ports_for_test(&self) -> Vec<u16> {
        match &self.overlay {
            Some(o) => match &o.kind {
                OverlayKind::PortPick { ports, .. } => ports.clone(),
                _ => Vec::new(),
            },
            None => Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn forward_bind_for_test(&self, remote: u16) -> Option<LocalBind> {
        self.ports.set.get(self.forward_id(remote)?).map(|f| f.bind)
    }

    #[cfg(test)]
    pub fn forward_spec_for_test(&self, remote: u16) -> Option<String> {
        self.ports.set.get(self.forward_id(remote)?)?.spec.clone()
    }

    #[cfg(test)]
    pub fn set_forward_visibility_for_test(&mut self, remote: u16, bind: LocalBind, window: &mut Window, cx: &mut Context<Self>) {
        self.run_port_menu(PortMenuCmd::Visibility(bind), remote, window, cx);
    }

    #[cfg(test)]
    pub fn set_forward_label_for_test(&mut self, remote: u16, label: &str, cx: &mut Context<Self>) {
        self.finish_port_label(remote, label.into(), cx);
    }

    fn forward_id(&self, remote: u16) -> Option<crate::port_forwards::ForwardId> {
        self.ports.set.by_remote(&self.ssh_alias()?, remote).map(|f| f.id)
    }

    /// Writes a forward the user touched to the project's saved forwards (it comes back when the project opens again).
    fn save_forward(&self, remote: u16) {
        let (Some(state), Some(ws), Some(id)) = (self.persist.state.as_ref(), self.persist.workspace_id, self.forward_id(remote)) else { return };
        let Some(f) = self.ports.set.get(id) else { return };
        let saved = state::SavedForward {
            remote,
            local: f.wanted_local.filter(|_| f.strict),
            label: f.label.clone(),
            protocol: f.protocol.as_str().into(),
            bind: bind_name(f.bind).into(),
        };
        if let Err(e) = state.save_port_forward(ws, &saved) {
            self.persist_failed(crate::workbench::notifications_glue::failures::Area::PortForwards, &e);
        }
    }

    /// The project opened over SSH: forward the ports saved for it (quietly; failures show on their rows).
    pub(super) fn restore_forwards(&mut self, cx: &mut Context<Self>) {
        if self.ssh_alias().is_none() || self.persist.workspace_id.is_none() {
            return;
        }
        // Where each port listens is only known after the first scan (a service bound to one address is reached there).
        if self.ports.baseline.is_none() {
            self.ports.restore_pending = true;
            return;
        }
        self.open_saved_forwards(cx);
    }

    fn open_saved_forwards(&mut self, cx: &mut Context<Self>) {
        self.ports.restore_pending = false;
        let (Some(alias), Some(ws)) = (self.ssh_alias(), self.persist.workspace_id) else { return };
        let Some(saved) = self.persist.state.as_ref().map(|s| s.port_forwards(ws)) else { return };
        let default_bind = self.port_bind(cx);
        let mut effects = Vec::new();
        for f in saved {
            if self.ports.set.by_remote(&alias, f.remote).is_some() {
                continue;
            }
            let target = self.ports.listening.iter().find(|p| p.port == f.remote).map_or(RemoteTarget::Localhost, |p| ports::forward_target(&p.binds));
            // A forward the user made public stays public; the setting only decides for the others.
            let bind = if f.bind == "all" { LocalBind::All } else { default_bind };
            let mut r = ForwardRequest::user(&alias, f.remote, target, bind);
            // The saved local port is preferred, not required: another program may hold it now.
            (r.wanted_local, r.label) = (f.local, f.label);
            r.protocol = Protocol::parse(&f.protocol).unwrap_or_default();
            effects.extend(self.ports.set.request(r).1);
        }
        self.run_port_effects(effects, true, cx);
    }

    /// The "Forward a port" field: `3000`, `localhost:3000`, or `3000:8080` for server port 3000 on local port 8080.
    pub(super) fn submit_port_field(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        match parse_forward_input(text) {
            Ok((remote, local)) => {
                self.forward_port_to(remote, local, cx);
                true
            }
            Err(()) => {
                self.notify(NoticeSource::Remote, Notice::Error(crate::i18n::tf("“{}” is not a port number", &[&text.trim()]).into()));
                cx.notify();
                false
            }
        }
    }

    pub(super) fn run_port_menu(&mut self, cmd: PortMenuCmd, remote: u16, window: &mut Window, cx: &mut Context<Self>) {
        if cmd == PortMenuCmd::CopyPort {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(remote.to_string()));
            return;
        }
        let Some(id) = self.forward_id(remote) else {
            if cmd == PortMenuCmd::Forward {
                self.forward_port(remote, cx);
            }
            return;
        };
        let Some(f) = self.ports.set.get(id).cloned() else { return };
        let address = f.local.map(|l| format!("localhost:{l}"));
        match cmd {
            PortMenuCmd::OpenBrowser => {
                if let Some(url) = f.local.and_then(|l| f.protocol.url(l)) {
                    cx.open_url(&url);
                }
            }
            PortMenuCmd::CopyAddress => {
                if let Some(a) = address {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(a));
                }
            }
            PortMenuCmd::SetLabel => self.show_input(
                InputPurpose::PortLabel { remote },
                crate::i18n::t("Set"),
                crate::i18n::t("label, e.g. web (empty: none)"),
                f.label.as_deref().unwrap_or(""),
                window,
                cx,
            ),
            PortMenuCmd::ChangeLocal => {
                let current = f.local.map(|l| l.to_string()).unwrap_or_default();
                self.show_input(InputPurpose::PortLocal { remote }, crate::i18n::t("Change"), crate::i18n::t("local port, e.g. 8080"), &current, window, cx)
            }
            PortMenuCmd::Protocol(p) => {
                self.ports.set.set_protocol(id, p);
                self.save_forward(remote);
            }
            PortMenuCmd::Visibility(bind) => {
                let effects = self.ports.set.set_bind(id, bind);
                self.save_forward(remote);
                self.run_port_effects(effects, self.forwards_silently(cx), cx);
            }
            PortMenuCmd::Retry => self.retry_forward(remote, cx),
            PortMenuCmd::Stop => self.stop_forward(remote, cx),
            PortMenuCmd::Forward | PortMenuCmd::CopyPort => {}
        }
        cx.notify();
    }

    pub(super) fn finish_port_label(&mut self, remote: u16, label: String, cx: &mut Context<Self>) {
        if let Some(id) = self.forward_id(remote) {
            self.ports.set.set_label(id, &label);
            self.save_forward(remote);
            cx.notify();
        }
    }

    pub(super) fn finish_port_local(&mut self, remote: u16, text: String, cx: &mut Context<Self>) {
        let Some(id) = self.forward_id(remote) else { return };
        match text.trim().parse::<u16>() {
            Ok(local) if local > 0 && !self.ports.set.iter().any(|f| f.id != id && f.local == Some(local)) => {
                let effects = self.ports.set.change_local(id, local);
                self.run_port_effects(effects, self.forwards_silently(cx), cx);
            }
            _ => self.notify(NoticeSource::Remote, Notice::Error(crate::i18n::tf("“{}” is not a free local port", &[&text.trim()]).into())),
        }
        cx.notify();
    }
}

/// `3000`, `localhost:3000`, `127.0.0.1:3000` → (3000, None); `3000:8080` → server port 3000 on local port 8080.
pub fn parse_forward_input(text: &str) -> Result<(u16, Option<u16>), ()> {
    let t = text.trim();
    let t = ["localhost:", "127.0.0.1:"].iter().find_map(|p| t.strip_prefix(p)).unwrap_or(t);
    let port = |s: &str| s.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or(());
    match t.split_once(':') {
        Some((remote, local)) => Ok((port(remote)?, Some(port(local)?))),
        None => Ok((port(t)?, None)),
    }
}

/// How a forward's visibility is stored.
fn bind_name(bind: LocalBind) -> &'static str {
    match bind {
        LocalBind::Loopback => "loopback",
        LocalBind::All => "all",
    }
}

/// The host part of a forward's local address as the table shows it.
fn bind_host(bind: LocalBind) -> &'static str {
    match bind {
        LocalBind::Loopback => "localhost",
        LocalBind::All => "0.0.0.0",
    }
}

/// What a pick from the forwarded ports does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortPick {
    OpenBrowser,
    CopyAddress,
    Stop,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(remote: u16, origin: Origin, kind: FailKind) -> Failure {
        Failure { remote, origin, kind, why: "The SSH connection refused this forward".into() }
    }

    #[test]
    fn dozens_of_automatic_failures_are_one_history_entry() {
        use super::super::notifications_glue::model::Log;
        let mut log = Log::default();
        // Four batches of ten ports each: what a server that opens many short-lived ports produced, one entry per port.
        for batch in 0..4u16 {
            let failures: Vec<Failure> = (0..10).map(|i| failure(40_000 + batch * 10 + i, Origin::Auto, FailKind::Rejected)).collect();
            for note in failure_notices(&failures) {
                log.post(note, 0);
            }
        }
        assert_eq!(log.len(), 1, "the 40 ports share one entry");
        let entry = log.newest_first().next().unwrap();
        assert_eq!(entry.count, 4);
        assert!(entry.message.contains("10 ports"), "{}", entry.message);
        assert!(entry.action.is_some(), "a refusing connection offers Reconnect");
    }

    #[test]
    fn a_users_own_failures_name_their_port_and_collapse_per_port() {
        use super::super::notifications_glue::model::Log;
        let mut log = Log::default();
        for _ in 0..3 {
            for note in failure_notices(&[failure(3000, Origin::User, FailKind::Rejected), failure(3001, Origin::User, FailKind::Rejected)]) {
                log.post(note, 0);
            }
        }
        assert_eq!(log.len(), 2);
        assert!(log.newest_first().all(|e| e.count == 3 && e.severity == Severity::Error));
        // A busy local port is that port's own problem: no Reconnect on it.
        let busy = failure_notices(&[failure(3000, Origin::Auto, FailKind::AddrInUse)]);
        assert!(busy[0].action.is_none());
    }

    #[test]
    fn only_failures_of_the_connection_pause_automatic_forwarding() {
        assert!(pauses_auto(&[failure(1, Origin::Auto, FailKind::Rejected)]));
        assert!(pauses_auto(&[failure(1, Origin::Auto, FailKind::MasterGone)]));
        assert!(!pauses_auto(&[failure(1, Origin::Auto, FailKind::AddrInUse)]), "a busy local port says nothing about the connection");
        assert!(!pauses_auto(&[failure(1, Origin::Auto, FailKind::Privileged)]));
        assert!(!pauses_auto(&[failure(1, Origin::User, FailKind::Rejected)]), "the user's own forward is not an automatic one");
    }

    #[test]
    fn the_forward_field_reads_a_port_or_a_pair() {
        assert_eq!(parse_forward_input(" 3000 "), Ok((3000, None)));
        assert_eq!(parse_forward_input("localhost:5173"), Ok((5173, None)));
        assert_eq!(parse_forward_input("3000:8080"), Ok((3000, Some(8080))));
        for bad in ["", "0", "70000", "web", "3000:", ":80", "1:2:3", "localhost:"] {
            assert!(parse_forward_input(bad).is_err(), "{bad:?}");
        }
    }
}
