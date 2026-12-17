//! Keystroke display for presentations and screen recordings. This file holds the rules (which keys are shown, what the
//! privacy gate lets through, how long they stay) and the small overlay entity that draws them; `workbench_screencast.rs`
//! listens to the keyboard and tells the overlay. Keys are held in memory only while they are on screen: they are never
//! saved, logged or sent anywhere.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use gpui::{Animation, AnimationExt as _, Context, Entity, IntoElement, Keystroke, Render, Task, Window, div, prelude::*, px};

use crate::ui::{c, ensure_contrast, palette, text};

/// Most keys on screen at once; the oldest one leaves first.
pub const MAX_KEYS: usize = 8;
/// Bounds of `screencast.duration` (ms): shorter is unreadable, longer leaves stale keys on screen.
pub const MIN_DURATION_MS: u32 = 500;
pub const MAX_DURATION_MS: u32 = 10_000;
pub const DEFAULT_DURATION_MS: u32 = 1500;
/// The last part of the display time in which the keys fade out.
const FADE: Duration = Duration::from_millis(300);
/// Distance of the overlay from the bottom of the window.
const BOTTOM_GAP: f32 = 56.;
/// Text of the keys against their background: more than the 4.5 of normal text, as the audience watches a recording.
const KEY_CONTRAST: f64 = 7.0;

/// `screencast.mode`: what is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Key combinations with Ctrl, Alt or Cmd, and keys like Esc, Enter and F5; typed characters are not shown.
    #[default]
    Shortcuts,
    /// Every key, except where the privacy gate says otherwise.
    All,
}

impl Mode {
    pub const CHOICES: [&'static str; 2] = ["shortcuts", "all"];

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "shortcuts" => Some(Self::Shortcuts),
            "all" => Some(Self::All),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shortcuts => "shortcuts",
            Self::All => "all",
        }
    }
}

/// `screencast.duration`, held to the supported range.
pub fn clamp_duration(ms: f64) -> u32 {
    ms.clamp(MIN_DURATION_MS as f64, MAX_DURATION_MS as f64) as u32
}

/// Where the keyboard is, as far as the privacy gate cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// A password, passphrase or other hidden input has the keyboard: nothing is shown.
    Secret,
    /// A terminal has the keyboard: it may be reading a password, so only shortcuts are shown.
    Terminal,
    Other,
}

/// Whether `key` is shown given where the keyboard is. The one decision point for what may reach the screen.
pub fn is_shown(mode: Mode, focus: Focus, key: &Keystroke) -> bool {
    if MODIFIER_KEYS.contains(&key.key.as_str()) {
        return false;
    }
    match focus {
        Focus::Secret => false,
        // Enter, Backspace and Delete (and the control keys that send the same) would also tell the length of a password
        // typed in a shell.
        Focus::Terminal => is_shortcut(key) && !is_edit_key(key),
        Focus::Other => mode == Mode::All || is_shortcut(key),
    }
}

const MODIFIER_KEYS: [&str; 7] = ["shift", "control", "alt", "platform", "function", "cmd", "super"];

/// A key combination with Ctrl, Alt or Cmd, or a key that is not a character (Esc, Enter, arrows, F-keys).
fn is_shortcut(key: &Keystroke) -> bool {
    if composes_text(key) {
        return false;
    }
    let m = &key.modifiers;
    m.control || m.alt || m.platform || is_named_key(&key.key)
}

/// Alt (or AltGr) with a letter that types another character (`⌥Q` is `@` on a Turkish keyboard): text, not a shortcut.
fn composes_text(key: &Keystroke) -> bool {
    let m = &key.modifiers;
    if !m.alt || m.platform {
        return false;
    }
    key.key_char.as_deref().is_some_and(|typed| !typed.is_empty() && !typed.chars().all(char::is_control) && !typed.eq_ignore_ascii_case(&key.key))
}

fn is_named_key(key: &str) -> bool {
    matches!(key, "escape" | "enter" | "tab" | "backspace" | "delete" | "insert" | "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown")
        || key.strip_prefix('f').is_some_and(|n| !n.is_empty() && n.chars().all(|d| d.is_ascii_digit()))
}

