//! Tests of the Settings page (`settings_page.rs`).

use super::*;

#[gpui::test]
fn settings_reflow_with_pane_width_and_zoom(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    page.update(cx, |page, cx| page.set_query("terminal font", cx));
    for scale in [1., 2.] {
        cx.update(|_, cx| cx.set_ui_scale(scale));
        for width in [480., 800., 1280.] {
            cx.simulate_resize(gpui::size(px(width), px(1000.)));
            cx.run_until_parked();
            let pane = cx.debug_bounds("settings-page").expect("settings pane");
            assert_eq!(page.read_with(cx, |page, _| page.compact), pane.size.width < px(760.));
            let view = page.update_in(cx, |page, window, cx| page.access_view(256, window, cx));
            let search = view.search_bounds.expect("visible search");
            let physical_width = cx.update(|window, _| f64::from(pane.size.width / px(1.)) * f64::from(window.scale_factor()));
            assert!(search.x0 >= 0. && search.x1 <= physical_width + 0.5, "search fits at {width}/{scale}: {search:?}");
            for bounds in view.button_bounds {
                let b = bounds.expect("utility action visible");
                assert!(b.x0 >= 0. && b.x1 <= physical_width + 0.5, "utility fits at {width}/{scale}: {b:?}");
            }
            let description = cx.debug_bounds("setting-description-terminal.fontSize").expect("description");
            let control = cx.debug_bounds("setting-control-terminal.fontSize").expect("control");
            assert!(control.top() >= description.bottom(), "controls sit below readable descriptions");
            assert!(control.left() >= pane.left() && control.right() <= pane.right(), "control stays within pane: {control:?}");
            assert!(control.bottom() <= pane.bottom(), "first control is visible at {width}/{scale}: {control:?}");
            let list = cx.debug_bounds("settings-list").expect("settings list");
            assert!(list.size.height >= px(180.), "header leaves useful content space at {width}/{scale}: {list:?}");
            let nav = cx.debug_bounds("settings-categories").expect("categories");
            if pane.size.width < px(760.) {
                assert!(nav.size.height < px(70.), "compact categories form a horizontal strip");
            } else {
                assert_eq!(nav.size.width, px(208.));
            }
        }
    }
}

#[gpui::test]
fn compact_settings_keep_content_space_with_workbench_chrome_at_two_hundred_percent(cx: &mut gpui::TestAppContext) {
    let (wb, cx) = crate::qa_workbench_tests::setup(cx);
    cx.update(|_, cx| cx.set_ui_scale(2.));
    cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    wb.update_in(cx, |wb, window, cx| wb.run_command_for_test("Preferences: Open Settings", window, cx));
    cx.run_until_parked();
    let pane = cx.debug_bounds("settings-page").expect("settings pane");
    let list = cx.debug_bounds("settings-list").expect("scrollable settings");
    assert!(list.size.height >= px(120.), "the header leaves scrollable content in a short pane: {pane:?} {list:?}");
    let page = wb.read_with(cx, |wb, _| wb.settings_page_for_test().unwrap());
    let view = page.update_in(cx, |page, window, cx| page.access_view(256, window, cx));
    for b in view.button_bounds {
        let b = b.expect("utility action stays visible");
        assert!(b.width() >= 24. && b.height() >= 24., "usable utility action: {b:?}");
    }
}

#[test]
fn container_module_is_findable_without_search() {
    assert_eq!(category_of("modules.containers.enabled"), "Modules");
    assert!(CATEGORIES.contains(&"Modules"));
    assert!(COMMON.contains(&"modules.containers.enabled"));
    assert!(COMMON.contains(&"modules.webPreview.enabled"));
}

/// The interface language and spelling (languages people write) and language servers, schemas and Rust builds (programming
/// languages) are in different categories, each translated.
#[gpui::test]
fn writing_languages_and_programming_languages_have_their_own_categories(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    let keys_of = |cx: &mut gpui::VisualTestContext, name: &str| {
        page.update(cx, |page, cx| {
            page.category = CATEGORIES.iter().position(|c| *c == name).unwrap();
            cx.notify();
        });
        page.read_with(cx, |page, cx| page.visible_keys(cx))
    };
    let region = keys_of(cx, "Language & Region");
    assert!(region.contains(&"ui.language") && region.contains(&"spelling.enabled"), "{region:?}");
    assert!(!region.contains(&"lsp.enabled"), "{region:?}");
    let programming = keys_of(cx, "Development");
    for key in ["lsp.enabled", "json.validate.enable", "http.runOn", "rust.profile", "rust.testRunner", "rust.inlayHints.types"] {
        assert!(programming.contains(&key), "{key} in {programming:?}");
    }
    assert!(!programming.contains(&"ui.language"), "{programming:?}");
    assert!(CATEGORIES.iter().all(|c| !c.contains("Remote & Languages")));
    let _tr = crate::i18n::LangGuard::set("tr");
    assert_eq!((category_label("Language & Region"), category_label("Development")), ("Dil ve Bölge", "Geliştirme"));
}

