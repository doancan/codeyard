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
    assert!(COMMON.contains(&"modules.database.enabled"));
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

/// Only a setting marked `beta(...)` in the catalog carries the badge, and its explanation tells what beta means.
#[gpui::test]
fn a_beta_setting_shows_the_badge_and_says_what_it_means(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    page.update(cx, |page, cx| page.set_query("modules.database.enabled", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("setting-beta-modules.database.enabled").is_some(), "the badge is drawn");
    let spoken = cx.update(|window, cx| page.read(cx).access_view(10, window, cx));
    assert!(spoken.rows[0].about.starts_with("beta: "), "screen readers hear it: {}", spoken.rows[0].about);
    assert!(spoken.rows[0].about.contains("still being tested"), "the popup text is also what screen readers hear: {}", spoken.rows[0].about);
    page.update(cx, |page, cx| page.set_query("modules.webPreview.enabled", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("setting-beta-modules.webPreview.enabled").is_none(), "a released setting has no badge");
    let beta: Vec<_> = CATALOG.iter().filter(|e| e.beta).map(|e| e.key).collect();
    assert_eq!(beta, ["modules.database.enabled"], "adding a beta setting is a deliberate change: update this list and docs/settings-help.md");
}

/// The "?" is a popup: its text is the written help (in the UI language) and the facts, and the page keeps no open/closed state.
#[gpui::test]
fn the_question_mark_popup_has_the_help_and_the_facts_in_the_ui_language(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    page.update(cx, |page, cx| page.set_query("ui.language", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("setting-help-ui.language").is_some(), "every row has the button");
    assert!(cx.debug_bounds("setting-help-text-ui.language").is_none(), "nothing opens inside the page");
    let lines = help_lines("ui.language", CATALOG.iter().find(|e| e.key == "ui.language").map(|e| e.kind), &current(&Settings::default(), "ui.language"));
    assert!(lines.iter().any(|l| l.contains("The language of menus")) && lines.iter().any(|l| l.starts_with("Default: ")), "{lines:?}");
    let _tr = crate::i18n::LangGuard::set("tr");
    let lines = help_lines("ui.language", None, &Value::Null);
    assert!(lines.iter().any(|l| l.contains("Menülerin")), "{lines:?}");
}

/// The Dark preview shows a dark theme and the Light preview a light one: the chosen theme in its own kind, a pointed-at theme in
/// its kind instead, the Codeyard theme in the other.
#[test]
fn the_previews_show_each_kind_and_follow_the_pointer() {
    let themes = builtin_themes();
    let kind = |id: &str| themes.iter().find(|t| t.id == id).map(|t| t.dark);
    assert_eq!(kind("nord"), Some(true));
    assert_eq!(kind("solarized-light"), Some(false));
    assert_eq!(preview_ids(themes, "auto", None), ("codeyard-dark".into(), "codeyard-light".into()));
    assert_eq!(preview_ids(themes, "nord", None), ("nord".into(), "codeyard-light".into()));
    assert_eq!(preview_ids(themes, "nord", Some("solarized-light")), ("nord".into(), "solarized-light".into()));
    assert_eq!(preview_ids(themes, "nord", Some("dracula")), ("dracula".into(), "codeyard-light".into()));
    assert_eq!(preview_ids(themes, "user:mine", Some("unknown")), ("codeyard-dark".into(), "codeyard-light".into()));
}

/// The file icon row draws a card per icon set (each in its own icons) and a click on a card writes that set.
#[gpui::test]
fn an_icon_card_chooses_its_icon_set(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = written.clone();
    cx.update(|_, cx| {
        cx.subscribe(&page, move |_, ev: &SettingsEvent, _| {
            if let SettingsEvent::Write(key, value) = ev {
                log.borrow_mut().push((key.clone(), value.clone()));
            }
        })
        .detach()
    });
    page.update(cx, |page, cx| page.set_query("workbench.iconTheme", cx));
    cx.run_until_parked();
    let selectors = ["icon-card-material", "icon-card-catppuccin", "icon-card-vscode", "icon-card-seti", "icon-card-prism", "icon-card-line", "icon-card-none"];
    let cards: Vec<_> = selectors.iter().map(|s| cx.debug_bounds(s).unwrap_or_else(|| panic!("a card for {s}"))).collect();
    assert!(cards.iter().all(|b| b.size == cards[0].size), "one size for every card: {cards:?}");
    assert!(cards[0].top() == cards[1].top() && cards[1].top() == cards[2].top(), "the first cards share a row");
    let at = cards[3].center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.run_until_parked();
    assert_eq!(*written.borrow(), [("workbench.iconTheme".to_string(), Value::String("seti".into()))]);
}

/// Every icon set shows its own icons: the same file name has a different picture in each set that has icons.
#[test]
fn the_icon_sets_have_different_pictures_for_the_same_file() {
    let maps = crate::icon_theme::maps();
    let assets: std::collections::HashSet<_> = [0, 3, 4, 5, 6].iter().map(|i| maps[*i].file_asset("main.rs")).collect();
    assert_eq!(assets.len(), 5, "Material, VS Code, Seti, Prism and Line draw main.rs differently: {assets:?}");
}

/// A theme dot reports the theme it names; "Auto" reports "auto"; the page draws both previews.
#[gpui::test]
fn a_theme_dot_chooses_its_theme_and_pointing_at_it_changes_a_preview(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    let chosen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = chosen.clone();
    cx.update(|_, cx| {
        cx.subscribe(&page, move |_, ev: &SettingsEvent, _| {
            if let SettingsEvent::SetTheme(id) = ev {
                log.borrow_mut().push(id.clone());
            }
        })
        .detach()
    });
    page.update(cx, |page, cx| page.set_query("theme", cx));
    cx.run_until_parked();
    assert!(cx.debug_bounds("theme-card-dark").is_some() && cx.debug_bounds("theme-card-light").is_some(), "a Dark and a Light preview");
    page.update(cx, |page, cx| {
        page.theme_hover = Some("solarized-light".into());
        cx.notify();
    });
    assert_eq!(page.read_with(cx, |p, _| p.theme_hover.clone()).as_deref(), Some("solarized-light"));
    for selector in ["theme-chip-nord", "theme-chip-auto"] {
        let at = cx.debug_bounds(selector).unwrap_or_else(|| panic!("a dot for {selector}")).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    }
    assert_eq!(*chosen.borrow(), ["nord", "auto"]);
}

/// The help is searched too: a word that only the written explanation has finds the setting.
#[gpui::test]
fn search_finds_a_setting_by_its_help_text(cx: &mut gpui::TestAppContext) {
    crate::qa_workbench_tests::globals(cx);
    let (page, cx) = cx.add_window_view(|_, cx| SettingsPage::new(cx));
    page.update(cx, |page, cx| page.set_query("nextest installed", cx));
    assert!(page.read_with(cx, |page, cx| page.visible_keys(cx)).contains(&"rust.testRunner"));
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
            "modules.database.enabled",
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
    page.update(cx, |page, cx| page.set_query("veritabanı yöneticisi", cx));
    assert!(page.read_with(cx, |page, cx| page.visible_keys(cx)).contains(&"modules.database.enabled"));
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
    assert_eq!(total, CATALOG.len() + 1, "every setting (and the theme) is in exactly one category");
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