/// Ctrl-H is Backspace, Ctrl-M and Ctrl-J are Enter, Ctrl-W erases a word: in a terminal they show what the keys above do.
fn is_edit_key(key: &Keystroke) -> bool {
    let m = &key.modifiers;
    if m.control && !m.alt && !m.platform {
        return matches!(key.key.as_str(), "h" | "m" | "j" | "w");
    }
    !(m.control || m.alt || m.platform) && matches!(key.key.as_str(), "enter" | "backspace" | "delete")
}

/// The keys on screen, oldest first. Time is passed in, so expiry is a plain function of it.
#[derive(Debug, Default)]
pub struct KeyTape {
    labels: VecDeque<String>,
    last: Option<Instant>,
}

impl KeyTape {
    /// Adds a key. Keys that stayed for the full `duration` are gone first, so a key after a pause starts a new line.
    pub fn push(&mut self, label: String, now: Instant, duration: Duration) {
        if self.is_expired(now, duration) {
            self.labels.clear();
        }
        if self.labels.len() == MAX_KEYS {
            self.labels.pop_front();
        }
        self.labels.push_back(label);
        self.last = Some(now);
    }

    pub fn is_expired(&self, now: Instant, duration: Duration) -> bool {
        self.last.is_none_or(|last| now.saturating_duration_since(last) >= duration)
    }

    pub fn clear(&mut self) {
        self.labels.clear();
        self.last = None;
    }

    pub fn labels(&self) -> impl Iterator<Item = &str> {
        self.labels.iter().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }
}

/// The overlay: its own entity, so a key press redraws only this and never the editor.
pub struct KeystrokeOverlay {
    tape: KeyTape,
    /// Counts the keys shown, so a fade started for an older key is replaced by the one of the latest.
    generation: u64,
    fading: bool,
    timer: Option<Task<()>>,
}

impl KeystrokeOverlay {
    pub fn new() -> Self {
        Self { tape: KeyTape::default(), generation: 0, fading: false, timer: None }
    }

    /// Shows `label` for `duration` after the last key, the last part of it fading out.
    pub fn show(&mut self, label: String, duration: Duration, cx: &mut Context<Self>) {
        self.tape.push(label, Instant::now(), duration);
        self.generation += 1;
        self.fading = false;
        let hold = duration.saturating_sub(FADE);
        let generation = self.generation;
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(hold).await;
            this.update(cx, |this, cx| {
                this.fading = this.generation == generation;
                cx.notify();
            })
            .ok();
            cx.background_executor().timer(FADE).await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.tape.clear();
                    this.fading = false;
                    cx.notify();
                }
            })
            .ok();
        }));
        cx.notify();
    }

    /// Takes everything off the screen at once (the display was turned off).
    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        self.fading = false;
        self.tape.clear();
        cx.notify();
    }

    #[cfg(test)]
    pub fn labels(&self) -> Vec<String> {
        self.tape.labels().map(str::to_string).collect()
    }
}

impl Render for KeystrokeOverlay {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *palette(cx);
        if self.tape.is_empty() {
            return div().into_any_element();
        }
        let fg = ensure_contrast(p.text, p.text, &[p.surface_raised], KEY_CONTRAST);
        let keys = self.tape.labels().map(|label| {
            div()
                .px(px(theme::SPACE[4]))
                .py(px(theme::SPACE[2]))
                .rounded(px(theme::radius::MD))
                .bg(c(p.surface_raised))
                .border_1()
                .border_color(c(p.border))
                .text_color(c(fg))
                .text_size(px(text::LG.0))
                .child(label.to_string())
        });
        // No element with a handler, no hit box: the mouse goes through to what is below. The accessibility tree is built from
        // the workbench's own state and has no node for this, so a screen reader never reads it.
        let row = div().flex().flex_row().gap(px(theme::SPACE[3])).children(keys);
        let row = if self.fading && !crate::system_prefs::motion_reduced() {
            row.with_animation(("keystroke-fade", self.generation as usize), Animation::new(FADE), |d, t| d.opacity(1. - t)).into_any_element()
        } else {
            row.into_any_element()
        };
        div().absolute().bottom(px(BOTTOM_GAP)).left_0().right_0().flex().justify_center().child(row).into_any_element()
    }
}

/// The overlay as the workbench holds it.
pub fn new_overlay(cx: &mut gpui::App) -> Entity<KeystrokeOverlay> {
    cx.new(|_| KeystrokeOverlay::new())
}

#[cfg(test)]
#[path = "screencast_tests.rs"]
mod tests;
