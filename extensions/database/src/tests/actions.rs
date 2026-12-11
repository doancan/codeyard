//! Row actions in reach, tabs that close in one click, prompts that say what is wrong, one name per thing, and key bindings.

use super::*;

/// The text a user can read or hear in a node: labels, texts, titles, placeholders and hints. Keys are not shown.
fn visible_texts(node: &Value, out: &mut Vec<String>) {
    if let Some(element) = node["element"].as_object() {
        for props in element.values() {
            for field in ["label", "text", "title", "placeholder", "hint", "body"] {
                if let Some(text) = props[field].as_str() {
                    out.push(text.to_owned());
                }
            }
            if let Some(columns) = props["columns"].as_array() {
                out.extend(columns.iter().filter_map(Value::as_str).map(str::to_owned));
            }
            if let Some(actions) = props["row-actions"].as_array() {
                out.extend(actions.iter().filter_map(|action| action["label"].as_str()).map(str::to_owned));
            }
        }
    }
    for child in node["children"].as_array().into_iter().flatten() {
        visible_texts(child, out);
    }
}

fn screen_texts(host: &MockHost) -> Vec<String> {
    let mut texts = Vec::new();
    visible_texts(&host.render(VIEW).unwrap(), &mut texts);
    texts
}

/// "edits" only as the name of the mode ("row edits"); never "pending" or "profile".
fn assert_one_name_per_thing(texts: &[String]) {
    for text in texts {
        let lower = text.to_lowercase();
        assert!(!lower.contains("pending"), "{text:?}");
        assert!(!lower.contains("profile"), "{text:?}");
        assert!(!lower.replace("row edits", "").contains("edits"), "{text:?}");
    }
}

fn button<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    find_node(tree, &|node| node["key"] == key && node["element"]["button"].is_object()).map(|node| &node["element"]["button"])
}

fn data_table(tree: &Value) -> &Value {
    find_node(tree, &|node| node["key"].as_str().is_some_and(|key| key.starts_with("grid-"))).map(|node| &node["element"]["table"]).expect("a data table")
}

fn row_action_keys(tree: &Value) -> Vec<String> {
    data_table(tree)["row-actions"].as_array().into_iter().flatten().map(|action| action["key"].as_str().unwrap().to_owned()).collect()
}

fn enable_edits(host: &MockHost) {
    host.answer_pick(&[1]);
    click(host, "enable-edits");
}

fn row_action(host: &MockHost, table: &str, action: &str, rows: &[&str]) {
    host.view_event(VIEW, json!({"row-action":{"path":event_path(host, table),"action":action,"rows":rows}})).unwrap();
}

fn two_row_table(api_version: Option<&str>) -> MockHost {
    let host = MockHost::new();
    if let Some(version) = api_version {
        host.api_version(version);
    }
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":keyed_rows(&["1", "2"])}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host
}

#[test]
fn toolbar_shows_row_buttons_only_when_edits_are_on() {
    let host = two_row_table(None);
    let tree = host.render(VIEW).unwrap();
    for key in ["insert-row", "edit-row", "delete-row"] {
        assert!(button(&tree, key).is_none(), "{key} while read-only");
    }
    assert!(screen_texts(&host).iter().any(|text| text == "Read-only. Turn on row edits from the access menu to change rows."));

    enable_edits(&host);
    let tree = host.render(VIEW).unwrap();
    assert!(!tree.to_string().contains("Turn on row edits from the access menu"));
    let add = button(&tree, "insert-row").expect("Add Row…");
    assert_eq!(add["label"], "Add Row…", "it always asks for the row's values first");
    assert!(add.get("disabled").is_none_or(|disabled| disabled == false));
    let edit = button(&tree, "edit-row").expect("Edit Row…");
    assert_eq!(edit["label"], "Edit Row…");
    let delete = button(&tree, "delete-row").expect("Delete Row");
    assert_eq!(delete["label"], "Delete Row");
    assert_eq!(delete["tone"], "danger");
    for disabled in [edit, delete] {
        assert_eq!(disabled["disabled"], true, "{disabled}");
        assert_eq!(disabled["hint"], "Select one row.", "{disabled}");
    }

    select_row(&host, &rendered_table_key(&host), "0");
    let tree = host.render(VIEW).unwrap();
    for key in ["edit-row", "delete-row"] {
        let enabled = button(&tree, key).unwrap();
        assert!(enabled.get("disabled").is_none_or(|disabled| disabled == false), "{enabled}");
        assert!(enabled.get("hint").is_none(), "{enabled}");
    }
    select_rows(&host, &rendered_table_key(&host), &["0", "1"]);
    assert_eq!(button(&host.render(VIEW).unwrap(), "delete-row").unwrap()["disabled"], true, "one row at a time");
}

