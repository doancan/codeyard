//! Workbench: the Explorer's header. Its buttons give way from the end in a narrow side bar and its "…" menu holds them all
//! (`view_header_glue`).

use gpui::{App, Context, px};

use super::view_header_glue::{HeaderEntry, HeaderRun, quick_buttons, whole_title};
use super::*;

/// The surface the header's buttons are reported under to assistive technology.
const SURFACE: &str = "Explorer";

/// The header's buttons, in the order they show (the last ones give way first): element id, glyph, hint and what it does.
fn buttons() -> [(&'static str, &'static str, &'static str, HeaderRun); 6] {
    let t = crate::i18n::t;
    [
        ("exp-new-file", "file-plus", t("New File… (⌘N)"), |this, w, cx| this.new_file(&NewFile, w, cx)),
        ("exp-new-folder", "folder-plus", t("New Folder…"), |this, w, cx| this.new_folder(w, cx)),
        ("exp-filter", "list-filter", t("Filter Files…"), |this, w, cx| this.roots.primary.update(cx, |t, cx| t.toggle_filter(w, cx))),
        ("exp-refresh", "refresh-cw", t("Refresh Explorer"), |this, _, cx| this.refresh_explorer(cx)),
        ("exp-expand", "chevrons-up-down", t("Expand Folders (the selected one, or the open file's folders)"), |this, _, cx| {
            this.roots.primary.update(cx, |t, cx| t.expand_selected_recursive(cx))
        }),
        ("exp-collapse", "square-minus", t("Collapse Folders"), |this, _, cx| this.roots.primary.update(cx, |t, cx| t.collapse_all(cx))),
    ]
}

impl Workbench {
    pub(super) fn explorer_header(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let quick = buttons().into_iter().fold(quick_buttons("explorer-header-tools"), |row, (id, glyph, hint, run)| {
            row.child(
                ui::icon_button(id, glyph, hint, p)
                    .relative()
                    .child(self.ctl(crate::i18n::t(SURFACE), id, hint, cx, run))
                    .on_click(cx.listener(move |this, _, w, cx| run(this, w, cx))),
            )
        });
        ui::pane_header(p)
            .debug_selector(|| "explorer-header".into())
            .gap(px(theme::SPACE[1]))
            .pl(px(theme::SPACE[6]))
            .pr(px(theme::SPACE[3]))
            .text_size(px(text::SM.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(c(p.text))
            .child(whole_title(crate::i18n::t(SURFACE)))
            .child(quick.ml_auto())
            .child(self.header_more_button(SURFACE, "exp-more", Self::explorer_menu, p, cx))
    }

    /// The Explorer "…" menu: the header's buttons, named as the menu bar names them.
    fn explorer_menu(&self, _: &App) -> Vec<HeaderEntry> {
        let t = crate::i18n::t;
        let [new_file, new_folder, filter, refresh, expand, collapse] = buttons().map(|(_, _, _, run)| run);
        vec![
            HeaderEntry::new(t("New File…"), new_file).shortcut(&NewFile),
            HeaderEntry::new(t("New Folder…"), new_folder).shortcut(&NewFolder),
            HeaderEntry::new(t("Filter Files…"), filter).shortcut(&crate::tree::ToggleFilter).separator(),
            HeaderEntry::new(t("Refresh Explorer"), refresh).shortcut(&RefreshExplorer),
            HeaderEntry::new(t("Expand Folders"), expand).separator(),
            HeaderEntry::new(t("Collapse Folders"), collapse).shortcut(&CollapseFolders),
        ]
    }
}
