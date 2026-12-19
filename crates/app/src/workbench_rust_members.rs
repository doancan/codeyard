//! Workbench: the Cargo workspace each folder's rust-analyzer is configured from. Its packages (`cargo metadata`) filter
//! `rust.features` down to what they declare (rust_analyzer_features.rs); they are read before the server starts, again when a
//! `Cargo.toml` is saved or changes on disk (a checkout, another program) or the picker lists the features, and the running server is
//! told when they changed.

use std::sync::Arc;

use gpui::Context;

use super::super::lsp_glue::{ServerSlot, slot_language, slot_root};
use super::super::*;
use crate::cargo_project::{BuildOptions, PackageFeatures};
use crate::lsp::ServerConfig;
use crate::rust_toolchain::features::analyzer::{has_selection, server_settings};

type Members = Arc<[PackageFeatures]>;

/// The language key of the server this module configures.
const RUST: &str = "rust";

/// A checkout or `cargo add` touches several manifests one after the other: the workspace is read once they have settled.
const MANIFEST_SETTLE: std::time::Duration = std::time::Duration::from_millis(500);

/// At most this many member manifests, over all folders, are watched for changes. The watcher holds `MAX_PATHS` paths in
/// all (open files, expanded folders, git, settings, extensions): manifests are a small share of it.
pub(in super::super) const MEMBER_BUDGET: usize = 512;

/// The folders whose packages were read, one entry per read, for the test that checks a burst of changes is read once.
#[cfg(test)]
pub(super) static READ_ROOTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The workspace's packages, or `None` when Cargo failed or did not answer in time (the server then keeps its own features).
fn read_members(host: Arc<dyn Host>, root: &str) -> Option<Members> {
    let root = root.to_string();
    crate::rust_toolchain::probe::within(crate::rust_toolchain::probe::LIMIT, move || {
        crate::cargo_project::parse_features(&crate::cargo_project::read_metadata(host.as_ref(), &root)?)
    })?
    .ok()
    .map(Into::into)
}

/// `config` with the Cargo features of `build` for rust-analyzer; for a folder whose packages are not `known` yet they are read
/// here, on the thread that starts the server (and returned, to be remembered). Run it in the background.
pub(in super::super) fn configured(
    host: &Arc<dyn Host>,
    mut config: ServerConfig,
    root: &str,
    build: &BuildOptions,
    known: Option<Members>,
) -> (ServerConfig, Option<Members>) {
    if config.language != RUST {
        return (config, None);
    }
    let read = if known.is_none() && has_selection(build) { read_members(host.clone(), root) } else { None };
    let members = known.or_else(|| read.clone());
    config.settings = Arc::new(server_settings(&config.settings, build, members.as_deref()));
    (config, read)
}

impl Workbench {
    /// The packages known for `root`, for `configured`.
    pub(in super::super) fn rust_members(&self, root: &str) -> Option<Members> {
        self.lsp.rust.members.get(root).cloned()
    }

    /// The configuration of the server in `slot` as it is running: the user's settings and the Cargo features known now.
    pub(in super::super) fn slot_config(&self, slot: &str, cx: &gpui::App) -> Option<ServerConfig> {
        let mut config = crate::lsp::server_for(slot_language(slot), &cx.global::<Settings>().lsp_servers)?;
        if config.language == RUST {
            let root = slot_root(slot).map(str::to_string).or_else(|| self.root(cx));
            let members = root.and_then(|root| self.rust_members(&root));
            config.settings = Arc::new(server_settings(&config.settings, &cx.global::<Settings>().rust_build, members.as_deref()));
        }
        Some(config)
    }

    /// The folders of the rust-analyzers that are running.
    fn rust_slot_roots(&self, cx: &gpui::App) -> Vec<String> {
        let running = self.lsp.servers.iter().filter(|(slot, server)| slot_language(slot) == RUST && matches!(server, ServerSlot::Running(_)));
        running.filter_map(|(slot, _)| slot_root(slot).map(str::to_string).or_else(|| self.root(cx))).collect()
    }

    /// Remember the packages of `root`; a running rust-analyzer is told when they are not what it was configured from.
    pub(in super::super) fn rust_members_read(&mut self, root: &str, members: Members, cx: &mut Context<Self>) {
        if self.rust_members(root).is_some_and(|known| *known == *members) {
            return;
        }
        self.lsp.rust.members.insert(root.to_string(), members);
        if has_selection(&cx.global::<Settings>().rust_build) {
            self.change_lsp_settings(&[RUST.to_string()], cx);
        }
    }

    /// Read the packages of `root` again (in the background) and remember them.
    fn refresh_rust_members(&mut self, root: String, cx: &mut Context<Self>) {
        #[cfg(test)]
        READ_ROOTS.lock().unwrap().push(root.clone());
        let host = self.remote.host.clone();
        let asked = root.clone();
        let read = cx.background_executor().spawn(async move { read_members(host, &asked) });
        cx.spawn(async move |this, cx| {
            if let Some(members) = read.await {
                this.update(cx, |this, cx| this.rust_members_read(&root, members, cx)).ok();
            }
        })
        .detach();
    }

