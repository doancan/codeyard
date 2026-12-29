//! Editor: dragging the selected text to another place, in this editor or another one of the window
//! (`editor.dragAndDrop`). A press on a selection waits: a small movement starts the drag, a release places the caret.
//!
//! There is one pointer, so the drag is kept once for the app and not in an editor. The window ends it (`watch`), because the
//! editor it began in may be hidden meanwhile; the editor under the pointer shows where the text would go and takes it. The
//! text is taken from the source only after the target has it, and only if the source still reads as it did when the drag
//! began.

use gpui::{BorrowAppContext, CursorStyle, EntityId, WeakEntity};

use super::*;

/// The pointer moves this far before a press on a selection becomes a drag.
const START_DISTANCE: f64 = 4.;
/// How often the view under a resting pointer scrolls at its top or bottom edge.
const SCROLL_EVERY: std::time::Duration = std::time::Duration::from_millis(60);
/// Lengths of the strokes and gaps of the drop mark, and its width.
const MARK_DASH: (f32, f32, f32) = (3., 2., 2.);

/// The left button is down on selected text.
pub(super) enum TextPress {
    /// Not moved yet: a release places the caret at `at` in the view that was pressed. (Every view of the file hears of
    /// the pointer, whichever was pressed.)
    Waiting { slot: usize, from: Point<Pixels>, at: usize, range: Range<usize> },
    /// It became a drag (which may have been cancelled since).
    Dragging,
}

/// The text being dragged.
struct TextDrag {
    source: WeakEntity<EditorView>,
    /// The view it began in: undoing a move brings the selection back there.
    slot: usize,
    range: Range<usize>,
    text: String,
    /// The source's version when the drag began.
    version: u64,
    /// The view under the pointer.
    over: Option<Over>,
    /// Escape and leaving the window end the drag.
    _cancel: [gpui::Subscription; 2],
}

struct Over {
    editor: EntityId,
    slot: usize,
    pointer: Point<Pixels>,
}

/// The drag that is on, if any.
#[derive(Default)]
struct Current(Option<TextDrag>);

impl gpui::Global for Current {}

fn current(cx: &App) -> Option<&TextDrag> {
    cx.try_global::<Current>()?.0.as_ref()
}

/// Ends the drag; whoever drew something for it draws again.
fn end(cx: &mut App) -> Option<TextDrag> {
    current(cx)?;
    let drag = cx.update_global::<Current, _>(|current, _| current.0.take())?;
    cx.notify(drag.source.entity_id());
    if let Some(over) = &drag.over {
        cx.notify(over.editor);
    }
    Some(drag)
}

/// Whether the text is copied instead of moved: ⌥ on macOS, Ctrl elsewhere, as in other programs of the system.
fn copies(modifiers: gpui::Modifiers) -> bool {
    if cfg!(target_os = "macos") { modifiers.alt } else { modifiers.control }
}

impl TextDrag {
    /// The source has not changed since the drag began.
    fn is_current(&self, source: &EditorView) -> bool {
        source.buffer.version() == self.version && source.buffer.text_range(self.range.clone()) == self.text
    }
}

impl EditorView {
    /// A single click without a modifier: over selected text it waits for a movement. `false`: an ordinary click.
    pub(super) fn press_on_selection(&mut self, ev: &MouseDownEvent, at: usize, cx: &mut Context<Self>) -> bool {
        self.text_press = None;
        if ev.click_count != 1 || ev.modifiers.shift || !cx.global::<Settings>().drag_and_drop {
            return false;
        }
        let Some(char) = self.char_under(ev.position) else { return false };
        let Some(range) = self.buffer.selections().into_iter().find(|r| r.contains(&char)) else { return false };
        self.text_press = Some(TextPress::Waiting { slot: self.slot, from: ev.position, at, range });
        cx.notify();
        true
    }

    /// The character the pointer is on; `None` beside the text, where a press starts a new selection.
    fn char_under(&self, at: Point<Pixels>) -> Option<usize> {
        let line = self.visible.iter().find(|v| at.y >= v.bounds.top() && at.y < v.bounds.bottom())?;
        let x = at.x - line.text_left;
        let byte = line.layout.index_for_x(x).filter(|b| x >= px(0.) && *b < line.text.len())?;
        Some(line.start + line.text[..byte].chars().count())
    }