#[test]
fn row_actions_are_declared_on_the_data_table() {
    let host = two_row_table(None);
    assert_eq!(row_action_keys(&host.render(VIEW).unwrap()), ["inspect", "copy-row"]);
    let labels: Vec<_> = data_table(&host.render(VIEW).unwrap())["row-actions"].as_array().unwrap().iter().map(|action| action["label"].clone()).collect();
    assert_eq!(labels, [json!("Inspect Row"), json!("Copy Row")]);
    enable_edits(&host);
    assert_eq!(row_action_keys(&host.render(VIEW).unwrap()), ["inspect", "copy-row", "edit-row", "delete-row"]);
    // With more than one row selected, only what acts on every selected row is offered.
    select_rows(&host, &rendered_table_key(&host), &["0", "1"]);
    let tree = host.render(VIEW).unwrap();
    assert_eq!(row_action_keys(&tree), ["copy-row"]);
    assert_eq!(data_table(&tree)["row-actions"][0]["label"], "Copy Rows");
    select_row(&host, &rendered_table_key(&host), "1");
    assert_eq!(row_action_keys(&host.render(VIEW).unwrap()), ["inspect", "copy-row", "edit-row", "delete-row"]);

    driver_response(&host, "query", json!({"grid":grid("from sql")}));
    click(&host, "query");
    submit_text(&host, "sql-input-1-1", "SELECT 1");
    let tree = host.render(VIEW).unwrap();
    assert!(tree.to_string().contains("from sql"), "{tree}");
    assert!(row_action_keys(&tree).is_empty(), "query results declare no row actions");
}

#[test]
fn a_row_action_acts_on_the_rows_it_names() {
    let host = two_row_table(None);
    let table = rendered_table_key(&host);
    row_action(&host, &table, "copy-row", &["1"]);
    assert_eq!(selected_data(&host), [1]);
    let copied = host.calls().into_iter().rev().find_map(|call| match call {
        Call::WriteClipboard(text) => Some(text),
        _ => None,
    });
    assert!(copied.as_deref().is_some_and(|text| text.contains('2') && !text.contains("1,v")), "{copied:?}");

    let writes = host.calls().iter().filter(|call| matches!(call, Call::WriteClipboard(_))).count();
    row_action(&host, "grid-999", "copy-row", &["0"]);
    assert_eq!(host.calls().iter().filter(|call| matches!(call, Call::WriteClipboard(_))).count(), writes, "a stale table is ignored");

    enable_edits(&host);
    // Delete is not offered on more than one row; one sent anyway (a menu from before the selection grew) stages nothing.
    let table = rendered_table_key(&host);
    row_action(&host, &table, "delete-row", &["0", "1"]);
    assert!(shown_error().is_some_and(|error| error.ends_with("Select one row to continue.")), "{:?}", shown_error());
    assert_eq!(workspace(|workspace| workspace.changes.len()), Some(0));

    let before = host.calls().len();
    row_action(&host, &rendered_table_key(&host), "delete-row", &["0"]);
    assert_eq!(selected_data(&host), [0]);
    assert!(
        host.calls()[before..].iter().any(|call| matches!(call, Call::Spawn(command) if command.args == ["plan"])),
        "one row is staged for deletion: {:?}",
        &host.calls()[before..]
    );
}