    /// A saved `Cargo.toml` may declare other features: read the workspace again when something depends on it.
    pub(in super::super) fn rust_manifest_saved(&mut self, ed: &Entity<EditorView>, cx: &mut Context<Self>) {
        let (path, same_host) = {
            let e = ed.read(cx);
            (e.path.clone(), e.uses_host(&self.remote.host))
        };
        if !same_host || ui::file_name(&path) != "Cargo.toml" {
            return;
        }
        let Some(root) = self.root_of(&path, cx).filter(|root| self.is_trusted_root(root, cx)) else { return };
        if self.rust_members(&root).is_some() || has_selection(&cx.global::<Settings>().rust_build) {
            self.refresh_rust_members(root, cx);
        }
    }

    /// `rust.features` or `rust.noDefaultFeatures` changed in a reload that did not already tell the servers (`told`): tell the
    /// running rust-analyzers, and read the workspaces they were started without.
    pub(in super::super) fn rust_features_changed(&mut self, told: bool, cx: &mut Context<Self>) {
        let unread: Vec<String> = self.rust_slot_roots(cx).into_iter().filter(|root| self.rust_members(root).is_none()).collect();
        if !told {
            self.change_lsp_settings(&[RUST.to_string()], cx);
        }
        if has_selection(&cx.global::<Settings>().rust_build) {
            for root in unread {
                self.refresh_rust_members(root, cx);
            }
        }
    }

    /// `Cargo.toml` and `Cargo.lock` files changed on disk: a folder whose packages are known (or wanted) is read again once the
    /// changes have settled, so the feature filter follows a checkout or an edit made outside the editor.
    pub(in super::super) fn rust_manifests_changed(&mut self, changed: &[String], cx: &mut Context<Self>) {
        let is_cargo_file = |path: &String| matches!(ui::file_name(path), "Cargo.toml" | "Cargo.lock");
        if !changed.iter().any(is_cargo_file) {
            return;
        }
        let wanted = has_selection(&cx.global::<Settings>().rust_build);
        for root in self.all_roots(cx) {
            let inside = |path: &String| path.starts_with(&format!("{}/", root.trim_end_matches('/')));
            let known = self.rust_members(&root).is_some();
            if (known || wanted) && self.is_trusted_root(&root, cx) && changed.iter().filter(|path| is_cargo_file(path)).any(inside) {
                self.refresh_rust_members_settled(root, cx);
            }
        }
    }

    /// `refresh_rust_members` after `MANIFEST_SETTLE`; another request for the folder in the meantime replaces this one.
    fn refresh_rust_members_settled(&mut self, root: String, cx: &mut Context<Self>) {
        let asked = root.clone();
        let waiting = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(MANIFEST_SETTLE).await;
            this.update(cx, |this, cx| {
                this.lsp.rust.members_refresh.remove(&asked);
                this.refresh_rust_members(asked, cx);
            })
            .ok();
        });
        self.lsp.rust.members_refresh.insert(root, waiting);
    }

    /// The `Cargo.toml` and `Cargo.lock` of each folder whose packages are known: their change makes the packages out of date.
    pub(in super::super) fn rust_root_paths(&self) -> Vec<String> {
        self.rust_roots_in_order().into_iter().flat_map(|root| [ui::join(root, "Cargo.toml"), ui::join(root, "Cargo.lock")]).collect()
    }

    /// The member manifests worth watching, at most `budget` of them, shared fairly between the folders. A member left out is
    /// not watched: its change is noticed when it is saved in the editor (`rust_manifest_saved`).
    pub(in super::super) fn rust_member_paths(&self, budget: usize) -> Vec<String> {
        let host = self.remote.host.as_ref();
        let lists: Vec<Vec<String>> = self
            .rust_roots_in_order()
            .into_iter()
            .map(|root| self.lsp.rust.members[root].iter().map(|member| super::cargo::audit::host_path(host, &member.manifest)).collect())
            .collect();
        share_budget(&lists, budget)
    }

    /// The folders whose packages are known, in a stable order (the budget is shared the same way every time).
    fn rust_roots_in_order(&self) -> Vec<&String> {
        let mut roots: Vec<&String> = self.lsp.rust.members.keys().collect();
        roots.sort();
        roots
    }
}

/// At most `budget` paths from `lists`, taken round-robin so that no list starves the others.
pub(in super::super) fn share_budget(lists: &[Vec<String>], budget: usize) -> Vec<String> {
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    (0..longest).flat_map(|index| lists.iter().filter_map(move |list| list.get(index))).take(budget).cloned().collect()
}