    /// The pointer moved since the press on selected text (anywhere in the window). `false`: there is no such press.
    pub(super) fn text_press_moved(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(press) = &self.text_press else { return false };
        if ev.pressed_button != Some(MouseButton::Left) {
            // The release was not seen (it happened over another program).
            self.text_press = None;
            return true;
        }
        if let TextPress::Waiting { slot, from, range, .. } = press
            && (ev.position - *from).magnitude() > START_DISTANCE
        {
            let (slot, range, before) = (*slot, range.clone(), self.slot);
            self.text_press = Some(TextPress::Dragging);
            self.enter(slot);
            // An edit in the meantime (a formatter, an extension) may have moved the selection: nothing to drag then.
            if self.buffer.selections().contains(&range) {
                self.start_text_drag(range, window, cx);
            }
            self.enter(before);
        }
        true
    }

    fn start_text_drag(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        (self.hover, self.completion) = (None, None);
        let escape = cx.intercept_keystrokes(|ev, _, cx| {
            if ev.keystroke.key == "escape" {
                end(cx);
                cx.stop_propagation();
            }
        });
        let left = cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                end(cx);
            }
        });
        let drag = TextDrag {
            source: cx.weak_entity(),
            slot: self.slot,
            text: self.buffer.text_range(range.clone()),
            range,
            version: self.buffer.version(),
            over: None,
            _cancel: [escape, left],
        };
        cx.default_global::<Current>().0 = Some(drag);
        cx.notify();
    }

    /// The pointer moves over this view. `false`: no text is being dragged.
    pub(super) fn text_dragged_over(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) -> bool {
        if current(cx).is_none() {
            return false;
        }
        let over = Over { editor: cx.entity_id(), slot: self.slot, pointer: ev.position };
        cx.update_global::<Current, _>(|current, _| {
            if let Some(drag) = &mut current.0 {
                drag.over = Some(over);
            }
        });
        if self.drop_scroll(ev.position) != 0 {
            self.scroll_under_drag(cx);
        }
        cx.notify();
        true
    }

    /// Where the dragged text would go from `pointer`; `None`: a drop there changes nothing.
    fn drop_index(&self, drag: &TextDrag, own: bool, pointer: Point<Pixels>, copy: bool) -> Option<usize> {
        let at = self.index_for_position(pointer)?;
        let inside = drag.range.start < at && at < drag.range.end;
        let at_edge = at == drag.range.start || at == drag.range.end;
        // A copy may go right before or after the text; in the middle of it, both would only garble it.
        (!own || !(inside || at_edge && !copy)).then_some(at)
    }

    /// Rows to scroll while the pointer rests there: one up or down in the first and the last row of the view.
    fn drop_scroll(&self, pointer: Point<Pixels>) -> isize {
        let row = self.visible.first().map_or(px(0.), |v| v.bounds.size.height);
        let y = pointer.y - self.surface_origin.y;
        if self.surface_h < row * 3. {
            0 // Every place would be an edge.
        } else if y < row {
            -1
        } else if y > self.surface_h - row {
            1
        } else {
            0
        }
    }

    fn scroll_under_drag(&mut self, cx: &mut Context<Self>) {
        if self.autoscroll_task.is_some() {
            return;
        }
        self.autoscroll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SCROLL_EVERY).await;
                if !this.update(cx, |e, cx| e.scroll_step_under_drag(cx)).unwrap_or(false) {
                    break;
                }
            }
            this.update(cx, |e, _| e.autoscroll_task = None).ok();
        }));
    }

    fn scroll_step_under_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let me = cx.entity_id();
        let over = current(cx).and_then(|d| d.over.as_ref()).filter(|o| o.editor == me).map(|o| (o.slot, o.pointer));
        let Some((slot, pointer)) = over else { return false };
        let before = self.slot;
        self.enter(slot);
        let rows = self.drop_scroll(pointer);
        if rows != 0 {
            self.scroll_rows(rows, cx);
        }
        self.enter(before);
        rows != 0
    }

    /// The button came up over this view: the dragged text goes here.
    pub(super) fn drop_text(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = end(cx) else { return };
        let (own, copy) = (drag.source.entity_id() == cx.entity_id(), copies(ev.modifiers));
        let Some(at) = self.drop_index(&drag, own, ev.position, copy) else { return };
        let Some(source) = drag.source.upgrade() else { return };
        if !(if own { drag.is_current(self) } else { drag.is_current(source.read(cx)) }) {
            return;
        }
        if own && !copy {
            self.buffer.move_text(drag.range.clone(), at);
        } else {
            self.buffer.insert_selected(at, &drag.text);
        }
        self.marked = None;
        self.after_edit(cx);
        window.focus(&self.focus_handle);
        cx.emit(EditorEvent::Changed);
        cx.notify();
        if !own && !copy {
            source.update(cx, |source, cx| {
                let before = source.slot;
                source.enter(drag.slot);
                source.buffer.apply_edits(vec![(drag.range, String::new())]);
                source.after_edit(cx);
                source.enter(before);
                cx.emit(EditorEvent::Changed);
                cx.notify();
            });
        }
    }

    /// The button came up, wherever that was: a press without a movement places the caret.
    pub(super) fn release_text_press(&mut self, cx: &mut Context<Self>) {
        match self.text_press.take() {
            Some(TextPress::Waiting { slot, at, .. }) => {
                let before = self.slot;
                self.enter(slot);
                self.buffer.set_cursor(at, false);
                self.marked = None;
                self.enter(before);
                cx.emit(EditorEvent::Changed);
                cx.notify();
            }
            Some(TextPress::Dragging) | None => {}
        }
    }
}