fn tab_ids(tree: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    collect_keys(tree, &mut ids);
    ids.into_iter().filter_map(|key| key.strip_prefix("query-tab-").filter(|id| id.parse::<u64>().is_ok()).map(str::to_owned)).collect()
}

fn collect_keys(node: &Value, out: &mut Vec<String>) {
    if let Some(key) = node["key"].as_str() {
        out.push(key.to_owned());
    }
    for child in node["children"].as_array().into_iter().flatten() {
        collect_keys(child, out);
    }
}

fn active_tab() -> u64 {
    workspace(|workspace| workspace.queries.active().id).unwrap()
}

#[test]
fn the_tab_cap_explains_itself_and_tabs_close_in_one_click() {
    let host = table_browser_fixture(json!({"grid":grid("row")}));
    click(&host, "query");
    for _ in 0..5 {
        click(&host, "new-query-tab");
    }
    let tree = host.render(VIEW).unwrap();
    let ids = tab_ids(&tree);
    assert_eq!(ids.len(), 6, "{ids:?}");
    let new_tab = button(&tree, "new-query-tab").unwrap();
    assert_eq!(new_tab["disabled"], true);
    assert_eq!(new_tab["hint"], "6 tabs are open. Close one first.");
    let active = active_tab().to_string();
    for id in &ids {
        let tab = button(&tree, &format!("query-tab-{id}")).unwrap();
        assert_eq!(tab["selected"] == true, *id == active, "{tab}");
    }
    assert!(!tree.to_string().contains("close-query-tab-"), "no close button per tab");
    let close = button(&tree, "close-query-tab").expect("one Close Tab button");
    assert_eq!((close["label"].as_str(), close["icon"].as_str()), (Some("Close Tab"), Some("x")));
    let title = workspace(|workspace| workspace.queries.active().title.clone()).unwrap();
    assert_eq!(close["hint"], format!("Close {title}"));

    // An empty active tab closes in one click; its neighbour becomes active.
    let closing = active_tab();
    let before = host.calls().len();
    click(&host, "close-query-tab");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. })), "an empty tab closes without asking");
    let tree = host.render(VIEW).unwrap();
    assert_eq!(tab_ids(&tree).len(), 5);
    assert!(!tab_ids(&tree).contains(&closing.to_string()));
    assert!(button(&tree, "new-query-tab").unwrap().get("hint").is_none(), "below the cap there is no hint");
    let title = workspace(|workspace| workspace.queries.active().title.clone()).unwrap();
    assert_eq!(button(&tree, "close-query-tab").unwrap()["hint"], format!("Close {title}"), "the hint follows the active tab");

    // A tab with text asks first, with its title, and stays when the answer is Cancel.
    let with_text = active_tab();
    change_text(&host, &format!("sql-input-1-{with_text}"), "SELECT 2");
    host.answer_pick(&[0]);
    click(&host, "close-query-tab");
    assert!(
        host.calls().iter().any(|call| matches!(call, Call::QuickPick { options, .. } if options.title.as_deref() == Some(format!("Close {title}?").as_str())))
    );
    assert_eq!(tab_ids(&host.render(VIEW).unwrap()).len(), 5);
    assert_eq!(active_tab(), with_text);

    host.answer_pick(&[1]);
    click(&host, "close-query-tab");
    let ids = tab_ids(&host.render(VIEW).unwrap());
    assert_eq!(ids.len(), 4);
    assert!(!ids.contains(&with_text.to_string()));
}

fn add_named_server(host: &MockHost, name: &str) {
    host.answer_pick(&[0]).answer_input("tester@localhost:5432 sample").answer_input(name).answer_pick(&[0]).answer_pick(&[0]).answer_input("fixture password");
    click(host, "add-profile");
    click(host, "disconnect");
}

