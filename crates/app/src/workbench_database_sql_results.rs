//! Track script execution and navigate its completed result sets.

use futures::{channel::oneshot, future::Either};
use gpui::{ClickEvent, Context, Div, FocusHandle, KeyDownEvent, Stateful, Window, div, prelude::*, px};

use super::DatabasePage;
use crate::a11y_controls::{Control, control};
use crate::i18n::{t, tf};
use crate::ui::{Palette, c, icon, text};
use crate::workbench::Tooltip;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ScriptPhase {
    Processing,
    Running,
}

impl ScriptPhase {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Processing => t("Processing SQL script…"),
            Self::Running => t("Running SQL script…"),
        }
    }
}

pub(super) async fn wait_for_script<T>(task: gpui::Task<T>, started: oneshot::Receiver<()>, on_start: impl FnOnce()) -> T {
    futures::pin_mut!(task);
    // If completion is already available, publish it directly.
    match futures::future::select(task, started).await {
        Either::Left((result, _)) => result,
        Either::Right((signal, task)) => {
            if signal.is_ok() {
                on_start();
            }
            task.await
        }
    }
}

pub(super) struct Controls {
    previous: FocusHandle,
    next: FocusHandle,
}

#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub(super) active: usize,
    pub(super) count: usize,
    pub(super) enabled: bool,
}

#[derive(Clone, Copy)]
enum Direction {
    Previous,
    Next,
}

impl Direction {
    fn from_key(key: &str) -> Option<Self> {
        match key {
            "left" => Some(Self::Previous),
            "right" => Some(Self::Next),
            _ => None,
        }
    }
}

impl Selection {
    fn destination(self, direction: Direction) -> Option<usize> {
        if !self.enabled || self.active >= self.count {
            return None;
        }
        match direction {
            Direction::Previous => self.active.checked_sub(1),
            Direction::Next => (self.active + 1 < self.count).then_some(self.active + 1),
        }
    }
}

impl Controls {
    pub(super) fn new(cx: &Context<DatabasePage>) -> Self {
        Self { previous: cx.focus_handle(), next: cx.focus_handle() }
    }

    pub(super) fn render(
        &self,
        state: Selection,
        p: &Palette,
        cx: &mut Context<DatabasePage>,
        select: impl Fn(&mut DatabasePage, usize, &mut Window, &mut Context<DatabasePage>) + Copy + 'static,
    ) -> Option<Stateful<Div>> {
        if state.count < 2 || state.active >= state.count {
            return None;
        }
        let label = tf("Result {} of {}", &[&(state.active + 1), &state.count]);
        Some(
            div()
                .id("sql-results-selector")
                .debug_selector(|| "sql-results-selector".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .child(self.button(state, Direction::Previous, p, cx, select))
                .child(
                    div()
                        .id("sql-result-index")
                        .debug_selector(|| "sql-result-index".into())
                        .relative()
                        .text_size(px(text::XS.0))
                        .text_color(c(p.text_muted))
                        .child(control(Control::text(t("Database Manager"), "sql-result-index", accesskit::Role::Status, &label)))
                        .child(label),
                )
                .child(self.button(state, Direction::Next, p, cx, select))
                .on_key_down(cx.listener(move |page, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    if let Some(direction) = Direction::from_key(&event.keystroke.key) {
                        cx.stop_propagation();
                        if let Some(index) = state.destination(direction) {
                            select(page, index, window, cx);
                        }
                    }
                })),
        )
    }

    fn button(
        &self,
        state: Selection,
        direction: Direction,
        p: &Palette,
        cx: &mut Context<DatabasePage>,
        select: impl Fn(&mut DatabasePage, usize, &mut Window, &mut Context<DatabasePage>) + Copy + 'static,
    ) -> Stateful<Div> {
        let (id, label, arrow, focus) = match direction {
            Direction::Previous => ("sql-result-previous", t("Previous result"), "arrow-left", &self.previous),
            Direction::Next => ("sql-result-next", t("Next result"), "arrow-right", &self.next),
        };
        let destination = state.destination(direction);
        let mut semantic = Control::new(t("Database Manager"), id, accesskit::Role::Button, label).focus(focus.clone());
        semantic.disabled = destination.is_none();
        if let Some(index) = destination {
            semantic = semantic.on_entity(cx.entity().downgrade(), move |page, window, cx| select(page, index, window, cx));
        }
        div()
            .id(id)
            .debug_selector(move || id.into())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded(px(theme::radius::SM))
            .border_1()
            .border_color(c(p.border))
            .track_focus(&focus.clone().tab_stop(destination.is_some()))
            .focus(|button| button.border_color(c(p.accent)))
            .child(control(semantic))
            .child(icon(arrow, 14., if destination.is_some() { p.text } else { p.text_muted }))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(label.into())).into())
            .when_some(destination, |button, index| {
                button
                    .cursor_pointer()
                    .hover(|button| button.bg(c(p.surface_hover)))
                    .on_click(cx.listener(move |page, event: &ClickEvent, window, cx| {
                        if !event.is_keyboard() {
                            select(page, index, window, cx);
                        }
                    }))
                    .on_key_down(cx.listener(move |page, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            select(page, index, window, cx);
                        }
                    }))
            })
    }
}
