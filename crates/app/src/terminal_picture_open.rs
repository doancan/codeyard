//! Opening a picture: one drawn smaller than it is shows in full over the window after a click. Not in a full-screen program,
//! where a click is part of its own screen.

use gpui::AnyElement;

use super::*;

/// Space between an open picture and the window's edges.
const MARGIN: f32 = 32.;

/// Cells on screen that show a picture smaller than it is.
#[derive(Clone, Copy)]
pub(super) struct Openable {
    /// Its serial (`Pictures::opened`).
    pub picture: u64,
    pub rows: (usize, usize),
    pub cols: (usize, usize),
}

#[derive(Default)]
pub(super) struct Opening {
    /// As last drawn.
    openable: Vec<Openable>,
    /// The mouse button went down on this one.
    pressed: Option<u64>,
    hovered: bool,
    open: Option<u64>,
}

impl TerminalView {
    /// What the frame about to be drawn has to open.
    pub(super) fn set_openable(&mut self, drawing: &picture_paint::Drawing) {
        let full_screen = self.term.mode().contains(TermMode::ALT_SCREEN);
        self.opening.openable = if full_screen { Vec::new() } else { drawing.openable() };
    }

    fn picture_at(&self, pos: Point<Pixels>) -> Option<u64> {
        let (origin, cell_w) = self.grid;
        let (row, col) = ((pos.y - origin.y) / self.line_h(), (pos.x - origin.x) / cell_w);
        let within = |at: f32, (from, to): (usize, usize)| at >= from as f32 && at < to as f32;
        self.opening.openable.iter().find(|o| within(row, o.rows) && within(col, o.cols)).map(|o| o.picture)
    }

    pub(super) fn over_picture(&self) -> bool {
        self.opening.hovered && !self.opening.openable.is_empty()
    }

    pub(super) fn hover_picture(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let over = self.picture_at(pos).is_some();
        if std::mem::replace(&mut self.opening.hovered, over) != over {
            cx.notify();
        }
    }

    pub(super) fn press_picture(&mut self, ev: &MouseDownEvent) {
        let plain = ev.click_count == 1 && !ev.modifiers.modified();
        self.opening.pressed = if plain { self.picture_at(ev.position) } else { None };
    }

    /// The button came up and nothing was selected: a click.
    pub(super) fn click_picture(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let pressed = self.opening.pressed.take();
        if pressed.is_some() && pressed == self.picture_at(pos) {
            self.opening.open = pressed;
            cx.notify();
        }
    }

    /// Whether there was an open picture to close.
    pub(super) fn close_picture(&mut self, cx: &mut Context<Self>) -> bool {
        // One whose picture is gone is not shown any more: Escape is the program's again.
        let shown = self.opening.open.take().is_some_and(|serial| self.pictures.opened(serial).is_some());
        if shown {
            cx.notify();
        }
        shown
    }

    /// The open picture over the whole window: a pixel is a pixel, unless it has to shrink to fit.
    pub(super) fn open_picture(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (image, (width, height)) = self.pictures.opened(self.opening.open?)?;
        let view = window.viewport_size();
        let (w, h) = (width as f32 / window.scale_factor(), height as f32 / window.scale_factor());
        let fit = ((view.width / px(1.) - MARGIN * 2.) / w).min((view.height / px(1.) - MARGIN * 2.) / h).clamp(0.01, 1.);
        let backdrop = div()
            .id("terminal-picture")
            .debug_selector(|| "terminal-picture".into())
            .occlude()
            .w(view.width)
            .h(view.height)
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::ui::ca(0x000000, 0.75))
            .cursor(gpui::CursorStyle::PointingHand)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.close_picture(cx);
            }))
            .child(gpui::img(gpui::ImageSource::Render(image)).w(px(w * fit)).h(px(h * fit)));
        Some(gpui::deferred(gpui::anchored().position(Point::default()).child(backdrop)).with_priority(1).into_any_element())
    }

    #[cfg(test)]
    pub(super) fn openable_pictures(&self) -> usize {
        self.opening.openable.len()
    }

    #[cfg(test)]
    pub(super) fn open_picture_size(&self) -> Option<(u32, u32)> {
        self.pictures.opened(self.opening.open?).map(|(_, size)| size)
    }
}
