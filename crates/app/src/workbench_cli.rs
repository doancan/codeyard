//! Workbench: what the command line asks for once the window is up.

use super::*;

impl Workbench {
    /// `codeyard -g FILE:LINE:COLUMN`: opens `path` like `open_path` and puts the cursor at `at` (line and column from 1).
    pub fn open_path_at(&mut self, path: &str, at: Option<(usize, usize)>, window: &mut Window, cx: &mut Context<Self>) {
        let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
        self.open_path(path, window, cx);
        // After the open: moving to the file's folder starts the window's tabs over, and with them any wish kept in them.
        if let Some((line, col)) = at.filter(|_| abs.is_file()) {
            self.tabs.pending_reveal =
                Some((ui::local_path(&abs), u32::try_from(line).unwrap_or(u32::MAX), u32::try_from(col.saturating_sub(1)).unwrap_or(u32::MAX), 0.into()));
        }
    }

    /// A file handed over by `codeyard FILE` while this window was in front (`cli_open`). With `wait` it is always a tab here,
    /// whatever folder is open: a commit message is no project to move the window to. Otherwise it opens as a file from Finder.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn open_from_command_line(&mut self, path: &str, at: Option<(usize, usize)>, wait: bool, window: &mut Window, cx: &mut Context<Self>) {
        let reveal = at.map(|(line, col)| {
            (
                ui::local_path(std::path::Path::new(path)),
                u32::try_from(line).unwrap_or(u32::MAX),
                u32::try_from(col.saturating_sub(1)).unwrap_or(u32::MAX),
                0.into(),
            )
        });
        // A folder is a project: the window that holds it, else a new one in the rail (in this window's place).
        if !wait && self.root(cx).is_some() && std::path::Path::new(path).is_dir() {
            return self.rail_open_path(path, window, cx);
        }
        if !wait && self.root(cx).is_none() {
            // The file's folder opens, as on a first start: that starts the tabs over, so the position is kept afterwards.
            return self.open_path_at(path, at, window, cx);
        }
        self.tabs.pending_reveal = reveal;
        if wait {
            let local = self.remote.local_host.clone();
            self.open_file_on(local, path.to_string(), window, cx);
        } else {
            self.open_external_file(path, window, cx);
        }
    }

    /// Whether a tab or an editor window shows `path` of this computer.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn shows_local_file(&self, path: &str, cx: &App) -> bool {
        let path = ui::local_path(std::path::Path::new(path));
        self.all_editors().iter().any(|e| {
            let e = e.read(cx);
            e.path == path && e.uses_host(&self.remote.local_host)
        })
    }
}
