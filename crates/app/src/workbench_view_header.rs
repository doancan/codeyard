//! Workbench: what the side bar views' headers share when the side bar is narrow. The quick buttons sit in a row that gives
//! way from the end (a button that does not fit wraps out of sight, whole, instead of being cut at the edge), and a "…" menu
//! after them holds every one of the header's actions, so nothing is out of reach at any width.

use gpui::{App, Context, Window, div, px};

use super::*;

/// What a header's button (and its line in the "…" menu) does.
pub(super) type HeaderRun = fn(&mut Workbench, &mut Window, &mut Context<Workbench>);

/// A line of a header's "…" menu.
pub(super) struct HeaderEntry {
    label: &'static str,
    run: HeaderRun,
    /// `Some(on)`: a toggle, shown with a check mark.
    checked: Option<bool>,
    /// The action whose key binding the line shows, when the entry has one.
    shortcut: Option<&'static dyn gpui::Action>,
    separator: bool,
}

impl HeaderEntry {
    pub(super) fn new(label: &'static str, run: HeaderRun) -> Self {
        Self { label, run, checked: None, shortcut: None, separator: false }
    }

    pub(super) fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }

    pub(super) fn shortcut(mut self, action: &'static dyn gpui::Action) -> Self {
        self.shortcut = Some(action);
        self
    }

    /// A divider above this line.
    pub(super) fn separator(mut self) -> Self {
        self.separator = true;
        self
    }
}

/// The row of a header's quick buttons: the last ones give way first, wrapping to a second line that is clipped away.
pub(super) fn quick_buttons(selector: &'static str) -> gpui::Div {
    div().debug_selector(move || selector.into()).flex_shrink().min_w_0().h(px(22.)).flex().flex_wrap().gap(px(theme::SPACE[1])).overflow_hidden()
}

/// A header title that keeps its whole width: the quick buttons give way before it.
pub(super) fn whole_title(title: &'static str) -> gpui::Div {
    div().flex_none().whitespace_nowrap().child(crate::i18n::heading(title))
}

/// A header title that gives way to the header's buttons, cut with an ellipsis.
pub(super) fn yielding_title(title: &'static str) -> gpui::Div {
    div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(crate::i18n::heading(title))
}

impl Workbench {
    /// The "…" button of a header on `surface` (as assistive technology names it): `entries` is read when the menu opens, so
    /// it shows the state of that moment.
    pub(super) fn header_more_button(
        &self,
        surface: &'static str,
        key: &'static str,
        entries: fn(&Workbench, &App) -> Vec<HeaderEntry>,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        ui::icon_button(key, "ellipsis", crate::i18n::t("More Actions…"), p)
            .relative()
            .child(self.ctl(crate::i18n::t(surface), key, crate::i18n::t("More Actions…"), cx, move |this, w, cx| {
                this.show_header_menu(surface, key, entries, None, w, cx)
            }))
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, w, cx| {
                let pointer = (!ev.is_keyboard()).then(|| ev.position());
                this.show_header_menu(surface, key, entries, pointer, w, cx)
            }))
    }

    /// A header's "…" menu at the pointer or, from the keyboard, under its button.
    fn show_header_menu(
        &mut self,
        surface: &'static str,
        key: &'static str,
        entries: fn(&Workbench, &App) -> Vec<HeaderEntry>,
        pointer: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::menu::MenuItem;
        let at = pointer.or_else(|| crate::a11y_controls::bounds_of(cx, window, surface, key).map(|b| b.bottom_left())).unwrap_or_default();
        let shortcut = |a: &dyn gpui::Action| Command { label: String::new(), run: Run::Action(a.boxed_clone()) }.shortcut(cx);
        let (items, commands): (Vec<MenuItem>, Vec<MenuCmd>) = entries(self, cx)
            .into_iter()
            .map(|e| {
                let mut item = MenuItem::new(e.label).shortcut(e.shortcut.and_then(shortcut));
                if let Some(on) = e.checked {
                    item = item.checked(on);
                }
                (if e.separator { item.separator() } else { item }, MenuCmd::Run(e.run))
            })
            .unzip();
        let target = MenuTarget { path: String::new(), is_dir: false, tab: None };
        self.show_menu(items, commands, Vec::new(), target, at, window, cx);
    }
}