#[test]
fn landing_says_how_many_connections_are_hidden() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "verify-profile", json!({"profile_verified":true}));
    for index in 0..6 {
        add_named_server(&host, &format!("Server {index}"));
    }
    assert!(!rendered(&host).contains(" more · "), "six fit");
    for index in 6..9 {
        add_named_server(&host, &format!("Server {index}"));
    }
    let tree = host.render(VIEW).unwrap();
    let more = button(&tree, "more-saved-profiles").expect("a button for the hidden connections");
    assert_eq!(more["label"], "3 more · Browse saved connections…");
    let before = host.calls().len();
    click(&host, "more-saved-profiles");
    assert_eq!(connection_picker_labels(&host.calls()[before..], "Open a saved database connection").len(), 9);
}

#[test]
fn connection_prompt_errors_name_the_wrong_part() {
    let error = |text: &str| match profiles::parse(text, driver::Engine::Postgres) {
        Err(Error::Invalid(message)) => message,
        other => panic!("{text}: {other:?}"),
    };
    assert_eq!(error("tester@db.example.com:99999 sales"), "Port must be a number from 1 to 65535.");
    assert_eq!(error("tester@db.example.com:port sales"), "Port must be a number from 1 to 65535.");
    assert_eq!(error("tester@db.example.com:0 sales"), "Port must be a number from 1 to 65535.");
    assert_eq!(error("tester@db.example.com:5432"), "Add the database name after a space.");
    assert_eq!(error("db.example.com:5432 sales"), "Add the user before @.");
    assert_eq!(error("@db.example.com:5432 sales"), "Add the user before @.");
    assert_eq!(error("tester@ sales"), "Add the server after @.");
    assert_eq!(error("tester@db.example.com:5432/sales"), "Add the database name after a space.");
    assert!(error("alice:password@localhost app").contains("password"));
    assert!(error("mysql://alice@localhost/app").starts_with("Use "));
    assert_eq!(profiles::parse("alice@[::1]:5544 analytics prod", driver::Engine::Postgres).unwrap().port, 5544);
    assert_eq!(profiles::parse("alice@db.example.com sales", driver::Engine::Postgres).unwrap().port, 5432);

    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    host.answer_pick(&[0]).answer_input("tester@db.example.com:99999 sales").answer_input("tester@db.example.com:5432 sales");
    click(&host, "add-profile");
    let prompts: Vec<_> = host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::InputBox(options) => Some(options),
            _ => None,
        })
        .collect();
    assert_eq!(prompts[0].placeholder.as_deref(), Some("user@db.example.com:5432 sales"));
    assert!(
        prompts[0].prompt.as_deref().is_some_and(|prompt| prompt.ends_with("user@db.example.com:5432 sales")),
        "Codeyard draws the prompt in the empty field"
    );
    assert!(host.notices().iter().any(|notice| notice == "Port must be a number from 1 to 65535."), "{:?}", host.notices());
    assert_eq!(prompts[1].prompt.as_deref(), Some("Port must be a number from 1 to 65535."), "the prompt reopens with the reason");
    assert_eq!(prompts[1].value.as_deref(), Some("tester@db.example.com:99999 sales"), "and the answer to fix");
    assert_eq!(prompts[2].value.as_deref(), Some("sales @ db.example.com"), "then the name step");

    assert_eq!(profiles::without_password("alice:secret@db.example.com:5432 app"), "alice@db.example.com:5432 app");
    assert_eq!(profiles::without_password("postgresql://alice:secret@db.example.com:5432/app"), "postgresql://alice@db.example.com:5432/app");
    assert_eq!(profiles::without_password("alice@db.example.com:5432 app:x"), "alice@db.example.com:5432 app:x");
    // A password may hold whitespace, `/`, `?`, `#`, `:` or `@`: everything from the user's `:` to the last `@` goes.
    for (typed, want) in [
        ("alice:pa ss@db.example.com:5432 app", "alice@db.example.com:5432 app"),
        ("alice:a/b?c#d@db.example.com:5432 app", "alice@db.example.com:5432 app"),
        ("postgresql://alice:a/b?c#d@db.example.com:5432/app", "postgresql://alice@db.example.com:5432/app"),
        ("postgresql://alice:p@ss w:rd@db.example.com/app?sslmode=require", "postgresql://alice@db.example.com/app?sslmode=require"),
        ("mysql://alice:@db.example.com/app", "mysql://alice@db.example.com/app"),
        // A user name may hold `@` itself (Azure: user@server).
        ("myadmin@srv:secret@host.example.com:5432 app", "myadmin@srv@host.example.com:5432 app"),
        ("postgresql://myadmin@srv:se@cret@host.example.com:5432/app", "postgresql://myadmin@srv@host.example.com:5432/app"),
        ("alice@db.example.com:5432 app", "alice@db.example.com:5432 app"),
        ("db.example.com:5432 app", "db.example.com:5432 app"),
        ("postgresql://db.example.com:5432/app", "postgresql://db.example.com:5432/app"),
    ] {
        assert_eq!(profiles::without_password(typed), want, "{typed}");
    }
    for typed in ["alice:secret@db.example.com:5432 app", "postgresql://alice:secret@db.example.com:5432/app"] {
        let host = MockHost::new();
        host.activate::<DatabaseManager>().unwrap();
        host.answer_pick(&[0]).answer_input(typed);
        click(&host, "add-profile");
        let refilled: Vec<_> = host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::InputBox(options) => options.value,
                _ => None,
            })
            .collect();
        assert!(!refilled.is_empty(), "{typed}: the refused address is refilled");
        assert!(refilled.iter().all(|value| !value.contains("secret")), "{typed}: {refilled:?}");
    }
}

