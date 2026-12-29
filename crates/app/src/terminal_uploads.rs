//! Pictures on their way to where the terminal's program can open them. They are saved one paste at a time, so their paths
//! arrive in the order they were pasted; what takes longer than a moment is said over the terminal, with a way to stop it.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::AnyElement;

use super::*;
use crate::terminal_image_paste::{self, Failed};

/// Saving on this computer, and on a near host, is done before that: a notice would only flash.
const SAID_AFTER: std::time::Duration = std::time::Duration::from_millis(400);

/// Room for the find bar with its margin.
const FIND_BAR_H: f32 = 48.;

#[derive(Clone, Debug)]
pub(super) enum Picture {
    /// From the clipboard.
    Copied(gpui::Image),
    /// A file of this computer.
    File(PathBuf),
}

/// The pictures of one paste or drop, and the shell it was meant for.
struct Paste {
    pictures: Vec<Picture>,
    pty: Option<u32>,
}

struct Running {
    pictures: usize,
    cancel: Arc<AtomicBool>,
    said: bool,
}

#[derive(Default)]
pub(super) struct Uploads {
    running: Option<Running>,
    waiting: VecDeque<Paste>,
}

impl Uploads {
    fn stop(&mut self) {
        self.waiting.clear();
        if let Some(running) = self.running.take() {
            running.cancel.store(true, Ordering::Release);
        }
    }
}

impl Drop for Uploads {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Saves them where a program on `host` can open them. All or none: a prompt with a part of what was pasted is worse than an
/// error, so what can be told without reading everything is told before the first is sent, and what was sent is taken back.
/// One at a time is in memory.
fn save_all(host: &dyn Host, pictures: Vec<Picture>, cancel: &AtomicBool) -> Result<Vec<String>, Failed> {
    terminal_image_paste::can_save(host)?;
    for picture in &pictures {
        if let Picture::File(path) = picture {
            terminal_image_paste::check_file(path).map_err(|why| named(path, why))?;
        }
    }
    let mut saved = Vec::new();
    for picture in pictures {
        match save_one(host, picture, cancel) {
            Ok(path) => saved.push(path),
            Err(failed) => {
                saved.iter().for_each(|path| terminal_image_paste::discard(host, path));
                return Err(failed);
            }
        }
    }
    Ok(saved)
}

fn save_one(host: &dyn Host, picture: Picture, cancel: &AtomicBool) -> Result<String, Failed> {
    if cancel.load(Ordering::Acquire) {
        return Err(Failed::Cancelled);
    }
    let ready = match picture {
        Picture::Copied(image) => terminal_image_paste::prepared(image).map_err(Failed::Because)?,
        Picture::File(path) => terminal_image_paste::read_file(&path).and_then(terminal_image_paste::prepared).map_err(|why| named(&path, why))?,
    };
    terminal_image_paste::save(host, ready, cancel)
}

fn named(path: &Path, why: String) -> Failed {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    Failed::Because(format!("{name}: {why}"))
}

impl TerminalView {
    /// Whether a paste meant for the shell `pty` can still be given to it. (`None` to a number is its start.)
    pub(super) fn takes_paste(&self, pty: Option<u32>) -> bool {
        let replaced = pty.is_some() && self.pty != pty;
        !(self.closed.get() || self.exit.is_some() || self.error.is_some() || replaced || (self.pty.is_none() && !self.starting))
    }

    pub(super) fn paste_image(&mut self, image: gpui::Image, cx: &mut Context<Self>) {
        self.paste_pictures(vec![Picture::Copied(image)], cx);
    }

    /// Save `pictures` and paste their paths, after those of an earlier paste.
    pub(super) fn paste_pictures(&mut self, pictures: Vec<Picture>, cx: &mut Context<Self>) {
        if pictures.is_empty() || !self.takes_paste(self.pty) {
            return;
        }
        self.uploads.waiting.push_back(Paste { pictures, pty: self.pty });
        self.next_upload(cx);
    }

