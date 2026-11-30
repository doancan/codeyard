//! Detail panel for a cell in the native Database Manager's retained preview.

use std::fmt::Write;

use database::{Cell, ExactCell};
use gpui::{AnyElement, Context, FocusHandle, Window, div, prelude::*, px};

use super::DatabasePage;
use crate::a11y_controls::{Control, click_on, said};
use crate::i18n::{t, tf};
use crate::ui::{self, c};
use theme::Palette;

const MAX_TEXT_DISPLAY: usize = 8_192;
const MAX_BINARY_DISPLAY: usize = 128;

pub(super) struct Inspection<'a> {
    pub(super) row: usize,
    pub(super) column: usize,
    pub(super) name: &'a str,
    pub(super) cell: &'a Cell,
    pub(super) exact: Option<ExactCell<'a>>,
}

impl Inspection<'_> {
    pub(super) fn copy_text(&self) -> Option<String> {
        if let Some((text, complete)) = self.text() {
            // A NUL terminates plain text on some clipboards, including CF_UNICODETEXT on Windows.
            let mut value = text.replace('\0', "␀");
            if !complete {
                value.push('…');
            }
            return Some(value);
        }
        if let Some((bytes, length)) = self.binary() {
            return Some(hex(bytes, length > bytes.len(), false));
        }
        (!matches!(self.cell, Cell::Null)).then(|| super::cell_text(self.cell))
    }

    fn copy_label(&self) -> Option<&str> {
        if let Some((text, complete)) = self.text() {
            return Some(if complete && !text.contains('\0') { t("Copy value") } else { t("Copy preview") });
        }
        if let Some((bytes, length)) = self.binary() {
            return Some(if bytes.len() == length { t("Copy hex") } else { t("Copy preview") });
        }
        (!matches!(self.cell, Cell::Null)).then(|| t("Copy value"))
    }

    fn text(&self) -> Option<(&str, bool)> {
        let Cell::Text { value, complete } = self.cell else { return None };
        match self.exact {
            Some(ExactCell::Text(exact)) => Some((exact, true)),
            _ => Some((value, *complete)),
        }
    }

    fn binary(&self) -> Option<(&[u8], usize)> {
        let Cell::Blob { prefix, length } = self.cell else { return None };
        match self.exact {
            Some(ExactCell::Blob(exact)) => Some((exact, exact.len())),
            _ => Some((prefix, *length)),
        }
    }

    fn kind(&self) -> &str {
        match self.cell {
            Cell::Null => t("SQL NULL"),
            Cell::Integer(_) => t("Integer"),
            Cell::Real(_) => t("Real number"),
            Cell::Text { .. } => t("Text"),
            Cell::Blob { .. } => t("Binary"),
        }
    }

    fn display(&self) -> (String, Option<&str>) {
        if let Some((value, complete)) = self.text() {
            if value.is_empty() && complete {
                return (t("Empty text").into(), None);
            }
            let (mut text, clipped, escaped) = visible(value, MAX_TEXT_DISPLAY, true);
            let guidance = if !complete {
                Some(t("Only a preview is available."))
            } else if value.contains('\0') {
                Some(t("Control characters are shown as markers."))
            } else if clipped {
                Some(t("Display shortened. Copy keeps the full value."))
            } else {
                escaped.then(|| t("Control characters are shown as markers."))
            };
            if !complete && !clipped {
                text.push('…');
            }
            return (text, guidance);
        }
        if let Some((bytes, length)) = self.binary() {
            if length == 0 {
                return (t("Empty binary value").into(), None);
            }
            let preview = &bytes[..bytes.len().min(MAX_BINARY_DISPLAY)];
            let guidance = if bytes.len() < length {
                Some(t("Only a preview is available."))
            } else {
                (preview.len() < length).then(|| t("Display shortened. Copy keeps the full value."))
            };
            return (hex(preview, preview.len() < length, true), guidance);
        }
        (if matches!(self.cell, Cell::Null) { t("SQL NULL").into() } else { super::cell_text(self.cell) }, None)
    }
}

