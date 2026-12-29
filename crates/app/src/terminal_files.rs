//! Files and pictures that are pasted into the terminal or dropped on it. A program takes them as a path, so it must be one
//! it can open: a local shell gets the path of the file, a shell in WSL the path WSL has for it, and a program on another
//! host gets a copy of a picture there (`uploads`). Other files are not copied to a host without being asked for.

use std::path::{Path, PathBuf};

use super::uploads::Picture;
use super::*;

/// Programs that give the terminal to another machine or a container.
const ELSEWHERE: [&str; 9] = ["ssh", "mosh", "mosh-client", "et", "telnet", "docker", "podman", "nerdctl", "kubectl"];

/// What is known by its name to be a picture that programs take, or that can be made into one.
fn is_picture(path: &Path) -> bool {
    const ENDINGS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff"];
    path.extension().and_then(|ending| ending.to_str()).is_some_and(|ending| ENDINGS.iter().any(|known| ending.eq_ignore_ascii_case(known)))
}

/// Whether `shell` starts a Linux shell in WSL.
fn is_wsl(shell: &str) -> bool {
    let shell = shell.replace('/', "\\").to_ascii_lowercase();
    let name = shell.rsplit('\\').next().unwrap_or(&shell);
    // The `bash.exe` of Windows itself; Git's is not in that folder.
    matches!(name, "wsl" | "wsl.exe") || (name == "bash.exe" && shell.contains("\\system32\\"))
}

/// What a Windows path is called in WSL: drives are mounted under `/mnt`, and the distribution's own files are shared as
/// `\\wsl.localhost\<name>`. `None`: WSL cannot reach it.
fn path_in_wsl(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    if let Some(share) = ["//wsl.localhost/", "//wsl$/"].iter().find_map(|prefix| path.strip_prefix(prefix)) {
        return share.split_once('/').map(|(_, inside)| format!("/{inside}"));
    }
    let (drive, rest) = path.split_once(":/")?;
    (drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic()).then(|| format!("/mnt/{}/{rest}", drive.to_ascii_lowercase()))
}

/// The names of the first few of `paths`, for a notice.
fn names_of(paths: &[impl AsRef<Path>]) -> String {
    const NAMED: usize = 3;
    // A line break in a name would break the notice.
    let name = |path: &Path| path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().replace(char::is_control, "?");
    let mut names: Vec<String> = paths.iter().take(NAMED).map(|path| name(path.as_ref())).collect();
    if paths.len() > NAMED {
        names.push("…".into());
    }
    names.join(", ")
}

impl TerminalView {
    /// `path` of this computer (of the host, for one on a host) as the terminal's shell reads it.
    pub(super) fn path_for_shell(&self, path: &str) -> Option<String> {
        if self.shell().is_some_and(is_wsl) {
            return crate::terminal_paste::quote_path(&path_in_wsl(path)?, crate::task_run::Family::Posix);
        }
        crate::terminal_paste::quote_path(path, self.shell_family())
    }