#[test]
fn escape_on_a_later_prompt_keeps_earlier_answers() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "verify-profile", json!({"profile_verified":true}));
    host.answer_pick(&[1]) // MySQL
        .answer_input("reader@db.example.com:3306 metrics")
        .dismiss_input() // Esc on the name
        .answer_input("reader@db.example.com:3306 metrics")
        .answer_input("Metrics")
        .answer_pick(&[]) // Esc on the environment
        .answer_input("Metrics again")
        .answer_pick(&[0])
        .answer_pick(&[0])
        .dismiss_input() // Esc on the password
        .answer_pick(&[0])
        .answer_input("password");
    click(&host, "add-profile");
    let prompts: Vec<_> = host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::InputBox(options) => Some(options),
            _ => None,
        })
        .collect();
    assert_eq!(prompts[2].value.as_deref(), Some("reader@db.example.com:3306 metrics"), "Esc on the name reopens the address with it kept");
    assert_eq!(prompts[4].value.as_deref(), Some("Metrics"), "Esc on the environment reopens the name with it kept");
    assert_eq!(prompts.last().unwrap().value, None, "the password is never filled in");
    let transports: Vec<_> = host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref() == Some("Transport security") => Some(items),
            _ => None,
        })
        .collect();
    assert_eq!(transports.len(), 2, "Esc on the password goes back to the transport");
    assert!(transports[1][0].picked && !transports[0][0].picked, "with the earlier choice marked");
    let catalog: Value = serde_json::from_slice(&host.storage()["saved-profiles"]).unwrap();
    let saved = &catalog["profiles"][0];
    assert_eq!((saved["name"].as_str(), saved["engine"].as_str()), (Some("Metrics again"), Some("mysql")));

    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    host.answer_pick(&[1]).dismiss_input().answer_pick(&[]);
    click(&host, "add-profile");
    let picks: Vec<_> = host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref() == Some("Database engine") => Some(items),
            _ => None,
        })
        .collect();
    assert_eq!(picks.len(), 2, "Esc on the address goes back to the engine");
    assert!(picks[1][1].picked && !picks[1][0].picked, "with MySQL still chosen");
    assert!(!host.storage().contains_key("saved-profiles"), "Esc on the first step cancels");
}

