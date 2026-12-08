use super::*;

#[gpui::test]
fn native_workspace_maps_previews_and_commits_server_imports(cx: &mut gpui::TestAppContext) {
    let Ok(engine) = std::env::var("CODEYARD_TEST_NATIVE_IMPORT_ENGINE") else {
        crate::test_sshd::skip_missing("native-server-import-fixture");
        return;
    };
    let (engine, prefix) = match engine.as_str() {
        "postgres" => (Engine::Postgres, "CODEYARD_TEST_NATIVE_POSTGRES"),
        "mysql" => (Engine::Mysql, "CODEYARD_TEST_NATIVE_MYSQL"),
        other => panic!("unexpected native import fixture engine {other}"),
    };
    assert!(std::env::var_os("CODEYARD_STATE_DIR").is_some(), "use the scratch fixture state directory");
    let fixture = |suffix| std::env::var(format!("{prefix}{suffix}")).unwrap();
    let endpoint = Endpoint::parse_for(engine, &fixture("")).unwrap();
    let password = fixture("_PASSWORD");
    let ca = read_ca(Path::new(&fixture("_CA"))).unwrap();
    let name = fixture("_IMPORT_RELATION");
    let (schema, table) = name.split_once('.').unwrap();
    let relation = RemoteRelation { schema: schema.into(), name: table.into(), kind: "table".into() };
    let folder = PathBuf::from(std::env::var_os("CODEYARD_TEST_NATIVE_IMPORT_ROOT").unwrap());
    let profile = Profile::new("Disposable import target", endpoint.clone(), Some(ca.clone()), Environment::Staging).unwrap();
    let store = profiles::Store::open_default().unwrap();
    store.save(&profile).unwrap();

    let (workbench, cx) = crate::qa_workbench_tests::setup(cx);
    cx.simulate_resize(gpui::size(px(660.), px(780.)));
    workbench.update_in(cx, |_, window, cx| window.dispatch_action(Box::new(OpenDatabaseManager), cx));
    let page = workbench.read_with(cx, |workbench, _| match workbench.tabs.page.clone() {
        Some(Page::Database(page)) => page,
        _ => panic!("Database Manager did not open"),
    });
    page.update_in(cx, |page, window, cx| {
        page.connect_postgres(endpoint.clone(), Some(ca.clone()), Some(profile.clone()), password.clone(), window, cx);
    });
    cx.run_until_parked();
    page.update_in(cx, |page, window, cx| page.open_postgres_relation(relation.clone(), window, cx));
    cx.run_until_parked();

    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let center = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is not available")).center();
        cx.simulate_click(center, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    click(cx, "postgres-data-actions");
    assert_eq!(page.read_with(cx, |page, cx| page.postgres.picker.as_ref().unwrap().picker.read(cx).labels()), ["Export…", "Import…", "Compare data…"]);
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let notice = |cx: &gpui::VisualTestContext| page.read_with(cx, |page, _| page.postgres.notice.as_ref().map(|entry| entry.label().to_owned()));
    let read = |query: &str| driver::query(endpoint.clone(), password.clone(), Some(&ca), query, &QueryCancellation::default()).unwrap().rows;
    let ids = || read(&format!("SELECT id FROM {name} ORDER BY id")).iter().map(|row| cell_text(&row[0])).collect::<Vec<_>>();
    let choose_file = |cx: &mut gpui::VisualTestContext, path: PathBuf| {
        page.update_in(cx, |page, window, cx| {
            assert!(page.can_start_postgres_import(cx));
            let target = Target::from_session(page.postgres.session.as_ref().unwrap()).unwrap();
            // The GPUI test platform provides no Open dialog. Exercise the
            // same file-selection callback continuation with the fixture path.
            page.inspect_postgres_import(target, path, window, cx);
        });
        cx.run_until_parked();
        assert!(page.read_with(cx, |page, _| page.postgres.import.is_some()), "{:?}", notice(cx));
    };
    let map_columns = |cx: &mut gpui::VisualTestContext| {
        let columns = page.read_with(cx, |page, _| page.postgres.import.as_ref().unwrap().form.source_fields.clone());
        for (index, column) in columns.iter().enumerate() {
            let id = Box::leak(format!("postgres-import-map-{index}").into_boxed_str());
            let destination = match column.as_str() {
                "incoming_id" => "id",
                "caption" => "label",
                "maybe_note" => "note",
                "exact_value" => "amount",
                "binary_value" => "payload",
                "unique_key" => "code",
                other => panic!("unknown fixture column {other}"),
            };
            click(cx, id);
            cx.simulate_input(destination);
            cx.simulate_keystrokes("enter");
            cx.run_until_parked();
        }
        assert!(page.read_with(cx, |page, _| page.postgres.import.as_ref().unwrap().form.can_review()));
    };
    let start_review = |cx: &mut gpui::VisualTestContext| {
        click(cx, "postgres-import-review");
        assert!(
            page.read_with(cx, |page, _| {
                matches!(page.postgres.import.as_ref().map(|flow| &flow.phase), Some(Phase::Reviewed(review)) if review.rows() == 2)
            }),
            "{:?}",
            notice(cx)
        );
        assert!(cx.debug_bounds("postgres-import-sample").is_some());
    };
    let confirm = |cx: &mut gpui::VisualTestContext| {
        click(cx, "postgres-import-apply");
        cx.simulate_keystrokes("down enter");
        cx.run_until_parked();
    };
    assert_eq!(ids(), ["1"]);
    let captured_file = folder.join("reviewed.csv");
    std::fs::copy(folder.join("mapped.csv"), &captured_file).unwrap();
    choose_file(cx, captured_file.clone());
    map_columns(cx);
    start_review(cx);
    assert_eq!(ids(), ["1"]);
    std::fs::write(captured_file, "changed after preview").unwrap();

    let mut production = profile.clone();
    production.environment = Environment::Production;
    store.remove(&profile).unwrap();
    store.save(&production).unwrap();
    confirm(cx);
    assert_eq!(ids(), ["1"]);
    assert!(page.read_with(cx, |page, _| matches!(page.postgres.notice, Some(Notice::ProfileWriteChanged))));
    store.remove(&production).unwrap();
    store.save(&profile).unwrap();
    confirm(cx);
    assert_eq!(notice(cx).as_deref(), Some("Imported 2 rows."));
    assert_eq!(ids(), ["1", "2", "3"]);
    let rows = read(&format!("SELECT note, flag FROM {name} WHERE id IN (2,3) ORDER BY id"));
    assert_eq!(rows[0][0], Cell::Null);
    assert_eq!(cell_text(&rows[1][0]), "");
    assert_eq!(cell_text(&rows[0][1]), "server default");

    choose_file(cx, folder.join("mapped.jsonl"));
    map_columns(cx);
    start_review(cx);
    confirm(cx);
    assert_eq!(notice(cx).as_deref(), Some("Imported 2 rows."));
    assert_eq!(ids(), ["1", "2", "3", "4", "5"]);
    let typed = read(&format!("SELECT amount, payload FROM {name} WHERE id = 4"));
    assert_eq!(cell_text(&typed[0][0]), "1234567890123456789012345.12345678901234567890");
    assert!(matches!(&typed[0][1], Cell::Blob { prefix, length: 3 } if prefix == &[0, 255, 128]));

    choose_file(cx, folder.join("late-duplicate.csv"));
    map_columns(cx);
    start_review(cx);
    confirm(cx);
    assert!(notice(cx).is_some_and(|message| message.contains("rolled back") && message.contains("2")));
    assert_eq!(ids(), ["1", "2", "3", "4", "5"]);
    click(cx, "postgres-import-close");
    assert!(page.read_with(cx, |page, _| page.postgres.import.is_none()));
}