pub(super) fn render(this: &DatabasePage, inspection: &Inspection<'_>, p: &Palette, cx: &mut Context<DatabasePage>) -> AnyElement {
    let title = t("Cell inspector");
    let name = visible(inspection.name, 96, false).0;
    let name = if name.is_empty() { "\"\"" } else { &name };
    let metadata = tf("Row {0} · Column {1} · {2}", &[&inspection.row.saturating_add(1), &inspection.column.saturating_add(1), &name]);
    let kind = inspection.kind();
    let (value, guidance) = inspection.display();
    let surface = t("Database Manager");
    let tagged = |id: &'static str, value: String, role| div().relative().child(said(surface, id, role, value.clone())).child(value);
    div()
        .id("sqlite-inspector")
        .debug_selector(|| "sqlite-inspector".into())
        .h(px(190.))
        .max_h(gpui::relative(0.55))
        .min_h_0()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(5.))
        .border_t_1()
        .border_color(c(p.border))
        .bg(c(p.surface))
        .px(px(9.))
        .py(px(6.))
        .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                this.close_inspection(window, cx);
            }
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().flex_1().min_w_0().child(tagged("sqlite-inspector-title", title.into(), accesskit::Role::Heading).truncate()))
                .children(
                    inspection
                        .copy_label()
                        .map(|label| button("sqlite-inspector-copy", label, &this.inspection_copy_focus, p, cx, |this, _, cx| this.copy_inspected_cell(cx))),
                )
                .child(button("sqlite-inspector-close", t("Close inspector"), &this.inspection_close_focus, p, cx, DatabasePage::close_inspection)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .text_color(c(p.text_muted))
                .text_size(px(ui::text::XS.0))
                .child(tagged("sqlite-inspector-location", metadata, accesskit::Role::Label))
                .children((!matches!(inspection.cell, Cell::Null)).then(|| tagged("sqlite-inspector-kind", kind.into(), accesskit::Role::Label))),
        )
        .child(
            div()
                .id(gpui::SharedString::from(format!("sqlite-cell-inspector-value-{}-{}", inspection.row, inspection.column)))
                .debug_selector(|| "sqlite-inspector-value".into())
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .font_family(ui::MONO_FONT)
                .whitespace_normal()
                .p(px(6.))
                .bg(c(p.bg))
                .child(tagged("sqlite-inspector-document", value, accesskit::Role::Document)),
        )
        .children(guidance.map(|guidance| tagged("sqlite-inspector-guidance", guidance.into(), accesskit::Role::Label).text_color(c(p.text_muted))))
        .into_any_element()
}

fn button(
    id: &'static str,
    title: &str,
    focus: &FocusHandle,
    p: &Palette,
    cx: &mut Context<DatabasePage>,
    activate: fn(&mut DatabasePage, &mut Window, &mut Context<DatabasePage>),
) -> AnyElement {
    let semantic = Control::new(t("Database Manager"), id, accesskit::Role::Button, title).focus(focus.clone());
    click_on(
        div()
            .id(id)
            .debug_selector(move || id.into())
            .track_focus(&focus.clone().tab_stop(true))
            .h(px(26.))
            .px(px(8.))
            .flex()
            .flex_none()
            .items_center()
            .border_1()
            .border_color(c(p.border))
            .focus(|element| element.border_color(c(p.accent)))
            .rounded(px(theme::radius::SM))
            .hover(|element| element.bg(c(p.surface_hover)))
            .cursor_pointer()
            .child(title.to_owned()),
        semantic,
        cx,
        move |page, event, window, cx| {
            if !event.is_keyboard() {
                activate(page, window, cx);
            }
        },
    )
    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
            cx.stop_propagation();
            activate(this, window, cx);
        }
    }))
    .into_any_element()
}

fn hex(bytes: &[u8], truncated: bool, multiline: bool) -> String {
    let mut text = String::from("0x");
    for (index, byte) in bytes.iter().enumerate() {
        if multiline && index > 0 && index % 16 == 0 {
            text.push('\n');
        }
        let _ = write!(text, "{byte:02x}");
    }
    if truncated {
        text.push('…');
    }
    text
}

fn visible(text: &str, limit: usize, multiline: bool) -> (String, bool, bool) {
    let mut chars = text.chars();
    let mut escaped = false;
    let mut value: String = chars
        .by_ref()
        .take(limit)
        .map(|ch| match ch {
            '\t' | '\n' if multiline => ch,
            ch if ext_manifest::is_deceptive(ch) || matches!(ch, '\u{2028}' | '\u{2029}') => {
                escaped = true;
                match ch {
                    '\0' => '␀',
                    '\r' => '␍',
                    _ => '�',
                }
            }
            ch => ch,
        })
        .collect();
    let clipped = chars.next().is_some();
    if clipped {
        value.push('…');
    }
    (value, clipped, escaped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspection<'a>(cell: &'a Cell, exact: Option<ExactCell<'a>>) -> Inspection<'a> {
        Inspection { row: 0, column: 0, name: "payload", cell, exact }
    }

    #[test]
    fn inspector_preserves_exact_or_marks_preview_text_and_null() {
        let cell = Cell::Text { value: "first line".into(), complete: false };
        assert_eq!(inspection(&cell, None).copy_text().as_deref(), Some("first line…"));
        let exact = "a\r\nb\tc";
        assert_eq!(inspection(&cell, Some(ExactCell::Text(exact))).copy_text().as_deref(), Some(exact));
        assert_eq!(inspection(&cell, Some(ExactCell::Text("a\0b"))).copy_text().as_deref(), Some("a␀b"));
        assert_eq!(inspection(&cell, Some(ExactCell::Text(""))).copy_text().as_deref(), Some(""));
        assert!(inspection(&Cell::Null, None).copy_text().is_none());
        assert_eq!(visible("a\nb\r\u{202e}", 10, true), ("a\nb␍�".into(), false, true));
    }

    #[test]
    fn inspector_copy_hex_uses_exact_bytes_when_available() {
        let cell = Cell::Blob { prefix: vec![0, 1], length: 3 };
        assert_eq!(inspection(&cell, None).copy_text().as_deref(), Some("0x0001…"));
        assert_eq!(inspection(&cell, Some(ExactCell::Blob(&[0, 1, 255]))).copy_text().as_deref(), Some("0x0001ff"));
        assert_eq!(hex(&[0; 17], false, true), format!("0x{}\n00", "00".repeat(16)));
    }
}