    /// Files dropped on the terminal.
    pub(super) fn drop_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        // Ready for the next word, as other terminals do it.
        self.take_files(paths.to_vec(), " ", cx);
    }

    /// Pastes the files on the clipboard, when there are any. A file manager puts their names beside them as text, so they
    /// are looked at first.
    pub(super) fn paste_files(&mut self, text: Option<&str>, cx: &mut Context<Self>) -> bool {
        let files = crate::system_clipboard::files_beside(text);
        if files.is_empty() {
            return false;
        }
        self.take_files(files, "", cx);
        true
    }

    /// The pictures of the clipboard a program on another host cannot read there itself; none when there is text to paste.
    pub(super) fn clipboard_pictures(&self, cx: &App) -> Vec<Picture> {
        let item = cx.read_from_clipboard();
        let text = item.as_ref().and_then(|item| item.text()).filter(|text| !text.trim().is_empty());
        let files: Vec<PathBuf> = crate::system_clipboard::files_beside(text.as_deref()).into_iter().filter(|path| is_picture(path)).collect();
        if !files.is_empty() || text.is_some() {
            return files.into_iter().map(Picture::File).collect();
        }
        item.and_then(crate::terminal_image_paste::from_clipboard).map(Picture::Copied).into_iter().collect()
    }

    fn take_files(&mut self, paths: Vec<PathBuf>, after: &str, cx: &mut Context<Self>) {
        if !self.takes_paste(self.pty) {
            return;
        }
        if !self.host.is_remote() {
            let (mut quoted, mut refused) = (Vec::new(), Vec::new());
            for path in &paths {
                match self.path_for_shell(&path.to_string_lossy()) {
                    Some(path) => quoted.push(path),
                    None => refused.push(path.as_path()),
                }
            }
            if !refused.is_empty() {
                let notice = crate::i18n::tf("Not pasted: {0}. The shell in this terminal can't open that path.", &[&names_of(&refused)]);
                cx.emit(TerminalEvent::PasteNotice(notice));
            }
            if quoted.is_empty() {
                return;
            }
            self.paste_program_text(&format!("{}{after}", quoted.join(" ")));
            self.warn_when_elsewhere(cx);
            cx.notify();
            return;
        }
        let (pictures, others): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|path| is_picture(path));
        if !others.is_empty() {
            cx.emit(TerminalEvent::PasteNotice(crate::i18n::tf(
                "Not sent: {0}. A terminal on {1} takes only pictures; drop other files on the Explorer to upload them.",
                &[&names_of(&others), &self.host_name()],
            )));
        }
        self.paste_pictures(pictures.into_iter().map(Picture::File).collect(), cx);
    }

    /// *Terminal: Paste as Image*: the picture, also when there is text beside it (cells of a spreadsheet).
    pub(super) fn paste_as_image(&mut self, _: &TermPasteAsImage, window: &mut Window, cx: &mut Context<Self>) {
        if crate::workbench::switching_terminal_input(window, None, cx) {
            cx.stop_propagation();
            return;
        }
        let files: Vec<PathBuf> = crate::system_clipboard::read().1.into_iter().filter(|path| is_picture(path)).collect();
        if !files.is_empty() {
            return self.take_files(files, "", cx);
        }
        if let Some(image) = cx.read_from_clipboard().and_then(crate::terminal_image_paste::from_clipboard) {
            return self.paste_pictures(vec![Picture::Copied(image)], cx);
        }
        if cfg!(not(target_os = "linux")) {
            return self.paste_picture_beside_text(crate::system_clipboard::picture(), cx);
        }
        // There other programs are asked, which may not answer for seconds.
        let shell = self.pty;
        let picture = cx.background_executor().spawn(async { crate::system_clipboard::picture() });
        cx.spawn(async move |this, cx| {
            let picture = picture.await;
            this.update(cx, |this, cx| {
                if this.takes_paste(shell) {
                    this.paste_picture_beside_text(picture, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn paste_picture_beside_text(&mut self, picture: Option<gpui::Image>, cx: &mut Context<Self>) {
        match picture {
            Some(image) => self.paste_pictures(vec![Picture::Copied(image)], cx),
            None => cx.emit(TerminalEvent::PasteNotice(crate::i18n::t("There is no picture on the clipboard.").into())),
        }
    }

    /// Text that Codeyard writes for the program (a path), as a paste.
    pub(super) fn paste_program_text(&mut self, text: &str) {
        let bracketed = self.term.mode().contains(TermMode::BRACKETED_PASTE);
        self.paste_confirmed(crate::terminal_paste::prepare(text, bracketed, crate::terminal_paste::Sanitize::Always).data);
    }

    /// The host by the name the user knows it by.
    pub(super) fn host_name(&self) -> String {
        let label = self.host.label();
        label.rsplit("://").next().unwrap_or(&label).to_string()
    }

    /// A path of this computer was pasted while `ssh` or `docker` runs here: the program that reads it is elsewhere and has no
    /// such file. Said, not refused: a shared folder may well be there.
    pub(super) fn warn_when_elsewhere(&self, cx: &mut Context<Self>) {
        let (Some(pty), false) = (self.pty, self.host.is_remote()) else { return };
        let host = self.host.clone();
        let status = cx.background_executor().spawn(async move { host.pty_status(pty) });
        cx.spawn(async move |this, cx| {
            let status = status.await;
            let Some(name) = status.name.filter(|_| status.busy == Some(true)) else { return };
            let name = crate::ui::file_name(&name).trim_end_matches(".exe").to_string();
            if ELSEWHERE.contains(&name.as_str()) {
                let notice = crate::i18n::tf(
                    "The pasted path is on this computer; what runs inside {0} can't open it. Connect with Remote: Connect to Host or Switch Workspace… to paste pictures there.",
                    &[&name],
                );
                this.update(cx, |_, cx| cx.emit(TerminalEvent::PasteNotice(notice))).ok();
            }
        })
        .detach();
    }
}

#[cfg(test)]
#[path = "terminal_files_tests.rs"]
mod tests;
