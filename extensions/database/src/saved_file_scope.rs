use codeyard_extension::prelude::{Context, Error, Result};

use crate::driver::{self, Source};

/// The exact file and workspace to which a persisted SQLite setting belongs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FileScope<'a> {
    pub root: &'a str,
    pub uri: &'a str,
    pub host_id: Option<&'a str>,
}

impl<'a> FileScope<'a> {
    pub(crate) fn from_source(ctx: &Context, source: &'a Source) -> Option<Self> {
        let Source::File { root, uri, remote, host_id } = source else { return None };
        if *remote != host_id.is_some() {
            return None;
        }
        let scope = Self { root, uri, host_id: host_id.as_deref() };
        scope.check_current(ctx).ok()?;
        Some(scope)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        let root_path = driver::path(self.root).trim_end_matches('/');
        let inside_root = driver::path(self.uri).strip_prefix(root_path).is_some_and(|path| path.starts_with('/') && path.len() > 1);
        if !is_file_uri(self.root) || !is_file_uri(self.uri) || !inside_root || self.host_id.is_some_and(|id| !is_host_id(id)) {
            return Err(Error::Invalid("The saved SQLite setting has an invalid file scope.".into()));
        }
        Ok(())
    }

    pub(crate) fn check_current(&self, ctx: &Context) -> Result<()> {
        self.validate()?;
        let env = ctx.env();
        if !env.workspace_trusted || env.remote != self.host_id.is_some() || ctx.workspace_host_id().as_deref() != self.host_id {
            return Err(Error::Invalid("The SQLite workspace host identity is unavailable or changed.".into()));
        }
        if !ctx.folders().iter().any(|root| root == self.root) {
            return Err(Error::Invalid("The SQLite file's workspace folder is no longer open.".into()));
        }
        Ok(())
    }
}

fn is_file_uri(uri: &str) -> bool {
    uri.starts_with("file:///") && !uri.contains('\0') && !driver::path(uri).split('/').any(|part| matches!(part, "." | ".."))
}

fn is_host_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}