/// Part of every window that shows editors: ends a drag whose button is up, whether or not its source is still on screen. A
/// drag left behind would drop its text at the next click.
pub fn watch() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|ev: &MouseMoveEvent, phase, _, cx| {
                if phase != gpui::DispatchPhase::Capture || current(cx).is_none() {
                    return;
                }
                if ev.pressed_button != Some(MouseButton::Left) {
                    end(cx);
                } else if let Some(over) = cx.update_global::<Current, _>(|current, _| current.0.as_mut()?.over.take()) {
                    // The view that was under the pointer is forgotten; the one that is there now says so afterwards.
                    cx.notify(over.editor);
                }
            });
            window.on_mouse_event(|_: &MouseDownEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    end(cx);
                }
            });
            window.on_mouse_event(|ev: &MouseUpEvent, phase, _, cx| {
                // The view under the pointer takes the text on this same release: the drag ends after it.
                if phase == gpui::DispatchPhase::Capture && ev.button == MouseButton::Left {
                    cx.defer(|cx| drop(end(cx)));
                }
            });
            window.on_mouse_event(|_: &gpui::MouseExitEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    end(cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// Painted over a view: the mark where the text would go, and for the view the drag began in the shape of the pointer.
pub(super) fn paint(editor: &Entity<EditorView>, window: &mut Window, cx: &mut App) {
    let e = editor.read(cx);
    let source = e.text_press.is_some().then(|| editor.entity_id());
    let Some(drag) = current(cx) else { return };
    let own = drag.source.entity_id() == editor.entity_id();
    let copy = copies(window.modifiers());
    let over = drag.over.as_ref().filter(|o| o.editor == editor.entity_id() && o.slot == e.slot);
    let mark = over.and_then(|o| e.drop_index(drag, own, o.pointer, copy)).and_then(|at| e.screen_pos(at)).map(|(line, x)| (line.bounds, x));
    let color = c(palette(cx).text);
    if own && source.is_some() {
        window.set_window_cursor_style(match (&drag.over, copy) {
            (None, _) => CursorStyle::OperationNotAllowed,
            (Some(_), true) => CursorStyle::DragCopy,
            (Some(_), false) => CursorStyle::Arrow,
        });
    }
    if drag.over.is_some() {
        // Pressing or releasing the copy key changes the pointer and the mark without a movement.
        let ids = [drag.source.entity_id(), editor.entity_id()];
        window.on_modifiers_changed(move |_, _, cx| ids.iter().for_each(|id| cx.notify(*id)));
    }
    if let Some((line, x)) = mark {
        let (stroke, gap, width) = MARK_DASH;
        window.with_content_mask(Some(gpui::ContentMask { bounds: line }), |window| {
            let mut y = line.top();
            while y < line.bottom() {
                let height = px(stroke).min(line.bottom() - y);
                window.paint_quad(fill(Bounds::new(point(x.max(line.left()), y), size(px(width), height)), color));
                y += px(stroke + gap);
            }
        });
    }
}

#[cfg(test)]
#[path = "editor_text_drag_tests.rs"]
mod tests;