    fn next_upload(&mut self, cx: &mut Context<Self>) {
        if self.uploads.running.is_some() {
            return;
        }
        // What waited for a shell that is gone is not sent any more.
        let waiting = std::mem::take(&mut self.uploads.waiting);
        self.uploads.waiting = waiting.into_iter().filter(|paste| self.takes_paste(paste.pty)).collect();
        let Some(Paste { pictures, pty }) = self.uploads.waiting.pop_front() else { return };
        let cancel = Arc::new(AtomicBool::new(false));
        self.uploads.running = Some(Running { pictures: pictures.len(), cancel: cancel.clone(), said: false });
        let (host, saved_on, stop) = (self.host.clone(), self.host.clone(), cancel.clone());
        let saved = cx.background_executor().spawn(async move { save_all(host.as_ref(), pictures, &stop) });
        let mine = cancel.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAID_AFTER).await;
            this.update(cx, |this, cx| {
                if let Some(running) = this.uploads.running.as_mut().filter(|running| Arc::ptr_eq(&running.cancel, &mine)) {
                    running.said = true;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let mut saved = Some(saved.await);
            this.update(cx, |this, cx| {
                // Stopped: what was pasted after that runs already.
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                this.uploads.running = None;
                // An error is told also when the shell is gone: a connection that is lost takes both.
                if let Some(saved) = saved.take_if(|saved| (saved.is_err() && !this.closed.get()) || this.takes_paste(pty)) {
                    this.paste_saved(saved, cx);
                }
                this.next_upload(cx);
                cx.notify();
            })
            .ok();
            // Stopped at the last moment, or the shell is gone: nobody will open them.
            if let Some(Ok(paths)) = saved {
                let discard = async move { paths.iter().for_each(|path| terminal_image_paste::discard(saved_on.as_ref(), path)) };
                cx.background_executor().spawn(discard).detach();
            }
        })
        .detach();
    }

    fn paste_saved(&mut self, saved: Result<Vec<String>, Failed>, cx: &mut Context<Self>) {
        match saved {
            Ok(paths) => {
                let paths: Vec<String> = paths.iter().filter_map(|path| self.path_for_shell(path)).collect();
                self.paste_program_text(&paths.join(" "));
                self.warn_when_elsewhere(cx);
            }
            Err(Failed::Cancelled) => {}
            Err(Failed::Because(error)) => cx.emit(TerminalEvent::ImagePasteFailed(error)),
        }
    }

    /// *Terminal: Cancel Picture Upload*, and the notice's button: also those that wait.
    pub(super) fn cancel_uploads(&mut self, cx: &mut Context<Self>) {
        self.uploads.stop();
        cx.notify();
    }

    /// What is on its way, once it takes longer than a moment.
    pub(super) fn upload_notice(&self) -> Option<String> {
        let running = self.uploads.running.as_ref().filter(|running| running.said)?;
        let pictures = running.pictures + self.uploads.waiting.iter().map(|paste| paste.pictures.len()).sum::<usize>();
        Some(if self.host.is_remote() {
            crate::i18n::tn("Sending {0} picture to {1}…", "Sending {0} pictures to {1}…", pictures, &[&self.host_name()])
        } else {
            crate::i18n::tn("Saving {0} picture…", "Saving {0} pictures…", pictures, &[])
        })
    }

    /// The notice at the top of the terminal: programs have their prompt at the bottom.
    pub(super) fn upload_bar(&self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::a11y_controls::{Control, control, press_on};
        let text = self.upload_notice()?;
        let surface = crate::i18n::t("Picture upload");
        let label = crate::i18n::t("Cancel");
        let button = div()
            .id("terminal-upload-cancel")
            .debug_selector(|| "terminal-upload-cancel".into())
            .h(px(22.))
            .px(px(theme::SPACE[3]))
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(theme::radius::SM))
            .bg(c(p.surface_hover))
            .border_1()
            .border_color(c(crate::ui::input_border(p)))
            .hover(|s| s.bg(c(p.surface_active)))
            .cursor(gpui::CursorStyle::PointingHand)
            .child(label.to_string());
        let button = press_on(button, Control::button(surface, "terminal-upload-cancel", label, |_, _| {}), cx, |this, _, cx| this.cancel_uploads(cx));
        let said = Control::text(surface, "terminal-upload", accesskit::Role::Status, text.clone()).announced();
        let notice = div()
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(theme::SPACE[3]))
            .py(px(theme::SPACE[1]))
            .pl(px(theme::SPACE[3]))
            .pr(px(theme::SPACE[1]))
            .bg(c(p.surface_raised))
            .border_1()
            .border_color(c(p.border))
            .rounded(px(theme::radius::MD))
            .shadow_md()
            .font_family(crate::ui::UI_FONT)
            .text_color(c(p.text))
            .text_size(px(crate::ui::text::XS.0))
            // The terminal under it would start a selection, and lose the keyboard to nothing.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(crate::ui::spinner("terminal-upload", crate::ui::text::SM.0, p.text_muted))
            .child(div().relative().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(text).child(control(said)))
            .child(button);
        // Under the find bar, which has the same corner.
        let top = if self.find.is_some() { FIND_BAR_H } else { 0. } + theme::SPACE[2];
        Some(div().absolute().top(px(top)).left(px(theme::SPACE[4])).right(px(theme::SPACE[4])).flex().justify_end().child(notice).into_any_element())
    }
}

#[cfg(test)]
#[path = "terminal_uploads_tests.rs"]
mod tests;