#[test]
fn every_category_has_an_embedded_icon() {
    for name in CATEGORIES {
        assert!(ui::has_icon(category_icon(name)), "{name}: no icon called {}", category_icon(name));
    }
    let distinct: std::collections::HashSet<_> = CATEGORIES.iter().map(|c| category_icon(c)).collect();
    assert_eq!(distinct.len(), CATEGORIES.len(), "each category has its own icon");
}

/// No setting is in beta right now: a released setting has no badge.
#[gpui::test]
fn no_setting_is_beta_and_none_shows_the_badge(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    page.update(cx, |page, cx| page.set_query("modules.webPreview.enabled", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("setting-beta-modules.webPreview.enabled").is_none(), "a released setting has no badge");
    let beta: Vec<&str> = CATALOG.iter().filter(|e| e.beta).map(|e| e.key).collect();
    assert!(beta.is_empty(), "adding a beta setting is a deliberate change: update this test and docs/settings-help.md");
}

#[gpui::test]
fn container_module_toggle_appears_first_and_has_a_translated_category(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    let keys = page.read_with(cx, |page, cx| page.visible_keys(cx));
    assert_eq!(keys.first().copied(), Some("modules.containers.enabled"));
    page.update(cx, |page, cx| {
        page.category = CATEGORIES.iter().position(|name| *name == "Modules").unwrap();
        cx.notify();
    });
    assert_eq!(
        page.read_with(cx, |page, cx| page.visible_keys(cx)),
        [
            "modules.containers.enabled",
            "modules.webPreview.enabled",
            "webPreview.port",
            "webPreview.host",
            "webPreview.liveReload",
            "webPreview.reloadInterval",
            "webPreview.root"
        ]
    );
    let _tr = crate::i18n::LangGuard::set("tr");
    assert_eq!(category_label("Modules"), "Modüller");
    page.update(cx, |page, cx| page.set_query("konteyner", cx));
    assert!(page.read_with(cx, |page, cx| page.visible_keys(cx)).contains(&"modules.containers.enabled"));
    page.update(cx, |page, cx| page.set_query("yenile", cx));
    assert!(page.read_with(cx, |page, cx| page.visible_keys(cx)).contains(&"webPreview.liveReload"));
}

#[test]
fn titles_are_readable() {
    assert_eq!(title_of("editor.fontSize"), "Editor: Font Size");
    assert_eq!(title_of("workbench.statusBar.visible"), "Workbench › Status Bar: Visible");
    assert_eq!(title_of("theme"), "Theme");
    assert_eq!(title_of("files.autoSaveDelay"), "Files: Auto Save Delay");
}

#[test]
fn every_catalog_entry_lands_in_a_category() {
    for e in CATALOG {
        assert!(CATEGORIES.contains(&category_of(e.key)), "{}", e.key);
    }
    for k in COMMON {
        assert!(*k == "theme" || CATALOG.iter().any(|e| e.key == *k), "{k} is missing");
    }
}

#[test]
fn modified_means_different_from_the_default() {
    let d = Settings::default();
    assert!(!SettingsPage::is_modified(&d, "editor.minimap.enabled"));
    let mut s = d.clone();
    s.minimap = !d.minimap;
    assert!(SettingsPage::is_modified(&s, "editor.minimap.enabled"));
    assert!(!SettingsPage::is_modified(&s, "editor.wordWrap"));
    assert_eq!(SettingsPage::category_count("Modified", &d), 0);
    assert_eq!(SettingsPage::category_count("Modified", &s), 1);
    s.theme = "nord".into();
    assert!(SettingsPage::is_modified(&s, "theme"));
    assert_eq!(SettingsPage::category_count("Modified", &s), 2);
}

#[test]
fn category_counts_add_up_to_the_catalog() {
    let s = Settings::default();
    let total: usize = CATEGORIES.iter().filter(|c| **c != "Commonly Used" && **c != "Modified").map(|c| SettingsPage::category_count(c, &s)).sum();
    assert_eq!(total, platform_entries().count() + 1, "every visible setting and the theme are in exactly one category");
    assert_eq!(SettingsPage::all_entries().iter().any(|(key, _)| *key == "window.stopRuntimeOnQuit"), cfg!(target_os = "linux"));
    assert_eq!(SettingsPage::category_count("Commonly Used", &s), COMMON.len());
}

#[test]
fn theme_labels_are_readable() {
    assert_eq!(theme_label("auto"), "Auto (follow system)");
    assert_eq!(theme_label("codeyard-light"), "Codeyard Light");
    assert_eq!(theme_label("user:mine"), "user:mine");
}

#[test]
fn search_looks_at_key_title_and_description() {
    assert!(matches_query("editor.fontSize", "Font size of the editor", "font"));
    assert!(matches_query("editor.minimap.enabled", "Show the minimap", "MINIMAP"));
    assert!(matches_query("files.autoSave", "Save files automatically", "automatic"));
    assert!(!matches_query("editor.fontSize", "Font size", "terminal"));
    assert!(matches_query("x.y", "", "  "));
}

#[test]
fn settings_search_combines_words_across_fields_in_any_order() {
    assert!(matches_query("terminal.fontSize", "Font size of the terminal", "terminal font"));
    assert!(matches_query("terminal.fontSize", "Font size of the terminal", " SIZE\tterminal  font "));
    assert!(matches_query("files.autoSaveDelay", "Delay for afterDelay (ms)", "files delay"));
    assert!(!matches_query("terminal.fontSize", "Font size of the terminal", "terminal minimap"));
    let _tr = crate::i18n::LangGuard::set("tr");
    assert!(matches_query("terminal.fontSize", "Font size of the terminal", "terminal boyutu"));
}

#[gpui::test]
fn modified_search_filters_the_actual_settings_and_combines_with_words(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    cx.update(|_, cx| cx.global_mut::<Settings>().terminal_font_size = 18.);
    for query in ["@modified", "@modified terminal font", " FONT\t@MODIFIED terminal "] {
        page.update(cx, |page, cx| page.set_query(query, cx));
        assert_eq!(page.read_with(cx, |page, cx| page.visible_keys(cx)), ["terminal.fontSize"], "{query}");
    }
    page.update(cx, |page, cx| page.set_query("@modified minimap", cx));
    assert!(page.read_with(cx, |page, cx| page.visible_keys(cx)).is_empty());
    page.update(cx, |page, cx| page.set_query("terminal font", cx));
    assert_eq!(page.read_with(cx, |page, cx| page.visible_keys(cx)).first(), Some(&"terminal.fontSize"));
}

#[gpui::test]
fn settings_reload_preserves_drafts_and_updates_untouched_fields(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    page.update(cx, |page, cx| page.fields["editor.fontSize"].update(cx, |f, cx| f.set_text("18", cx)));
    cx.update(|_, cx| {
        let settings = cx.global_mut::<Settings>();
        settings.minimap = !settings.minimap;
        settings.terminal_font_size = 22.;
    });
    page.update(cx, |page, cx| page.sync_fields(cx));
    page.read_with(cx, |page, cx| {
        assert_eq!(page.fields["editor.fontSize"].read(cx).text(), "18");
        assert!(page.has_draft("editor.fontSize", cx));
        assert_eq!(page.fields["terminal.fontSize"].read(cx).text(), "22");
        assert!(!page.has_draft("terminal.fontSize", cx));
    });
    // An acknowledged save makes that field clean; future changes can sync normally.
    cx.update(|_, cx| cx.global_mut::<Settings>().editor_font_size = 18.);
    page.update(cx, |page, cx| page.sync_fields(cx));
    assert!(!page.read_with(cx, |page, cx| page.has_draft("editor.fontSize", cx)));
    cx.update(|_, cx| cx.global_mut::<Settings>().editor_font_size = 20.);
    page.update(cx, |page, cx| page.sync_fields(cx));
    assert_eq!(page.read_with(cx, |page, cx| page.fields["editor.fontSize"].read(cx).text().to_string()), "20");
}

#[gpui::test]
fn explicit_settings_reset_discards_unsaved_drafts(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    page.update(cx, |page, cx| {
        page.fields["editor.fontSize"].update(cx, |f, cx| f.set_text("invalid draft", cx));
        page.sync_fields(cx);
        assert_eq!(page.fields["editor.fontSize"].read(cx).text(), "invalid draft");
        page.discard_drafts();
        page.sync_fields(cx);
        assert_eq!(page.fields["editor.fontSize"].read(cx).text(), shown(&current(cx.global::<Settings>(), "editor.fontSize")));
    });
}
