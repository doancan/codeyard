use super::*;

struct Opened<'a> {
    workbench: Entity<Workbench>,
    page: Entity<DatabasePage>,
    cx: &'a mut gpui::VisualTestContext,
}

fn open_sqlite<'a>(cx: &'a mut gpui::TestAppContext, name: &str, setup: &str) -> Opened<'a> {
    let root = crate::qa_workbench_tests::fresh(name);
    let path = root.join("quality.sqlite");
    rusqlite::Connection::open(&path).unwrap().execute_batch(setup).unwrap();
    let (workbench, cx) = crate::qa_workbench_tests::setup(cx);
    cx.simulate_resize(gpui::size(px(1280.), px(800.)));
    workbench.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(OpenDatabaseManager), cx));
    let page = workbench.read_with(cx, |workbench, _| match workbench.tabs.page.clone() {
        Some(Page::Database(page)) => page,
        _ => panic!("Database Manager did not open"),
    });
    page.update_in(cx, |page, window, cx| page.load(path, window, cx));
    cx.run_until_parked();
    Opened { workbench, page, cx }
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    let center = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} is not drawn")).center();
    cx.simulate_click(center, gpui::Modifiers::none());
    cx.run_until_parked();
}

fn clipboard(cx: &mut gpui::VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

#[gpui::test]
fn native_database_cell_copy_says_what_it_copied(cx: &mut gpui::TestAppContext) {
    let _english = crate::i18n::LangGuard::set("en");
    let setup = "CREATE TABLE people (id INTEGER PRIMARY KEY, nickname TEXT);
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 150)
        INSERT INTO people SELECT i, CASE WHEN i = 1 THEN NULL ELSE 'name ' || i END FROM n;";
    let Opened { page, cx, .. } = open_sqlite(cx, "native-database-cell-copy", setup);
    let copy = if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" };
    let info = |cx: &mut gpui::VisualTestContext| page.read_with(cx, |page, _| page.info.clone());
    click(cx, "sqlite-relation-0");

    cx.write_to_clipboard(gpui::ClipboardItem::new_string("older copy".into()));
    click(cx, "sqlite-cell-0-1");
    cx.simulate_keystrokes(copy);
    cx.run_until_parked();
    assert_eq!(clipboard(cx).as_deref(), Some(""), "a NULL cell must not leave the older clipboard in place");
    assert_eq!(info(cx).as_deref(), Some("The cell is NULL. Copied an empty value."));

    click(cx, "sqlite-cell-1-1");
    cx.simulate_keystrokes(copy);
    cx.run_until_parked();
    assert_eq!(clipboard(cx).as_deref(), Some("name 2"));
    assert_eq!(info(cx).as_deref(), Some("Copied to clipboard."));

    click(cx, "sqlite-copy-preview");
    assert_eq!(clipboard(cx).map(|csv| csv.lines().count()), Some(101), "header and the 100 loaded rows");
    assert_eq!(info(cx).as_deref(), Some("Copied the 100 rows shown as CSV. Rows that are not loaded are not included."));
    click(cx, "sqlite-page-next");
    click(cx, "sqlite-copy-preview");
    assert_eq!(info(cx).as_deref(), Some("Copied 50 rows as CSV."));
}

#[gpui::test]
fn native_database_new_sql_tab_explains_the_tab_limit(cx: &mut gpui::TestAppContext) {
    let _english = crate::i18n::LangGuard::set("en");
    let Opened { workbench, page, cx } = open_sqlite(cx, "native-database-sql-tab-limit", "CREATE TABLE notes (body TEXT);");
    let new_tab = |cx: &mut gpui::VisualTestContext| {
        let snapshot = workbench.update_in(cx, |workbench, window, cx| workbench.a11y_snapshot(window, cx));
        let tree = snapshot.to_tree();
        let (_, node) =
            tree.nodes.into_iter().find(|(_, node)| node.role() == accesskit::Role::Button && node.label() == Some("New SQL tab")).expect("New SQL tab button");
        (node.is_disabled(), node.description().map(str::to_owned))
    };
    assert_eq!(new_tab(cx), (false, None));
    let sql_tabs = |cx: &mut gpui::VisualTestContext| page.read_with(cx, |page, _| page.tabs.tabs().iter().filter(|tab| tab.kind == TabKind::Sql).count());
    while sql_tabs(cx) < tabs::MAX_SQL_TABS {
        click(cx, "sqlite-new-sql");
    }
    assert_eq!(new_tab(cx), (true, Some("Up to 8 SQL tabs can be open. Close one to open another.".into())));
    click(cx, "sqlite-new-sql");
    assert_eq!(sql_tabs(cx), tabs::MAX_SQL_TABS);
}
