//! Per-group editor elements retain independent view state through layout, paint and input.

use super::*;

/// Element that paints the editor with a given view (one per group).
pub struct SlotView {
    editor: Entity<EditorView>,
    slot: usize,
}

pub fn slot_view(editor: Entity<EditorView>, slot: usize) -> SlotView {
    SlotView { editor, slot }
}

impl SlotView {
    /// While `f` runs the editor is in this view; afterwards it returns to its old view.
    fn within<R>(&self, cx: &mut App, f: impl FnOnce(&mut App) -> R) -> R {
        let slot = self.slot;
        let prev = self.editor.update(cx, |e, _| {
            let prev = e.slot;
            e.enter(slot);
            prev
        });
        let r = f(cx);
        self.editor.update(cx, |e, _| e.enter(prev));
        r
    }
}

// Switching between, opening and closing the per-group views of one editor.
impl EditorView {
    /// Switch to the `slot` view (does nothing if it isn't open).
    pub(super) fn enter(&mut self, slot: usize) {
        if slot == self.slot {
            return;
        }
        let Some(mut v) = self.parked.get_mut(slot).and_then(Option::take) else { return };
        self.swap_view(&mut v);
        self.buffer.switch_selections(self.slot, slot);
        self.parked[self.slot] = Some(v);
        self.slot = slot;
        RENDER_SLOT.with(|s| s.set(slot));
    }

    // --- Line wrapping and folding ---

    /// Platform text input goes to the focused view.
    pub(super) fn enter_focused(&mut self, window: &Window) {
        if let Some(slot) =
            (0..self.parked.len()).find(|&s| self.parked[s].as_ref().is_some_and(|v| v.focus_handle.as_ref().is_some_and(|f| f.is_focused(window))))
        {
            self.enter(slot);
        }
    }

    /// Workbench: this view belongs to the focused group (calls from outside go to it).
    pub fn set_home(&mut self, slot: usize) {
        self.enter(slot);
    }

    pub fn has_slot(&self, slot: usize) -> bool {
        self.slot == slot || self.parked.get(slot).is_some_and(Option::is_some)
    }

    /// The keyboard focus of the `slot` view (a window of its own focuses its view, not the group's).
    pub fn slot_focus(&self, slot: usize) -> Option<FocusHandle> {
        if slot == self.slot { Some(self.focus_handle.clone()) } else { self.parked.get(slot)?.as_ref()?.focus_handle.clone() }
    }

    /// Opened in another group or a window of its own: that view (cursor and scroll same as the current one).
    pub fn open_slot(&mut self, slot: usize, cx: &mut Context<Self>) {
        if self.has_slot(slot) || slot >= crate::editor_layout::MAX_VIEW_SLOTS {
            return;
        }
        self.parked.resize_with(self.parked.len().max(slot + 1), || None);
        let line = self.buffer.char_to_line(self.buffer.cursor());
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item(line, ScrollStrategy::Center);
        // Folds are per view: the new view starts with the current view's folds.
        let folds = self.buffer.marks(FOLD_MARKS + self.slot).to_vec();
        self.buffer.set_marks(FOLD_MARKS + slot, folds);
        self.parked[slot] =
            Some(ViewState { focus_handle: Some(cx.focus_handle()), scroll, hscroll: self.hscroll, text_width: self.text_width, ..Default::default() });
    }

    /// A group closed this tab; the editor lives on in the other group.
    pub fn close_slot(&mut self, slot: usize) {
        if !self.has_slot(slot) {
            return;
        }
        self.buffer.set_marks(FIND_SCOPE_MARKS + slot, Vec::new());
        if self.slot == slot {
            let Some(other) = (0..self.parked.len()).find(|&s| s != slot && self.parked[s].is_some()) else { return };
            self.enter(other);
        }
        self.parked[slot] = None;
        self.buffer.forget_selections(slot);
        self.buffer.set_marks(FOLD_MARKS + slot, Vec::new());
    }
}

impl IntoElement for SlotView {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for SlotView {
    type RequestLayoutState = gpui::AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, gpui::AnyElement) {
        let editor = self.editor.clone();
        let slot = self.slot;
        let mut el = self.within(cx, |cx| {
            editor.update(cx, |e, cx| {
                e.enter(slot);
                e.render(window, cx).into_any_element()
            })
        });
        let id = self.within(cx, |cx| el.request_layout(window, cx));
        (id, el)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        el: &mut gpui::AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        let hidden = bounds.size.width < px(320.);
        let changed = self.within(cx, |cx| self.editor.update(cx, |e, _| std::mem::replace(&mut e.minimap_hidden, hidden) != hidden));
        if changed {
            let editor = self.editor.downgrade();
            window.defer(cx, move |_, cx| {
                editor.update(cx, |_, cx| cx.notify()).ok();
            });
        }
        self.within(cx, |cx| el.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        el: &mut gpui::AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        #[cfg(test)]
        SLOT_PAINTS.with(|counts| *counts.borrow_mut().entry((self.editor.entity_id(), self.slot)).or_default() += 1);
        self.within(cx, |cx| el.paint(window, cx));
    }
}
