//! Hiding status bar entries from the bar's context menu: remembered in the settings file, shown again from the same menu
//! or the palette, and left out of what screen readers hear.

use gpui::{Entity, MouseButton, TestAppContext, VisualTestContext};

use super::Workbench;
use crate::qa_workbench_tests::{fresh, open, open_in, setup_with_config};

fn run(wb: &Entity<Workbench>, command: &str, cx: &mut VisualTestContext) {
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test(command, window, cx));
    cx.run_until_parked();
}

/// What a screen reader hears from the status bar.
fn status(wb: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    wb.update_in(cx, |wb, window, cx| wb.a11y_snapshot(window, cx)).status
}

fn right_click_status_bar(cx: &mut VisualTestContext) {
    let at = cx.debug_bounds("status-notice-area").expect("the status bar").center();
    cx.simulate_mouse_down(at, MouseButton::Right, gpui::Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Right, gpui::Modifiers::none());
    cx.run_until_parked();
}

fn checked(wb: &Entity<Workbench>, label: &str, cx: &mut VisualTestContext) -> Option<bool> {
    wb.read_with(cx, |wb, cx| wb.menu_checked_for_test(label, cx))
}

fn select(wb: &Entity<Workbench>, label: &str, cx: &mut VisualTestContext) {
    wb.update(cx, |wb, cx| wb.select_menu_for_test(label, cx));
    cx.run_until_parked();
}

/// Right-click the bar, untick "Cursor Position": the entry goes away, the settings file keeps its comment and gains
/// `workbench.statusBar.hidden`, and the same menu (or the palette) brings it back.
#[gpui::test]
fn hiding_a_status_bar_entry_is_remembered_and_can_be_undone(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let config = fresh("status-items-config");
    std::fs::write(config.join("settings.jsonc"), "// benim ayarlarım\n{\n  \"editor.fontSize\": 13\n}\n").unwrap();
    let dir = fresh("status-items");
    let file = dir.join("çalışma.txt");
    std::fs::write(&file, "bir\n").unwrap();
    let (wb, cx) = setup_with_config(cx, &config);
    open(&wb, &dir, cx);
    open_in(&wb, &file, cx);
    assert!(status(&wb, cx).iter().any(|s| s == "Ln 1, Col 1"), "{:?}", status(&wb, cx));

    right_click_status_bar(cx);
    assert_eq!(checked(&wb, "Cursor Position", cx), Some(true));
    assert_eq!(checked(&wb, "Problems", cx), Some(true));
    select(&wb, "Cursor Position", cx);
    let settings = std::fs::read_to_string(config.join("settings.jsonc")).unwrap();
    assert!(settings.starts_with("// benim ayarlarım\n") && settings.contains("\"editor.fontSize\": 13"), "{settings}");
    assert!(settings.contains("\"workbench.statusBar.hidden\": [\"editor.position\"]"), "{settings}");
    assert!(!status(&wb, cx).iter().any(|s| s.starts_with("Ln ")), "hidden: {:?}", status(&wb, cx));
    assert!(status(&wb, cx).iter().any(|s| s.contains("errors")), "the other entries stay");

    right_click_status_bar(cx);
    assert_eq!(checked(&wb, "Cursor Position", cx), Some(false));
    select(&wb, "Problems", cx);
    assert!(!status(&wb, cx).iter().any(|s| s.contains("errors")));
    let settings = std::fs::read_to_string(config.join("settings.jsonc")).unwrap();
    assert!(settings.contains("[\"editor.position\",\"problems\"]") || settings.contains("[\"editor.position\", \"problems\"]"), "{settings}");

    run(&wb, "View: Show All Status Bar Items", cx);
    assert!(status(&wb, cx).iter().any(|s| s == "Ln 1, Col 1") && status(&wb, cx).iter().any(|s| s.contains("errors")));
    let settings = std::fs::read_to_string(config.join("settings.jsonc")).unwrap();
    assert!(!settings.contains("editor.position"), "{settings}");
}

/// The palette opens the same menu above the bar for the keyboard, and it still works with the status bar turned off.
#[gpui::test]
fn the_palette_opens_the_status_bar_menu(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let config = fresh("status-items-palette");
    let (wb, cx) = setup_with_config(cx, &config);
    cx.run_until_parked();
    run(&wb, "View: Choose Status Bar Items…", cx);
    assert_eq!(checked(&wb, "Problems", cx), Some(true));
    assert_eq!(wb.read_with(cx, |wb, cx| wb.menu_anchor_for_test(cx)), Some(gpui::Corner::BottomLeft));
    select(&wb, "Problems", cx);
    run(&wb, "View: Choose Status Bar Items…", cx);
    assert_eq!(checked(&wb, "Problems", cx), Some(false));
}

/// An extension's entry is listed by its text and id and hidden like the built-in ones; an id hidden earlier whose
/// extension is gone stays in the menu so it can be shown again.
#[gpui::test]
fn extension_entries_can_be_hidden_by_their_id(cx: &mut TestAppContext) {
    let _en = crate::i18n::LangGuard::set("en");
    let config = fresh("status-items-ext");
    std::fs::write(config.join("settings.jsonc"), "{ \"workbench.statusBar.hidden\": [\"gone.ext.item\"] }\n").unwrap();
    let (wb, cx) = setup_with_config(cx, &config);
    cx.run_until_parked();
    wb.update(cx, |wb, cx| {
        wb.add_extension_status_for_test("acme.tools", "clock", "12:00");
        cx.notify();
    });
    right_click_status_bar(cx);
    assert_eq!(checked(&wb, "12:00 (acme.tools.clock)", cx), Some(true));
    assert_eq!(checked(&wb, "gone.ext.item", cx), Some(false));
    select(&wb, "12:00 (acme.tools.clock)", cx);
    let settings = std::fs::read_to_string(config.join("settings.jsonc")).unwrap();
    assert!(settings.contains("[\"gone.ext.item\",\"acme.tools.clock\"]"), "{settings}");
    // The settings reload drops the entries of extensions that are not running (this one is only a stand-in), so the
    // hidden id is listed on its own, unchecked, and can be shown again.
    right_click_status_bar(cx);
    assert_eq!(checked(&wb, "acme.tools.clock", cx), Some(false));
}

/// A value that is not a list of texts is reported and hides nothing.
#[test]
fn a_wrong_hidden_list_is_reported() {
    let (settings, warnings) = crate::settings::parse("{ \"workbench.statusBar.hidden\": \"problems\" }");
    assert!(settings.status_bar_hidden.is_empty());
    assert!(warnings.iter().any(|w| w.contains("workbench.statusBar.hidden")), "{warnings:?}");
    let (settings, _) = crate::settings::parse("{ \"workbench.statusBar.hidden\": [\"problems\", \"editor.eol\"] }");
    assert_eq!(settings.status_bar_hidden, ["problems", "editor.eol"]);
}
