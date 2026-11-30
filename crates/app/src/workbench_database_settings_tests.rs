//! The Database Manager module setting: it adds or removes the activity icon and keeps the open page.

use super::*;

#[gpui::test]
fn database_module_setting_gates_the_activity_icon_and_preserves_the_open_page(cx: &mut gpui::TestAppContext) {
    assert!(crate::ui::has_icon("file-data"), "Database Manager needs a built-in activity icon");
    let config = crate::qa_workbench_tests::fresh("native-database-settings");
    let settings = config.join("settings.jsonc");
    std::fs::write(&settings, r#"{"modules.database.enabled":false}"#).unwrap();
    let (workbench, cx) = crate::qa_workbench_tests::setup_with_config(cx, &config);
    cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    cx.run_until_parked();
    assert!(cx.debug_bounds("act-database").is_none());
    workbench.update_in(cx, |workbench, window, cx| {
        window.dispatch_action(Box::new(OpenDatabaseManager), cx);
        workbench.open_palette(">", window, cx);
    });
    cx.run_until_parked();
    assert!(workbench.read_with(cx, |workbench, _| !matches!(workbench.tabs.page, Some(Page::Database(_)))));
    assert!(workbench.read_with(cx, |workbench, cx| workbench.overlay_labels(cx).unwrap_or_default()).iter().all(|label| label != "Database Manager"));
    cx.simulate_keystrokes("escape");

    let set_enabled = |enabled, cx: &mut gpui::VisualTestContext| {
        workbench.update_in(cx, |workbench, window, cx| {
            workbench.write_setting("modules.database.enabled", serde_json::Value::Bool(enabled), window, cx);
        });
        cx.run_until_parked();
    };
    set_enabled(true, cx);
    let button = cx.debug_bounds("act-database").expect("the module adds its activity icon");
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    let page = workbench.read_with(cx, |workbench, _| match workbench.tabs.page.clone() {
        Some(Page::Database(page)) if workbench.tabs.page_active => page,
        _ => panic!("the activity icon did not open Database Manager"),
    });
    page.update(cx, |page, cx| page.active_sql().unwrap().update(cx, |field, cx| field.set_text("SELECT 42;", cx)));

    set_enabled(false, cx);
    assert!(cx.debug_bounds("database-disabled").is_some());
    set_enabled(true, cx);
    assert!(cx.debug_bounds("native-database").is_some());
    assert!(page.read_with(cx, |page, cx| page.active_sql().unwrap().read(cx).text() == "SELECT 42;"));
}