#[test]
fn ui_copy_uses_changes_and_connection() {
    let host = staged_update_fixture(None);
    assert_one_name_per_thing(&screen_texts(&host));
    click(&host, "review-edits");
    let texts = screen_texts(&host);
    assert_one_name_per_thing(&texts);
    assert!(texts.iter().any(|text| text == "Review changes"), "{texts:?}");
    assert!(texts.iter().any(|text| text == "Discard staged changes"), "{texts:?}");

    host.answer_pick(&[1]);
    driver_response(&host, "apply", json!({}));
    click(&host, "apply");
    let titles: Vec<_> = host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::QuickPick { options, .. } => options.title,
            _ => None,
        })
        .collect();
    assert!(titles.iter().any(|title| title == "Apply 1 staged change to orders?"), "{titles:?}");
    assert!(rendered(&host).contains("Applied 1 staged change."));
    assert_one_name_per_thing(&screen_texts(&host));

    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    host.answer_pick(&[0]).answer_input("tester@localhost:5432 sample");
    click(&host, "add-profile");
    let prompts: Vec<_> = host
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::InputBox(options) => options.prompt,
            _ => None,
        })
        .collect();
    assert!(prompts.iter().any(|prompt| prompt == "Connection name"), "{prompts:?}");
}

#[test]
fn pull_down_buttons_have_no_ellipsis() {
    let host = staged_update_fixture(None);
    select_row(&host, &rendered_table_key(&host), "0");
    let mut labels = Vec::new();
    let mut collect = |tree: &Value| {
        let mut nodes = vec![tree.clone()];
        while let Some(node) = nodes.pop() {
            if node["element"]["button"]["icon"] == "chevron-down" {
                labels.push(node["element"]["button"]["label"].as_str().unwrap().to_owned());
            }
            nodes.extend(node["children"].as_array().cloned().unwrap_or_default());
        }
    };
    collect(&host.render(VIEW).unwrap());
    driver_response(&host, "query", json!({"grid":keyed_rows(&["1", "2"])}));
    click(&host, "query");
    submit_text(&host, "sql-input-1-1", "SELECT 1");
    select_row(&host, &rendered_table_key(&host), "0");
    collect(&host.render(VIEW).unwrap());
    for label in ["Connection", "Schema", "Data Actions", "Query", "Results", "Selected Rows"] {
        assert!(labels.iter().any(|shown| shown == label), "{label} in {labels:?}");
    }
    assert!(labels.iter().all(|label| !label.ends_with('…')), "{labels:?}");
}

#[test]
fn data_actions_come_in_groups_with_destructive_items_last() {
    let host = two_row_table(None);
    enable_edits(&host);
    select_row(&host, &rendered_table_key(&host), "0");
    let labels = data_action_labels(&host);
    let position = |label: &str| labels.iter().position(|shown| shown == label).unwrap_or_else(|| panic!("{label} in {labels:?}"));
    let groups = ["Choose columns…", "Copy displayed page as CSV", "Review CSV import…", "Edit Row…", "Rows: Delete Row"];
    assert!(groups.windows(2).all(|pair| position(pair[0]) < position(pair[1])), "{labels:?}");
    assert!(position("Count rows") < position("Export entire object to CSV…"), "View before Copy and Export: {labels:?}");
    assert!(position("Review JSON Lines import…") < position("Add Row…"), "Import before Rows: {labels:?}");
    let first_destructive = labels.iter().position(|label| label.starts_with("Rows: ")).unwrap();
    assert!(labels[first_destructive..].iter().all(|label| label.starts_with("Rows: ")), "{labels:?}");
}

#[test]
fn the_sql_placeholder_names_the_run_keys_for_the_platform() {
    assert_eq!(view::sql_placeholder(Platform::Macos), "SELECT * FROM … · Cmd+Enter to run, Cmd+Shift+Enter to run the statement at the cursor");
    for platform in [Platform::Linux, Platform::Windows] {
        assert!(view::sql_placeholder(platform).contains("Ctrl+Enter to run"));
    }
    for platform in [Platform::Macos, Platform::Linux, Platform::Windows] {
        assert!(!view::sql_placeholder(platform).contains('⌘'));
    }
    let host = table_browser_fixture(json!({"grid":grid("row")}));
    click(&host, "query");
    assert!(rendered(&host).contains("Enter to run"));
}

