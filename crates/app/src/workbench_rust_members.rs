//! Workbench: the Cargo workspace each folder's rust-analyzer is configured from. Its packages (`cargo metadata`) filter
//! `rust.features` down to what they declare (rust_analyzer_features.rs); they are read before the server starts, again when a
//! `Cargo.toml` is saved or the picker lists the features, and the running server is told when they changed.

use std::sync::Arc;

use gpui::Context;

use super::super::lsp_glue::{ServerSlot, slot_language, slot_root};
use super::super::*;
use crate::cargo_project::{BuildOptions, PackageFeatures};
use crate::lsp::ServerConfig;
use crate::rust_toolchain::features::analyzer::{analyzer_settings, has_selection};

type Members = Arc<[PackageFeatures]>;

/// The language key of the server this module configures.
const RUST: &str = "rust";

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
    config.settings = Arc::new(analyzer_settings(&config.settings, build, members.as_deref()));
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
            config.settings = Arc::new(analyzer_settings(&config.settings, &cx.global::<Settings>().rust_build, members.as_deref()));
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
}