const MANIFEST: &str = include_str!("../../codeyard-extension.toml");

/// Run is the SQL editor's own submit (Cmd/Ctrl+Enter), and Cancel is the view's Escape, so neither has a binding of its own.
#[test]
fn manifest_binds_new_tab_close_tab_refresh_and_apply_to_the_view() {
    let bindings: Vec<_> = MANIFEST.split("[[keybindings]]").skip(1).map(|table| table.split("\n[[").next().unwrap()).collect();
    let field = |table: &str, name: &str| {
        table.lines().find_map(|line| line.trim().strip_prefix(name)?.trim().strip_prefix('=')).map(|value| value.trim().trim_matches('"').to_owned())
    };
    let bound: Vec<_> = bindings.iter().map(|table| field(table, "command").unwrap()).collect();
    assert_eq!(bound, ["new-query-tab", "close-query-tab", "refresh", "apply-changes"]);
    for table in &bindings {
        assert_eq!(field(table, "when").as_deref(), Some("view == 'codeyard.database.database'"), "{table}");
        assert!(field(table, "key").is_some_and(|key| key.starts_with("secondary-")), "{table}");
        let command = field(table, "command").unwrap();
        assert!(MANIFEST.contains(&format!("id = \"{command}\"")), "{command} is declared under [[commands]]");
    }

    let host = staged_update_fixture(None);
    host.command("refresh", Value::Null).unwrap();
    assert!(shown_error().is_some_and(|error| error.contains("staged changes")), "{:?}", shown_error());
    host.command("apply-changes", Value::Null).unwrap();
    assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Review), "outside the review the key opens it first");
    host.answer_pick(&[1]);
    driver_response(&host, "apply", json!({}));
    host.command("apply-changes", Value::Null).unwrap();
    assert_eq!(workspace(|workspace| workspace.changes.len()), Some(0), "in the review the key applies after the confirmation");

    click(&host, "query");
    host.command("new-query-tab", Value::Null).unwrap();
    assert_eq!(workspace(|workspace| workspace.queries.tabs.len()), Some(2));
    host.command("close-query-tab", Value::Null).unwrap();
    assert_eq!(workspace(|workspace| workspace.queries.tabs.len()), Some(1));

    let empty = MockHost::new();
    empty.activate::<DatabaseManager>().unwrap();
    for command in ["new-query-tab", "close-query-tab", "refresh", "apply-changes"] {
        empty.command(command, Value::Null).unwrap();
    }
    assert!(empty.calls().iter().all(|call| !matches!(call, Call::Spawn(_) | Call::QuickPick { .. })), "with no connection the keys do nothing");
}

#[test]
fn an_older_host_gets_no_hints_selected_buttons_or_row_actions() {
    let host = MockHost::new();
    host.api_version("1.3.0");
    host.activate::<DatabaseManager>().unwrap();
    let clean = |host: &MockHost| {
        let output = rendered(host);
        for property in [r#""hint":"#, r#""selected":"#, r#""row-actions""#] {
            assert!(!output.contains(property), "{property} in {output}");
        }
        output
    };
    clean(&host);

    let host = two_row_table(Some("1.3.0"));
    assert!(clean(&host).contains("Turn on row edits from the access menu"));
    enable_edits(&host);
    let output = clean(&host);
    assert!(output.contains(r#""key":"delete-row""#), "the row buttons are there, without hints");
    click(&host, "query");
    for _ in 0..5 {
        click(&host, "new-query-tab");
    }
    let output = clean(&host);
    assert!(output.contains(r#""key":"close-query-tab""#), "{output}");
    click(&host, "close-query-tab");
    assert_eq!(tab_ids(&host.render(VIEW).unwrap()).len(), 5);
    clean(&host);
}
