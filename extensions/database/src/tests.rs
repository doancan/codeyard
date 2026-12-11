use codeyard_extension_test::{Call, MockHost, ProcessFixture};

use super::*;

mod actions;

const PROGRAM: &str = "./bin/database-driver";
const ROW_CHANGE_RECEIPT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn amount_update_guard() -> Value {
    json!({
        "sql":"SELECT id, amount FROM orders WHERE id = ?",
        "args":["1"],
        "original":{"id":{"kind":"text","text":"1"},"amount":{"kind":"text","text":"42"}}
    })
}

fn driver_response(host: &MockHost, operation: &str, response: Value) {
    host.process(PROGRAM, &[operation], ProcessFixture::ok(response.to_string().into_bytes()));
}

fn add_fixture_server(host: &MockHost) {
    driver_response(host, "verify-profile", json!({"profile_verified":true}));
    answer_server_setup(host);
    click(host, "add-profile");
}

fn answer_server_setup(host: &MockHost) {
    host.answer_pick(&[0])
        .answer_input("tester@localhost:5432 sample")
        .answer_input("Test server")
        .answer_pick(&[0])
        .answer_pick(&[0])
        .answer_input("fixture password");
}

fn add_second_fixture_server(host: &MockHost) {
    host.answer_pick(&[1])
        .answer_pick(&[1])
        .answer_input("reader@another.example:3306 metrics")
        .answer_input("Alpha services")
        .answer_pick(&[0])
        .answer_pick(&[0])
        .answer_input("second fixture password");
    click(host, "new-connection");
}

fn connection_landing_menu(host: &MockHost, button: &str, title: &str) -> Vec<String> {
    let before = host.calls().len();
    click(host, button);
    connection_picker_labels(&host.calls()[before..], title)
}

fn connection_picker_labels(calls: &[Call], title: &str) -> Vec<String> {
    calls
        .iter()
        .find_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref() == Some(title) => Some(items.iter().map(|item| item.label.clone()).collect()),
            _ => None,
        })
        .unwrap_or_default()
}

fn manage_connection_labels(host: &MockHost) -> Vec<String> {
    connection_landing_menu(host, "manage-connections", "Manage connections")
}

fn connection_landing_action(actions: &[String], label: &str) -> u32 {
    u32::try_from(actions.iter().position(|action| action == label).unwrap_or_else(|| panic!("{label} is missing from {actions:?}"))).unwrap()
}

#[test]
fn connection_landing_offers_one_new_connection_picker_and_gates_management() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    let output = rendered(&host);
    assert!(output.contains(r#""key":"new-connection""#));
    assert!(output.contains(r#""key":"manage-connections""#));
    assert!(!output.contains(r#""key":"saved-profiles""#));
    assert!(!output.contains("open-saved-profile-"));
    for key in ["open-file", "add-profile", "test-saved-connection", "edit-profile", "duplicate-profile", "forget-profile", "transfer-connection-settings"] {
        assert!(!output.contains(&format!(r#""key":"{key}""#)), "{key}");
    }
    assert_eq!(connection_landing_menu(&host, "new-connection", "New connection"), ["Open SQLite…", "Add server…"]);
    assert_eq!(manage_connection_labels(&host), ["Transfer connection settings…", "Check SQLite file integrity…"]);
    host.workspace_folders(&[]);
    assert!(!rendered(&host).contains(r#""key":"manage-connections""#));
    assert!(manage_connection_labels(&host).is_empty());
    host.workspace_folders(&["file:///work"]);

    host.answer_pick(&[0]).answer_pick(&[0]);
    click(&host, "new-connection");
    assert_eq!(last_driver_request(&host, "objects")["source"]["path"], driver::path(&host.uri("orders.db")));
    assert!(rendered(&host).contains("orders.db"));
}

#[test]
fn connection_landing_routes_saved_profiles_by_id_and_keeps_management_in_one_menu() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "disconnect");
    add_second_fixture_server(&host);
    assert_eq!(last_driver_request(&host, "verify-profile")["source"]["engine"], "mysql");
    click(&host, "disconnect");

    let catalog: Value = serde_json::from_slice(&host.storage()["saved-profiles"]).unwrap();
    let profile_key = |name| {
        let id = catalog["profiles"].as_array().unwrap().iter().find(|profile| profile["name"] == name).unwrap()["id"].as_u64().unwrap();
        format!("open-saved-profile-{id}")
    };
    let test_server = profile_key("Test server");
    let alpha_server = profile_key("Alpha services");
    assert_ne!(test_server, alpha_server);
    let output = rendered(&host);
    for text in [test_server.as_str(), alpha_server.as_str(), "Browse saved connections…"] {
        assert!(output.contains(text), "{text}");
    }
    let management = manage_connection_labels(&host);
    for label in
        ["Test saved connection…", "Edit saved connection…", "Duplicate saved connection…", "Forget saved connection…", "Transfer connection settings…"]
    {
        assert!(management.iter().any(|action| action == label), "{management:?}");
        assert!(!output.contains(label), "{label} should appear in the picker");
    }
    assert!(!management.iter().any(|label| label == "Close another connection…"));
    let before = host.calls().len();
    click(&host, &test_server);
    assert_eq!(last_driver_request(&host, "objects")["source"]["host"], "localhost");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. })));

    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());
    let parked = manage_connection_labels(&host);
    assert!(parked.iter().any(|label| label == "Test saved connection…"));
    assert!(parked.iter().any(|label| label == "Edit saved connection…"));
    assert!(parked.iter().any(|label| label == "Organize saved connections…"));
    assert!(parked.iter().any(|label| label == "Manage connection groups…"));
    assert!(parked.iter().all(|label| {
        !management.contains(label)
            || matches!(label.as_str(), "Test saved connection…" | "Edit saved connection…" | "Organize saved connections…" | "Manage connection groups…")
    }));
    let close = connection_landing_action(&parked, "Close another connection…");
    host.answer_pick(&[close]).answer_pick(&[0]);
    click(&host, "manage-connections");
    assert!(connection_scope(&host).is_none());
    assert_eq!(manage_connection_labels(&host), management);

    let before = host.calls().len();
    host.answer_pick(&[0]);
    click(&host, "saved-profiles");
    assert_eq!(last_driver_request(&host, "objects")["source"]["host"], "another.example");
    assert!(host.calls()[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.placeholder.as_deref() == Some("Search names or environments") && items.len() == 2)));
    click(&host, "disconnect");
    let forget = connection_landing_action(&management, "Forget saved connection…");
    host.answer_pick(&[forget]).answer_pick(&[1]).answer_pick(&[1]);
    click(&host, "manage-connections");
    let output = rendered(&host);
    assert!(!output.contains(&test_server) && output.contains(&alpha_server));

    let catalog = host.storage();
    let before = host.calls().len();
    click(&host, &test_server);
    assert!(connection_scope(&host).is_none());
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::QuickPick { .. } | Call::SecretGet(_))));
    assert_eq!(host.storage(), catalog);
}

#[test]
fn organized_connections_persist_and_route_pinned_and_group_pickers() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "disconnect");
    add_second_fixture_server(&host);
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());

    let catalog = || serde_json::from_slice::<Value>(&host.storage()["saved-profiles"]).unwrap();
    let original = catalog();
    let id = |name| original["profiles"].as_array().unwrap().iter().find(|profile| profile["name"] == name).unwrap()["id"].as_u64().unwrap().to_string();
    let test_id = id("Test server");
    let alpha_id = id("Alpha services");
    let test_key = format!("open-saved-profile-{test_id}");
    let alpha_key = format!("open-saved-profile-{alpha_id}");
    let initial = rendered(&host);
    assert!(!initial.contains("browse-profile-groups"));
    assert!(initial.find(&alpha_key).unwrap() < initial.find(&test_key).unwrap());

    let before_organization = host.calls().len();
    let secrets = host.secrets();
    let organize_index = connection_landing_action(&manage_connection_labels(&host), "Organize saved connections…");
    let organize = |answers: &[u32]| {
        let before = host.calls().len();
        host.answer_pick(&[organize_index]);
        for &answer in answers {
            host.answer_pick(&[answer]);
        }
        click(&host, "manage-connections");
        host.calls()[before..].to_vec()
    };
    let profile_index = |name: &str| {
        let profiles = connection_picker_labels(&organize(&[]), "Choose a connection to organize");
        let choice = profiles.iter().position(|label| label == name || label.ends_with(&format!(" · {name}"))).unwrap();
        u32::try_from(choice).unwrap()
    };
    let organize_action = |name, label| {
        let calls = organize(&[profile_index(name)]);
        connection_landing_action(&connection_picker_labels(&calls, &format!("Organize {name}")), label)
    };
    let pin = organize_action("Test server", "Pin connection");
    organize(&[profile_index("Test server"), pin]);
    let move_to_group = organize_action("Test server", "Move to a group…");
    let calls = organize(&[profile_index("Test server"), move_to_group]);
    assert_eq!(connection_picker_labels(&calls, "Choose a connection group"), ["New group…"]);

    host.dismiss_input();
    let before_cancel = catalog();
    organize(&[profile_index("Test server"), move_to_group, 0]);
    assert_eq!(catalog(), before_cancel);

    host.answer_input("Operations");
    organize(&[profile_index("Test server"), move_to_group, 0]);
    let after_test = catalog();
    assert_eq!(after_test["organization"][&test_id], json!({"pinned":true,"group":"Operations"}));
    assert!(after_test["organization"].get(&alpha_id).is_none());
    let alpha_group = organize_action("Alpha services", "Move to a group…");
    let group_options = organize(&[profile_index("Alpha services"), alpha_group]);
    assert_eq!(connection_picker_labels(&group_options, "Choose a connection group"), ["New group…", "Operations"]);
    host.answer_input("Analytics");
    organize(&[profile_index("Alpha services"), alpha_group, 0]);
    let organized = catalog();
    assert_eq!(organized["profiles"], original["profiles"]);
    assert_eq!(organized["organization"][&test_id], after_test["organization"][&test_id]);
    assert_eq!(organized["organization"][&alpha_id], json!({"group":"Analytics"}));
    assert_eq!(host.secrets(), secrets);
    assert!(
        host.calls()[before_organization..]
            .iter()
            .all(|call| { !matches!(call, Call::Spawn(_) | Call::SecretGet(_) | Call::SecretSet { .. } | Call::SecretDelete(_)) })
    );

    host.reload::<DatabaseManager>().unwrap();
    assert_eq!(catalog(), organized);
    let landing = rendered(&host);
    assert!(landing.find(&test_key).unwrap() < landing.find(&alpha_key).unwrap());
    for label in ["Pinned", "Group · Operations", "browse-profile-groups"] {
        assert!(landing.contains(label), "{landing}");
    }
    let before = host.calls().len();
    click(&host, "saved-profiles");
    let calls = host.calls();
    let saved = calls[before..].iter().find_map(|call| match call {
        Call::QuickPick { items, .. } => Some(items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>()),
        _ => None,
    });
    let saved = saved.unwrap();
    assert_eq!(saved.len(), 2);
    assert!(saved[0].starts_with("Pinned · Operations") && saved[0].ends_with("Test server"), "{saved:?}");
    assert!(saved[1].starts_with("Analytics") && saved[1].ends_with("Alpha services"), "{saved:?}");

    let groups = connection_landing_menu(&host, "browse-profile-groups", "Browse saved connection groups");
    assert_eq!(groups, ["Analytics", "Operations"]);
    let operations = connection_landing_action(&groups, "Operations");
    let before = host.calls().len();
    host.answer_pick(&[operations]);
    click(&host, "browse-profile-groups");
    let members = connection_picker_labels(&host.calls()[before..], "Connections in Operations");
    assert_eq!(members.len(), 1);
    assert!(members[0].ends_with("Test server"), "{members:?}");
    assert!(connection_scope(&host).is_none());
    host.answer_pick(&[operations]).answer_pick(&[0]);
    click(&host, "browse-profile-groups");
    let request = last_driver_request(&host, "objects");
    assert_eq!(request["source"]["host"], "localhost");
    assert!(connection_scope(&host).is_some());
}

#[test]
fn connection_group_maintenance_moves_renames_and_clears_only_membership() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "disconnect");
    add_second_fixture_server(&host);
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());

    let catalog = || serde_json::from_slice::<Value>(&host.storage()["saved-profiles"]).unwrap();
    let original = catalog();
    let profile_id =
        |name| original["profiles"].as_array().unwrap().iter().find(|profile| profile["name"] == name).unwrap()["id"].as_u64().unwrap().to_string();
    let test_id = profile_id("Test server");
    let alpha_id = profile_id("Alpha services");
    let before = host.calls().len();
    let secrets = host.secrets();
    let actions = manage_connection_labels(&host);
    let organize = connection_landing_action(&actions, "Organize saved connections…");
    let groups = connection_landing_action(&actions, "Manage connection groups…");
    host.answer_pick(&[organize]).answer_pick(&[1]).answer_pick(&[0]);
    click(&host, "manage-connections");
    let pinned = catalog();
    assert_eq!(pinned["organization"][&test_id], json!({"pinned":true}));

    let manage_groups = |answers: &[&[u32]]| {
        let before = host.calls().len();
        host.answer_pick(&[groups]);
        for answer in answers {
            host.answer_pick(answer);
        }
        click(&host, "manage-connections");
        host.calls()[before..].to_vec()
    };
    let group_actions = || connection_picker_labels(&manage_groups(&[]), "Manage connection groups");
    assert_eq!(group_actions(), ["Move connections to a group…"]);
    let move_connections = connection_landing_action(&group_actions(), "Move connections to a group…");
    let move_picker = manage_groups(&[&[move_connections]]);
    assert_eq!(catalog(), pinned, "dismissing the connection picker must preserve storage");
    let targets = connection_picker_labels(&move_picker, "Choose connections to move");
    assert_eq!(targets.len(), 2);
    assert!(targets[0].starts_with("Pinned") && targets[0].ends_with("Test server"), "{targets:?}");
    assert!(targets[1].ends_with("Alpha services"), "{targets:?}");
    assert!(move_picker.iter().any(|call| matches!(call, Call::QuickPick { options, .. }
        if options.title.as_deref() == Some("Choose connections to move") && options.many)));

    let destination = manage_groups(&[&[move_connections], &[0, 1]]);
    assert_eq!(connection_picker_labels(&destination, "Choose a connection group"), ["New group…"]);
    host.answer_input("Operations");
    manage_groups(&[&[move_connections], &[0, 1], &[0]]);
    let moved = catalog();
    assert_eq!(moved["version"], 9);
    assert_eq!(moved["profiles"], original["profiles"]);
    assert_eq!(moved["organization"][&test_id], json!({"pinned":true,"group":"Operations"}));
    assert_eq!(moved["organization"][&alpha_id], json!({"group":"Operations"}));
    let existing_destination = manage_groups(&[&[move_connections], &[0]]);
    assert_eq!(connection_picker_labels(&existing_destination, "Choose a connection group"), ["New group…", "Operations"]);
    manage_groups(&[&[move_connections], &[0], &[1]]);
    assert_eq!(catalog(), moved, "moving to the current group is a no-op");

    let rename = connection_landing_action(&group_actions(), "Rename a group…");
    let rename_picker = manage_groups(&[&[rename]]);
    assert_eq!(connection_picker_labels(&rename_picker, "Choose a group to rename"), ["Operations"]);
    host.dismiss_input();
    let rename_input = manage_groups(&[&[rename], &[0]]);
    assert!(rename_input.iter().any(|call| matches!(call, Call::InputBox(options)
        if options.prompt.as_deref() == Some("New connection group name") && options.value.as_deref() == Some("Operations"))));
    assert_eq!(catalog(), moved, "dismissing the rename input must preserve storage");
    host.answer_input("OPERATIONS");
    manage_groups(&[&[rename], &[0]]);
    let renamed = catalog();
    assert_eq!(renamed["profiles"], original["profiles"]);
    assert_eq!(renamed["organization"][&test_id], json!({"pinned":true,"group":"OPERATIONS"}));
    assert_eq!(renamed["organization"][&alpha_id], json!({"group":"OPERATIONS"}));
    assert_eq!(connection_landing_menu(&host, "browse-profile-groups", "Browse saved connection groups"), ["OPERATIONS"]);
    assert!(rendered(&host).contains("Group · OPERATIONS"));

    let clear_group = connection_landing_action(&group_actions(), "Clear group membership…");
    let clear_picker = manage_groups(&[&[clear_group]]);
    assert_eq!(connection_picker_labels(&clear_picker, "Choose a group to clear"), ["OPERATIONS"]);
    let confirmation = manage_groups(&[&[clear_group], &[0]]);
    let buttons = confirmation
        .iter()
        .find_map(|call| match call {
            Call::QuickPick { options, items } if options.title.as_deref().is_some_and(|title| title.starts_with("Ungroup ")) => {
                Some(items.iter().map(|item| item.label.clone()).collect::<Vec<_>>())
            }
            _ => None,
        })
        .unwrap();
    let cancel = connection_landing_action(&buttons, "Cancel");
    let ungroup = connection_landing_action(&buttons, "Ungroup connections");
    manage_groups(&[&[clear_group], &[0], &[cancel]]);
    assert_eq!(catalog(), renamed);
    manage_groups(&[&[clear_group], &[0], &[ungroup]]);
    let cleared = catalog();
    assert_eq!(cleared["version"], 9);
    assert_eq!(cleared["organization"], pinned["organization"]);
    assert_eq!(cleared["profiles"], original["profiles"]);
    assert_eq!(group_actions(), ["Move connections to a group…"]);
    assert!(!rendered(&host).contains("browse-profile-groups"));
    assert!(connection_scope(&host).is_none());
    assert_eq!(host.secrets(), secrets);
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::SecretGet(_) | Call::SecretSet { .. } | Call::SecretDelete(_))));
}

#[test]
fn server_setup_does_not_save_an_unconfirmed_profile() {
    for (reply, message) in [(json!({"error":"TLS verification failed"}), "TLS verification failed"), (json!({}), "did not confirm the connection settings")] {
        let host = MockHost::new();
        host.activate::<DatabaseManager>().unwrap();
        driver_response(&host, "verify-profile", reply);
        answer_server_setup(&host);
        click(&host, "add-profile");
        assert!(rendered(&host).contains(message));
        assert!(host.storage().is_empty());
        assert!(host.secrets().is_empty());
        assert!(connection_scope(&host).is_none());
        let operations = host
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::Spawn(command) => Some(command.args),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(operations, [["verify-profile"]]);
    }
}

#[test]
fn server_setup_does_not_save_when_the_host_refuses_verification() {
    let host = MockHost::new();
    host.untrusted();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "verify-profile", json!({"profile_verified":true}));
    answer_server_setup(&host);
    click(&host, "add-profile");
    let output = rendered(&host);
    assert!(output.contains("untrusted"), "{output}");
    assert!(host.storage().is_empty());
    assert!(host.secrets().is_empty());
    assert!(connection_scope(&host).is_none());
}

#[test]
fn server_setup_verifies_before_saving_and_shows_when_opening_fails_afterward() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"error":"Catalog could not be loaded"}));
    add_fixture_server(&host);
    let calls = host.calls();
    let verify = calls.iter().position(|call| matches!(call, Call::Spawn(command) if command.args == ["verify-profile"])).unwrap();
    let save = calls.iter().position(|call| matches!(call, Call::SecretSet { .. })).unwrap();
    let open = calls.iter().position(|call| matches!(call, Call::Spawn(command) if command.args == ["objects"])).unwrap();
    assert!(verify < save && save < open);
    let envelope = last_driver_request(&host, "verify-profile");
    assert_eq!(envelope["source"]["password"], "fixture password");
    assert_eq!(envelope["source"]["host"], "localhost");
    assert_eq!(envelope["source"]["database"], "sample");
    assert!(envelope.get("sql").is_none());
    let output = rendered(&host);
    assert!(output.contains("Saved connection · Test server") && output.contains("Catalog could not be loaded"));
    assert!(!output.contains("fixture password"));
    assert_eq!(host.secrets().len(), 1);
    assert!(connection_scope(&host).is_none());
}

#[test]
fn certificate_setup_loads_the_revised_keychain_for_normal_operations() {
    let host = MockHost::new();
    host.manifest(include_str!("../codeyard-extension.toml"));
    host.activate::<DatabaseManager>().unwrap();
    let chain = "-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----\n";
    let key = format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", "A".repeat(2600));
    host.file("certs/client.crt", chain.as_bytes().to_vec()).file("certs/client.key", key.as_bytes().to_vec());
    driver_response(&host, "verify-profile", json!({"profile_verified":true}));
    driver_response(&host, "objects", json!({"objects":[]}));
    host.answer_pick(&[0])
        .answer_input("reader@db.example:5432 sample")
        .answer_input("mTLS server")
        .answer_pick(&[2])
        .answer_pick(&[2])
        .answer_pick(&[0])
        .answer_pick(&[0])
        .answer_input("interactive fixture password");
    click(&host, "add-profile");
    let output = rendered(&host);
    assert!(output.contains("mTLS server") && !output.contains("PRIVATE KEY"), "{output}");
    let verify = last_driver_request(&host, "verify-profile");
    let open = last_driver_request(&host, "objects");
    assert_eq!(verify["source"], open["source"]);
    assert_eq!(open["source"]["client_certificate_pem"], chain);
    assert_eq!(open["source"]["client_private_key_pem"], key);
    assert_eq!(open["source"]["local_plaintext"], false);
    let secrets = host.secrets();
    assert!(secrets.len() >= 2 && secrets.values().all(|part| part.len() <= 2048));
    for metadata in host.storage().values() {
        let text = String::from_utf8_lossy(metadata);
        assert!(!text.contains("PRIVATE KEY") && !text.contains("client.key") && !text.contains("interactive fixture password"));
    }
}

#[test]
fn connection_template_export_excludes_credentials_permissions_and_local_tls_files() {
    let host = MockHost::new();
    host.manifest(include_str!("../codeyard-extension.toml"));
    host.activate::<DatabaseManager>().unwrap();
    let chain = "-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----\n";
    let key = "-----BEGIN PRIVATE KEY-----\nQUJD\n-----END PRIVATE KEY-----\n";
    host.file("certs/client.crt", chain.as_bytes().to_vec()).file("certs/client.key", key.as_bytes().to_vec());
    driver_response(&host, "verify-profile", json!({"profile_verified":true}));
    driver_response(&host, "objects", json!({"objects":[]}));
    host.answer_pick(&[0])
        .answer_input("reader@db.example:5544 sample")
        .answer_input("Operations server")
        .answer_pick(&[0])
        .answer_pick(&[2])
        .answer_pick(&[0])
        .answer_pick(&[0])
        .answer_input("secret export fixture");
    click(&host, "add-profile");
    assert_eq!(last_driver_request(&host, "verify-profile")["source"]["client_certificate_pem"], chain);
    click(&host, "disconnect");
    host.answer_pick(&[0]).answer_pick(&[3]).answer_pick(&[1]);
    click(&host, "edit-profile");
    host.answer_pick(&[0]);
    click(&host, "saved-profiles");
    assert_eq!(last_driver_request(&host, "objects")["source"]["read_only"], false);
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());

    let storage = host.storage();
    let secrets = host.secrets();
    let before = host.calls().len();
    host.answer_pick(&[1]).answer_pick(&[0]).dismiss_input();
    click(&host, "transfer-connection-settings");
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::QuickPick { items, .. }
        if items.iter().map(|item| item.label.as_str()).eq(["Import connection settings…","Export connection settings…"]))));
    assert!(calls[before..].iter().any(|call| matches!(call, Call::InputBox(options)
        if options.value.as_deref() == Some("connection.codeyard-connection.json"))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::SecretGet(_) | Call::ReadFile(_))));

    driver_response(&host, "export-connection-template", json!({"transfer":{"rows":0}}));
    let path = "exports/operations.codeyard-connection.json";
    host.answer_pick(&[1]).answer_pick(&[0]).answer_input(path);
    click(&host, "transfer-connection-settings");
    let request = last_driver_request(&host, "export-connection-template");
    assert_eq!(
        request["connection_template"],
        json!({
            "version":1,"name":"Operations server","engine":"postgres","host":"db.example","port":5544,
            "database":"sample","user":"reader","environment":"development"
        })
    );
    assert_eq!(request["transfer"], json!({"path":path}));
    for field in ["source", "sql", "parameters", "object"] {
        assert!(request.get(field).is_none(), "{field} was included in the connection settings export");
    }
    let encoded = request.to_string();
    for credential in ["secret export fixture", "BEGIN CERTIFICATE", "BEGIN PRIVATE KEY", "certs/client"] {
        assert!(!encoded.contains(credential));
    }
    let calls = host.calls();
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::SecretGet(_) | Call::SecretSet { .. } | Call::ReadFile(_) | Call::WriteFile { .. })));
    let commands = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) => Some(command),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].args, ["export-connection-template"]);
    assert_eq!(commands[0].cwd.as_deref(), Some(host.uri("").trim_end_matches('/')));
    assert!(rendered(&host).contains(path));
    assert_eq!(host.storage(), storage);
    assert_eq!(host.secrets(), secrets);

    host.workspace_folders(&[]);
    assert!(!manage_connection_labels(&host).iter().any(|label| label == "Transfer connection settings…"));
    let before = host.calls().len();
    click(&host, "transfer-connection-settings");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
}

fn connection_settings_fixture() -> Value {
    json!({
        "version":1,"name":"Imported operations","engine":"postgres","host":"db.example","port":5544,
        "database":"sample","user":"reader","environment":"development"
    })
}

#[test]
fn connection_template_import_reviews_the_endpoint_and_verifies_fresh_read_only_settings() {
    let host = MockHost::new();
    host.manifest(include_str!("../codeyard-extension.toml"));
    let path = "incoming.codeyard-connection.json";
    let ca = "-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----\n";
    host.file(path, connection_settings_fixture().to_string().into_bytes()).file("certs/local-ca.crt", ca.as_bytes().to_vec());
    host.activate::<DatabaseManager>().unwrap();
    assert!(manage_connection_labels(&host).iter().any(|label| label == "Transfer connection settings…"));
    host.answer_pick(&[0]).answer_pick(&[0]).answer_pick(&[0]);
    click(&host, "transfer-connection-settings");
    let calls = host.calls();
    assert!(calls.iter().any(|call| matches!(call, Call::ReadFile(uri) if *uri == host.uri(path))));
    assert!(calls.iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref().is_some_and(|title| title.contains("Imported operations") && title.contains("PostgreSQL") && title.contains("Development"))
            && items.first().is_some_and(|item| item.label == "Cancel")
            && items.get(1).is_some_and(|item| item.label == "Import connection" && item.detail.as_deref() == Some("reader@db.example:5544 sample")))));
    assert!(calls.iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_) | Call::SecretSet { .. })));
    assert!(host.storage().is_empty() && host.secrets().is_empty());

    let answer = || {
        host.answer_pick(&[0]).answer_pick(&[0]).answer_pick(&[1]).answer_pick(&[1]).answer_pick(&[0]).answer_input("fresh import password");
        click(&host, "transfer-connection-settings");
    };
    host.process_once(PROGRAM, &["verify-profile"], ProcessFixture::ok(br#"{"error":"Could not verify imported transport."}"#.to_vec()));
    driver_response(&host, "verify-profile", json!({"profile_verified":true}));
    answer();
    assert!(rendered(&host).contains("Could not verify imported transport."));
    assert!(host.storage().is_empty() && host.secrets().is_empty());

    let before = host.calls().len();
    answer();
    let request = last_driver_request(&host, "verify-profile");
    let source = &request["source"];
    assert_eq!(source["engine"], "postgres");
    assert_eq!(source["host"], "db.example");
    assert_eq!(source["port"], 5544);
    assert_eq!(source["database"], "sample");
    assert_eq!(source["user"], "reader");
    assert_eq!(source["password"], "fresh import password");
    assert_eq!(source["ca_certificate_pem"], ca);
    assert_eq!(source["local_plaintext"], false);
    assert_eq!(source["read_only"], true);
    let calls = host.calls();
    let imported = &calls[before..];
    let probe = imported.iter().position(|call| matches!(call, Call::Spawn(command) if command.args == ["verify-profile"])).unwrap();
    let save = imported.iter().position(|call| matches!(call, Call::SecretSet { .. })).unwrap();
    assert!(probe < save);
    assert!(imported[..probe].iter().any(|call| matches!(call, Call::InputBox(options) if options.password)));
    assert!(imported.iter().all(|call| !matches!(call, Call::Spawn(command) if command.args != ["verify-profile"])));
    assert!(rendered(&host).contains("Imported operations"));
    assert!(!rendered(&host).contains("fresh import password"));
    assert!(connection_scope(&host).is_none());
    assert_eq!(host.secrets().len(), 1);
    assert!(host.storage().values().all(|bytes| !String::from_utf8_lossy(bytes).contains("fresh import password")));

    driver_response(&host, "objects", json!({"objects":[]}));
    host.answer_pick(&[0]);
    click(&host, "saved-profiles");
    assert_eq!(last_driver_request(&host, "objects")["source"], *source);
}

#[test]
fn connection_template_rejects_private_or_unknown_fields_before_prompting_for_credentials() {
    let path = "incoming.codeyard-connection.json";
    for (field, value) in [
        ("password", json!("untrusted proposed password")),
        ("access", json!("review_writes")),
        ("ca_certificate_pem", json!("untrusted trust setting")),
        ("client_private_key_pem", json!("untrusted private key")),
        ("local_plaintext", json!(true)),
    ] {
        let host = MockHost::new();
        let mut template = connection_settings_fixture();
        template[field] = value;
        host.file(path, template.to_string().into_bytes());
        host.activate::<DatabaseManager>().unwrap();
        host.answer_pick(&[0]).answer_pick(&[0]).answer_pick(&[1]).answer_pick(&[0]).answer_input("unused local credential");
        click(&host, "transfer-connection-settings");
        let calls = host.calls();
        assert!(calls.iter().any(|call| matches!(call, Call::ReadFile(uri) if *uri == host.uri(path))), "{field}");
        assert!(
            calls.iter().all(|call| !matches!(call, Call::QuickPick { items, .. } if items.iter().any(|item| item.label == "Import connection"))),
            "{field}"
        );
        assert!(calls.iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_) | Call::SecretSet { .. })), "{field}");
        assert!(!rendered(&host).contains("untrusted proposed password"));
        assert!(host.storage().is_empty() && host.secrets().is_empty(), "{field}");
        assert!(connection_scope(&host).is_none());
    }
}

fn click(host: &MockHost, name: &str) {
    host.view_event(VIEW, json!({ "click": { "path": event_path(host, name) } })).unwrap();
}

fn connection_scope(host: &MockHost) -> Option<String> {
    host.render(VIEW).unwrap()["key"].as_str().map(str::to_owned)
}

fn event_path(host: &MockHost, name: &str) -> Vec<String> {
    connection_scope(host).into_iter().chain([name.to_owned()]).collect()
}

fn change_text(host: &MockHost, name: &str, text: &str) {
    host.view_event(VIEW, json!({"change":{"path":event_path(host, name),"value":{"text":text}}})).unwrap();
}

fn submit_text(host: &MockHost, name: &str, text: &str) {
    host.view_event(VIEW, json!({"submit":{"path":event_path(host, name),"text":text}})).unwrap();
}

fn select_row(host: &MockHost, name: &str, row: &str) {
    select_rows(host, name, &[row]);
}

fn select_rows(host: &MockHost, name: &str, rows: &[&str]) {
    host.view_event(VIEW, json!({"select":{"path":event_path(host, name),"rows":rows}})).unwrap();
}

#[test]
fn sqlite_migration_test_uses_retained_steps_and_requires_confirmation_from_driver() {
    for validated in [1, 2] {
        let host = MockHost::new();
        host.activate::<DatabaseManager>().unwrap();
        host.file("destination.db", Vec::new()).answer_pick(&[0]);
        driver_response(&host, "objects", json!({"objects":[]}));
        click(&host, "open-file");
        let statements = [
            (driver::MigrationStepKind::CreateTable, "orders", "CREATE TABLE orders (id INTEGER);"),
            (driver::MigrationStepKind::AddColumn, "orders", "ALTER TABLE main.\"orders\" ADD COLUMN \"note\" TEXT;"),
        ];
        workspace(|workspace| {
            workspace.pane = Pane::Migration;
            workspace.grid = Some(Grid { columns: vec!["Object".into()], rows: Vec::new(), more_rows: false, hidden_columns: 0 });
            workspace.migration = Some(MigrationSql {
                sql: statements.iter().map(|&(_, _, sql)| sql).collect::<Vec<_>>().join("\n"),
                statements: statements.len(),
                sqlite_steps: statements.iter().map(|&(kind, table, sql)| driver::MigrationStep { kind, table: table.into(), sql: sql.into() }).collect(),
                validated_snapshot: false,
            });
        });
        driver_response(&host, "validate-sqlite-migration", json!({"migration_validated":validated}));
        click(&host, "validate-migration");
        let output = rendered(&host);
        assert_eq!(output.contains("Generated statements passed"), validated == 2, "{output}");
        assert_eq!(output.contains("The driver did not confirm"), validated == 1, "{output}");
        let request = host
            .calls()
            .into_iter()
            .find_map(|call| match call {
                Call::Spawn(command) if command.args == ["validate-sqlite-migration"] => command.stdin,
                _ => None,
            })
            .expect("snapshot validation request");
        let envelope: Value = serde_json::from_slice(&request).unwrap();
        assert_eq!(envelope["source"]["engine"], "sqlite");
        assert_eq!(
            envelope["migration"],
            json!([
                {"kind":"create-table", "table":"orders", "sql":statements[0].2},
                {"kind":"add-column", "table":"orders", "sql":statements[1].2},
            ])
        );
        assert!(envelope.get("sql").is_none());
    }
}

fn rendered(host: &MockHost) -> String {
    host.render(VIEW).unwrap().to_string()
}

#[test]
fn opening_keeps_the_connection_when_the_initial_data_preview_fails() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"error":"Initial table is unavailable."}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    let output = rendered(&host);
    assert!(output.contains("orders.db") && output.contains("Initial table is unavailable."), "{output}");
    click(&host, "query");
    assert!(rendered(&host).contains("sql-input-1-1"));
}

fn grid(value: &str) -> Value {
    json!({ "columns": ["id", "amount"], "rows": [[{"kind":"text","text":"1"}, {"kind":"text","text":value}]], "more_rows": false, "hidden_columns": 0 })
}

fn spawn_count(host: &MockHost) -> usize {
    host.calls().iter().filter(|call| matches!(call, Call::Spawn(_))).count()
}

fn table_browser_fixture(response: Value) -> MockHost {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", response);
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host
}

fn grid_table_key(node: &Value) -> Option<String> {
    if let Some(key) = node["key"].as_str().filter(|key| key.starts_with("grid-")) {
        return Some(key.to_owned());
    }
    node["children"].as_array()?.iter().find_map(grid_table_key)
}

fn rendered_table_key(host: &MockHost) -> String {
    grid_table_key(&host.render(VIEW).unwrap()).expect("a grid table is on screen")
}

fn keyed_rows(values: &[&str]) -> Value {
    let rows: Vec<Value> = values.iter().map(|value| json!([{"kind":"text","text":value}, {"kind":"text","text":"v"}])).collect();
    json!({ "columns": ["id", "amount"], "rows": rows, "more_rows": false, "hidden_columns": 0 })
}

fn two_object_fixture(rows: &[&str]) -> MockHost {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"},{"schema":"","name":"receipts","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":keyed_rows(rows)}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host
}

fn next_data(host: &MockHost, grid: Value) {
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(json!({"grid":grid}).to_string().into_bytes()));
}

fn selected_data(_host: &MockHost) -> Vec<usize> {
    workspace(|workspace| workspace.selected_data_rows.clone()).unwrap()
}

#[test]
fn refreshing_the_same_object_keeps_the_table_key() {
    let host = two_object_fixture(&["a", "b", "c"]);
    let key = rendered_table_key(&host);
    select_rows(&host, &key, &["0", "2"]);
    assert_eq!(selected_data(&host), [0, 2]);

    next_data(&host, keyed_rows(&["a", "b", "c"]));
    click(&host, "refresh");
    assert_eq!(rendered_table_key(&host), key, "identical rows keep the table");
    assert_eq!(selected_data(&host), [0, 2]);
    select_rows(&host, &key, &["1"]);
    assert_eq!(selected_data(&host), [1], "the kept key still accepts selection");

    let mut paged = keyed_rows(&["x", "y"]);
    paged["more_rows"] = json!(true);
    next_data(&host, paged);
    select_row(&host, "database-objects", "object-1");
    let other = rendered_table_key(&host);
    assert_ne!(other, key, "another object is another table");
    assert!(selected_data(&host).is_empty());

    next_data(&host, keyed_rows(&["z"]));
    click(&host, "next");
    assert_ne!(rendered_table_key(&host), other, "another page is another table");
}

#[test]
fn a_refresh_that_moves_or_removes_selected_rows_resets_the_table() {
    for rows in [&["a", "x", "b"][..], &["a"][..]] {
        let host = two_object_fixture(&["a", "b", "c"]);
        let key = rendered_table_key(&host);
        select_row(&host, &key, "1");
        assert_eq!(workspace(|workspace| workspace.row), Some(Some(1)));
        next_data(&host, keyed_rows(rows));
        click(&host, "refresh");
        assert_ne!(rendered_table_key(&host), key, "{rows:?}");
        assert!(selected_data(&host).is_empty());
        assert_eq!(workspace(|workspace| workspace.row), Some(None));
    }
}

#[test]
fn a_refresh_that_hides_a_selected_row_behind_the_find_resets_the_table() {
    let host = two_object_fixture(&["apple", "banana", "avocado"]);
    click(&host, "toggle-data-find");
    let find = workspace(|workspace| workspace.data_find_key()).unwrap();
    change_text(&host, &find, "a");
    let key = rendered_table_key(&host);
    select_rows(&host, &key, &["0", "2"]);
    assert_eq!(selected_data(&host), [0, 2]);
    next_data(&host, keyed_rows(&["apple", "banana", "avocado"]));
    click(&host, "refresh");
    assert_eq!(rendered_table_key(&host), key);
    assert_eq!(selected_data(&host), [0, 2]);

    let key = rendered_table_key(&host);
    next_data(&host, keyed_rows(&["pear", "banana", "avocado"]));
    click(&host, "refresh");
    assert_ne!(rendered_table_key(&host), key, "row 0 no longer matches the find");
    assert!(selected_data(&host).is_empty());
    assert_eq!(workspace(|workspace| workspace.row), Some(None));
}

#[test]
fn a_selection_made_while_the_grid_refreshes_resets_the_table() {
    let host = two_object_fixture(&["a", "b", "c"]);
    let key = rendered_table_key(&host);
    select_row(&host, &key, "0");
    SESSION.with(|session| session.borrow_mut().busy = true);
    select_row(&host, &key, "2");
    SESSION.with(|session| session.borrow_mut().busy = false);
    assert_eq!(selected_data(&host), [0], "the event during the refresh is not recorded");
    next_data(&host, keyed_rows(&["a", "b", "c"]));
    click(&host, "refresh");
    assert_ne!(rendered_table_key(&host), key, "the host selection no longer matches, so the table is re-created");
    assert!(selected_data(&host).is_empty());
}

#[test]
fn connection_access_requires_confirmation_and_preserves_the_current_table() {
    let host = table_browser_fixture(json!({"grid":grid("keep the current preview")}));
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let scope = connection_scope(&host);
    let spawns = spawn_count(&host);
    assert!(rendered(&host).contains("Read-only"));
    assert_eq!(connection_landing_menu(&host, "connection-access", "Connection access"), ["Cancel", "Enable row edits…"]);

    host.answer_pick(&[1]).answer_pick(&[0]);
    click(&host, "connection-access");
    assert_eq!(workspace(|workspace| workspace.edit_enabled), Some(false));

    host.answer_pick(&[1]).answer_pick(&[1]);
    click(&host, "connection-access");
    assert!(rendered(&host).contains("Row edits on"));
    assert_eq!(connection_landing_menu(&host, "connection-access", "Connection access"), ["Cancel", "Turn off row edits"]);

    host.answer_pick(&[1]);
    click(&host, "connection-access");
    let output = rendered(&host);
    assert!(output.contains("Read-only") && output.contains("keep the current preview") && output.contains("Row edits are off for this connection."));
    assert_eq!(workspace(|workspace| workspace.edit_enabled), Some(false));
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(spawn_count(&host), spawns);
}

#[test]
fn connection_access_keeps_an_unstaged_insert_draft() {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    host.answer_pick(&[1]).answer_pick(&[1]);
    click(&host, "connection-access");
    insert_columns_fixture(&host);
    host.answer_pick(&[2]).answer_pick(&[0]).answer_input("84").answer_pick(&[]);
    click(&host, "insert-row");

    let spawns = spawn_count(&host);
    assert_eq!(connection_landing_menu(&host, "connection-access", "Connection access"), ["Close"]);
    assert!(host.calls().iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Connection access")
            && items[0].detail.as_deref() == Some("Finish or discard row drafts before turning off row edits."))));
    assert_eq!(workspace(|workspace| workspace.edit_enabled), Some(true));
    assert_eq!(spawn_count(&host), spawns);
    assert_eq!(inspect_amount_insert_prefill(&host).as_deref(), Some("84"));
}

#[test]
fn connection_access_explains_saved_read_only_policies_without_offering_writes() {
    let host = server_table_fixture(json!({"grid":grid("42")}));
    for (environment, reason) in [
        (None, "The saved connection is read-only."),
        (Some(2), "Production connections are always read-only."),
        (Some(3), "Unclassified connections are read-only."),
    ] {
        if let Some(environment) = environment {
            click(&host, "disconnect");
            host.answer_pick(&[0]).answer_pick(&[2]).answer_pick(&[environment]);
            click(&host, "edit-profile");
            host.answer_pick(&[0]);
            click(&host, "saved-profiles");
        }
        assert_eq!(last_driver_request(&host, "data")["source"]["read_only"], true);
        let spawns = spawn_count(&host);
        let storage = host.storage();
        let before = host.calls().len();
        assert_eq!(connection_landing_menu(&host, "connection-access", "Connection access"), ["Close"]);
        assert!(
            host.calls()[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
            if options.title.as_deref() == Some("Connection access")
                && items[0].detail.as_deref().is_some_and(|detail| detail.starts_with(reason)))),
            "{reason}"
        );
        assert_eq!(workspace(|workspace| workspace.edit_enabled), Some(false));
        assert_eq!(spawn_count(&host), spawns);
        assert_eq!(host.storage(), storage);
    }
}

#[test]
fn sqlite_favorite_reopens_from_outside_the_catalog_and_survives_a_connection_close() {
    let host = table_browser_fixture(json!({"grid":grid("original amount")}));
    assert!(rendered(&host).contains("object-favorites"));
    let before = spawn_count(&host);
    host.answer_pick(&[0]);
    click(&host, "object-favorites");
    assert_eq!(spawn_count(&host), before);
    assert!(rendered(&host).contains("Added to favorites"));

    click(&host, "disconnect");
    host.answer_pick(&[0]);
    click(&host, "open-file");
    workspace(|workspace| {
        workspace.objects.clear();
        workspace.object_search = "a different table".into();
        workspace.choose_object(Object { schema: String::new(), name: "invoices".into(), kind: "table".into() });
    });
    driver_response(&host, "open-object", json!({"grid":grid("favorite amount")}));
    host.answer_pick(&[0]).answer_pick(&[0]);
    click(&host, "object-favorites");
    assert_eq!(last_driver_request(&host, "open-object")["object"], json!({"schema":"","name":"orders","kind":"table"}));
    assert!(rendered(&host).contains("favorite amount"));
    workspace(|workspace| {
        assert_eq!(workspace.object().unwrap().name, "orders");
        assert_eq!(workspace.object_search, "a different table");
        assert_eq!(workspace.pane, Pane::Data);
    });

    let before = spawn_count(&host);
    host.answer_pick(&[1]);
    click(&host, "object-favorites");
    assert_eq!(spawn_count(&host), before);
    assert!(!host.storage().contains_key("sqlite-object-favorites"));
}

#[test]
fn stale_sqlite_favorite_preserves_current_object_preview_and_remains_removable() {
    let host = table_browser_fixture(json!({"grid":grid("preview to preserve")}));
    host.answer_pick(&[0]);
    click(&host, "object-favorites");
    driver_response(&host, "open-object", json!({"error":"The selected object is no longer visible with the same catalog identity."}));
    let current = Object { schema: String::new(), name: "invoices".into(), kind: "table".into() };
    workspace(|workspace| workspace.choose_object(current.clone()));
    host.answer_pick(&[0]).answer_pick(&[0]);
    click(&host, "object-favorites");
    assert!(rendered(&host).contains("no longer visible with the same catalog identity"));
    assert!(rendered(&host).contains("preview to preserve"));
    assert_eq!(workspace(|workspace| workspace.object().cloned()).flatten(), Some(current));

    host.answer_pick(&[2]).answer_pick(&[0]);
    click(&host, "object-favorites");
    assert!(!host.storage().contains_key("sqlite-object-favorites"));
}

fn last_driver_request(host: &MockHost, operation: &str) -> Value {
    let stdin = host
        .calls()
        .into_iter()
        .rev()
        .find_map(|call| match call {
            Call::Spawn(command) if command.args == [operation] => command.stdin,
            _ => None,
        })
        .unwrap_or_else(|| panic!("{operation} request"));
    serde_json::from_slice(&stdin).unwrap()
}

fn assert_table_browser_request(host: &MockHost, page: usize, filters: &Value, sorts: &Value) {
    let request = last_driver_request(host, "data");
    assert_eq!(request["page"], page, "{request}");
    assert_eq!(&request["filters"], filters, "{request}");
    assert_eq!(&request["sorts"], sorts, "{request}");
}

#[test]
fn table_browser_preserves_filters_and_sorts_on_next_page() {
    let mut data = grid("42");
    data["more_rows"] = json!(true);
    let host = table_browser_fixture(json!({"grid":data}));
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    let sorts = json!([{"column":"id","direction":"desc"}]);

    click(&host, "next");
    assert_table_browser_request(&host, 1, &Value::Null, &Value::Null);
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    assert_table_browser_request(&host, 0, &filters, &Value::Null);

    click(&host, "next");
    assert_table_browser_request(&host, 1, &filters, &Value::Null);
    host.answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "add-sort");
    assert_table_browser_request(&host, 0, &filters, &sorts);

    for page in [1, 2] {
        click(&host, "next");
        assert_table_browser_request(&host, page, &filters, &sorts);
    }
    assert!(rendered(&host).contains("Rows 101–101"));
    host.answer_pick(&[3]);
    click(&host, "add-sort");
    assert_table_browser_request(&host, 0, &filters, &Value::Null);

    host.answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "add-sort");
    click(&host, "next");
    assert_table_browser_request(&host, 1, &filters, &sorts);
    host.answer_pick(&[3]);
    click(&host, "add-filter");
    assert_table_browser_request(&host, 0, &Value::Null, &sorts);
    assert!(rendered(&host).contains("Rows 1–1"));
}

#[test]
fn table_browser_retains_the_previous_page_when_a_plan_fails() {
    let host = table_browser_fixture(json!({"error":"The data operation was rejected."}));
    // MockHost always uses the first fixture for a program and argument match. Seed the prior
    // successful page directly so the next call can exercise failure without changing the fixture.
    let mut previous = grid("previous amount");
    previous["more_rows"] = json!(true);
    workspace(|workspace| {
        workspace.page = 2;
        workspace.grid = Some(serde_json::from_value(previous).unwrap());
        workspace.browse.filters.push(data_controls::Filter {
            column: "amount".into(),
            operator: data_controls::Operator::GreaterThan,
            term: Some("10".into()),
        });
    });
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    let before = spawn_count(&host);

    host.answer_pick(&[0]).answer_pick(&[1]).answer_pick(&[5]).dismiss_input();
    click(&host, "add-filter");
    assert_eq!(spawn_count(&host), before);

    host.answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "add-sort");
    let sorts = json!([{"column":"id","direction":"desc"}]);
    assert_table_browser_request(&host, 0, &filters, &sorts);
    assert_eq!(spawn_count(&host), before + 1);
    let output = rendered(&host);
    assert!(output.contains("Rows 101–101") && output.contains("previous amount") && output.contains("The data operation was rejected."), "{output}");

    click(&host, "next");
    assert_table_browser_request(&host, 3, &filters, &Value::Null);
}

fn filtered_sorted_page_fixture() -> (MockHost, Value, Value) {
    let mut data = grid("visible page value");
    data["more_rows"] = json!(true);
    let host = table_browser_fixture(json!({"grid":data}));
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    host.answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "add-sort");
    click(&host, "next");
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    let sorts = json!([{"column":"id","direction":"desc"}]);
    assert_table_browser_request(&host, 1, &filters, &sorts);
    (host, filters, sorts)
}

#[test]
fn row_count_applies_filters_without_changing_the_displayed_page() {
    let (host, filters, sorts) = filtered_sorted_page_fixture();
    let before = host.ran();
    assert!(before.iter().all(|command| command.args != ["count-rows"]));
    assert!(data_action_labels(&host).iter().any(|label| label == "Count rows") && !rendered(&host).contains("Last count"));

    let result = json!({"row_count":140});
    host.process_once(PROGRAM, &["count-rows"], ProcessFixture::ok(result.to_string().into_bytes()));
    click(&host, "count-rows");
    let request = last_driver_request(&host, "count-rows");
    assert_eq!(request["object"], json!({"schema":"","name":"orders","kind":"table"}));
    assert_eq!(request["filters"], filters);
    assert!(request.get("sorts").is_none() && request.get("page").is_none(), "{request}");
    let output = rendered(&host);
    assert!(output.contains("Last count · 140 matching rows") && output.contains("Rows 51–51") && output.contains("visible page value"), "{output}");

    let failure = json!({"error":"Unable to count the current rows."});
    host.process_once(PROGRAM, &["count-rows"], ProcessFixture::ok(failure.to_string().into_bytes()));
    click(&host, "count-rows");
    let output = rendered(&host);
    assert!(output.contains("Unable to count the current rows.") && output.contains("Last count · 140 matching rows") && output.contains("Rows 51–51"));

    click(&host, "next");
    assert_table_browser_request(&host, 2, &filters, &sorts);
    assert!(rendered(&host).contains("Last count · 140 matching rows"));
    let empty = json!({"row_count":0});
    host.process_once(PROGRAM, &["count-rows"], ProcessFixture::ok(empty.to_string().into_bytes()));
    click(&host, "count-rows");
    assert!(rendered(&host).contains("Last count · 0 matching rows"));

    host.answer_pick(&[3]);
    click(&host, "add-filter");
    assert!(!rendered(&host).contains("Last count"));
    driver_response(&host, "count-rows", json!({"row_count":0}));
    click(&host, "count-rows");
    assert!(last_driver_request(&host, "count-rows").get("filters").is_none());
    assert!(rendered(&host).contains("Last count · 0 rows"));

    click(&host, "refresh");
    assert!(!rendered(&host).contains("Last count"));
}

#[test]
fn row_count_stays_with_its_object_and_connection() {
    let host = MockHost::new();
    host.file("alpha.db", Vec::new()).file("beta.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"},{"schema":"","name":"receipts","kind":"view"}]}));
    driver_response(&host, "data", json!({"grid":grid("visible row")}));
    driver_response(&host, "count-rows", json!({"row_count":1}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    click(&host, "count-rows");
    let alpha_scope = connection_scope(&host).unwrap();
    assert_eq!(last_driver_request(&host, "count-rows")["object"]["name"], "orders");
    assert!(rendered(&host).contains(r#""text":"Last count · 1 row""#));

    select_row(&host, "database-objects", "object-1");
    assert!(!rendered(&host).contains("Last count"));
    click(&host, "count-rows");
    assert_eq!(last_driver_request(&host, "count-rows")["object"], json!({"schema":"","name":"receipts","kind":"view"}));

    host.answer_pick(&[1]);
    click(&host, "open-file");
    assert!(rendered(&host).contains("beta.db") && !rendered(&host).contains("Last count"));
    let before = spawn_count(&host);
    host.view_event(VIEW, json!({"click":{"path":[alpha_scope,"count-rows"]}})).unwrap();
    assert_eq!(spawn_count(&host), before);
    assert!(!rendered(&host).contains("Last count"));

    click(&host, "query");
    let before = spawn_count(&host);
    click(&host, "count-rows");
    assert_eq!(spawn_count(&host), before);
    assert!(!rendered(&host).contains("Count rows"));
}

#[test]
fn jump_to_page_keeps_filters_sort_and_stale_count() {
    let (host, filters, sorts) = filtered_sorted_page_fixture();
    driver_response(&host, "count-rows", json!({"row_count":2}));
    click(&host, "count-rows");
    let prior = spawn_count(&host);
    let calls_before = host.calls().len();

    host.answer_input("2");
    click(&host, "jump-page");
    assert_eq!(spawn_count(&host), prior, "jumping to the current page must not fetch");
    assert!(host.calls()[calls_before..].iter().any(|call| matches!(call, Call::InputBox(options)
        if options.value.as_deref() == Some("2") && options.prompt.as_deref().is_some_and(|prompt| prompt.contains("1–1000001")))));

    let reply = json!({"grid":grid("direct page result")});
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(reply.to_string().into_bytes()));
    host.answer_input("17");
    click(&host, "jump-page");
    assert_eq!(spawn_count(&host), prior + 1);
    assert_table_browser_request(&host, 16, &filters, &sorts);
    assert_eq!(workspace(|workspace| (workspace.page, workspace.row_count)), Some((16, Some(2))));
    let output = rendered(&host);
    assert!(output.contains("Page 17 · Rows 801–801") && output.contains("direct page result") && output.contains("Last count · 2 matching rows"), "{output}");

    host.answer_input("1000001");
    click(&host, "jump-page");
    assert_table_browser_request(&host, 1_000_000, &filters, &sorts);
    assert_eq!(workspace(|workspace| (workspace.page, workspace.row_count)), Some((1_000_000, Some(2))));
    click(&host, "next");
    assert_eq!(spawn_count(&host), prior + 2, "next must not fetch beyond the last supported page");
}

#[test]
fn jump_to_page_recovers_from_invalid_empty_and_failed_requests() {
    let (host, filters, sorts) = filtered_sorted_page_fixture();
    driver_response(&host, "count-rows", json!({"row_count":12}));
    click(&host, "count-rows");
    let before = spawn_count(&host);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let retains_page = || {
        let output = rendered(&host);
        assert!(output.contains("Rows 51–51") && output.contains("visible page value") && output.contains("Last count · 12 matching rows"), "{output}");
        assert_eq!(workspace(|workspace| (workspace.page, workspace.row_count)), Some((1, Some(12))));
        assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    };

    for input in ["", "0", "-1", "+1", "2.0", "1,000", "１", "1000002", "184467440737095516160"] {
        host.answer_input(input);
        click(&host, "jump-page");
        assert_eq!(spawn_count(&host), before, "invalid one-based page {input:?}");
        assert!(rendered(&host).contains("Enter a page number from 1 to 1000001."));
        retains_page();
    }
    host.dismiss_input();
    click(&host, "jump-page");
    assert_eq!(spawn_count(&host), before);
    retains_page();

    let rejected = json!({"error":"The requested page could not be loaded."});
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(rejected.to_string().into_bytes()));
    host.answer_input("6");
    click(&host, "jump-page");
    assert_eq!(spawn_count(&host), before + 1);
    assert_table_browser_request(&host, 5, &filters, &sorts);
    assert!(rendered(&host).contains("The requested page could not be loaded."));
    retains_page();

    let empty = json!({"grid":{"columns":["id","amount"],"rows":[],"more_rows":false,"hidden_columns":0}});
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(empty.to_string().into_bytes()));
    host.answer_input("7");
    click(&host, "jump-page");
    assert_eq!(spawn_count(&host), before + 2);
    assert_table_browser_request(&host, 6, &filters, &sorts);
    assert!(rendered(&host).contains("Page 7 has no rows."));
    retains_page();

    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(empty.to_string().into_bytes()));
    host.answer_input("1");
    click(&host, "jump-page");
    assert_eq!(spawn_count(&host), before + 3);
    assert_table_browser_request(&host, 0, &filters, &sorts);
    assert_eq!(workspace(|workspace| (workspace.page, workspace.row_count)), Some((0, Some(12))));
    let output = rendered(&host);
    assert!(output.contains("0 matching rows") && !output.contains("visible page value"), "{output}");
}

#[test]
fn stale_jump_to_page_events_do_not_open_the_prompt() {
    let host = table_browser_fixture(json!({"grid":grid("first connection rows")}));
    let saved_scope = connection_scope(&host).unwrap();
    host.file("other.db", Vec::new()).answer_pick(&[1]);
    click(&host, "open-file");
    assert_ne!(connection_scope(&host).as_deref(), Some(saved_scope.as_str()));

    let before = host.calls().len();
    host.view_event(VIEW, json!({"click":{"path":[saved_scope,"jump-page"]}})).unwrap();
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_))));

    click(&host, "query");
    let before = host.calls().len();
    click(&host, "jump-page");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_))));
}

fn column_visibility_fixture() -> MockHost {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"},{"schema":"","name":"archive","kind":"table"}]}));
    driver_response(
        &host,
        "data",
        json!({"grid":{
            "columns":["id","amount","memo"],
            "rows":[
                [{"kind":"text","text":"1"},{"kind":"text","text":"hidden amount one"},{"kind":"text","text":"memo one"}],
                [{"kind":"text","text":"2"},{"kind":"text","text":"hidden amount two"},{"kind":"text","text":"memo two"}]
            ],
            "more_rows":true,"hidden_columns":0
        }}),
    );
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host
}

#[test]
fn choosing_visible_columns_projects_the_grid_and_clipboard_without_refetching() {
    let host = column_visibility_fixture();
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "1");
    let before = spawn_count(&host);
    let pick = |indices: &[u32], expected: [bool; 3]| {
        let start = host.calls().len();
        host.answer_pick(indices);
        click(&host, "choose-columns");
        let calls = host.calls();
        let (items, options) = calls[start..]
            .iter()
            .find_map(|call| match call {
                Call::QuickPick { items, options } => Some((items, options)),
                _ => None,
            })
            .expect("column visibility picker");
        assert!(options.many);
        assert_eq!(items.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(), ["id", "amount", "memo"]);
        assert_eq!(items.iter().map(|item| item.picked).collect::<Vec<_>>(), expected);
    };
    let assert_projected = || {
        let output = rendered(&host);
        assert!(output.contains(r#""columns":["id","memo"]"#) && output.contains("memo two") && !output.contains("hidden amount two"), "{output}");
    };
    let projected_csv = "\"id\",\"memo\"\r\n\"1\",\"memo one\"\r\n\"2\",\"memo two\"";
    pick(&[2, 0], [true, true, true]);
    assert_projected();
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(projected_csv));

    // Both dismissing and submitting an empty multiselection return zero choices.
    pick(&[], [true, false, true]);
    assert_projected();
    assert_eq!(spawn_count(&host), before);

    driver_response(
        &host,
        "inspect-row",
        json!({"row_inspection":{"columns":[
            {"name":"id","type":"integer","kind":"text","text":"2","bytes":1,"truncated":false}
        ],"hidden_columns":0}}),
    );
    let calls_before_inspect = host.calls().len();
    click(&host, "inspect-row");
    assert!(host.calls()[calls_before_inspect..].iter().all(|call| !matches!(call, Call::QuickPick { .. })));
    assert_eq!(
        last_driver_request(&host, "inspect-row")["row"],
        json!({"id":{"kind":"text","text":"2"},"amount":{"kind":"text","text":"hidden amount two"},"memo":{"kind":"text","text":"memo two"}})
    );
    click(&host, "back-from-inspection");
    assert_projected();

    let before_reset = spawn_count(&host);
    click(&host, "reset-columns");
    assert_eq!(spawn_count(&host), before_reset);
    let output = rendered(&host);
    assert!(output.contains(r#""columns":["id","amount","memo"]"#) && output.contains("hidden amount two"), "{output}");
    click(&host, "csv");
    assert_eq!(
        host.clipboard().as_deref(),
        Some("\"id\",\"amount\",\"memo\"\r\n\"1\",\"hidden amount one\",\"memo one\"\r\n\"2\",\"hidden amount two\",\"memo two\"")
    );
}

#[test]
fn table_column_visibility_survives_paging_and_is_scoped_to_the_relation_and_workspace() {
    let host = column_visibility_fixture();
    let choose = |indices: &[u32]| {
        host.answer_pick(indices);
        click(&host, "choose-columns");
    };
    let assert_columns = |headers: &str| {
        let output = rendered(&host);
        assert!(output.contains(headers), "{output}");
    };
    let compact = r#""columns":["id","memo"]"#;
    let all = r#""columns":["id","amount","memo"]"#;

    choose(&[0, 2]);
    click(&host, "next");
    assert_table_browser_request(&host, 1, &Value::Null, &Value::Null);
    assert_columns(compact);

    host.answer_pick(&[1]).answer_pick(&[1]);
    click(&host, "add-sort");
    let sorts = json!([{"column":"amount","direction":"desc"}]);
    assert_table_browser_request(&host, 0, &Value::Null, &sorts);
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    assert_table_browser_request(&host, 0, &filters, &sorts);
    assert_columns(compact);

    select_row(&host, "database-objects", "object-1");
    assert_columns(all);
    select_row(&host, "database-objects", "object-0");
    assert_columns(compact);

    driver_response(&host, "query", json!({"grid":grid("whole SQL result")}));
    click(&host, "query");
    let before = host.calls().len();
    click(&host, "choose-columns");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    let generation = workspace(|workspace| workspace.generation).unwrap();
    change_text(&host, &format!("sql-input-{generation}-1"), "SELECT 1, 'whole SQL result'");
    click(&host, "run");
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some("\"id\",\"amount\"\r\n\"1\",\"whole SQL result\""));

    host.file("other.db", Vec::new()).answer_pick(&[1]);
    click(&host, "open-file");
    assert!(rendered(&host).contains("other.db"));
    assert_columns(all);
}

#[test]
fn changed_schema_does_not_reveal_new_fields_through_visible_page_copy() {
    let host = column_visibility_fixture();
    host.answer_pick(&[0, 2]);
    click(&host, "choose-columns");
    click(&host, "csv");
    let previous_copy = host.clipboard().expect("copy of previously selected columns");

    let updated = json!({"grid":{
        "columns":["price","currency"],
        "rows":[[{"kind":"text","text":"hidden-new-price"},{"kind":"text","text":"hidden-new-currency"}]],
        "more_rows":false,"hidden_columns":0
    }});
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(updated.to_string().into_bytes()));
    click(&host, "next");
    assert_eq!(last_driver_request(&host, "data")["page"], 1);
    let output = rendered(&host);
    assert!(
        output.contains("Choose columns to display this page.")
            && output.contains("reset-columns")
            && !output.contains("hidden-new-price")
            && !output.contains("hidden-new-currency"),
        "{output}"
    );
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(previous_copy.as_str()));
    assert!(rendered(&host).contains("Choose visible columns before copying this page."));

    let before_reset = spawn_count(&host);
    click(&host, "reset-columns");
    assert_eq!(spawn_count(&host), before_reset);
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some("\"price\",\"currency\"\r\n\"hidden-new-price\",\"hidden-new-currency\""));
}

fn assert_export_leaves_the_displayed_page(host: &MockHost, grid_epoch: u64) {
    let output = rendered(host);
    assert!(output.contains("Rows 51–51") && output.contains("visible page value"), "{output}");
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), grid_epoch);
}

#[test]
fn matching_csv_export_uses_the_plan_but_not_the_displayed_page() {
    let (host, filters, sorts) = filtered_sorted_page_fixture();
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    driver_response(&host, "export-matching-csv", json!({"transfer":{"rows":24}}));
    driver_response(&host, "export-csv", json!({"transfer":{"rows":200}}));

    host.answer_input("matching.csv");
    click(&host, "export-matching-csv");
    let matching = last_driver_request(&host, "export-matching-csv");
    assert_eq!(matching["object"]["name"], "orders");
    assert_eq!(matching["transfer"]["path"], "matching.csv");
    assert_eq!(matching["filters"], filters);
    assert_eq!(matching["sorts"], sorts);
    assert!(matching.get("page").is_none(), "{matching}");
    assert!(rendered(&host).contains("Exported 24 rows to matching.csv."));
    assert_export_leaves_the_displayed_page(&host, epoch);

    host.answer_input("all-orders.csv");
    click(&host, "export-csv");
    let full = last_driver_request(&host, "export-csv");
    assert_eq!(full["object"], matching["object"]);
    assert_eq!(full["transfer"]["path"], "all-orders.csv");
    for field in ["filters", "sorts", "page"] {
        assert!(full.get(field).is_none(), "{full}");
    }
    assert!(rendered(&host).contains("Exported 200 rows to all-orders.csv."));
    assert_export_leaves_the_displayed_page(&host, epoch);
    click(&host, "next");
    assert_table_browser_request(&host, 2, &filters, &sorts);
}

#[test]
fn jsonl_exports_keep_browse_state_and_validate_the_destination() {
    let (host, filters, sorts) = filtered_sorted_page_fixture();
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let scope = connection_scope(&host);
    driver_response(&host, "export-matching-jsonl", json!({"transfer":{"rows":24}}));
    driver_response(&host, "export-jsonl", json!({"transfer":{"rows":200}}));

    let before = spawn_count(&host);
    host.answer_input("matching.csv");
    click(&host, "export-matching-jsonl");
    assert_eq!(spawn_count(&host), before);
    assert!(rendered(&host).contains(".jsonl"));
    host.answer_input("../matching.jsonl");
    click(&host, "export-matching-jsonl");
    assert_eq!(spawn_count(&host), before);
    assert_export_leaves_the_displayed_page(&host, epoch);

    host.answer_input("matching.jsonl");
    click(&host, "export-matching-jsonl");
    let matching = last_driver_request(&host, "export-matching-jsonl");
    assert_eq!(matching["object"], json!({"schema":"", "name":"orders", "kind":"table"}));
    assert_eq!(matching["transfer"], json!({"path":"matching.jsonl"}));
    assert_eq!(matching["filters"], filters);
    assert_eq!(matching["sorts"], sorts);
    assert!(matching.get("page").is_none(), "{matching}");
    assert!(rendered(&host).contains("Exported 24 rows to matching.jsonl."));
    assert_export_leaves_the_displayed_page(&host, epoch);

    host.answer_input("all-orders.jsonl");
    click(&host, "export-jsonl");
    let full = last_driver_request(&host, "export-jsonl");
    assert_eq!(full["object"], matching["object"]);
    assert_eq!(full["transfer"], json!({"path":"all-orders.jsonl"}));
    for field in ["filters", "sorts", "page"] {
        assert!(full.get(field).is_none(), "{full}");
    }
    assert_eq!(spawn_count(&host), before + 2);
    assert_eq!(connection_scope(&host), scope);
    assert!(rendered(&host).contains("Exported 200 rows to all-orders.jsonl."));
    assert_export_leaves_the_displayed_page(&host, epoch);
    click(&host, "next");
    assert_table_browser_request(&host, 2, &filters, &sorts);
}

#[test]
fn matching_csv_cancel_and_rejected_destination_keep_the_active_plan() {
    let (host, filters, sorts) = filtered_sorted_page_fixture();
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    driver_response(&host, "export-matching-csv", json!({"error":"The export destination already exists."}));
    let before = spawn_count(&host);

    host.dismiss_input();
    click(&host, "export-matching-csv");
    assert_eq!(spawn_count(&host), before);
    assert_export_leaves_the_displayed_page(&host, epoch);

    host.answer_input("existing.csv");
    click(&host, "export-matching-csv");
    assert_eq!(spawn_count(&host), before + 1);
    assert_eq!(last_driver_request(&host, "export-matching-csv")["transfer"]["path"], "existing.csv");
    assert!(rendered(&host).contains("The export destination already exists."));
    assert_export_leaves_the_displayed_page(&host, epoch);
    click(&host, "next");
    assert_table_browser_request(&host, 2, &filters, &sorts);
}

fn data_action_labels(host: &MockHost) -> Vec<String> {
    click(host, "data-actions");
    host.calls()
        .into_iter()
        .rev()
        .find_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref() == Some("Data actions") => {
                Some(items.into_iter().map(|item| item.label).collect::<Vec<_>>())
            }
            _ => None,
        })
        .expect("Data actions picker")
}

#[test]
fn data_find_filters_the_visible_page_and_keeps_server_requests_unchanged() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"},{"schema":"","name":"archive","kind":"table"}]}));
    let cell = |text| json!({"kind":"text","text":text});
    driver_response(
        &host,
        "data",
        json!({"grid":{
            "columns":["id","amount","memo"],
            "rows":[[cell("1"),cell("Résumé needle"),cell("first row")],
                    [cell("2"),cell("second row"),cell("hidden needle")],
                    [cell("3"),cell("third row"),cell("ordinary memo")]],
            "more_rows":true,"hidden_columns":0
        }}),
    );
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    let grid_key = || format!("grid-{}", SESSION.with(|session| session.borrow().table_key));
    let old_grid = grid_key();
    select_row(&host, &old_grid, "2");
    let before = spawn_count(&host);
    click(&host, "toggle-data-find");
    let key = workspace(|workspace| workspace.data_find_key()).unwrap();
    change_text(&host, &key, "NEEDLE");
    let output = rendered(&host);
    assert!(output.contains("2 of 3 rows match") && output.contains("Résumé needle") && output.contains("hidden needle"), "{output}");
    assert!(!output.contains("third row"), "{output}");
    assert_ne!(grid_key(), old_grid);
    select_row(&host, &old_grid, "0");
    assert!(!data_action_labels(&host).iter().any(|label| label == "Copy selected rows as CSV"));

    host.answer_pick(&[1, 0]);
    click(&host, "choose-columns");
    let output = rendered(&host);
    assert!(output.contains("1 of 3 rows match") && output.contains("Résumé needle") && !output.contains("second row"), "{output}");
    select_row(&host, &grid_key(), "1");
    assert!(!data_action_labels(&host).iter().any(|label| label == "Copy selected rows as CSV"));
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some("\"id\",\"amount\"\r\n\"1\",\"Résumé needle\""));
    assert_eq!(spawn_count(&host), before, "Find and visible-page copy do not execute more SQL");

    driver_response(&host, "export-matching-csv", json!({"transfer":{"rows":42}}));
    driver_response(&host, "export-csv", json!({"transfer":{"rows":80}}));
    for (operation, filename) in [("export-matching-csv", "server-matches.csv"), ("export-csv", "whole-table.csv")] {
        host.answer_input(filename);
        click(&host, operation);
        let request = last_driver_request(&host, operation);
        assert!(request.get("page").is_none() && !request.to_string().contains("NEEDLE"), "{request}");
        if operation == "export-matching-csv" {
            assert_eq!(request["filters"], filters);
        } else {
            assert!(request.get("filters").is_none());
        }
    }

    click(&host, "next");
    assert_table_browser_request(&host, 1, &filters, &Value::Null);
    let output = rendered(&host);
    assert!(output.contains("Page 2") && output.contains("NEEDLE") && output.contains("1 of 3 rows match"), "{output}");
    select_row(&host, "database-objects", "object-1");
    let output = rendered(&host);
    assert!(output.contains("archive") && !output.contains("NEEDLE") && output.contains("third row"), "{output}");
}

#[test]
fn data_find_row_pickers_target_matching_physical_rows() {
    let cell = |text| json!({"kind":"text","text":text});
    let host = table_browser_fixture(json!({"grid":{
        "columns":["id","amount"],
        "rows":[[cell("1"),cell("keep first")],[cell("2"),cell("skip second")],[cell("3"),cell("keep third")]],
        "more_rows":false,"hidden_columns":0
    }}));
    click(&host, "toggle-data-find");
    let key = workspace(|workspace| workspace.data_find_key()).unwrap();
    change_text(&host, &key, "keep");
    driver_response(
        &host,
        "inspect-row",
        json!({"row_inspection":{"columns":[
        {"name":"id","type":"INTEGER","kind":"text","text":"3","bytes":1,"truncated":false}
    ],"hidden_columns":0}}),
    );
    let before = host.calls().len();
    host.answer_pick(&[1]);
    click(&host, "inspect-row");
    assert!(host.calls()[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Choose a row from this page")
            && items.iter().map(|item| item.label.as_str()).eq(["Row 1", "Row 3"]))));
    assert_eq!(last_driver_request(&host, "inspect-row")["row"]["id"]["text"], "3");
    click(&host, "back-from-inspection");
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    let grid_key = format!("grid-{}", SESSION.with(|session| session.borrow().table_key));
    select_row(&host, &grid_key, "2");
    for (action, title) in [("update-multiple-rows", "Choose rows to stage for editing"), ("delete-multiple-rows", "Choose rows to stage for deletion")] {
        let before = host.calls().len();
        host.answer_pick(&[]);
        click(&host, action);
        assert!(host.calls()[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
            if options.title.as_deref() == Some(title) && options.many
                && items.iter().map(|item| item.label.as_str()).eq(["Row 1", "Row 3"])
                && items.iter().map(|item| item.picked).eq([false, true]))));
        assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_))));
    }
    let original = json!({"id":{"kind":"text","text":"3"},"amount":{"kind":"text","text":"keep third"}});
    driver_response(
        &host,
        "plan",
        json!({"updates":[{
        "sql":"DELETE FROM orders WHERE id = ?","args":["3"],
        "guard":{"sql":"SELECT id, amount FROM orders WHERE id = ?","args":["3"],"original":original}
    }],"change_digest":ROW_CHANGE_RECEIPT}),
    );
    host.answer_pick(&[1]);
    click(&host, "delete-multiple-rows");
    assert_eq!(last_driver_request(&host, "plan")["changes"], json!([{"kind":"delete","original":original}]));
    assert!(host.ran().iter().all(|command| command.args != ["apply"]));
}

#[test]
fn data_multi_selection_copies_and_saves_visible_columns_in_page_order() {
    let host = table_browser_fixture(json!({"grid":{
        "columns":["id","amount","private"],
        "rows":[[{"kind":"text","text":"1"},{"kind":"text","text":"=2+2"},{"kind":"text","text":"first hidden"}],
                [{"kind":"text","text":"2"},{"kind":"text","text":"leading-zero decoy"},{"kind":"text","text":"second hidden"}],
                [{"kind":"text","text":"3"},{"kind":"null","text":""},{"kind":"text","text":"third hidden"}]],
        "more_rows":true,"hidden_columns":0
    }}));
    host.answer_pick(&[1, 0]);
    click(&host, "choose-columns");
    let grid_key = || format!("grid-{}", SESSION.with(|session| session.borrow().table_key));
    let old_grid = grid_key();
    assert!(rendered(&host).contains(r#""selection":"many""#));
    let copy = "Copy selected rows as CSV";
    let save = "Save selected rows as CSV…";
    assert!(!data_action_labels(&host).iter().any(|label| label == copy || label == save));
    select_rows(&host, &old_grid, &["2", "0", "2", "01", "999", "invalid"]);
    assert!(rendered(&host).contains("2 selected"));
    let before = host.calls().len();
    click(&host, "inspect-row");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));

    let choose = |label| {
        let index = connection_landing_action(&data_action_labels(&host), label);
        host.answer_pick(&[index]);
        click(&host, "data-actions");
    };
    let before = spawn_count(&host);
    choose(copy);
    let csv = "\"id\",\"amount\"\r\n\"1\",\"'=2+2\"\r\n\"3\",\"\"";
    assert_eq!(host.clipboard().as_deref(), Some(csv));
    assert_eq!(spawn_count(&host), before);

    driver_response(&host, "export-query-preview-csv", json!({"transfer":{"rows":2}}));
    let before_save = host.calls().len();
    host.answer_input("visible-table-rows.csv");
    choose(save);
    let calls = host.calls();
    assert!(calls[before_save..].iter().any(|call| matches!(call, Call::InputBox(options) if options.value.as_deref() == Some("table-selection.csv"))));
    assert_eq!(spawn_count(&host), before + 1);
    let request = last_driver_request(&host, "export-query-preview-csv");
    assert_eq!(request["preview_csv"], json!({"text":csv,"rows":2}));
    assert_eq!(request["transfer"], json!({"path":"visible-table-rows.csv"}));
    for field in ["source", "sql", "parameters", "object"] {
        assert!(request.get(field).is_none(), "{field} was included in the cached selection export");
    }

    click(&host, "next");
    assert_ne!(grid_key(), old_grid);
    assert!(!rendered(&host).contains(" · 2 selected"));
    select_rows(&host, &old_grid, &["0", "2"]);
    assert!(!data_action_labels(&host).iter().any(|label| label == copy || label == save));
    let before = host.calls().len();
    click(&host, "copy-selected-data-rows");
    click(&host, "save-selected-data-rows");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_) | Call::WriteClipboard(_))));
    assert_eq!(host.clipboard().as_deref(), Some(csv));
}

#[test]
fn object_select_draft_preserves_an_existing_tab_and_data_preview() {
    let host = column_visibility_fixture();
    driver_response(&host, "query", json!({"grid":grid("retained query result")}));
    driver_response(&host, "sql-catalog", json!({"sql_catalog":{"tables":[],"truncated":false}}));
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    host.answer_pick(&[1]).answer_pick(&[1]);
    click(&host, "add-sort");
    click(&host, "next");
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    let sorts = json!([{"column":"amount","direction":"desc"}]);
    assert_table_browser_request(&host, 1, &filters, &sorts);

    click(&host, "query");
    submit_text(&host, "sql-input-1-1", "SELECT 1");
    change_text(&host, "sql-input-1-1", "SELECT 'unsaved original draft'");
    click(&host, "data");
    assert!(rendered(&host).contains(r#""key":"query-object""#));
    let scope = connection_scope(&host);
    let choices = connection_landing_menu(&host, "query-object", "Start a SELECT draft");
    assert_eq!(choices, ["SELECT all columns", "SELECT all columns with preview filters and sort"]);
    let before = host.calls().len();
    host.answer_pick(&[0]);
    click(&host, "query-object");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(command) if command.args != ["sql-catalog"])));
    workspace(|workspace| {
        assert_eq!(workspace.pane, Pane::Query);
        assert_eq!(workspace.queries.tabs.len(), 2);
        let original = &workspace.queries.tabs[0];
        assert_eq!(original.draft, "SELECT 'unsaved original draft'");
        assert_eq!(original.result.as_ref().unwrap().statement, "SELECT 1");
        let draft = workspace.queries.active();
        assert_eq!(draft.title, "SELECT orders");
        assert_eq!(draft.draft, "SELECT *\nFROM \"main\".\"orders\"\nLIMIT 50;");
        assert!(draft.result.is_none());
    })
    .unwrap();
    assert!(!rendered(&host).contains("retained query result"));
    change_text(&host, "sql-input-1-2", "SELECT 'editable'");
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some("SELECT 'editable'"));
    click(&host, "query-tab-1");
    assert!(rendered(&host).contains("retained query result"));

    for _ in 2..query_tabs::MAX_TABS {
        click(&host, "new-query-tab");
    }
    click(&host, "data");
    assert_table_browser_request(&host, 1, &filters, &sorts);
    let before = host.calls().len();
    click(&host, "query-object");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    assert_eq!(workspace(|workspace| (workspace.pane, workspace.queries.tabs.len())), Some((Pane::Data, query_tabs::MAX_TABS)));
    assert_eq!(connection_scope(&host), scope);
}

#[test]
fn mysql_object_select_draft_quotes_the_active_projection_without_running_sql() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "verify-profile", json!({"profile_verified":true}));
    driver_response(&host, "objects", json!({"objects":[{"schema":"metrics","name":"sales`2026","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":{"columns":["id","omitted","price`net"],"rows":[],"more_rows":false,"hidden_columns":0}}));
    driver_response(&host, "sql-catalog", json!({"sql_catalog":{"tables":[],"truncated":false}}));
    add_second_fixture_server(&host);
    host.answer_pick(&[2, 0]);
    click(&host, "choose-columns");

    workspace(|workspace| workspace.changes.push(Change::Insert { values: Default::default() }));
    let before = host.calls().len();
    click(&host, "query-object");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    assert_eq!(workspace(|workspace| (workspace.pane, workspace.changes.len(), workspace.queries.tabs.len())), Some((Pane::Data, 1, 1)));
    workspace(|workspace| workspace.changes.clear());

    let choices = connection_landing_menu(&host, "query-object", "Start a SELECT draft");
    assert_eq!(choices, ["SELECT all columns", "SELECT visible columns"]);
    assert_eq!(workspace(|workspace| (workspace.pane, workspace.queries.tabs.len())), Some((Pane::Data, 1)));
    let before = host.calls().len();
    host.answer_pick(&[connection_landing_action(&choices, "SELECT visible columns")]);
    click(&host, "query-object");
    workspace(|workspace| {
        assert_eq!(workspace.pane, Pane::Query);
        assert_eq!(workspace.queries.tabs.len(), 2);
        let tab = workspace.queries.active();
        assert_eq!(tab.draft, "SELECT\n    `id`,\n    `price``net`\nFROM `metrics`.`sales``2026`\nLIMIT 50;");
        assert!(tab.result.is_none());
    })
    .unwrap();
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(command) if command.args != ["sql-catalog"])));

    click(&host, "data");
    assert!(rendered(&host).contains(r#""columns":["id","price`net"]"#));
    let before = host.calls().len();
    host.answer_pick(&[connection_landing_action(&choices, "SELECT all columns")]);
    click(&host, "query-object");
    workspace(|workspace| {
        assert_eq!(workspace.queries.tabs.len(), 3);
        assert_eq!(workspace.queries.active().draft, "SELECT *\nFROM `metrics`.`sales``2026`\nLIMIT 50;");
        assert!(workspace.queries.active().result.is_none());
    })
    .unwrap();
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(command) if command.args != ["sql-catalog"])));
}

#[test]
fn contextual_select_drafts_reuse_exact_preview_options_without_running_the_query() {
    let host = column_visibility_fixture();
    driver_response(&host, "sql-catalog", json!({"sql_catalog":{"tables":[],"truncated":false}}));
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    host.answer_pick(&[1]).answer_pick(&[1]);
    click(&host, "add-sort");
    click(&host, "next");
    host.answer_pick(&[2, 0]);
    click(&host, "choose-columns");
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    let sorts = json!([{"column":"amount","direction":"desc"}]);
    assert_table_browser_request(&host, 1, &filters, &sorts);
    let scope = connection_scope(&host);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);

    workspace(|workspace| workspace.changes.push(Change::Insert { values: Default::default() }));
    let before = host.calls().len();
    click(&host, "query-object");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    assert_eq!(workspace(|workspace| workspace.changes.len()), Some(1));
    workspace(|workspace| workspace.changes.clear());

    let choices = connection_landing_menu(&host, "query-object", "Start a SELECT draft");
    assert_eq!(
        choices,
        [
            "SELECT all columns",
            "SELECT visible columns",
            "SELECT all columns with preview filters and sort",
            "SELECT visible columns with preview filters and sort",
        ]
    );
    let assert_contextual_request = |columns: Option<&Value>| {
        let request = last_driver_request(&host, "build-select-draft");
        assert_eq!(request["object"], json!({"schema":"","name":"orders","kind":"table"}));
        assert_eq!(request["source"]["engine"], "sqlite");
        assert_eq!(request["source"]["path"], driver::path(&host.uri("orders.db")));
        assert_eq!(request["filters"], filters);
        assert_eq!(request["sorts"], sorts);
        assert_eq!(request.get("select_columns"), columns);
        for field in ["sql", "page", "parameters", "changes", "transfer"] {
            assert!(request.get(field).is_none(), "{field} was included in the SELECT draft request");
        }
    };

    let rejected = json!({"error":"The preview filter is no longer available."});
    host.process_once(PROGRAM, &["build-select-draft"], ProcessFixture::ok(rejected.to_string().into_bytes()));
    let before = spawn_count(&host);
    host.answer_pick(&[3]);
    click(&host, "query-object");
    assert_eq!(spawn_count(&host), before + 1);
    assert_contextual_request(Some(&json!(["id", "memo"])));
    assert_eq!(workspace(|workspace| (workspace.pane, workspace.page, workspace.queries.tabs.len())), Some((Pane::Data, 1, 1)));
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    let output = rendered(&host);
    assert!(
        output.contains("The preview filter is no longer available.")
            && output.contains("Page 2")
            && output.contains(r#""columns":["id","memo"]"#)
            && output.contains("memo two"),
        "{output}"
    );

    for (index, (choice, columns, sql)) in [
        (2, None, "SELECT *\nFROM \"main\".\"orders\"\nWHERE \"amount\" > 10\nORDER BY \"amount\" DESC\nLIMIT 50;"),
        (
            3,
            Some(json!(["id", "memo"])),
            "SELECT\n    \"id\",\n    \"memo\"\nFROM \"main\".\"orders\"\nWHERE \"amount\" > 10\nORDER BY \"amount\" DESC\nLIMIT 50;",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = json!({"select_draft":sql});
        host.process_once(PROGRAM, &["build-select-draft"], ProcessFixture::ok(reply.to_string().into_bytes()));
        let before = host.ran().len();
        host.answer_pick(&[choice]);
        click(&host, "query-object");
        let ran = host.ran();
        assert_eq!(ran[before..].iter().filter(|command| command.args == ["build-select-draft"]).count(), 1);
        assert!(ran[before..].iter().all(|command| command.args == ["build-select-draft"] || command.args == ["sql-catalog"]));
        assert_contextual_request(columns.as_ref());
        assert_eq!(
            workspace(|workspace| {
                let tab = workspace.queries.active();
                (workspace.pane, workspace.queries.tabs.len(), tab.draft.clone(), tab.result.is_none())
            }),
            Some((Pane::Query, index + 2, sql.into(), true))
        );
        click(&host, "data");
        assert_table_browser_request(&host, 1, &filters, &sorts);
        assert!(rendered(&host).contains(r#""columns":["id","memo"]"#));
    }
}

#[test]
fn visible_file_exports_keep_filters_sort_page_and_exact_column_order() {
    let memo = r#"Total "USD""#;
    let host = table_browser_fixture(json!({"grid":{
        "columns":["id","amount",memo],
        "rows":[[{"kind":"text","text":"1"},{"kind":"text","text":"hidden amount"},{"kind":"text","text":"shown memo"}]],
        "more_rows":true,"hidden_columns":0
    }}));
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    host.answer_pick(&[1]).answer_pick(&[1]);
    click(&host, "add-sort");
    click(&host, "next");
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    let sorts = json!([{"column":"amount","direction":"desc"}]);
    assert_table_browser_request(&host, 1, &filters, &sorts);
    let original_menu = data_action_labels(&host);
    host.answer_pick(&[2, 0]);
    click(&host, "choose-columns");
    let visible_menu = data_action_labels(&host);
    assert!(
        visible_menu.iter().filter(|label| !label.starts_with("Export visible columns") && label.as_str() != "Show all columns").eq(&original_menu),
        "existing actions retain their relative order: {visible_menu:?}"
    );

    driver_response(&host, "count-rows", json!({"row_count":67}));
    click(&host, "count-rows");
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    for (action, label, path, suggested) in [
        ("export-visible-csv", "Export visible columns to CSV…", "visible.csv", "orders-columns.csv"),
        ("export-visible-jsonl", "Export visible columns to JSON Lines…", "visible.jsonl", "orders-columns.jsonl"),
    ] {
        driver_response(&host, action, json!({"transfer":{"rows":67}}));
        let before = host.calls().len();
        host.answer_pick(&[connection_landing_action(&visible_menu, label)]).answer_input(path);
        click(&host, "data-actions");
        assert!(host.calls()[before..].iter().any(|call| matches!(call, Call::InputBox(options) if options.value.as_deref() == Some(suggested))));
        let request = last_driver_request(&host, action);
        assert_eq!(request["object"], json!({"schema":"","name":"orders","kind":"table"}));
        assert_eq!(request["transfer"], json!({"path":path,"columns":["id",memo]}));
        assert_eq!(request["filters"], filters);
        assert_eq!(request["sorts"], sorts);
        assert!(request.get("page").is_none(), "{request}");
        let output = rendered(&host);
        assert!(
            output.contains(&format!("Exported 67 rows with 2 visible columns to {path}."))
                && output.contains("Rows 51–51")
                && output.contains("Last count · 67 matching rows")
                && output.contains("shown memo")
                && !output.contains("hidden amount"),
            "{output}"
        );
        assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    }

    let denied = json!({"error":"The export destination already exists."});
    host.process_once(PROGRAM, &["export-visible-csv"], ProcessFixture::ok(denied.to_string().into_bytes()));
    let before = spawn_count(&host);
    host.answer_input("existing.csv");
    click(&host, "export-visible-csv");
    assert_eq!(spawn_count(&host), before + 1, "a rejected projected export is not retried with another mode");
    assert_eq!(last_driver_request(&host, "export-visible-csv")["transfer"], json!({"path":"existing.csv","columns":["id",memo]}));
    let output = rendered(&host);
    assert!(output.contains("The export destination already exists.") && output.contains("Last count · 67 matching rows"), "{output}");

    for (action, path) in
        [("export-csv", "entire.csv"), ("export-matching-csv", "matching.csv"), ("export-jsonl", "entire.jsonl"), ("export-matching-jsonl", "matching.jsonl")]
    {
        driver_response(&host, action, json!({"transfer":{"rows":67}}));
        host.answer_input(path);
        click(&host, action);
        assert_eq!(last_driver_request(&host, action)["transfer"], json!({"path":path}));
    }
}

#[test]
fn visible_file_exports_require_a_nonempty_effective_projection() {
    let (host, _, _) = filtered_sorted_page_fixture();
    let assert_unavailable = || {
        assert!(!data_action_labels(&host).iter().any(|label| label.contains("Export visible columns")));
        let before = host.calls().len();
        click(&host, "export-visible-csv");
        click(&host, "export-visible-jsonl");
        assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_))));
    };
    assert_unavailable();

    let mut capped = grid("visible page value");
    capped["hidden_columns"] = json!(12);
    capped["more_rows"] = json!(true);
    let reply = json!({"grid":capped});
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(reply.to_string().into_bytes()));
    click(&host, "previous");
    assert!(data_action_labels(&host).iter().any(|label| label == "Export visible columns to CSV…"));
    driver_response(&host, "export-visible-csv", json!({"transfer":{"rows":24}}));
    host.answer_input("preview.csv");
    click(&host, "export-visible-csv");
    assert_eq!(last_driver_request(&host, "export-visible-csv")["transfer"], json!({"path":"preview.csv","columns":["id","amount"]}));

    host.answer_pick(&[0]);
    click(&host, "choose-columns");
    let changed = json!({"grid":{
        "columns":["replacement"], "rows":[[{"kind":"text","text":"hidden replacement"}]], "more_rows":true, "hidden_columns":12
    }});
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(changed.to_string().into_bytes()));
    click(&host, "next");
    assert!(rendered(&host).contains("Choose columns to display this page."));
    assert_unavailable();
    click(&host, "query");
    let before = host.calls().len();
    click(&host, "export-visible-csv");
    click(&host, "export-visible-jsonl");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_))));
}

#[test]
fn matching_csv_menu_tracks_filters_and_sort_and_ignores_stale_events() {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    let actions = || data_action_labels(&host);
    let matching = "Export all matching rows to CSV…";
    let ordered = "Export in current sort order to CSV…";
    let labels = actions();
    assert!(labels.iter().any(|label| label == "Export entire object to CSV…"));
    assert!(labels.iter().all(|label| label != matching && label != ordered));
    let assert_stale_action_is_inert = || {
        let before = host.calls().len();
        click(&host, "export-matching-csv");
        assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_))));
    };
    assert_stale_action_is_inert();

    host.answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "add-sort");
    let labels = actions();
    assert!(labels.iter().any(|label| label == ordered));
    assert!(labels.iter().all(|label| label != matching));

    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    let labels = actions();
    assert!(labels.iter().any(|label| label == matching));
    assert!(labels.iter().all(|label| label != ordered));

    click(&host, "query");
    assert_stale_action_is_inert();
}

fn assert_pending_switch_is_blocked(host: &MockHost) {
    let scope = connection_scope(host).expect("active connection has an event scope");
    let before = host.calls().len();
    click(host, "switch-connection");
    assert_eq!(connection_scope(host).as_deref(), Some(scope.as_str()));
    assert!(
        host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))),
        "pending writes must block the switch before choosing or probing another connection"
    );
}

fn assert_old_connection_events_are_ignored(host: &MockHost, old_scope: &str) {
    let scope = connection_scope(host).expect("active connection has an event scope");
    assert_ne!(scope, old_scope);
    let generation = scope.strip_prefix("connection-").expect("connection scope contains its generation");
    let active_editor = format!("sql-input-{generation}-1");
    let before = rendered(host);
    let before_calls = spawn_count(host);
    // Use the current leaf key to prove the connection scope itself is checked.
    host.view_event(VIEW, json!({"click":{"path":[old_scope,"new-query-tab"]}})).unwrap();
    host.view_event(VIEW, json!({"change":{"path":[old_scope,&active_editor],"value":{"text":"SELECT 'stale change'"}}})).unwrap();
    host.view_event(VIEW, json!({"change":{"path":[old_scope,"object-search"],"value":{"text":"stale filter"}}})).unwrap();
    host.view_event(VIEW, json!({"submit":{"path":[old_scope,&active_editor],"text":"SELECT 'stale submit'"}})).unwrap();
    assert_eq!(spawn_count(host), before_calls);
    assert_eq!(rendered(host), before);
}

#[test]
fn opens_a_workspace_database_and_runs_the_active_sql_selection() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("42")}));
    driver_response(&host, "query", json!({"grid":grid("84")}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    let output = rendered(&host);
    assert!(output.contains("Rows 1–1") && output.contains("Database objects") && output.contains(r#""label":"Schema""#), "{output}");

    host.active_document("scratch.sql", "sql", "SELECT 1;\nSELECT\n  sum(amount)\nFROM orders;")
        .selections(&[Range::new(Position::new(1, 0), Position::new(3, 12))]);
    host.command("run-editor-sql", Value::Null).unwrap();
    let output = rendered(&host);
    assert!(output.contains("Query results") && output.contains("84"), "{output}");
    let calls = host.calls();
    let payload = calls
        .iter()
        .rev()
        .find_map(|call| match call {
            Call::Spawn(command) => command.stdin.as_ref(),
            _ => None,
        })
        .unwrap();
    let envelope: Value = serde_json::from_slice(payload).unwrap();
    assert_eq!(envelope["sql"], "SELECT\n  sum(amount)\nFROM orders;");
    assert_eq!(envelope["source"]["engine"], "sqlite");
    assert!(envelope.get("sql_cursor").is_none());
    assert!(envelope.get("sql_span").is_none());

    host.active_document("scratch.sql", "sql", "SELECT 'whole document fallback'").selections(&[]);
    host.command("run-editor-sql", Value::Null).unwrap();
    let request = last_driver_request(&host, "query");
    assert_eq!(request["sql"], "SELECT 'whole document fallback'");
    assert!(request.get("sql_cursor").is_none());
    assert!(request.get("sql_span").is_none());
}

#[test]
fn editor_sql_caret_resolves_unicode_and_retries_the_same_statement_with_parameters() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    let prefix = "-- 🧭 editor fixture\nSELECT 'first sentinel';\n";
    let left_of_caret = "SELECT '😀', ";
    let statement = format!("{left_of_caret}{{{{customer}}}} AS lookup;");
    let document = format!("{prefix}{statement}\nSELECT 'last sentinel';");
    let cursor = prefix.len() + left_of_caret.len();
    let column = u32::try_from(left_of_caret.encode_utf16().count()).unwrap();
    let span = json!({"start":prefix.len(),"end":prefix.len() + statement.len()});
    host.active_document("scratch.sql", "sql", &document).selections(&[Range::line(2, column, column)]);
    let discovery = json!({"required_parameters":["customer"],"sql_span":span});
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(discovery.to_string().into_bytes()));
    driver_response(&host, "query", json!({"grid":grid("resolved caret result"),"sql_span":span}));
    let before = host.calls().len();
    host.answer_pick(&[1]).answer_input("private editor bind value");
    host.command("run-editor-sql", Value::Null).unwrap();
    let calls = host.calls();
    let sequence = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) if command.args == ["query"] => Some(serde_json::from_slice::<Value>(command.stdin.as_deref().unwrap()).unwrap()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(sequence.len(), 2);
    for request in &sequence {
        assert_eq!(request["sql"], document);
        assert_eq!(request["sql_cursor"], cursor);
    }
    assert!(sequence[0].get("sql_span").is_none());
    assert!(sequence[0].get("parameters").is_none());
    assert_eq!(sequence[1]["sql_span"], span);
    assert_eq!(sequence[1]["parameters"]["customer"]["text"], "private editor bind value");
    workspace(|workspace| {
        let tab = workspace.queries.active();
        assert_eq!(tab.draft, statement);
        assert_eq!(tab.result.as_ref().unwrap().statement, statement);
    });
    let output = rendered(&host);
    assert!(output.contains("resolved caret result"));
    for private in ["first sentinel", "last sentinel", "private editor bind value"] {
        assert!(!output.contains(private), "{private} should not appear in the editor result");
    }
    assert_eq!(recent_query_labels(&host), [view::label(&statement)]);

    driver_response(&host, "export-query-csv", json!({"transfer":{"rows":2}}));
    host.answer_pick(&[1]).answer_pick(&[1]).answer_input("fresh export bind").answer_input("editor-query.csv");
    click(&host, "export-query-csv");
    let export = last_driver_request(&host, "export-query-csv");
    assert_eq!(export["sql"], statement);
    assert_eq!(export["parameters"]["customer"]["text"], "fresh export bind");
    assert_eq!(export["transfer"]["path"], "editor-query.csv");
    assert!(export.get("sql_cursor").is_none());
    assert!(export.get("sql_span").is_none());
}

#[test]
fn editor_sql_caret_refuses_invalid_spans_and_ambiguous_carets_without_losing_the_previous_result() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let previous = "SELECT 'previous statement'";
    let fixture = |reply: Value| host.process_once(PROGRAM, &["query"], ProcessFixture::ok(reply.to_string().into_bytes()));
    fixture(json!({"grid":grid("previous result is retained")}));
    edit_active_query(&host, previous);
    click(&host, "run");
    let assert_retained = || {
        let output = rendered(&host);
        assert!(output.contains("previous result is retained") && !output.contains("alternate driver result"), "{output}");
        workspace(|workspace| {
            let tab = workspace.queries.active();
            assert_eq!(tab.draft, previous);
            assert_eq!(tab.result.as_ref().unwrap().statement, previous);
            assert_eq!(workspace.history, [previous]);
        });
    };

    let prefix = "SELECT 1;\n  ";
    let statement = "SELECT '😀', {{customer}};";
    let document = format!("{prefix}{statement}\nSELECT 2;");
    let start = prefix.len();
    let end = start + statement.len();
    let caret = Range::line(1, 16, 16);
    host.active_document("scratch.sql", "sql", &document).selections(&[caret]);
    let alternate = grid("alternate driver result");
    let emoji = document.find('😀').unwrap();
    for response in [
        json!({"grid":alternate}),
        json!({"grid":alternate,"sql_span":{"start":start,"end":document.len()+1}}),
        json!({"grid":alternate,"sql_span":{"start":emoji+1,"end":end}}),
        json!({"grid":alternate,"sql_span":{"start":0,"end":"SELECT 1;".len()}}),
    ] {
        fixture(response);
        let before = spawn_count(&host);
        host.command("run-editor-sql", Value::Null).unwrap();
        assert_eq!(spawn_count(&host), before + 1);
        assert_retained();
    }

    let valid_span = json!({"start":start,"end":end});
    fixture(json!({"required_parameters":["customer"],"sql_span":valid_span}));
    fixture(json!({"grid":alternate,"sql_span":{"start":start-1,"end":end}}));
    host.answer_pick(&[1]).answer_input("uncommitted editor bind");
    let before = spawn_count(&host);
    host.command("run-editor-sql", Value::Null).unwrap();
    assert_eq!(spawn_count(&host), before + 2);
    assert_eq!(last_driver_request(&host, "query")["sql_span"], valid_span);
    assert_retained();

    for invalid in [vec![Range::line(0, 2, 2), caret], vec![Range::line(1, 11, 11)]] {
        host.selections(&invalid);
        let before = spawn_count(&host);
        host.command("run-editor-sql", Value::Null).unwrap();
        assert_eq!(spawn_count(&host), before);
        assert_retained();
    }
}

#[test]
fn query_pad_submits_selected_utf8_sql_without_replacing_the_full_draft() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let key = "sql-input-1-1";
    let prefix = "-- earlier 🧭\n";
    let statement = "SELECT '😀', {{customer}};";
    let whole = format!("{prefix}{statement}\n-- trailing SQL notes");
    let span = json!({"start":prefix.len(),"end":prefix.len() + statement.len()});
    let submit = |text: &str, selection: Value| {
        host.view_event(VIEW, json!({"submit":{"path":event_path(&host,key),"text":text,"selection":selection}})).unwrap();
    };
    edit_active_query(&host, &whole);
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(br#"{"required_parameters":["customer"]}"#.to_vec()));
    driver_response(&host, "query", json!({"grid":grid("result from selected SQL")}));
    host.answer_pick(&[5]);
    let before = host.ran().len();
    submit(&whole, span.clone());
    let commands = host.ran();
    let queries: Vec<Value> = commands[before..]
        .iter()
        .filter(|command| command.args == ["query"])
        .map(|command| serde_json::from_slice(command.stdin.as_deref().unwrap()).unwrap())
        .collect();
    assert_eq!(queries.len(), 2);
    for request in &queries {
        assert_eq!(request["sql"], statement);
        assert!(request.get("sql_cursor").is_none());
        assert!(request.get("sql_span").is_none());
    }
    assert!(queries[0].get("parameters").is_none());
    assert_eq!(queries[1]["parameters"], json!({"customer":{"kind":"null"}}));
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(whole.as_str()));
    let output = rendered(&host);
    assert!(output.contains("Selection results") && output.contains("result from selected SQL"), "{output}");
    assert_eq!(recent_query_labels(&host), [view::label(statement)]);

    let start = prefix.len();
    let end = start + statement.len();
    let emoji = whole.find('😀').unwrap();
    let before_invalid = spawn_count(&host);
    for invalid in
        [json!({"start":start,"end":start}), json!({"start":end,"end":start}), json!({"start":emoji+1,"end":end}), json!({"start":start,"end":whole.len()+1})]
    {
        submit(&whole, invalid);
        assert_eq!(spawn_count(&host), before_invalid);
        assert!(rendered(&host).contains("result from selected SQL"));
    }

    let changed = "SELECT 98; -- changed after selected run";
    edit_active_query(&host, changed);
    let output = rendered(&host);
    assert!(output.contains("Results from previous selection") && output.contains(changed), "{output}");
    driver_response(&host, "export-query-csv", json!({"transfer":{"rows":1}}));
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("selected-results.csv");
    click(&host, "export-query-csv");
    let export = last_driver_request(&host, "export-query-csv");
    assert_eq!(export["sql"], statement);
    assert_eq!(export["parameters"], json!({"customer":{"kind":"null"}}));
    assert_eq!(export["transfer"]["path"], "selected-results.csv");
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(changed));

    click(&host, "run");
    assert_eq!(last_driver_request(&host, "query")["sql"], changed);
    assert!(rendered(&host).contains("Query results"));
    let legacy = "SELECT 99; -- legacy full submit";
    submit_text(&host, key, legacy);
    assert_eq!(last_driver_request(&host, "query")["sql"], legacy);
    assert!(rendered(&host).contains("Query results"));
}

#[test]
fn query_pad_runs_the_resolved_cursor_statement_and_retains_the_draft() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let prefix = "SELECT 'earlier 🧭';\n";
    let left = "SELECT '😀', ";
    let statement = format!("{left}{{{{customer}}}};");
    let whole = format!("{prefix}{statement}\nSELECT 'later';");
    let cursor = prefix.len() + left.len();
    let span = json!({"start":prefix.len(),"end":prefix.len() + statement.len()});
    let path = event_path(&host, "sql-input-1-1");
    let submit_at = |cursor| {
        host.view_event(VIEW, json!({"submit-at-cursor":{"path":path,"text":whole,"cursor":cursor}})).unwrap();
    };
    let fixture = |response: Value| host.process_once(PROGRAM, &["query"], ProcessFixture::ok(response.to_string().into_bytes()));
    edit_active_query(&host, &whole);
    fixture(json!({"required_parameters":["customer"],"sql_span":span}));
    fixture(json!({"grid":grid("resolved cursor result"),"sql_span":span}));
    host.answer_pick(&[5]);
    let before = host.ran().len();
    submit_at(cursor);
    let commands = host.ran();
    let queries: Vec<Value> = commands[before..]
        .iter()
        .filter(|command| command.args == ["query"])
        .map(|command| serde_json::from_slice(command.stdin.as_deref().unwrap()).unwrap())
        .collect();
    assert_eq!(queries.len(), 2);
    for request in &queries {
        assert_eq!(request["sql"], whole);
        assert_eq!(request["sql_cursor"], cursor);
    }
    assert!(queries[0].get("sql_span").is_none());
    assert_eq!(queries[1]["sql_span"], span);
    assert_eq!(queries[1]["parameters"], json!({"customer":{"kind":"null"}}));
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(whole.as_str()));
    let output = rendered(&host);
    assert!(output.contains("Statement at cursor") && output.contains("resolved cursor result"), "{output}");
    assert_eq!(recent_query_labels(&host), [view::label(&statement)]);

    let before_invalid = spawn_count(&host);
    for bad_cursor in [whole.len() + 1, whole.find('😀').unwrap() + 1] {
        submit_at(bad_cursor);
        assert_eq!(spawn_count(&host), before_invalid);
    }
    for invalid in [json!({"grid":grid("invalid result")}), json!({"grid":grid("invalid result"),"sql_span":{"start":0,"end":prefix.len() - 1}})] {
        fixture(invalid);
        let before = spawn_count(&host);
        submit_at(cursor);
        assert_eq!(spawn_count(&host), before + 1, "an invalid receipt must not trigger a fallback query");
        assert_eq!(last_driver_request(&host, "query")["sql_cursor"], cursor);
        let output = rendered(&host);
        assert!(output.contains("resolved cursor result") && !output.contains("invalid result"), "{output}");
    }

    let changed = "SELECT 'changed full draft'";
    edit_active_query(&host, changed);
    assert!(rendered(&host).contains("Results from previous cursor statement"));
    driver_response(&host, "export-query-csv", json!({"transfer":{"rows":1}}));
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("cursor-results.csv");
    click(&host, "export-query-csv");
    let export = last_driver_request(&host, "export-query-csv");
    assert_eq!(export["sql"], statement);
    assert!(export.get("sql_cursor").is_none() && export.get("sql_span").is_none());
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(changed));

    driver_response(&host, "query", json!({"grid":grid("whole draft result")}));
    click(&host, "run");
    let request = last_driver_request(&host, "query");
    assert_eq!(request["sql"], changed);
    assert!(request.get("sql_cursor").is_none());
    assert!(rendered(&host).contains("Query results"));
}

#[test]
fn editor_sql_in_new_tab_only_adds_a_tab_after_a_successful_run() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let original = "SELECT 'original tab'";
    let fixture = |reply: Value| host.process_once(PROGRAM, &["query"], ProcessFixture::ok(reply.to_string().into_bytes()));
    fixture(json!({"grid":grid("original result")}));
    edit_active_query(&host, original);
    click(&host, "run");

    let prefix = "SELECT 1;\n";
    let statement = "SELECT {{customer}};";
    let document = format!("{prefix}{statement}\nSELECT 2;");
    let statement_end = prefix.len() + statement.len();
    let span = json!({"start":prefix.len(),"end":statement_end});
    host.active_document("scratch.sql", "sql", &document).selections(&[Range::line(1, 7, 7)]);
    let run_new_tab = || host.command("run-editor-sql-in-new-tab", Value::Null).unwrap();
    let assert_original_tab = || {
        workspace(|workspace| {
            assert_eq!(workspace.queries.tabs.len(), 1);
            let tab = workspace.queries.active();
            assert_eq!(tab.draft, original);
            assert_eq!(tab.result.as_ref().unwrap().statement, original);
        })
        .unwrap();
        assert!(rendered(&host).contains("original result"));
    };

    fixture(json!({"grid":grid("unresolved result")}));
    run_new_tab();
    assert_original_tab();
    let discovery = json!({"required_parameters":["customer"],"sql_span":span});
    fixture(discovery.clone());
    host.answer_pick(&[]);
    run_new_tab();
    assert_original_tab();

    fixture(discovery);
    fixture(json!({"grid":grid("new tab result"),"sql_span":span}));
    host.answer_pick(&[1]).answer_input("new tab bind");
    run_new_tab();
    let request = last_driver_request(&host, "query");
    assert_eq!(request["sql"], document);
    assert_eq!(request["sql_cursor"], prefix.len() + 7);
    assert_eq!(request["sql_span"], span);
    assert_eq!(request["parameters"]["customer"]["text"], "new tab bind");
    workspace(|workspace| {
        assert_eq!(workspace.queries.tabs.len(), 2);
        let tab = workspace.queries.active();
        assert_eq!(tab.title, "Query 2");
        assert_eq!(tab.draft, statement);
        assert_eq!(tab.result.as_ref().unwrap().statement, statement);
        assert_eq!(workspace.queries.tabs[0].draft, original);
        assert_eq!(workspace.queries.tabs[0].result.as_ref().unwrap().statement, original);
    })
    .unwrap();
    assert!(rendered(&host).contains("new tab result"));

    host.selections(&[Range::line(2, 0, 9)]);
    fixture(json!({"grid":grid("selected result")}));
    run_new_tab();
    let request = last_driver_request(&host, "query");
    assert_eq!(request["sql"], "SELECT 2;");
    assert!(request.get("sql_cursor").is_none());
    assert_eq!(workspace(|workspace| workspace.queries.active().title.clone()).as_deref(), Some("Query 3"));
    for _ in 3..query_tabs::MAX_TABS {
        click(&host, "new-query-tab");
    }
    let before = spawn_count(&host);
    run_new_tab();
    assert_eq!(spawn_count(&host), before);
    assert_eq!(workspace(|workspace| workspace.queries.tabs.len()), Some(query_tabs::MAX_TABS));
}

#[test]
fn query_tabs_keep_results_and_ignore_submits_from_old_editors() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[]}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    click(&host, "query");

    driver_response(&host, "query", json!({"grid":grid("fixture result")}));
    change_text(&host, "sql-input-1-1", "SELECT 1");
    click(&host, "run");

    click(&host, "new-query-tab");
    let output = rendered(&host);
    assert!(output.contains("sql-input-1-2") && !output.contains("fixture result"), "{output}");
    let calls_before_stale_submit = host.calls().iter().filter(|call| matches!(call, Call::Spawn(_))).count();
    submit_text(&host, "sql-input-1-1", "SELECT 'stale tab'");
    assert_eq!(calls_before_stale_submit, host.calls().iter().filter(|call| matches!(call, Call::Spawn(_))).count());
    submit_text(&host, "sql-input-1-2", "SELECT 2");

    click(&host, "query-tab-1");
    let output = rendered(&host);
    assert!(output.contains("SELECT 1") && output.contains("fixture result") && output.contains("Query results"), "{output}");
    change_text(&host, "sql-input-1-1", "SELECT 10");
    assert!(rendered(&host).contains("Results from previous statement"));
    host.answer_pick(&[0]);
    click(&host, "close-query-tab");
    assert!(rendered(&host).contains("SELECT 10"));
    host.answer_pick(&[1]);
    click(&host, "close-query-tab");
    let output = rendered(&host);
    assert!(
        !output.contains("query-tab-1") && output.contains("SELECT 2") && output.contains("Query results") && output.contains("fixture result"),
        "{output}"
    );

    host.answer_pick(&[1]);
    click(&host, "disconnect");
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    let calls_before_stale_submit = host.calls().iter().filter(|call| matches!(call, Call::Spawn(_))).count();
    change_text(&host, "sql-input-1-1", "SELECT 'stale connection'");
    submit_text(&host, "sql-input-1-1", "SELECT 'stale connection'");
    assert_eq!(calls_before_stale_submit, host.calls().iter().filter(|call| matches!(call, Call::Spawn(_))).count());
    let output = rendered(&host);
    assert!(output.contains("sql-input-2-1") && !output.contains("stale connection"), "{output}");
}

#[test]
fn switches_connections_without_crossing_query_state_or_accepting_stale_events() {
    let host = MockHost::new();
    host.file("alpha.db", Vec::new()).file("beta.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "query", json!({"grid":grid("query fixture result")}));
    host.activate::<DatabaseManager>().unwrap();

    click(&host, "open-file");
    let original_alpha_scope = connection_scope(&host).unwrap();
    click(&host, "query");
    submit_text(&host, "sql-input-1-1", "SELECT 101");
    assert!(rendered(&host).contains("query fixture result"));

    host.answer_pick(&[1]);
    click(&host, "open-file");
    let beta_scope = connection_scope(&host).unwrap();
    click(&host, "query");
    let output = rendered(&host);
    assert!(output.contains("beta.db") && !output.contains("SELECT 101") && !output.contains("query fixture result"), "{output}");
    assert_old_connection_events_are_ignored(&host, &original_alpha_scope);
    submit_text(&host, "sql-input-2-1", "SELECT 202");
    assert!(rendered(&host).contains("query fixture result"));

    host.answer_pick(&[0]);
    click(&host, "switch-connection");
    let resumed_alpha_scope = connection_scope(&host).unwrap();
    assert_ne!(resumed_alpha_scope, original_alpha_scope);
    assert_ne!(resumed_alpha_scope, beta_scope);
    let output = rendered(&host);
    assert!(
        output.contains("alpha.db")
            && output.contains("SELECT 101")
            && output.contains("query fixture result")
            && !output.contains("Results from previous statement"),
        "{output}"
    );
    assert!(!output.contains("SELECT 202"));
    assert_old_connection_events_are_ignored(&host, &original_alpha_scope);
    assert_old_connection_events_are_ignored(&host, &beta_scope);

    host.answer_pick(&[0]);
    click(&host, "disconnect");
    assert_eq!(connection_scope(&host).as_deref(), Some(resumed_alpha_scope.as_str()));
    assert!(rendered(&host).contains("SELECT 101"));

    host.answer_pick(&[1]);
    click(&host, "disconnect");
    assert_eq!(connection_scope(&host), None);
    assert!(!rendered(&host).contains("SELECT 101"));

    host.answer_pick(&[1]);
    click(&host, "open-file");
    let output = rendered(&host);
    assert!(output.contains("beta.db") && output.contains("SELECT 202") && output.contains("query fixture result"), "{output}");
}

#[test]
fn changing_a_parked_server_in_another_window_preserves_the_active_sqlite_draft() {
    struct PeerProfileEdit;

    impl Extension for PeerProfileEdit {
        fn activate(ctx: Context) -> Result<()> {
            DatabaseManager::activate(ctx)?;
            // A second window does not share this window's open workspace list.
            ctx.command("change-profile-as-peer", async |ctx, _| profiles::edit(&ctx).await);
            Ok(())
        }
    }

    let host = MockHost::new();
    host.file("orders.db", Vec::new());
    driver_response(&host, "objects", json!({"objects":[]}));
    host.activate::<PeerProfileEdit>().unwrap();
    add_fixture_server(&host);
    assert!(rendered(&host).contains("Test server"));

    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    change_text(&host, "sql-input-2-1", "SELECT 'keep SQLite draft'");
    let sqlite_scope = connection_scope(&host).unwrap();

    host.answer_pick(&[0]).answer_pick(&[2]).answer_pick(&[2]);
    let edited = host.command("change-profile-as-peer", Value::Null).unwrap();
    assert_eq!(edited["environment"], "production");

    let before_switch = host.calls().len();
    host.answer_pick(&[0]);
    click(&host, "switch-connection");
    assert_eq!(connection_scope(&host).as_deref(), Some(sqlite_scope.as_str()));
    let output = rendered(&host);
    assert!(output.contains("orders.db") && output.contains("SELECT 'keep SQLite draft'"), "{output}");
    assert!(output.contains("This saved connection changed or was removed"), "{output}");
    assert!(host.calls()[before_switch..].iter().all(|call| !matches!(call, Call::SecretGet(_) | Call::Spawn(_))));
}

#[test]
fn saved_query_reopens_as_a_separate_tab_after_reconnecting() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "query");
    change_text(&host, "sql-input-1-1", "SELECT 42 AS answer");
    host.answer_pick(&[0]).answer_input("Find answer");
    click(&host, "saved-queries");
    assert!(rendered(&host).contains("Saved query · Find answer"));

    host.answer_pick(&[1]);
    click(&host, "disconnect");
    host.answer_pick(&[0]);
    click(&host, "saved-profiles");
    click(&host, "query");
    host.answer_pick(&[1]).answer_pick(&[0]);
    click(&host, "saved-queries");
    let output = rendered(&host);
    assert!(output.contains("Find answer") && output.contains("sql-input-2-2") && output.contains("SELECT 42 AS answer"), "{output}");
    assert!(host.calls().iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["query"])));
}

#[test]
fn quick_picker_duplicates_saved_sql_from_the_selected_query() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "query");
    change_text(&host, "sql-input-1-1", "SELECT 42 AS stored_value");
    host.answer_pick(&[0]).answer_input("Original");
    click(&host, "saved-queries");
    change_text(&host, "sql-input-1-1", "SELECT 7 AS current_draft");
    host.answer_pick(&[5]).answer_pick(&[0]).answer_input("Copy");
    click(&host, "saved-queries");
    assert!(rendered(&host).contains("Saved query copy · Copy"));
    assert!(host.calls().iter().any(|call| matches!(call, Call::QuickPick { items, .. }
        if items.iter().any(|item| item.label == "Original" && item.detail.as_deref() == Some("SELECT 42 AS stored_value")))));
    host.answer_pick(&[1]).answer_pick(&[0]);
    click(&host, "saved-queries");
    let output = rendered(&host);
    assert!(output.contains("Copy") && output.contains("SELECT 42 AS stored_value"), "{output}");
    assert!(host.calls().iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["query"])));
}

fn saved_query_menu(host: &MockHost) -> Vec<String> {
    let before = host.calls().len();
    click(host, "saved-queries");
    host.calls()[before..]
        .iter()
        .find_map(|call| match call {
            Call::QuickPick { items, .. } => Some(items.iter().map(|item| item.label.clone()).collect()),
            _ => None,
        })
        .unwrap_or_default()
}

fn saved_query_action(host: &MockHost, label: &str) -> u32 {
    let index = saved_query_menu(host).iter().position(|item| item == label).unwrap_or_else(|| panic!("{label} is available"));
    u32::try_from(index).unwrap()
}

#[test]
fn query_sql_file_opens_an_editable_named_draft_with_no_execution() {
    let host = MockHost::new();
    host.manifest(include_str!("../codeyard-extension.toml"));
    let file = "reports/customer lookup.sql";
    let sql = "  SELECT {{customer}} AS müşteri\r\n\t-- preserve exact draft\r\n";
    host.file("orders.db", Vec::new()).file(file, sql.as_bytes().to_vec());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "query", json!({"grid":grid("previous tab result")}));
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    submit_text(&host, "sql-input-1-1", "SELECT 1");
    change_text(&host, "sql-input-1-1", "SELECT 'old unsaved draft'");

    let menu = connection_landing_menu(&host, "sql-file-actions", "SQL files");
    let open = connection_landing_action(&menu, "Open SQL file in a new tab…");
    let storage = host.storage();
    let scope = connection_scope(&host);
    let before = host.calls().len();
    host.answer_pick(&[open]);
    click(&host, "sql-file-actions");
    let calls = host.calls();
    assert_eq!(connection_picker_labels(&calls[before..], "Choose a SQL file to open in a new tab").len(), 1);
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::ReadFile(_) | Call::Spawn(_))));
    assert_eq!(workspace(|workspace| workspace.queries.tabs.len()), Some(1));

    let before = host.calls().len();
    host.answer_pick(&[open]).answer_pick(&[0]);
    click(&host, "sql-file-actions");
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::ReadFile(uri) if *uri == host.uri(file))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::WriteFile { .. } | Call::SecretGet(_))));
    workspace(|workspace| {
        assert_eq!(workspace.queries.tabs.len(), 2);
        let original = &workspace.queries.tabs[0];
        assert_eq!(original.draft, "SELECT 'old unsaved draft'");
        assert_eq!(original.result.as_ref().unwrap().statement, "SELECT 1");
        let opened = workspace.queries.active();
        assert_eq!(opened.title, "customer lookup");
        assert_eq!(opened.draft, sql);
        assert!(opened.result.is_none());
    })
    .unwrap();
    assert!(!rendered(&host).contains("previous tab result"));
    change_text(&host, "sql-input-1-2", "SELECT 'editing file draft'");
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some("SELECT 'editing file draft'"));
    click(&host, "query-tab-1");
    assert!(rendered(&host).contains("previous tab result"));
    for _ in 2..query_tabs::MAX_TABS {
        click(&host, "new-query-tab");
    }
    assert_eq!(workspace(|workspace| workspace.queries.tabs.len()), Some(query_tabs::MAX_TABS));
    assert_eq!(connection_landing_menu(&host, "sql-file-actions", "SQL files"), ["Open SQL file in a new tab…"]);
    let before = host.calls().len();
    click(&host, "open-sql-draft-file");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::FindFiles { .. } | Call::ReadFile(_) | Call::Spawn(_))));
    assert_eq!(workspace(|workspace| workspace.queries.tabs.len()), Some(query_tabs::MAX_TABS));
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(host.storage(), storage);
}

#[test]
fn query_sql_file_saves_current_draft_and_requires_a_trusted_destination() {
    let host = server_table_fixture(json!({"grid":grid("initial data preview")}));
    host.manifest(include_str!("../codeyard-extension.toml"));
    driver_response(&host, "query", json!({"grid":grid("executed earlier")}));
    driver_response(&host, "export-sql-file", json!({"transfer":{"rows":0}}));
    click(&host, "query");
    let actions = || connection_landing_menu(&host, "sql-file-actions", "SQL files");
    assert_eq!(actions(), ["Open SQL file in a new tab…"]);
    submit_text(&host, "sql-input-1-1", "SELECT 123");
    let sql = "  SELECT {{account}} AS müşteri\r\n\t-- current draft\r\n";
    change_text(&host, "sql-input-1-1", sql);
    let save = connection_landing_action(&actions(), "Save draft as new SQL file…");
    let scope = connection_scope(&host);
    let storage = host.storage();
    let before = host.calls().len();
    host.answer_pick(&[save]).dismiss_input();
    click(&host, "sql-file-actions");
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::InputBox(options) if options.value.as_deref() == Some("Query_1-copy.sql"))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::SecretGet(_) | Call::WriteFile { .. })));

    host.answer_pick(&[save]).answer_input("reports/current.sql");
    click(&host, "sql-file-actions");
    let request = last_driver_request(&host, "export-sql-file");
    assert_eq!(request["sql"], sql);
    assert_eq!(request["transfer"]["path"], "reports/current.sql");
    for field in ["source", "parameters", "object", "filters", "sorts"] {
        assert!(request.get(field).is_none(), "{field} was included in draft export");
    }
    let calls = host.calls();
    let commands = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) => Some(command),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].args, ["export-sql-file"]);
    assert_eq!(commands[0].cwd.as_deref(), Some(host.uri("").trim_end_matches('/')));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::SecretGet(_) | Call::WriteFile { .. })));
    workspace(|workspace| {
        assert_eq!(workspace.queries.tabs.len(), 1);
        assert_eq!(workspace.queries.active().draft, sql);
        assert_eq!(workspace.queries.active().result.as_ref().unwrap().statement, "SELECT 123");
    })
    .unwrap();
    assert!(rendered(&host).contains("executed earlier"));
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(host.storage(), storage);

    host.untrusted();
    assert!(!rendered(&host).contains("sql-file-actions"));
    let before = host.calls().len();
    for action in ["sql-file-actions", "open-sql-draft-file", "save-sql-draft-file"] {
        click(&host, action);
    }
    assert!(
        host.calls()[before..]
            .iter()
            .all(|call| { !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::FindFiles { .. } | Call::ReadFile(_) | Call::Spawn(_)) })
    );
}

#[test]
fn saved_sql_file_import_stays_scoped_and_opens_the_exact_draft_without_running_it() {
    let host = MockHost::new();
    host.manifest(include_str!("../codeyard-extension.toml"));
    let sql = "  SELECT {{customer}} AS müşteri\r\n\t-- retain this text\r\n";
    let file = "reports/customer lookup.sql";
    host.file("alpha/orders.db", Vec::new()).file("beta/orders.db", Vec::new()).file(file, sql.as_bytes().to_vec());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    change_text(&host, "sql-input-1-1", "SELECT 'working draft'");
    let scope = connection_scope(&host).unwrap();
    let stale = event_path(&host, "saved-queries");
    let import = saved_query_action(&host, "Import a SQL file…");

    let before = host.calls().len();
    host.answer_pick(&[import]).answer_pick(&[0]).dismiss_input();
    click(&host, "saved-queries");
    assert!(host.storage().is_empty());
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_))));

    let before = host.calls().len();
    host.answer_pick(&[import]).answer_pick(&[0]).answer_input("Imported report");
    click(&host, "saved-queries");
    let calls = &host.calls()[before..];
    assert!(calls.iter().any(|call| matches!(call, Call::ReadFile(uri) if *uri == host.uri(file))));
    assert!(calls.iter().any(|call| matches!(call, Call::InputBox(options) if options.value.as_deref() == Some("customer lookup"))));
    assert!(calls.iter().all(|call| !matches!(call, Call::Spawn(_) | Call::WriteFile { .. })));
    assert!(host.storage().contains_key("sqlite-saved-queries"));

    let open = saved_query_action(&host, "Open a saved query…");
    let before = spawn_count(&host);
    host.answer_pick(&[open]).answer_pick(&[0]);
    click(&host, "saved-queries");
    workspace(|workspace| {
        assert_eq!(workspace.queries.tabs.len(), 2);
        assert_eq!(workspace.queries.tabs[0].draft, "SELECT 'working draft'");
        assert_eq!(workspace.queries.active().title, "Imported report");
        assert_eq!(workspace.queries.active().draft, sql);
        assert!(workspace.queries.active().result.is_none());
    });
    assert_eq!(spawn_count(&host), before);
    let stored = host.storage();

    host.answer_pick(&[1]);
    click(&host, "open-file");
    click(&host, "query");
    assert_ne!(connection_scope(&host).as_deref(), Some(scope.as_str()));
    assert!(!saved_query_menu(&host).iter().any(|label| label == "Open a saved query…"));
    let before = host.calls().len();
    host.view_event(VIEW, json!({"click":{"path":stale}})).unwrap();
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::ReadFile(_) | Call::Spawn(_))));
    assert_eq!(host.storage(), stored);
}

#[test]
fn saved_sql_file_import_rejects_invalid_sql_before_naming_or_saving_it() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    let import = saved_query_action(&host, "Import a SQL file…");
    for invalid in [vec![0xff], b"SELECT \0".to_vec(), b" \r\n\t ".to_vec(), "ş".repeat(query_tabs::EDITOR_LIMIT + 1).into_bytes()] {
        host.file("invalid.sql", invalid);
        let before = host.calls().len();
        host.answer_pick(&[import]).answer_pick(&[0]);
        click(&host, "saved-queries");
        let calls = &host.calls()[before..];
        assert!(calls.iter().any(|call| matches!(call, Call::ReadFile(uri) if *uri == host.uri("invalid.sql"))));
        assert!(calls.iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_))));
        assert!(host.storage().is_empty());
    }
    host.file("invalid.sql", "🦀".repeat(query_tabs::EDITOR_LIMIT + 1).into_bytes());
    let before = host.calls().len();
    host.answer_pick(&[import]).answer_pick(&[0]);
    click(&host, "saved-queries");
    let calls = &host.calls()[before..];
    assert!(calls.iter().any(|call| matches!(call, Call::Stat(uri) if *uri == host.uri("invalid.sql"))));
    assert!(calls.iter().all(|call| !matches!(call, Call::ReadFile(_) | Call::InputBox(_) | Call::Spawn(_))));
    assert!(host.storage().is_empty());
}

#[test]
fn saved_sql_file_export_uses_the_saved_text_and_no_database_credentials() {
    let host = MockHost::new();
    host.manifest(include_str!("../codeyard-extension.toml"));
    host.file("existing.sql", b"keep existing".to_vec());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "query");
    let sql = "  SELECT {{customer}} AS müşteri\r\n\t-- retain saved text\r\n";
    change_text(&host, "sql-input-1-1", sql);
    host.answer_pick(&[0]).answer_input("Weekly report");
    click(&host, "saved-queries");
    change_text(&host, "sql-input-1-1", "SELECT 'unrelated draft'");
    let scope = connection_scope(&host);
    let storage = host.storage();
    let export = saved_query_action(&host, "Export a saved query to SQL…");
    let before = host.calls().len();

    host.answer_pick(&[export]).answer_pick(&[0]).dismiss_input();
    click(&host, "saved-queries");
    let calls = &host.calls()[before..];
    assert!(calls.iter().any(|call| matches!(call, Call::InputBox(options) if options.value.as_deref() == Some("Weekly_report.sql"))));
    assert!(calls.iter().all(|call| !matches!(call, Call::Spawn(_) | Call::SecretGet(_))));

    host.answer_pick(&[export]).answer_pick(&[0]).answer_input("../outside.sql");
    click(&host, "saved-queries");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::SecretGet(_))));

    host.process_once(PROGRAM, &["export-sql-file"], ProcessFixture::ok(br#"{"error":"The export destination already exists."}"#.to_vec()));
    driver_response(&host, "export-sql-file", json!({"transfer":{"rows":0}}));
    host.answer_pick(&[export]).answer_pick(&[0]).answer_input("existing.sql");
    click(&host, "saved-queries");
    assert!(rendered(&host).contains("The export destination already exists."));
    assert_eq!(host.read("existing.sql").as_deref(), Some(b"keep existing".as_slice()));

    host.answer_pick(&[export]).answer_pick(&[0]).answer_input("reports/weekly.sql");
    click(&host, "saved-queries");
    let request = last_driver_request(&host, "export-sql-file");
    assert_eq!(request["sql"], sql);
    assert_eq!(request["transfer"]["path"], "reports/weekly.sql");
    for field in ["source", "parameters", "object", "filters", "sorts"] {
        assert!(request.get(field).is_none(), "{field} was included in a saved SQL export");
    }
    let calls = host.calls();
    let commands = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) => Some(command),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(commands.len(), 2);
    assert!(commands.iter().all(|command| command.args == ["export-sql-file"] && command.cwd.as_deref() == Some(host.uri("").trim_end_matches('/'))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::SecretGet(_) | Call::WriteFile { .. })));
    assert!(rendered(&host).contains("reports/weekly.sql"));
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(host.storage(), storage);
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some("SELECT 'unrelated draft'"));

    host.workspace_folders(&[]);
    let actions = saved_query_menu(&host);
    assert!(actions.iter().any(|label| label == "Open a saved query…"));
    assert!(actions.iter().all(|label| label != "Import a SQL file…" && label != "Export a saved query to SQL…"));
}

#[test]
fn saved_query_bundle_import_requires_confirmation_and_preserves_exact_sql_in_scope() {
    let host = MockHost::new();
    host.manifest(include_str!("../codeyard-extension.toml"));
    let path = "reports/incoming.codeyard-queries.json";
    let alpha_sql = "  SELECT {{customer}} AS müşteri\r\n\t-- exact draft\r\n";
    let beta_sql = "SELECT 'other imported query'\n";
    let bundle = json!({"version":1,"queries":[{"name":"Beta","sql":beta_sql},{"name":"  Alpha  ","sql":alpha_sql}]});
    host.file("alpha/orders.db", Vec::new())
        .file("beta/orders.db", Vec::new())
        .file("reports/unrelated.json", b"{}".to_vec())
        .file(path, bundle.to_string().into_bytes());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    change_text(&host, "sql-input-1-1", "SELECT 'working draft'");
    let before = host.calls().len();
    let stale = event_path(&host, "saved-queries");
    let import = saved_query_action(&host, "Import a saved query bundle…");
    host.answer_pick(&[import]).answer_pick(&[0]).answer_pick(&[0]);
    click(&host, "saved-queries");
    assert!(host.storage().is_empty());
    assert!(host.calls()[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Import 2 saved queries into orders.db?")
            && items.iter().map(|item| item.label.as_str()).eq(["Cancel", "Import saved queries"]))));

    host.answer_pick(&[import]).answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "saved-queries");
    let stored = host.storage();
    assert!(stored.contains_key("sqlite-saved-queries"));
    let open = saved_query_action(&host, "Open a saved query…");
    for (index, name, sql) in [(0, "Alpha", alpha_sql), (1, "Beta", beta_sql)] {
        host.answer_pick(&[open]).answer_pick(&[index]);
        click(&host, "saved-queries");
        workspace(|workspace| {
            assert_eq!(workspace.queries.tabs[0].draft, "SELECT 'working draft'");
            let tab = workspace.queries.active();
            assert_eq!(tab.title, name);
            assert_eq!(tab.draft, sql);
            assert!(tab.result.is_none());
        });
    }
    let calls = host.calls();
    let read_paths = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::ReadFile(uri) => Some(uri.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(read_paths, [host.uri(path), host.uri(path)]);
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::InputBox(_) | Call::WriteFile { .. })));

    host.answer_pick(&[1]);
    click(&host, "open-file");
    click(&host, "query");
    let menu = saved_query_menu(&host);
    assert!(menu.iter().all(|label| label != "Open a saved query…" && label != "Export a saved query bundle…"));
    let before = host.calls().len();
    host.view_event(VIEW, json!({"click":{"path":stale}})).unwrap();
    assert!(host.calls()[before..].is_empty());
    assert_eq!(host.storage(), stored);
}

#[test]
fn saved_query_bundle_import_rejects_conflicts_and_unrecognized_fields_without_partial_saves() {
    let new = json!({"name":"New draft","sql":"SELECT {{new_value}}"});
    let cases = [
        (json!({"version":1,"queries":[new,{"name":" new DRAFT ","sql":"SELECT 2"}]}), false, "duplicate query names"),
        (json!({"version":1,"queries":[new,{"name":" existing ","sql":"SELECT 3"}]}), true, "already uses that name"),
        (json!({"version":2,"queries":[new]}), false, "unsupported version"),
        (json!({"version":1,"queries":[new],"source":{"uri":"file:///work/orders.db"}}), false, "not a valid Codeyard saved query bundle"),
        (json!({"version":1,"queries":[new,{"name":"Other","sql":"SELECT 4","id":123}]}), false, "not a valid Codeyard saved query bundle"),
    ];
    for (bundle, may_confirm, error) in cases {
        let host = MockHost::new();
        host.file("orders.db", Vec::new()).file("incoming.codeyard-queries.json", bundle.to_string().into_bytes());
        host.activate::<DatabaseManager>().unwrap();
        driver_response(&host, "objects", json!({"objects":[]}));
        host.answer_pick(&[0]);
        click(&host, "open-file");
        click(&host, "query");
        change_text(&host, "sql-input-1-1", "SELECT 'keep'");
        host.answer_pick(&[0]).answer_input("Existing");
        click(&host, "saved-queries");
        let stored = host.storage();
        assert!(stored.contains_key("sqlite-saved-queries"));
        let import = saved_query_action(&host, "Import a saved query bundle…");
        let before = host.calls().len();
        host.answer_pick(&[import]).answer_pick(&[0]);
        if may_confirm {
            host.answer_pick(&[1]);
        }
        click(&host, "saved-queries");
        assert_eq!(host.storage(), stored, "{bundle}");
        let calls = &host.calls()[before..];
        assert!(calls.iter().any(|call| matches!(call, Call::ReadFile(_))));
        assert!(calls.iter().all(|call| !matches!(call, Call::Spawn(_) | Call::InputBox(_))));
        if !may_confirm {
            assert!(calls.iter().all(|call| !matches!(call, Call::QuickPick { items, .. } if items.iter().any(|item| item.label == "Import saved queries"))));
        }
        assert!(rendered(&host).contains(error), "{bundle}");
    }
}

#[test]
fn saved_query_bundle_export_transfers_only_selected_queries_in_library_order() {
    let host = MockHost::new();
    host.manifest(include_str!("../codeyard-extension.toml"));
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "query");
    let alpha_sql = "  SELECT {{lookup}} AS müşteri\r\n\t-- exact Alpha\r\n";
    let gamma_sql = "SELECT 'last saved query'\n";
    for (name, sql) in [("Gamma", gamma_sql), ("Beta", "SELECT 'omit this saved query'"), ("Alpha", alpha_sql)] {
        change_text(&host, "sql-input-1-1", sql);
        host.answer_pick(&[0]).answer_input(name);
        click(&host, "saved-queries");
    }
    change_text(&host, "sql-input-1-1", "SELECT 'unsaved draft'");
    let storage = host.storage();
    let export = saved_query_action(&host, "Export a saved query bundle…");
    let before = host.calls().len();
    host.answer_pick(&[export]).answer_pick(&[]);
    click(&host, "saved-queries");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::InputBox(_) | Call::Spawn(_))));
    host.answer_pick(&[export]).answer_pick(&[0]).dismiss_input();
    click(&host, "saved-queries");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_))));

    driver_response(&host, "export-query-bundle", json!({"transfer":{"rows":0}}));
    let path = "reports/selected.codeyard-queries.json";
    host.answer_pick(&[export]).answer_pick(&[2, 0]).answer_input(path);
    click(&host, "saved-queries");
    let request = last_driver_request(&host, "export-query-bundle");
    assert_eq!(request["query_bundle"], json!({"version":1,"queries":[{"name":"Alpha","sql":alpha_sql},{"name":"Gamma","sql":gamma_sql}]}));
    assert_eq!(request["transfer"], json!({"path":path}));
    for field in ["source", "object", "sql", "parameters"] {
        assert!(request.get(field).is_none(), "{field} was included in query bundle export");
    }
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Choose saved queries to export")
            && options.many && items.iter().map(|item| item.label.as_str()).eq(["Alpha","Beta","Gamma"]))));
    assert!(calls[before..].iter().any(|call| matches!(call, Call::InputBox(options)
        if options.value.as_deref() == Some("saved-queries.codeyard-queries.json"))));
    let commands = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) => Some(command),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].args, ["export-query-bundle"]);
    assert_eq!(commands[0].cwd.as_deref(), Some(host.uri("").trim_end_matches('/')));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::SecretGet(_) | Call::WriteFile { .. })));
    assert!(rendered(&host).contains(path));
    assert_eq!(host.storage(), storage);
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some("SELECT 'unsaved draft'"));
}

#[test]
fn sqlite_named_queries_isolate_local_and_ssh_sessions_for_the_same_file() {
    let host = MockHost::new();
    host.file("orders.db", b"SQLite fixture".to_vec());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "query");
    change_text(&host, "sql-input-1-1", "SELECT 'server library fixture'");
    host.answer_pick(&[0]).answer_input("Server report");
    click(&host, "saved-queries");
    host.answer_pick(&[1]);
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());
    let server_storage = host.storage();
    assert!(server_storage.contains_key("saved-profiles"));
    assert!(!server_storage.contains_key("sqlite-saved-queries"));

    let first = "a".repeat(64);
    let second = "b".repeat(64);
    let cases = [
        (None, "  SELECT {{lookup}} AS local_report\n\t-- preserve local whitespace\n"),
        (Some(first.as_str()), "  SELECT {{lookup}} AS first_ssh_report\n\t-- preserve first remote whitespace\n"),
        (Some(second.as_str()), "  SELECT {{lookup}} AS second_ssh_report\n\t-- preserve second remote whitespace\n"),
    ];
    let set_host = |id: Option<&str>| match id {
        Some(id) => host.remote_workspace(Some(id)),
        None => host.local_workspace(),
    };

    for (id, sql) in cases {
        let previous_scope = connection_scope(&host);
        set_host(id);
        if let Some(ref scope) = previous_scope {
            let old_draft = workspace(|workspace| workspace.queries.active().draft.clone());
            let before = host.calls().len();
            let stored = host.storage();
            host.view_event(VIEW, json!({"click":{"path":[scope,"saved-queries"]}})).unwrap();
            assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
            assert_eq!(host.storage(), stored);
            assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()), old_draft);
        }
        host.answer_pick(&[0]);
        click(&host, "open-file");
        assert_ne!(connection_scope(&host), previous_scope);
        click(&host, "query");
        assert!(query_action_labels(&host).iter().any(|label| label == "Saved queries…"));
        let input = workspace(|workspace| {
            assert_eq!(workspace.queries.tabs.len(), 1);
            assert!(workspace.queries.active().draft.is_empty());
            format!("sql-input-{}-{}", workspace.generation, workspace.queries.active().id)
        })
        .unwrap();
        change_text(&host, &input, sql);
        let before = spawn_count(&host);
        host.answer_pick(&[0]).answer_input("Review orders");
        click(&host, "saved-queries");
        assert!(rendered(&host).contains("Saved query · Review orders"));

        change_text(&host, &input, "SELECT 'scratch draft'");
        host.answer_pick(&[5]).answer_pick(&[0]).answer_input("A copy");
        click(&host, "saved-queries");
        assert!(rendered(&host).contains("Saved query copy · A copy"));
        host.answer_pick(&[1]).answer_pick(&[0]);
        click(&host, "saved-queries");
        workspace(|workspace| {
            assert_eq!(workspace.queries.tabs.len(), 2);
            assert_eq!(workspace.queries.tabs[0].draft, "SELECT 'scratch draft'");
            assert_eq!(workspace.queries.active().title, "A copy");
            assert_eq!(workspace.queries.active().draft, sql);
            assert!(workspace.queries.active().result.is_none());
        });
        assert_eq!(spawn_count(&host), before);
    }

    let stale = event_path(&host, "saved-queries");
    let original_root = host.uri("");
    host.workspace_folders(&["file:///"]);
    assert!(!query_action_labels(&host).iter().any(|label| label == "Saved queries…"));
    let before = host.calls().len();
    let stored = host.storage();
    host.view_event(VIEW, json!({"click":{"path":stale}})).unwrap();
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
    assert_eq!(host.storage(), stored);
    host.workspace_folders(&[original_root.trim_end_matches('/')]);
    assert!(query_action_labels(&host).iter().any(|label| label == "Saved queries…"));

    for (id, sql) in cases {
        set_host(id);
        host.answer_pick(&[0]);
        click(&host, "open-file");
        click(&host, "query");
        assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(sql));
    }

    let storage = host.storage();
    assert!(storage.contains_key("sqlite-saved-queries"));
    assert_eq!(storage.iter().filter(|(key, _)| key.as_str() != "sqlite-saved-queries").collect::<Vec<_>>(), server_storage.iter().collect::<Vec<_>>());
    for (id, sql) in cases {
        set_host(id);
        host.reload::<DatabaseManager>().unwrap();
        host.answer_pick(&[0]);
        click(&host, "open-file");
        click(&host, "query");
        let before = spawn_count(&host);
        host.answer_pick(&[1]).answer_pick(&[1]);
        click(&host, "saved-queries");
        assert_eq!(workspace(|workspace| workspace.queries.active().title.clone()).as_deref(), Some("Review orders"));
        assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(sql));
        assert_eq!(spawn_count(&host), before);
    }
    assert_eq!(host.storage(), storage);
    assert!(host.calls().iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["query"])));
    assert_eq!(host.read("orders.db").as_deref(), Some(b"SQLite fixture".as_slice()));
}

#[test]
fn remote_sqlite_saved_queries_require_a_trusted_workspace_and_known_host() {
    let host = MockHost::new();
    host.remote_workspace(None).file("orders.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    assert!(rendered(&host).contains("SQL statement"));
    assert!(!query_action_labels(&host).iter().any(|label| label == "Saved queries…"));
    let before = host.calls().len();
    click(&host, "saved-queries");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));

    host.remote_workspace(Some(&"a".repeat(64))).answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    assert!(query_action_labels(&host).iter().any(|label| label == "Saved queries…"));
    let stale = event_path(&host, "saved-queries");
    host.untrusted();
    assert!(!query_action_labels(&host).iter().any(|label| label == "Saved queries…"));
    let before = host.calls().len();
    host.view_event(VIEW, json!({"click":{"path":stale}})).unwrap();
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
    assert!(host.storage().is_empty());
}

fn server_table_fixture(response: Value) -> MockHost {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[{"schema":"public","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", response);
    add_fixture_server(&host);
    host
}

fn connection_diagnostics_fixture(host: &MockHost) {
    let rows = [
        ("Engine", "PostgreSQL"),
        ("Endpoint", "localhost:5432"),
        ("Database", "sample"),
        ("User", "tester"),
        ("Server version", "PostgreSQL 18.0"),
        ("Transport", "Verified TLS"),
        ("TLS version", "TLSv1.3"),
        ("TLS cipher", "TLS_AES_256_GCM_SHA384"),
        ("Connect and ping", "Passed"),
        ("Read-only transaction", "Passed"),
    ]
    .map(|(check, result)| [json!({"kind":"text","text":check}), json!({"kind":"text","text":result})]);
    driver_response(host, "connection-diagnostics", json!({"grid":{"columns":["Check","Result"],"rows":rows,"more_rows":false,"hidden_columns":0}}));
}

fn active_connection_labels(host: &MockHost) -> Vec<String> {
    let title = workspace(|workspace| format!("Connection · {}", workspace.source.detail())).unwrap();
    connection_landing_menu(host, "connection-actions", &title)
}

#[test]
fn rotating_an_unopened_profile_preserves_open_connections_and_sql() {
    let host = server_table_fixture(json!({"grid":grid("server table")}));
    click(&host, "disconnect");
    add_second_fixture_server(&host);
    click(&host, "disconnect");
    host.answer_pick(&[1]);
    click(&host, "saved-profiles");

    let candidates = |host| connection_landing_menu(host, "edit-profile", "Edit a saved connection");
    let offered = candidates(&host);
    assert_eq!(offered.len(), 1);
    assert!(offered[0].contains("Alpha services"), "{offered:?}");

    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    driver_response(&host, "query", json!({"grid":grid("query result survives rotation")}));
    edit_active_query(&host, "SELECT amount FROM orders;");
    click(&host, "run");
    let draft = "SELECT 'keep this draft during password rotation';";
    edit_active_query(&host, draft);
    let scope = connection_scope(&host);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    assert_eq!(candidates(&host), offered);

    let action = connection_landing_action(&active_connection_labels(&host), "Edit saved connection…");
    let before = spawn_count(&host);
    host.answer_pick(&[action]).answer_pick(&[0]).answer_pick(&[5]).answer_input("rotated fixture password");
    click(&host, "connection-actions");
    assert_eq!(spawn_count(&host), before + 1);
    let verification = last_driver_request(&host, "verify-profile");
    assert_eq!(verification["source"]["host"], "another.example");
    assert_eq!(verification["source"]["password"], "rotated fixture password");
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    let output = rendered(&host);
    assert!(output.contains(draft) && output.contains("query result survives rotation"), "{output}");

    host.answer_pick(&[0]);
    click(&host, "saved-profiles");
    assert_eq!(last_driver_request(&host, "objects")["source"]["password"], "rotated fixture password");
    let spawns = spawn_count(&host);
    assert!(!active_connection_labels(&host).iter().any(|label| label == "Edit saved connection…"));
    assert!(candidates(&host).is_empty());
    assert_eq!(spawn_count(&host), spawns);
}

#[test]
fn sqlite_integrity_quick_check_preserves_the_current_page_and_query_draft() {
    let mut data = grid("retained table data");
    data["more_rows"] = json!(true);
    let host = table_browser_fixture(json!({"grid":data}));
    click(&host, "query");
    let draft = "SELECT 'preserve this draft'";
    edit_active_query(&host, draft);
    click(&host, "data");
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    click(&host, "next");
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    assert_table_browser_request(&host, 1, &filters, &Value::Null);
    let scope = connection_scope(&host);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let integrity = connection_landing_action(&active_connection_labels(&host), "Check SQLite integrity…");

    let before = host.calls().len();
    host.answer_pick(&[]);
    click(&host, "sqlite-integrity");
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("SQLite integrity checks")
            && items.iter().map(|item| item.label.as_str()).eq(["Quick check","Full integrity check","Foreign key check"]))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::WriteFile { .. })));
    assert!(rendered(&host).contains("Page 2"));

    driver_response(&host, "sqlite-quick-check", json!({"grid":{"columns":["Issue"],"rows":[],"more_rows":false,"hidden_columns":0}}));
    let before = spawn_count(&host);
    host.answer_pick(&[integrity]).answer_pick(&[0]);
    click(&host, "connection-actions");
    assert_eq!(spawn_count(&host), before + 1);
    let request = last_driver_request(&host, "sqlite-quick-check");
    assert_eq!(request["source"]["engine"], "sqlite");
    assert_eq!(request["source"]["path"], driver::path(&host.uri("orders.db")));
    for field in ["object", "sql", "page", "filters", "parameters", "changes", "transfer"] {
        assert!(request.get(field).is_none(), "{field} was included in the integrity check");
    }
    let output = rendered(&host);
    assert!(output.contains("SQLite integrity report") && output.contains("Quick check · No issues found") && output.contains("Back to database"), "{output}");
    assert!(!output.contains("retained table data"), "{output}");
    assert_eq!(connection_scope(&host), scope);

    click(&host, "close-diagnostics");
    assert_eq!(spawn_count(&host), before + 1);
    let output = rendered(&host);
    assert!(output.contains("Page 2") && output.contains("retained table data") && !output.contains("SQLite integrity report"), "{output}");
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(draft));
    click(&host, "next");
    assert_table_browser_request(&host, 2, &filters, &Value::Null);
    assert!(host.calls().iter().all(|call| !matches!(call, Call::WriteFile { .. } | Call::DeleteFile(_) | Call::Rename { .. })));
}

#[test]
fn sqlite_foreign_key_check_displays_the_bounded_findings_and_returns_to_query() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    let text = |value| json!({"kind":"text","text":value});
    let rows = (0..100)
        .map(|row| {
            let row_id = if row == 0 { json!({"kind":"null","text":""}) } else { text(row.to_string()) };
            [text(format!("child_{row:03}")), row_id, text("parent table".into()), text("0".into())]
        })
        .collect::<Vec<_>>();
    driver_response(
        &host,
        "sqlite-foreign-key-check",
        json!({"grid":{
            "columns":["Table","Row ID","Parent table","Constraint"],"rows":rows,"more_rows":true,"hidden_columns":0
        }}),
    );
    click(&host, "query");
    let draft = "SELECT 'leave query draft open'";
    edit_active_query(&host, draft);
    let before = spawn_count(&host);
    host.answer_pick(&[2]);
    click(&host, "sqlite-integrity");
    assert_eq!(spawn_count(&host), before + 1);
    assert_eq!(last_driver_request(&host, "sqlite-foreign-key-check")["source"]["engine"], "sqlite");
    let output = rendered(&host);
    for expected in [
        "SQLite integrity report",
        "Foreign key check · Showing the first 100 issues",
        r#""columns":["Table","Row ID","Parent table","Constraint"]"#,
        "child_000",
        "child_099",
    ] {
        assert!(output.contains(expected), "{expected} missing from report");
    }
    assert!(!output.contains("child_100"));
    click(&host, "close-diagnostics");
    let output = rendered(&host);
    assert!(output.contains("SQL editor") && output.contains(draft) && !output.contains("SQLite integrity report"), "{output}");
    assert_eq!(spawn_count(&host), before + 1);
}

#[test]
fn malformed_and_failed_sqlite_full_checks_do_not_open_a_success_report() {
    let host = table_browser_fixture(json!({"grid":grid("leave current data displayed")}));
    let response = |columns: Value, more_rows| json!({"grid":{"columns":columns,"rows":[],"more_rows":more_rows,"hidden_columns":0}});
    let malformed = "The driver did not return a complete SQLite integrity report.";
    for (reply, error) in [
        (json!({"error":"SQLite could not finish the full check."}), "SQLite could not finish the full check."),
        (json!({}), malformed),
        (response(json!(["Result"]), false), malformed),
        (response(json!(["Issue"]), true), malformed),
    ] {
        host.process_once(PROGRAM, &["sqlite-full-check"], ProcessFixture::ok(reply.to_string().into_bytes()));
        let before = spawn_count(&host);
        host.answer_pick(&[1]);
        click(&host, "sqlite-integrity");
        assert_eq!(spawn_count(&host), before + 1);
        assert_eq!(last_driver_request(&host, "sqlite-full-check")["source"]["engine"], "sqlite");
        let output = rendered(&host);
        assert!(!output.contains("No issues found") && output.contains(error) && output.contains("leave current data displayed"), "{output}");
        assert!(!output.contains("Back to database"), "{output}");
        assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Data));
    }
}

#[test]
fn sqlite_integrity_is_unavailable_for_server_connections() {
    let host = server_table_fixture(json!({"grid":grid("server table preview")}));
    assert!(!active_connection_labels(&host).iter().any(|label| label == "Check SQLite integrity…"));
    let before = host.calls().len();
    click(&host, "sqlite-integrity");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
}

#[test]
fn detached_sqlite_integrity_checks_a_file_whose_catalog_cannot_open() {
    let host = MockHost::new();
    host.file("damaged.db", b"damaged sqlite fixture".to_vec());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"error":"Unreadable SQLite catalog fixture."}));
    host.answer_pick(&[0]);
    click(&host, "open-file");
    assert!(rendered(&host).contains("Unreadable SQLite catalog fixture."));
    assert!(connection_scope(&host).is_none());
    let action = connection_landing_action(&manage_connection_labels(&host), "Check SQLite file integrity…");

    let before = spawn_count(&host);
    host.answer_pick(&[action]).answer_pick(&[]);
    click(&host, "manage-connections");
    assert_eq!(spawn_count(&host), before);
    assert!(connection_scope(&host).is_none());
    let issue = "Page 7 is unreadable";
    driver_response(
        &host,
        "sqlite-full-check",
        json!({"grid":{
            "columns":["Issue"],"rows":[[{"kind":"text","text":issue}]],"more_rows":false,"hidden_columns":0
        }}),
    );
    let before = host.calls().len();
    host.answer_pick(&[action]).answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "manage-connections");
    let calls = host.calls();
    let operations = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) => command.args.first().map(String::as_str),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(operations, ["sqlite-full-check"]);
    assert_eq!(last_driver_request(&host, "sqlite-full-check")["source"]["path"], driver::path(&host.uri("damaged.db")));
    let output = rendered(&host);
    assert!(
        output.contains("SQLite integrity report")
            && output.contains("Full integrity check · 1 issue found")
            && output.contains(issue)
            && output.contains("Back to connections"),
        "{output}"
    );
    assert!(connection_scope(&host).is_none());
    click(&host, "close-diagnostics");
    let output = rendered(&host);
    assert!(output.contains("Connect to a database") && !output.contains("SQLite integrity report"), "{output}");
    assert!(connection_scope(&host).is_none());
    assert_eq!(host.read("damaged.db").as_deref(), Some(b"damaged sqlite fixture".as_slice()));
}

#[test]
fn connection_diagnostics_preserve_the_open_database_and_its_page() {
    let mut data = grid("current table data");
    data["more_rows"] = json!(true);
    let host = server_table_fixture(json!({"grid":data}));
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    click(&host, "next");
    assert_table_browser_request(&host, 1, &filters, &Value::Null);
    let scope = connection_scope(&host);
    connection_diagnostics_fixture(&host);
    click(&host, "connection-actions");
    let diagnostics = host
        .calls()
        .into_iter()
        .rev()
        .find_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref().is_some_and(|title| title.starts_with("Connection ·")) => {
                items.iter().position(|item| item.label.starts_with("Connection diagnostics")).map(|index| index as u32)
            }
            _ => None,
        })
        .expect("diagnostics in the active Connection menu");
    let before = spawn_count(&host);
    host.answer_pick(&[diagnostics]);
    click(&host, "connection-actions");
    assert_eq!(spawn_count(&host), before + 1);
    let request = last_driver_request(&host, "connection-diagnostics");
    assert_eq!(request["source"]["database"], "sample");
    assert_eq!(request["source"]["read_only"], true);
    for field in ["object", "sql", "page", "filters", "changes"] {
        assert!(request.get(field).is_none(), "{request}");
    }
    let output = rendered(&host);
    assert!(output.contains("Connection diagnostics") && output.contains("Read-only transaction") && output.contains("TLSv1.3"), "{output}");
    assert!(!output.contains("fixture password"));
    assert!(!output.contains("Editing enabled"));
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(workspace(|workspace| (workspace.page, workspace.edit_enabled)), Some((1, false)));

    click(&host, "close-diagnostics");
    let output = rendered(&host);
    assert!(output.contains("Rows 51–51") && output.contains("current table data") && !output.contains("Connection diagnostics"), "{output}");
    assert_eq!(connection_scope(&host), scope);
    click(&host, "next");
    assert_table_browser_request(&host, 2, &filters, &Value::Null);
}

#[test]
fn saved_connection_diagnostics_do_not_open_a_workspace() {
    let host = server_table_fixture(json!({"grid":grid("42")}));
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());
    let test_connection = connection_landing_action(&manage_connection_labels(&host), "Test saved connection…");
    connection_diagnostics_fixture(&host);
    let before = spawn_count(&host);
    host.answer_pick(&[test_connection]).answer_pick(&[0]);
    click(&host, "manage-connections");
    assert_eq!(spawn_count(&host), before + 1);
    let request = last_driver_request(&host, "connection-diagnostics");
    assert_eq!(request["source"]["engine"], "postgres");
    assert_eq!(request["source"]["database"], "sample");
    assert!(workspace(|_| ()).is_none());
    let output = rendered(&host);
    assert!(output.contains("Connection diagnostics") && output.contains("Back to connections"), "{output}");

    click(&host, "close-diagnostics");
    assert_eq!(spawn_count(&host), before + 1);
    assert!(connection_scope(&host).is_none());
    assert!(rendered(&host).contains("Browse saved connections…"));
}

#[test]
fn group_diagnostics_probe_only_members_and_preserve_the_active_workspace() {
    let host = writable_server_table_fixture();
    click(&host, "disconnect");
    add_second_fixture_server(&host);
    click(&host, "disconnect");
    host.answer_pick(&[0])
        .answer_input("auditor@ungrouped.example:5432 audit")
        .answer_input("Ungrouped audit")
        .answer_pick(&[2])
        .answer_pick(&[0])
        .answer_input("third fixture password");
    click(&host, "add-profile");
    click(&host, "disconnect");
    let catalog: Value = serde_json::from_slice(&host.storage()["saved-profiles"]).unwrap();
    let ungrouped = catalog["profiles"].as_array().unwrap().iter().find(|profile| profile["name"] == "Ungrouped audit").unwrap()["id"].as_u64().unwrap();

    let landing_actions = manage_connection_labels(&host);
    let organize = connection_landing_action(&landing_actions, "Organize saved connections…");
    let manage_groups = connection_landing_action(&landing_actions, "Manage connection groups…");
    host.answer_pick(&[organize]).answer_pick(&[1]).answer_pick(&[0]);
    click(&host, "manage-connections"); // Pin the writable Test server ahead of Alpha services.
    let group_actions = || {
        let before = host.calls().len();
        host.answer_pick(&[manage_groups]);
        click(&host, "manage-connections");
        connection_picker_labels(&host.calls()[before..], "Manage connection groups")
    };
    let test_action = "Test connections in a group…";
    assert!(!group_actions().iter().any(|label| label == test_action));
    let move_profiles = connection_landing_action(&group_actions(), "Move connections to a group…");
    host.answer_pick(&[manage_groups]).answer_pick(&[move_profiles]).answer_pick(&[0, 1]).answer_pick(&[0]).answer_input("Operations");
    click(&host, "manage-connections");
    let test_group = connection_landing_action(&group_actions(), test_action);
    let before = host.calls().len();
    host.answer_pick(&[manage_groups]).answer_pick(&[test_group]);
    click(&host, "manage-connections");
    assert_eq!(connection_picker_labels(&host.calls()[before..], "Choose a group to test"), ["Operations"]);
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::SecretGet(_))));
    assert!(connection_scope(&host).is_none());

    click(&host, &format!("open-saved-profile-{ungrouped}"));
    click(&host, "query");
    driver_response(&host, "query", json!({"grid":grid("existing ungrouped query result")}));
    let statement = "SELECT 7";
    edit_active_query(&host, statement);
    click(&host, "run");
    assert!(rendered(&host).contains("existing ungrouped query result"));
    let scope = connection_scope(&host).unwrap();
    let storage = host.storage();
    let secrets = host.secrets();
    let active_groups = connection_landing_action(&active_connection_labels(&host), "Manage connection groups…");

    let private_error = "private diagnostic backend detail: 10.42.6.10 denied";
    host.process_once(PROGRAM, &["connection-diagnostics"], ProcessFixture::ok(json!({"error":private_error}).to_string().into_bytes()));
    let checks = [
        ("Transport", "TLS (verified)"),
        ("Read-only transaction", "Accepted by server"),
        ("Connect and ping", "17 ms"),
        ("Endpoint", "backend endpoint diagnostic detail"),
        ("User", "backend user diagnostic detail"),
    ]
    .map(|(check, result)| [json!({"kind":"text","text":check}), json!({"kind":"text","text":result})]);
    driver_response(&host, "connection-diagnostics", json!({"grid":{"columns":["Check","Result"],"rows":checks,"more_rows":false,"hidden_columns":0}}));
    let before = host.calls().len();
    host.answer_pick(&[active_groups]).answer_pick(&[test_group]).answer_pick(&[0]);
    click(&host, "connection-actions");
    let calls = host.calls();
    let probes = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) => {
                assert_eq!(command.args, ["connection-diagnostics"]);
                Some(serde_json::from_slice::<Value>(command.stdin.as_deref().unwrap()).unwrap())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(probes.len(), 2);
    assert_eq!(probes[0]["source"]["host"], "localhost"); // Pinned first despite alphabetical order.
    assert_eq!(probes[1]["source"]["host"], "another.example");
    for probe in probes {
        assert_eq!(probe["source"]["read_only"], true);
        assert!(probe.get("sql").is_none() && probe.get("object").is_none());
    }
    assert!(!calls[before..].iter().any(|call| matches!(call, Call::SecretSet { .. } | Call::SecretDelete(_))));

    let output = rendered(&host);
    for label in ["Connection group tests", "Back to database", "Operations"] {
        assert!(output.contains(label), "{output}");
    }
    for private in [private_error, "fixture password", "Ungrouped audit", "backend endpoint diagnostic detail", "backend user diagnostic detail"] {
        assert!(!output.contains(private), "{output}");
    }
    assert_eq!(connection_scope(&host).as_deref(), Some(scope.as_str()));
    SESSION.with(|session| {
        let session = session.borrow();
        let report = session.diagnostics.as_ref().unwrap();
        assert_eq!(report.grid.columns, ["Connection", "Environment", "Engine", "Result", "Transport", "Connect and ping"]);
        assert_eq!(report.grid.rows.len(), 2);
        let text = |row: usize| report.grid.rows[row].iter().map(|cell| cell.text.as_str()).collect::<Vec<_>>();
        assert_eq!(text(0), ["Test server", "Development", "PostgreSQL", "Failed", "", ""]);
        assert_eq!(text(1), ["Alpha services", "Development", "MySQL", "Passed", "TLS (verified)", "17 ms"]);
    });
    let before = spawn_count(&host);
    click(&host, "close-diagnostics");
    assert_eq!(spawn_count(&host), before);
    assert_eq!(connection_scope(&host).as_deref(), Some(scope.as_str()));
    assert!(rendered(&host).contains("existing ungrouped query result"));
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(statement));
    assert_eq!(host.storage(), storage);
    assert_eq!(host.secrets(), secrets);
}

#[test]
fn failed_connection_diagnostics_preserve_the_current_query_pane() {
    let host = server_table_fixture(json!({"grid":grid("42")}));
    driver_response(&host, "query", json!({"grid":grid("last successful query result")}));
    click(&host, "query");
    change_text(&host, "sql-input-1-1", "SELECT amount FROM orders;");
    click(&host, "run");
    let scope = connection_scope(&host);
    driver_response(&host, "connection-diagnostics", json!({"error":"The connection probe failed."}));
    let before = spawn_count(&host);
    click(&host, "connection-diagnostics");
    assert_eq!(spawn_count(&host), before + 1);
    let output = rendered(&host);
    assert!(
        output.contains("The connection probe failed.")
            && output.contains("last successful query result")
            && output.contains("SELECT amount FROM orders;")
            && !output.contains("Back to database"),
        "{output}"
    );
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(workspace(|workspace| (workspace.pane, workspace.edit_enabled)), Some((Pane::Query, false)));
}

fn writable_server_table_fixture() -> MockHost {
    let host = server_table_fixture(json!({"grid":grid("42")}));
    enable_fixture_server_row_writes(&host);
    host
}

fn enable_fixture_server_row_writes(host: &MockHost) {
    click(host, "disconnect");
    host.answer_pick(&[0]).answer_pick(&[3]).answer_pick(&[1]);
    click(host, "edit-profile");
    host.answer_pick(&[0]);
    click(host, "saved-profiles");
    assert_eq!(last_driver_request(host, "data")["source"]["read_only"], false);
}

#[test]
fn session_activity_is_read_only_and_refresh_preserves_the_last_report_on_failure() {
    let host = writable_server_table_fixture();
    click(&host, "query");
    let draft = "SELECT 'keep this SQL draft open';";
    edit_active_query(&host, draft);
    let scope = connection_scope(&host);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let storage = host.storage();
    let secrets = host.secrets();
    let activity = connection_landing_action(&active_connection_labels(&host), "Session activity…");
    let text = |text| json!({"kind":"text","text":text});
    let report = |id, state, wait| {
        json!({"grid":{
            "columns":["Session ID","State","State age (s)","Wait / stage"],
            "rows":[[text(id),text(state),text("12"),text(wait)]],
            "more_rows":false,"hidden_columns":0
        }})
    };
    driver_response(&host, "session-activity", report("124", "idle in transaction", "ClientRead"));
    let before = spawn_count(&host);
    host.answer_pick(&[activity]);
    click(&host, "connection-actions");
    assert_eq!(spawn_count(&host), before + 1);
    let request = last_driver_request(&host, "session-activity");
    assert_eq!(request["source"]["engine"], "postgres");
    assert_eq!(request["source"]["database"], "sample");
    assert_eq!(request["source"]["read_only"], true);
    for field in ["object", "sql", "parameters", "page", "filters", "sorts", "changes", "transfer"] {
        assert!(request.get(field).is_none(), "{field} was included in the activity request");
    }
    let output = rendered(&host);
    for expected in ["Session activity", "State age (s)", "idle in transaction", "ClientRead", "refresh-session-activity", "Back to database"] {
        assert!(output.contains(expected), "{expected}: {output}");
    }
    assert!(!output.contains(draft));
    assert!(!output.contains("fixture password"));
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);

    let denied = json!({"error":"Activity refresh unavailable."});
    host.process_once(PROGRAM, &["session-activity"], ProcessFixture::ok(denied.to_string().into_bytes()));
    click(&host, "refresh-session-activity");
    let output = rendered(&host);
    assert_eq!(spawn_count(&host), before + 2);
    assert!(output.contains("Activity refresh unavailable.") && output.contains("Session activity") && output.contains("ClientRead"), "{output}");

    let updated = report("256", "active", "Lock");
    host.process_once(PROGRAM, &["session-activity"], ProcessFixture::ok(updated.to_string().into_bytes()));
    click(&host, "refresh-session-activity");
    let output = rendered(&host);
    assert_eq!(spawn_count(&host), before + 3);
    assert!(output.contains("Lock") && !output.contains("ClientRead") && !output.contains("Activity refresh unavailable."), "{output}");

    let mut incomplete = report("512", "idle", "incomplete report");
    incomplete["grid"]["more_rows"] = json!(true);
    host.process_once(PROGRAM, &["session-activity"], ProcessFixture::ok(incomplete.to_string().into_bytes()));
    click(&host, "refresh-session-activity");
    let output = rendered(&host);
    assert!(output.contains("Lock") && output.contains("did not return a complete session activity report"), "{output}");
    assert!(!output.contains("incomplete report"));

    let mut empty = report("512", "idle", "unused row");
    empty["grid"]["rows"] = json!([]);
    host.process_once(PROGRAM, &["session-activity"], ProcessFixture::ok(empty.to_string().into_bytes()));
    click(&host, "refresh-session-activity");
    let output = rendered(&host);
    assert!(output.contains("No sessions found.") && !output.contains("Lock") && !output.contains("did not return"), "{output}");

    click(&host, "close-diagnostics");
    assert_eq!(spawn_count(&host), before + 5);
    let output = rendered(&host);
    assert!(output.contains("SQL editor") && output.contains(draft) && !output.contains("Session activity"), "{output}");
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    assert_eq!(host.storage(), storage);
    assert_eq!(host.secrets(), secrets);
}

#[test]
fn session_activity_direct_actions_do_not_run_for_sqlite_or_across_staged_edits() {
    let host = table_browser_fixture(json!({"grid":grid("sqlite work area")}));
    assert!(!active_connection_labels(&host).iter().any(|label| label == "Session activity…"));
    let before = spawn_count(&host);
    click(&host, "session-activity");
    click(&host, "refresh-session-activity");
    assert_eq!(spawn_count(&host), before);
    assert!(rendered(&host).contains("sqlite work area"));

    let host = writable_server_table_fixture();
    workspace(|workspace| {
        workspace.changes.push(Change::Insert { values: Default::default() });
    })
    .expect("connected server");
    let before = spawn_count(&host);
    click(&host, "session-activity");
    click(&host, "refresh-session-activity");
    assert_eq!(spawn_count(&host), before);
    assert_eq!(workspace(|workspace| workspace.changes.len()), Some(1));
    assert!(SESSION.with(|session| session.borrow().diagnostics.is_none()));
}

fn storage_usage_row(schema: &str, table: &str, bytes: [Option<&str>; 3]) -> Value {
    let text = |text| json!({"kind":"text","text":text});
    json!([
        text(schema),
        text(table),
        bytes[0].map_or_else(|| json!({"kind":"null","text":""}), text),
        bytes[1].map_or_else(|| json!({"kind":"null","text":""}), text),
        bytes[2].map_or_else(|| json!({"kind":"null","text":""}), text),
    ])
}

fn storage_usage_report(rows: Vec<Value>, more_rows: bool) -> Value {
    json!({"grid":{
        "columns":["Schema","Table","Data (bytes)","Indexes (bytes)","Total (bytes)"],
        "rows":rows,"more_rows":more_rows,"hidden_columns":0
    }})
}

#[test]
fn server_storage_usage_is_read_only_and_refreshes_without_replacing_query_state() {
    let host = writable_server_table_fixture();
    click(&host, "query");
    driver_response(&host, "query", json!({"grid":grid("Retained query result")}));
    let draft = "SELECT 'leave this draft open';";
    edit_active_query(&host, draft);
    click(&host, "run");
    let scope = connection_scope(&host);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let storage = host.storage();
    let secrets = host.secrets();
    let action = connection_landing_action(&active_connection_labels(&host), "Storage usage…");
    let valid = storage_usage_report(
        vec![
            storage_usage_row("public", "sample_orders", [Some("8192"), Some("8192"), Some("16384")]),
            storage_usage_row("public", "unknown_indexes", [Some("8192"), None, None]),
        ],
        false,
    );
    driver_response(&host, "storage-usage", valid);
    let before = spawn_count(&host);
    host.answer_pick(&[action]);
    click(&host, "connection-actions");
    assert_eq!(spawn_count(&host), before + 1);

    let request = last_driver_request(&host, "storage-usage");
    assert_eq!(request["source"]["engine"], "postgres");
    assert_eq!(request["source"]["database"], "sample");
    assert_eq!(request["source"]["read_only"], true);
    for field in ["object", "sql", "parameters", "page", "filters", "sorts", "changes", "transfer"] {
        assert!(request.get(field).is_none(), "{field} was included in the storage usage request");
    }
    let output = rendered(&host);
    for expected in ["Storage usage", "Indexes (bytes)", "sample_orders", "16,384", "NULL", "refresh-storage-usage", "Back to database"] {
        assert!(output.contains(expected), "{expected}: {output}");
    }
    assert!(!output.contains(draft) && !output.contains("fixture password"), "{output}");
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);

    let failed = json!({"error":"Storage usage refresh unavailable."});
    host.process_once(PROGRAM, &["storage-usage"], ProcessFixture::ok(failed.to_string().into_bytes()));
    click(&host, "refresh-storage-usage");
    let output = rendered(&host);
    assert!(output.contains("Storage usage refresh unavailable.") && output.contains("sample_orders"), "{output}");

    for (invalid_bytes, more_rows) in [(Some("-1"), false), (Some("3.5"), false), (Some("1024"), true)] {
        let invalid = storage_usage_report(vec![storage_usage_row("public", "invalid_table", [invalid_bytes, None, Some("1024")])], more_rows);
        host.process_once(PROGRAM, &["storage-usage"], ProcessFixture::ok(invalid.to_string().into_bytes()));
        click(&host, "refresh-storage-usage");
        let output = rendered(&host);
        assert!(
            output.contains("sample_orders") && output.contains("did not return a complete storage usage report") && !output.contains("invalid_table"),
            "{output}"
        );
    }

    let rows = (0..100).map(|index| storage_usage_row("public", &format!("report_table_{index:03}"), [Some("0"), Some("0"), Some("0")])).collect();
    let latest = storage_usage_report(rows, true);
    host.process_once(PROGRAM, &["storage-usage"], ProcessFixture::ok(latest.to_string().into_bytes()));
    click(&host, "refresh-storage-usage");
    let output = rendered(&host);
    assert!(
        output.contains("report_table_000")
            && output.contains("report_table_099")
            && output.contains("Showing the 100 largest tables.")
            && !output.contains("sample_orders"),
        "{output}"
    );

    click(&host, "close-diagnostics");
    assert_eq!(spawn_count(&host), before + 6);
    let output = rendered(&host);
    assert!(
        output.contains("SQL editor") && output.contains(draft) && output.contains("Retained query result") && !output.contains("Storage usage"),
        "{output}"
    );
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    assert_eq!(host.storage(), storage);
    assert_eq!(host.secrets(), secrets);
}

#[test]
fn sqlite_storage_usage_keeps_the_open_data_page_and_blocks_staged_edits() {
    let mut data = grid("SQLite table data");
    data["more_rows"] = json!(true);
    let host = table_browser_fixture(json!({"grid":data}));
    click(&host, "next");
    let scope = connection_scope(&host);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    assert!(active_connection_labels(&host).iter().any(|label| label == "Storage usage…"));
    driver_response(
        &host,
        "storage-usage",
        storage_usage_report(vec![storage_usage_row("main", "tracked_table", [Some("8192"), Some("4096"), Some("12288")])], false),
    );
    let before = spawn_count(&host);
    click(&host, "storage-usage");
    assert_eq!(spawn_count(&host), before + 1);
    let request = last_driver_request(&host, "storage-usage");
    assert_eq!(request["source"]["engine"], "sqlite");
    assert_eq!(request["source"]["path"], driver::path(&host.uri("orders.db")));
    assert!(rendered(&host).contains("tracked_table"));
    click(&host, "close-diagnostics");
    let output = rendered(&host);
    assert!(output.contains("Page 2") && output.contains("SQLite table data") && !output.contains("Storage usage"), "{output}");
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);

    workspace(|workspace| {
        workspace.changes.push(Change::Insert { values: Default::default() });
    })
    .expect("connected SQLite table");
    click(&host, "storage-usage");
    click(&host, "refresh-storage-usage");
    assert_eq!(spawn_count(&host), before + 1);
    assert_eq!(workspace(|workspace| (workspace.pane, workspace.page, workspace.changes.len())), Some((Pane::Data, 1, 1)));
    assert!(SESSION.with(|session| session.borrow().diagnostics.is_none()));
}

fn index_list(rows: &[&[&str; 6]], more_rows: bool) -> Value {
    let rows = rows.iter().map(|row| row.map(|text| json!({"kind":"text","text":text}))).collect::<Vec<_>>();
    json!({"grid":{
        "columns":["Index","Type","Method","Position","Key part","Details"],
        "rows":rows,"more_rows":more_rows,"hidden_columns":0
    }})
}

#[test]
fn constraints_scopes_catalog_reads_and_copies_only_complete_definitions() {
    let host = server_table_fixture(json!({"grid":grid("Retained table data")}));
    let definition = "CHECK (amount >= 0)";
    let truncated = "FOREIGN KEY (customer_id) REFERENCES";
    driver_response(
        &host,
        "constraints",
        json!({"grid":{
            "columns":["Constraint","Type","Definition"],
            "rows":[
                [{"kind":"text","text":"positive_amount"},{"kind":"text","text":"Check"},{"kind":"text","text":definition}],
                [{"kind":"text","text":"customer"},{"kind":"text","text":"Foreign key"},{"kind":"truncated","text":truncated}]
            ],
            "more_rows":false,"hidden_columns":0
        }}),
    );
    click(&host, "constraints");
    let request = last_driver_request(&host, "constraints");
    assert_eq!(request["object"], json!({"schema":"public","name":"orders","kind":"table"}));
    assert_eq!(request["source"]["read_only"], true);
    assert!(request.get("sql").is_none() && request.get("changes").is_none());
    assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Constraints));

    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let grid = format!("grid-{epoch}");
    let inspect = format!("inspect-constraint-{epoch}");
    let copy = format!("copy-constraint-definition-{epoch}");
    let before = spawn_count(&host);
    click(&host, &inspect);
    click(&host, &copy);
    assert_eq!(host.clipboard(), None);
    select_row(&host, &grid, "0");
    click(&host, &inspect);
    assert!(rendered(&host).contains("Copy definition"));
    click(&host, &copy);
    assert_eq!(host.clipboard().as_deref(), Some(definition));
    select_row(&host, &grid, "1");
    click(&host, &inspect);
    let output = rendered(&host);
    assert!(output.contains("Definition preview is incomplete.") && !output.contains("Copy definition"), "{output}");
    let before_copy = host.calls().len();
    click(&host, &copy);
    assert!(host.calls()[before_copy..].iter().all(|call| !matches!(call, Call::WriteClipboard(_))));
    assert_eq!(spawn_count(&host), before);

    host.process_once(PROGRAM, &["constraints"], ProcessFixture::ok(br#"{"error":"Could not read constraint metadata."}"#.to_vec()));
    click(&host, "constraints");
    let output = rendered(&host);
    assert!(output.contains("Could not read constraint metadata.") && output.contains(truncated), "{output}");
    click(&host, "data");
    assert!(rendered(&host).contains("Retained table data"));
}

#[test]
fn indexes_load_for_the_current_relation_and_copy_only_the_selected_definition() {
    let mut data = grid("Retained table data");
    data["more_rows"] = json!(true);
    let host = server_table_fixture(json!({"grid":data}));
    enable_fixture_server_row_writes(&host);
    click(&host, "next");
    let scope = connection_scope(&host);
    let table_sql = "CREATE TABLE public.orders (id INTEGER, amount NUMERIC);";
    driver_response(&host, "definition", json!({"definition":table_sql}));

    let reject_list = |response: Value| {
        host.process_once(PROGRAM, &["indexes"], ProcessFixture::ok(response.to_string().into_bytes()));
        let epoch = SESSION.with(|session| session.borrow().grid_epoch);
        click(&host, "indexes");
        assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    };
    reject_list(json!({"error":"Could not read index metadata."}));
    let output = rendered(&host);
    assert!(output.contains("Could not read index metadata.") && output.contains("Page 2") && output.contains("Retained table data"), "{output}");

    let exact = "Order paid amount (recent)";
    let second = "other_index";
    let index_rows =
        [&[exact, "Unique", "btree", "1", "amount", "Partial"], &[exact, "Unique", "btree", "2", "id", ""], &[second, "Index", "btree", "1", "id", ""]];
    click(&host, "definition");
    reject_list(index_list(&index_rows, true));
    assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Definition));
    assert!(rendered(&host).contains(table_sql));

    driver_response(&host, "indexes", index_list(&index_rows, false));
    click(&host, "indexes");
    let request = last_driver_request(&host, "indexes");
    let object = json!({"schema":"public","name":"orders","kind":"table"});
    assert_eq!(request["object"], object);
    assert_eq!(request["source"]["read_only"], true);
    for field in ["index_name", "sql", "parameters", "page", "filters", "changes", "transfer"] {
        assert!(request.get(field).is_none(), "{field} was included in the index metadata request");
    }
    let output = rendered(&host);
    assert!(output.contains("Key part") && output.contains(exact) && output.contains(second), "{output}");
    assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Indexes));
    assert_eq!(connection_scope(&host), scope);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let grid = format!("grid-{epoch}");
    let inspect = format!("inspect-index-{epoch}");
    let copy = format!("copy-index-definition-{epoch}");
    let before = spawn_count(&host);
    click(&host, &inspect);
    click(&host, &copy);
    assert_eq!(spawn_count(&host), before);
    assert_eq!(host.clipboard(), None);

    select_row(&host, &grid, "1");
    let exact_sql = "CREATE UNIQUE INDEX \"Order paid amount (recent)\" ON public.orders USING btree (amount, id) WHERE amount > 0;";
    driver_response(&host, "index-definition", json!({"definition":exact_sql}));
    click(&host, &inspect);
    let request = last_driver_request(&host, "index-definition");
    assert_eq!(request["object"], object);
    assert_eq!(request["source"]["read_only"], true);
    assert_eq!(request["index_name"], exact);
    assert!(request.get("sql").is_none() && request.get("changes").is_none());
    assert!(rendered(&host).contains("WHERE amount > 0;"));
    click(&host, &copy);
    assert_eq!(host.clipboard().as_deref(), Some(exact_sql));

    host.process_once(PROGRAM, &["index-definition"], ProcessFixture::ok(br#"{"error":"Definition lookup failed."}"#.to_vec()));
    click(&host, &inspect);
    let output = rendered(&host);
    assert!(output.contains("Definition lookup failed.") && output.contains("WHERE amount > 0;"), "{output}");

    let invalid = json!({"definition":"x".repeat(SCHEMA_DEFINITION_BYTES + 1)});
    host.process_once(PROGRAM, &["index-definition"], ProcessFixture::ok(invalid.to_string().into_bytes()));
    click(&host, &inspect);
    let output = rendered(&host);
    assert!(output.contains("invalid index definition") && output.contains("WHERE amount > 0;"), "{output}");

    select_row(&host, &grid, "2");
    let before_copy = host.calls().len();
    click(&host, &copy);
    assert!(host.calls()[before_copy..].iter().all(|call| !matches!(call, Call::WriteClipboard(_))));
    assert!(!rendered(&host).contains("WHERE amount > 0;"));

    click(&host, "data");
    let output = rendered(&host);
    assert!(output.contains("Page 2") && output.contains("Retained table data"), "{output}");
    click(&host, "indexes");
    let before = spawn_count(&host);
    select_row(&host, &grid, "1");
    click(&host, &inspect);
    let current_epoch = SESSION.with(|session| session.borrow().grid_epoch);
    click(&host, &format!("inspect-index-{current_epoch}"));
    assert_eq!(spawn_count(&host), before);
}

#[test]
fn sqlite_indexes_show_unavailable_sql_and_refuse_staged_edits_and_plain_views() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"},{"schema":"","name":"report","kind":"view"}]}));
    driver_response(&host, "data", json!({"grid":grid("SQLite preview")}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    let automatic = "sqlite_autoindex_orders_1";
    driver_response(&host, "indexes", index_list(&[&[automatic, "Unique", "btree", "1", "amount", "Unique constraint"]], false));
    driver_response(&host, "index-definition", json!({}));
    click(&host, "indexes");
    let request = last_driver_request(&host, "indexes");
    assert_eq!(request["source"]["engine"], "sqlite");
    assert_eq!(request["source"]["path"], driver::path(&host.uri("orders.db")));
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "0");
    click(&host, &format!("inspect-index-{epoch}"));
    assert_eq!(last_driver_request(&host, "index-definition")["index_name"], automatic);
    assert!(rendered(&host).contains("No stored SQL definition for this index."));
    let before_copy = host.calls().len();
    click(&host, &format!("copy-index-definition-{epoch}"));
    assert!(host.calls()[before_copy..].iter().all(|call| !matches!(call, Call::WriteClipboard(_))));

    click(&host, "data");
    workspace(|workspace| workspace.changes.push(Change::Insert { values: Default::default() })).expect("connected SQLite table");
    let before = spawn_count(&host);
    click(&host, "indexes");
    assert_eq!(spawn_count(&host), before);
    assert_eq!(workspace(|workspace| (workspace.pane, workspace.changes.len())), Some((Pane::Data, 1)));
    workspace(|workspace| workspace.changes.clear()).expect("connected SQLite table");

    select_row(&host, "database-objects", "object-1");
    assert_eq!(workspace(|workspace| workspace.object().unwrap().kind.clone()).as_deref(), Some("view"));
    assert!(!rendered(&host).contains(r#""key":"indexes""#));
    let before = spawn_count(&host);
    click(&host, "indexes");
    assert_eq!(spawn_count(&host), before);
    assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Data));
}

#[test]
fn mysql_indexes_show_bounded_key_parts_and_keep_ddl_in_table_definition() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "verify-profile", json!({"profile_verified":true}));
    host.answer_pick(&[1])
        .answer_input("tester@localhost:3306 sample")
        .answer_input("MySQL fixture")
        .answer_pick(&[0])
        .answer_pick(&[0])
        .answer_input("fixture password");
    driver_response(&host, "objects", json!({"objects":[{"schema":"sample","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("MySQL table data")}));
    click(&host, "add-profile");

    let key_part = ["uq_amount", "Unique", "BTREE", "1", "amount", ""];
    driver_response(&host, "indexes", index_list(&[&key_part; INDEX_PREVIEW_LIMIT], true));
    click(&host, "indexes");
    let request = last_driver_request(&host, "indexes");
    assert_eq!(request["source"]["engine"], "mysql");
    let output = rendered(&host);
    assert!(
        output.contains("Showing the first 200 index key parts.") && output.contains("Open Definition for the full table DDL.") && output.contains("uq_amount"),
        "{output}"
    );
    assert!(!output.contains("inspect-index-"));
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let before = spawn_count(&host);
    select_row(&host, &format!("grid-{epoch}"), "0");
    click(&host, &format!("inspect-index-{epoch}"));
    click(&host, &format!("copy-index-definition-{epoch}"));
    assert_eq!(spawn_count(&host), before);
    assert_eq!(host.clipboard(), None);
}

fn trigger_grid(rows: Vec<Value>, more_rows: bool) -> Value {
    json!({"grid":{"columns":["Trigger","Timing","Events","Status"],"rows":rows,"more_rows":more_rows,"hidden_columns":0}})
}

fn trigger_row(name: &str, timing: &str, events: &str) -> Value {
    json!([name, timing, events, "Enabled"].map(|text| json!({"kind":"text","text":text})))
}

#[test]
fn mysql_triggers_request_exact_metadata_and_copy_only_current_complete_sql() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "verify-profile", json!({"profile_verified":true}));
    host.answer_pick(&[1])
        .answer_input("tester@localhost:3306 sample")
        .answer_input("MySQL fixture")
        .answer_pick(&[0])
        .answer_pick(&[0])
        .answer_input("fixture password");
    let table = json!({"schema":"sample","name":"orders","kind":"table"});
    driver_response(&host, "objects", json!({"objects":[table,{"schema":"sample","name":"report","kind":"view"}]}));
    let mut data = grid("MySQL table data");
    data["more_rows"] = json!(true);
    driver_response(&host, "data", json!({"grid":data}));
    click(&host, "add-profile");
    enable_fixture_server_row_writes(&host);
    click(&host, "next");
    let scope = connection_scope(&host);
    let original_epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let storage = host.storage();
    let secrets = host.secrets();
    let baseline = host.ran().len();

    workspace(|workspace| workspace.changes.push(Change::Insert { values: Default::default() }));
    click(&host, "triggers");
    assert_eq!(host.ran().len(), baseline);
    assert_eq!(workspace(|workspace| workspace.changes.len()), Some(1));
    workspace(|workspace| workspace.changes.clear());

    for reply in [json!({"error":"Trigger catalog unavailable."}), trigger_grid(vec![trigger_row("Malformed preview", "BEFORE", "INSERT")], true)] {
        host.process_once(PROGRAM, &["triggers"], ProcessFixture::ok(reply.to_string().into_bytes()));
        click(&host, "triggers");
        let output = rendered(&host);
        assert!(output.contains("Page 2") && output.contains("MySQL table data") && !output.contains("Malformed preview"), "{output}");
        assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Data));
        assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), original_epoch);
    }

    let name = "before order total";
    let second = "order archive trigger";
    let mut rows = vec![trigger_row(name, "BEFORE", "UPDATE"), trigger_row(second, "AFTER", "DELETE")];
    rows.extend((2..100).map(|index| trigger_row(&format!("audit_trigger_{index:03}"), "AFTER", "INSERT")));
    driver_response(&host, "triggers", trigger_grid(rows, true));
    click(&host, "triggers");
    let request = last_driver_request(&host, "triggers");
    assert_eq!(request["object"], table);
    assert_eq!(request["source"]["engine"], "mysql");
    assert_eq!(request["source"]["read_only"], true);
    for field in ["trigger_name", "sql", "page", "filters", "parameters", "changes", "transfer"] {
        assert!(request.get(field).is_none(), "{field} was included in the trigger list request");
    }
    let output = rendered(&host);
    assert!(output.contains("audit_trigger_099") && output.contains("Showing the first 100 triggers."), "{output}");
    assert_eq!(connection_scope(&host), scope);

    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let grid_key = format!("grid-{epoch}");
    let inspect = format!("inspect-trigger-{epoch}");
    let copy = format!("copy-trigger-definition-{epoch}");
    let before = spawn_count(&host);
    click(&host, &inspect);
    click(&host, &copy);
    assert_eq!(spawn_count(&host), before);
    assert_eq!(host.clipboard(), None);

    select_row(&host, &grid_key, "0");
    let sql = "CREATE TRIGGER `before order total` BEFORE UPDATE ON orders FOR EACH ROW SET NEW.amount = 0;";
    driver_response(&host, "trigger-definition", json!({"definition":sql}));
    click(&host, &inspect);
    let request = last_driver_request(&host, "trigger-definition");
    assert_eq!(request["object"], table);
    assert_eq!(request["trigger_name"], name);
    assert_eq!(request["source"]["read_only"], true);
    assert!(request.get("sql").is_none() && request.get("changes").is_none());
    assert!(rendered(&host).contains("SET NEW.amount = 0;"));
    click(&host, &copy);
    assert_eq!(host.clipboard().as_deref(), Some(sql));

    let invalid = json!({"definition":"x".repeat(SCHEMA_DEFINITION_BYTES + 1)});
    host.process_once(PROGRAM, &["trigger-definition"], ProcessFixture::ok(invalid.to_string().into_bytes()));
    click(&host, &inspect);
    assert!(rendered(&host).contains("SET NEW.amount = 0;"), "an invalid response preserves the last complete definition");

    select_row(&host, &grid_key, "1");
    let before = host.calls().len();
    click(&host, &copy);
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::WriteClipboard(_))));
    assert!(!rendered(&host).contains("SET NEW.amount = 0;"));
    click(&host, "data");
    assert!(rendered(&host).contains("Page 2"));
    click(&host, "triggers");
    let before = spawn_count(&host);
    select_row(&host, &grid_key, "0");
    click(&host, &inspect);
    click(&host, &format!("inspect-trigger-{}", SESSION.with(|session| session.borrow().grid_epoch)));
    assert_eq!(spawn_count(&host), before);

    select_row(&host, "database-objects", "object-1");
    assert_eq!(workspace(|workspace| workspace.object().unwrap().kind.clone()).as_deref(), Some("view"));
    assert!(!rendered(&host).contains(r#""key":"triggers""#));
    let before = spawn_count(&host);
    click(&host, "triggers");
    assert_eq!(spawn_count(&host), before);
    assert!(
        host.ran()[baseline..]
            .iter()
            .all(|command| matches!(command.args.first().map(String::as_str), Some("triggers" | "trigger-definition" | "data" | "sql-catalog")))
    );
    assert_eq!(host.storage(), storage);
    assert_eq!(host.secrets(), secrets);
}

#[test]
fn sqlite_and_postgres_views_list_triggers_without_inspecting_truncated_names() {
    for (engine, schema) in [("sqlite", ""), ("postgres", "public")] {
        let host = MockHost::new();
        host.activate::<DatabaseManager>().unwrap();
        let object = json!({"schema":schema,"name":"report","kind":"view"});
        driver_response(&host, "objects", json!({"objects":[object]}));
        driver_response(&host, "data", json!({"grid":grid("View rows")}));
        if engine == "sqlite" {
            host.file("views.db", Vec::new()).answer_pick(&[0]);
            click(&host, "open-file");
        } else {
            add_fixture_server(&host);
        }
        assert!(connection_landing_menu(&host, "schema-actions", "Schema").iter().any(|label| label == "Triggers"), "{engine}");
        let name = "report_insert";
        let mut clipped = trigger_row("Truncated trigger…", "INSTEAD OF", "INSERT");
        clipped[0]["kind"] = json!("truncated");
        driver_response(&host, "triggers", trigger_grid(vec![clipped, trigger_row(name, "INSTEAD OF", "INSERT")], false));
        click(&host, "triggers");
        let request = last_driver_request(&host, "triggers");
        assert_eq!(request["object"], object);
        assert_eq!(request["source"]["engine"], engine);
        let epoch = SESSION.with(|session| session.borrow().grid_epoch);
        let inspect = format!("inspect-trigger-{epoch}");
        let copy = format!("copy-trigger-definition-{epoch}");
        let grid = format!("grid-{epoch}");
        select_row(&host, &grid, "0");
        let before = spawn_count(&host);
        click(&host, &inspect);
        click(&host, &copy);
        assert_eq!(spawn_count(&host), before);
        assert_eq!(host.clipboard(), None);

        select_row(&host, &grid, "1");
        let sql = if engine == "sqlite" {
            "CREATE TRIGGER report_insert INSTEAD OF INSERT ON report BEGIN SELECT 1; END"
        } else {
            "CREATE TRIGGER report_insert INSTEAD OF INSERT ON public.report FOR EACH ROW EXECUTE FUNCTION record_insertion();"
        };
        driver_response(&host, "trigger-definition", json!({"definition":sql}));
        click(&host, &inspect);
        let request = last_driver_request(&host, "trigger-definition");
        assert_eq!(request["object"], object);
        assert_eq!(request["trigger_name"], name);
        click(&host, &copy);
        assert_eq!(host.clipboard().as_deref(), Some(sql));
    }
}

#[test]
fn saved_table_view_restores_exact_options_on_the_first_page_after_reconnecting() {
    let mut data = grid("42");
    data["more_rows"] = json!(true);
    let host = server_table_fixture(json!({"grid":data}));
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    let sorts = json!([{"column":"id","direction":"desc"}]);
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    host.answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "add-sort");
    click(&host, "next");
    assert_table_browser_request(&host, 1, &filters, &sorts);

    host.answer_pick(&[0]).answer_input("Large recent orders");
    let before_save = spawn_count(&host);
    click(&host, "table-views");
    assert_eq!(spawn_count(&host), before_save);
    let output = rendered(&host);
    assert!(output.contains("Saved table view · Large recent orders") && output.contains("Rows 51–51"), "{output}");

    let old_scope = connection_scope(&host).expect("initial connection");
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());
    host.answer_pick(&[0]);
    click(&host, "saved-profiles");
    assert_ne!(connection_scope(&host).expect("reopened connection"), old_scope);
    assert_table_browser_request(&host, 0, &Value::Null, &Value::Null);
    click(&host, "next");
    assert_table_browser_request(&host, 1, &Value::Null, &Value::Null);

    host.answer_pick(&[0]).answer_pick(&[0]);
    click(&host, "table-views");
    assert_table_browser_request(&host, 0, &filters, &sorts);
    let output = rendered(&host);
    assert!(output.contains("Loaded table view · Large recent orders") && output.contains("Rows 1–1"), "{output}");
    click(&host, "next");
    assert_table_browser_request(&host, 1, &filters, &sorts);
}

fn saved_table_view_grid(headers: [&str; 3], marker: &str) -> Value {
    json!({"grid":{
        "columns":headers,
        "rows":[[{"kind":"text","text":"leading value"},{"kind":"text","text":marker},{"kind":"text","text":"trailing value"}]],
        "more_rows":true,"hidden_columns":0
    }})
}

fn saved_table_view_action_index(host: &MockHost, label: &str) -> u32 {
    click(host, "table-views");
    let index = host
        .calls()
        .into_iter()
        .rev()
        .find_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref() == Some("Saved table views") => Some(items),
            _ => None,
        })
        .expect("saved table view action picker")
        .iter()
        .position(|item| item.label == label)
        .unwrap_or_else(|| panic!("expected saved table view action {label}"));
    u32::try_from(index).unwrap()
}

#[test]
fn saved_column_only_table_view_reopens_by_exact_names_and_can_be_replaced_with_all_columns() {
    let columns = ["id", r#"Memo "USD""#, "amount"];
    let host = server_table_fixture(saved_table_view_grid(columns, "saved memo"));
    host.answer_pick(&[1, 0]);
    click(&host, "choose-columns");
    let save = saved_table_view_action_index(&host, "Save current table view…");
    let before = spawn_count(&host);
    host.answer_pick(&[save]).answer_input("Concise order layout");
    click(&host, "table-views");
    assert_eq!(spawn_count(&host), before);
    assert!(rendered(&host).contains("Saved table view · Concise order layout"));
    let catalog: Value = serde_json::from_slice(&host.storage()["saved-profiles"]).unwrap();
    assert_eq!(catalog["version"], 5);
    assert_eq!(catalog["table_views"]["views"][0]["columns"], json!([columns[0], columns[1]]));
    assert_eq!(catalog["table_views"]["views"][0]["browse"], serde_json::to_value(BrowseOptions::default()).unwrap());

    let initial_connection = connection_scope(&host).unwrap();
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());
    host.answer_pick(&[0]);
    click(&host, "saved-profiles");
    assert_ne!(connection_scope(&host).unwrap(), initial_connection);
    assert!(rendered(&host).contains(r#""columns":["id","Memo \"USD\"","amount"]"#));
    click(&host, "next");
    driver_response(&host, "count-rows", json!({"row_count":71}));
    click(&host, "count-rows");

    let load = saved_table_view_action_index(&host, "Load a saved view…");
    let reordered = saved_table_view_grid([columns[1], "new field", columns[0]], "new field value");
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(reordered.to_string().into_bytes()));
    host.answer_pick(&[load]).answer_pick(&[0]);
    click(&host, "table-views");
    let output = rendered(&host);
    assert!(
        output.contains("Loaded table view · Concise order layout")
            && output.contains(r#""columns":["Memo \"USD\"","id"]"#)
            && !output.contains("new field value")
            && output.contains("Page 1")
            && output.contains("Last count · 71 rows"),
        "{output}"
    );
    assert_table_browser_request(&host, 0, &Value::Null, &Value::Null);

    click(&host, "reset-columns");
    let replace = saved_table_view_action_index(&host, "Replace a saved view with current settings…");
    host.answer_pick(&[replace]).answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "table-views");
    assert!(rendered(&host).contains("Updated table view · Concise order layout"));
    let catalog: Value = serde_json::from_slice(&host.storage()["saved-profiles"]).unwrap();
    assert_eq!(catalog["version"], 5);
    assert_eq!(catalog["table_views"]["views"][0]["columns"], json!([]));

    host.answer_pick(&[0]);
    click(&host, "choose-columns");
    let load = saved_table_view_action_index(&host, "Load a saved view…");
    host.answer_pick(&[load]).answer_pick(&[0]);
    click(&host, "table-views");
    assert!(rendered(&host).contains(r#""columns":["id","Memo \"USD\"","amount"]"#));
}

#[test]
fn loading_a_legacy_saved_table_view_preserves_column_visibility_and_catalog_version() {
    struct LegacyTableViewFixture;

    impl Extension for LegacyTableViewFixture {
        fn activate(ctx: Context) -> Result<()> {
            DatabaseManager::activate(ctx)?;
            ctx.command("seed-legacy-table-view-catalog", async |ctx, catalog| ctx.storage().set_json("saved-profiles", &catalog));
            Ok(())
        }
    }

    let host = MockHost::new();
    host.activate::<LegacyTableViewFixture>().unwrap();
    driver_response(&host, "objects", json!({"objects":[{"schema":"public","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", saved_table_view_grid(["id", "amount", "note"], "unseen amount"));
    add_fixture_server(&host);
    let mut catalog: Value = serde_json::from_slice(&host.storage()["saved-profiles"]).unwrap();
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    catalog["version"] = 3.into();
    catalog["table_views"] = json!({"last_id":1,"views":[{
        "id":1,"name":"Legacy orders","revision":0,
        "scope":{"profile_id":catalog["profiles"][0]["id"],"schema":"public","name":"orders","kind":"table"},
        "browse":{"filters":filters,"sorts":[]}
    }]});
    host.command("seed-legacy-table-view-catalog", catalog).unwrap();
    let legacy = host.storage()["saved-profiles"].clone();

    host.answer_pick(&[0, 2]);
    click(&host, "choose-columns");
    click(&host, "next");
    driver_response(&host, "count-rows", json!({"row_count":92}));
    click(&host, "count-rows");
    let load = saved_table_view_action_index(&host, "Load a saved view…");
    host.answer_pick(&[load]).answer_pick(&[0]);
    click(&host, "table-views");
    let output = rendered(&host);
    assert!(
        output.contains("Loaded table view · Legacy orders")
            && output.contains(r#""columns":["id","note"]"#)
            && !output.contains("unseen amount")
            && !output.contains("Last count")
            && output.contains("Page 1"),
        "{output}"
    );
    assert_table_browser_request(&host, 0, &filters, &Value::Null);
    assert_eq!(host.storage()["saved-profiles"], legacy);
}

#[test]
fn rejected_saved_column_load_keeps_the_active_layout_grid_and_count() {
    let host = server_table_fixture(saved_table_view_grid(["id", "amount", "Note"], "retain this amount"));
    host.answer_pick(&[0, 2]);
    click(&host, "choose-columns");
    let save = saved_table_view_action_index(&host, "Save current table view…");
    host.answer_pick(&[save]).answer_input("Pinned columns");
    click(&host, "table-views");

    host.answer_pick(&[1]);
    click(&host, "choose-columns");
    click(&host, "next");
    driver_response(&host, "count-rows", json!({"row_count":104}));
    click(&host, "count-rows");
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let load = saved_table_view_action_index(&host, "Load a saved view…");
    let mut capped_reply = saved_table_view_grid(["id", "amount", "new preview column"], "different row from new schema");
    capped_reply["grid"]["hidden_columns"] = 7.into();
    let missing_column_error = "A saved column is no longer available in the table preview.";
    for (reply, error) in [
        (json!({"error":"Temporary refresh failure."}), "Temporary refresh failure."),
        (saved_table_view_grid(["id", "amount", "note"], "different row from new schema"), missing_column_error),
        (capped_reply, missing_column_error),
    ] {
        host.process_once(PROGRAM, &["data"], ProcessFixture::ok(reply.to_string().into_bytes()));
        host.answer_pick(&[load]).answer_pick(&[0]);
        click(&host, "table-views");
        assert_table_browser_request(&host, 0, &Value::Null, &Value::Null);
        let output = rendered(&host);
        assert!(
            output.contains(error)
                && output.contains(r#""columns":["amount"]"#)
                && output.contains("retain this amount")
                && output.contains("Page 2")
                && output.contains("Last count · 104 rows")
                && !output.contains("different row from new schema"),
            "{output}"
        );
        assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    }
}

#[test]
fn sqlite_saved_views_survive_reload_and_distinguish_files_with_the_same_name() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", saved_table_view_grid(["id", "amount", "memo"], "amount value"));
    add_fixture_server(&host);
    click(&host, "disconnect");
    let saved_servers = host.storage()["saved-profiles"].clone();
    let first = "a/orders.db";
    let second = "b/orders.db";
    host.file(first, b"first SQLite fixture".to_vec()).file(second, b"second SQLite fixture".to_vec());
    let view_name = "Review orders";
    let save_view = || {
        let save = saved_table_view_action_index(&host, "Save current table view…");
        let before = spawn_count(&host);
        let action = data_action_labels(&host).iter().position(|label| label == "Saved table views…").expect("local SQLite table views menu");
        host.answer_pick(&[u32::try_from(action).unwrap()]).answer_pick(&[save]).answer_input(view_name);
        click(&host, "data-actions");
        assert_eq!(spawn_count(&host), before);
        assert!(rendered(&host).contains("Saved table view · Review orders"));
    };

    host.answer_pick(&[0]);
    click(&host, "open-file");
    let first_scope = connection_scope(&host).unwrap();
    host.answer_pick(&[2, 0]);
    click(&host, "choose-columns");
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    host.answer_pick(&[1]).answer_pick(&[1]);
    click(&host, "add-sort");
    save_view();

    host.answer_pick(&[1]);
    click(&host, "open-file");
    assert_ne!(connection_scope(&host).as_deref(), Some(first_scope.as_str()));
    let stored_first = host.storage();
    assert!(stored_first.contains_key("sqlite-table-views"));
    let before = host.calls().len();
    host.view_event(VIEW, json!({"click":{"path":[first_scope,"table-views"]}})).unwrap();
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
    assert_eq!(host.storage(), stored_first);

    let before = host.calls().len();
    click(&host, "table-views");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))), "the other file has no saved views");
    host.answer_pick(&[1]);
    click(&host, "choose-columns");
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("20");
    click(&host, "add-filter");
    host.answer_pick(&[0]).answer_pick(&[0]);
    click(&host, "add-sort");
    save_view();
    let stored_both = host.storage();
    assert_eq!(stored_both["saved-profiles"], saved_servers);
    assert_ne!(stored_both["sqlite-table-views"], stored_first["sqlite-table-views"]);

    host.reload::<DatabaseManager>().unwrap();
    assert!(connection_scope(&host).is_none());
    for (file_index, path, threshold, sort, direction, headers) in
        [(0, first, "10", "amount", "desc", r#""columns":["id","memo"]"#), (1, second, "20", "id", "asc", r#""columns":["amount"]"#)]
    {
        host.answer_pick(&[file_index]);
        click(&host, "open-file");
        click(&host, "next");
        let load = saved_table_view_action_index(&host, "Load a saved view…");
        host.answer_pick(&[load]).answer_pick(&[0]);
        click(&host, "table-views");
        let request = last_driver_request(&host, "data");
        assert_eq!(request["source"]["path"], driver::path(&host.uri(path)));
        assert_eq!(request["object"], json!({"schema":"","name":"orders","kind":"table"}));
        let filters = json!([{"column":"amount","operator":"greater_than","term":threshold}]);
        let sorts = json!([{"column":sort,"direction":direction}]);
        assert_table_browser_request(&host, 0, &filters, &sorts);
        let output = rendered(&host);
        assert!(output.contains("Loaded table view · Review orders") && output.contains("Page 1") && output.contains(headers), "{output}");
        click(&host, "disconnect");
    }
    assert_eq!(host.storage(), stored_both);
    assert_eq!(host.read(first).as_deref(), Some(b"first SQLite fixture".as_slice()));
    assert_eq!(host.read(second).as_deref(), Some(b"second SQLite fixture".as_slice()));
    assert!(host.calls().iter().all(|call| !matches!(call, Call::WriteFile { .. } | Call::DeleteFile(_) | Call::Rename { .. })));
}

#[test]
fn sqlite_saved_views_isolate_two_ssh_hosts_and_local_at_the_same_path() {
    let host = MockHost::new();
    host.file("orders.db", b"fixture".to_vec());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", saved_table_view_grid(["id", "amount", "memo"], "row"));
    let first = "a".repeat(64);
    let second = "b".repeat(64);
    let select_host = |id: Option<&str>| match id {
        Some(id) => host.remote_workspace(Some(id)),
        None => host.local_workspace(),
    };
    let view_cases = [(None, 0, "id"), (Some(first.as_str()), 1, "amount"), (Some(second.as_str()), 2, "memo")];
    for (id, column, _) in view_cases {
        select_host(id);
        host.reload::<DatabaseManager>().unwrap();
        host.answer_pick(&[0]);
        click(&host, "open-file");
        host.answer_pick(&[column]);
        click(&host, "choose-columns");
        let save = saved_table_view_action_index(&host, "Save current table view…");
        host.answer_pick(&[save]).answer_input("Review");
        click(&host, "table-views");
        assert!(rendered(&host).contains("Saved table view · Review"));
    }
    let saved = host.storage();
    let catalog: Value = serde_json::from_slice(&saved["sqlite-table-views"]).unwrap();
    assert_eq!(catalog["version"], 2);
    // The active snapshot still belongs to the second SSH target.
    host.remote_workspace(Some(&first));
    let before = host.calls().len();
    click(&host, "table-views");
    click(&host, "count-rows");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    assert!(rendered(&host).contains("Open this SQLite file again on the current workspace host."));

    for (id, _, header) in view_cases {
        select_host(id);
        host.reload::<DatabaseManager>().unwrap();
        host.answer_pick(&[0]);
        click(&host, "open-file");
        let load = saved_table_view_action_index(&host, "Load a saved view…");
        host.answer_pick(&[load]).answer_pick(&[0]);
        click(&host, "table-views");
        let output = rendered(&host);
        assert!(output.contains("Loaded table view · Review") && output.contains(&format!(r#""columns":["{header}"]"#)), "{output}");
    }

    host.remote_workspace(None);
    host.reload::<DatabaseManager>().unwrap();
    host.answer_pick(&[0]);
    click(&host, "open-file");
    assert!(!data_action_labels(&host).iter().any(|label| label == "Saved table views…"));
    assert_eq!(host.storage(), saved);
}

#[test]
fn loading_a_rejected_table_view_retains_the_preceding_page_and_plan() {
    let host = server_table_fixture(json!({"error":"A saved view column no longer exists."}));
    // MockHost fixes the data response per command. Seed a prior successful page
    // so the real saved-view event can receive a rejected refresh.
    let mut previous = grid("previous amount");
    previous["more_rows"] = json!(true);
    workspace(|workspace| {
        workspace.grid = Some(serde_json::from_value(previous).unwrap());
        workspace.browse.sorts.push(data_controls::Sort { column: "amount".into(), direction: data_controls::Direction::Desc });
    });
    host.answer_pick(&[0]).answer_input("Order by old column");
    click(&host, "table-views");
    assert!(rendered(&host).contains("Saved table view · Order by old column"));
    workspace(|workspace| {
        workspace.page = 2;
        workspace.browse.sorts[0] = data_controls::Sort { column: "id".into(), direction: data_controls::Direction::Asc };
    });
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);

    host.answer_pick(&[1]).answer_pick(&[0]);
    click(&host, "table-views");
    let saved = json!([{"column":"amount","direction":"desc"}]);
    assert_table_browser_request(&host, 0, &Value::Null, &saved);
    let output = rendered(&host);
    assert!(output.contains("A saved view column no longer exists.") && output.contains("Rows 101–101") && output.contains("previous amount"), "{output}");
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);

    click(&host, "next");
    let current = json!([{"column":"id","direction":"asc"}]);
    assert_table_browser_request(&host, 3, &Value::Null, &current);
}

#[test]
fn explains_the_current_draft_and_identifies_an_outdated_plan() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "explain", json!({"grid":grid("SCAN orders")}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    click(&host, "query");
    change_text(&host, "sql-input-1-1", "SELECT * FROM orders");
    click(&host, "explain");
    let output = rendered(&host);
    assert!(output.contains("Estimated query plan") && output.contains("SCAN orders"), "{output}");
    assert!(!output.contains("Recent queries…"));
    let request = host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            Call::Spawn(command) if command.args == ["explain"] => command.stdin.map(|input| serde_json::from_slice::<Value>(&input).unwrap()),
            _ => None,
        })
        .expect("explain driver request");
    assert_eq!(request["sql"], "SELECT * FROM orders");
    change_text(&host, "sql-input-1-1", "SELECT * FROM orders WHERE id = 42");
    assert!(rendered(&host).contains("Plan from previous statement"));
}

fn query_action_labels(host: &MockHost) -> Vec<String> {
    let before = host.calls().len();
    click(host, "query-actions");
    host.calls()[before..]
        .iter()
        .find_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref() == Some("Query actions") => {
                Some(items.iter().map(|item| item.label.clone()).collect())
            }
            _ => None,
        })
        .expect("Query actions menu")
}

fn query_result_action_labels(host: &MockHost) -> Vec<String> {
    connection_landing_menu(host, "query-result-actions", "Results")
}

fn query_csv_export_pick_index(host: &MockHost) -> Option<u32> {
    query_result_action_labels(host).iter().position(|label| label.starts_with("Export query results")).map(|index| u32::try_from(index).unwrap())
}

fn recent_query_labels(host: &MockHost) -> Vec<String> {
    let before = host.calls().len();
    click(host, "history");
    host.calls()[before..]
        .iter()
        .find_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref() == Some("Recent queries") => {
                Some(items.iter().map(|item| item.label.clone()).collect())
            }
            _ => None,
        })
        .unwrap_or_default()
}

fn choose_query_history_setting(host: &MockHost, setting: &str, confirm: u32) {
    let before = host.calls().len();
    click(host, "configure-query-history");
    let index = host.calls()[before..]
        .iter()
        .find_map(|call| match call {
            Call::QuickPick { items, .. } => items.iter().position(|item| item.label == setting),
            _ => None,
        })
        .unwrap_or_else(|| panic!("History setting {setting} is available"));
    host.answer_pick(&[u32::try_from(index).unwrap()]).answer_pick(&[confirm]);
    click(host, "configure-query-history");
}

fn edit_active_query(host: &MockHost, sql: &str) {
    let input = workspace(|workspace| format!("sql-input-{}-{}", workspace.generation, workspace.queries.active().id)).unwrap();
    change_text(host, &input, sql);
}

fn apply_document_edits(text: &str, edits: &[TextEdit]) -> String {
    let mut changes: Vec<_> = edits
        .iter()
        .map(|edit| {
            let start = sql_position_offset(text, edit.range.start).unwrap();
            let end = sql_position_offset(text, edit.range.end).unwrap();
            (start..end, edit.new_text.as_str())
        })
        .collect();
    changes.sort_by_key(|(range, _)| range.start);
    assert!(changes.windows(2).all(|pair| pair[0].0.end <= pair[1].0.start));
    let mut formatted = text.to_owned();
    for (range, replacement) in changes.into_iter().rev() {
        formatted.replace_range(range, replacement);
    }
    formatted
}

#[test]
fn editor_sql_selection_formats_disjoint_utf16_ranges_in_one_edit_batch() {
    let host = MockHost::new();
    host.manifest(include_str!("../codeyard-extension.toml"));
    host.activate::<DatabaseManager>().unwrap();
    let first = "SELECT '😀', 3 FROM metrics;";
    let untouched = "CREATE TABLE untouched ( a INTEGER, b TEXT );";
    let last = "SELECT 4, 5 FROM untouched;";
    let document = format!("{first}\r\n{untouched}\r\n{last}\r\n");
    let uri = "file:///outside-workspace/scratch.sql";
    let first_range = Range::line(0, 0, u32::try_from(first.encode_utf16().count()).unwrap());
    let last_range = Range::line(2, 0, u32::try_from(last.encode_utf16().count()).unwrap());
    host.active_document(uri, "sql", &document).selections(&[last_range, first_range]);
    host.command("format-editor-sql-selection", Value::Null).unwrap();
    let applied = host.applied_edits();
    let [(opened, version, edits)] = applied.as_slice() else { panic!("expected a single edit batch, got {applied:?}") };
    assert_eq!(opened, uri);
    assert_eq!(*version, 1);
    assert!(edits.iter().all(|edit| [first_range, last_range].iter().any(|range| range.start <= edit.range.start && edit.range.end <= range.end)));
    assert_eq!(
        apply_document_edits(&document, edits),
        format!("SELECT '😀',\r\n    3\r\nFROM metrics;\r\n{untouched}\r\nSELECT 4,\r\n    5\r\nFROM untouched;\r\n")
    );
    assert_eq!(spawn_count(&host), 0);
    assert!(host.storage().is_empty());
    assert!(host.calls().iter().all(|call| !matches!(call, Call::WriteFile { .. })));
}

#[test]
fn editor_sql_selection_refuses_empty_overlapping_and_unsupported_selections() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    let first = "SELECT '😀', 3 FROM metrics;";
    let unsupported = "CREATE TABLE untouched (a INTEGER);";
    let document = format!("{first}\r\n{unsupported}\r\n");
    let first_end = u32::try_from(first.encode_utf16().count()).unwrap();
    let first_range = Range::line(0, 0, first_end);
    let unsupported_range = Range::line(1, 0, u32::try_from(unsupported.len()).unwrap());
    host.active_document("scratch.sql", "sql", &document);
    let assert_refused = |selections: &[Range]| {
        host.selections(selections);
        let before = host.notices().len();
        let result = host.command("format-editor-sql-selection", Value::Null);
        assert!(result.is_err() || host.notices().len() > before, "refused input should report why");
        assert!(host.applied_edits().is_empty());
        assert_eq!(spawn_count(&host), 0);
    };
    assert_refused(&[]);
    assert_refused(&[Range::line(0, 0, 0)]);
    assert_refused(&[first_range, Range::line(0, 11, first_end)]);
    assert_refused(&[Range::line(0, 9, first_end)]);
    assert_refused(&[first_range, unsupported_range]);

    let ambiguous = "SELECT 1, 2 FROM metrics /*!50100 WHERE id > 1 */;";
    host.active_document("scratch.sql", "sql", ambiguous);
    assert_refused(&[Range::line(0, 0, u32::try_from(ambiguous.len()).unwrap())]);
    assert!(host.calls().iter().all(|call| !matches!(call, Call::ApplyEdits { .. })));
}

#[test]
fn sql_document_formatter_honors_utf16_ranges_and_indentation() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    let format = |text: &str, range, insert_spaces| {
        let document = Document { uri: host.uri("scratch.sql"), language: "sql".into(), version: 1, text: text.into() };
        host.format(document, range, FormatOptions { tab_size: 2, insert_spaces }).unwrap()
    };
    let whole = "SELECT '😀', 9 FROM metrics WHERE active = 1;\r\n";
    let spaces = apply_document_edits(whole, &format(whole, None, true));
    assert!(spaces.contains("'😀',\r\n  9"), "{spaces:?}");
    assert!(!spaces.replace("\r\n", "").contains('\n'), "{spaces:?}");
    let tabs = apply_document_edits(whole, &format(whole, None, false));
    assert!(tabs.contains("'😀',\r\n\t9"), "{tabs:?}");
    assert_eq!(spaces.replace("\r\n  9", "\r\n\t9"), tabs);

    let prefix = "SELECT '😀'; ";
    let middle = "SELECT 4, 5 FROM metrics;";
    let suffix = " SELECT 6 FROM untouched;\r\n";
    let document = format!("{prefix}{middle}{suffix}");
    let selection =
        Range::line(0, u32::try_from(prefix.encode_utf16().count()).unwrap(), u32::try_from((prefix.to_owned() + middle).encode_utf16().count()).unwrap());
    let edits = format(&document, Some(selection), true);
    assert!(!edits.is_empty());
    assert!(edits.iter().all(|edit| selection.start <= edit.range.start && edit.range.end <= selection.end));
    let formatted = apply_document_edits(&document, &edits);
    assert!(formatted.starts_with(prefix) && formatted.ends_with(suffix), "{formatted:?}");
    assert!(formatted.contains("SELECT 4,\r\n  5"), "{formatted:?}");

    let long = format!("SELECT '{}', 4 FROM metrics;", "x".repeat(8_192));
    assert!(!format(&long, None, true).is_empty(), "the provider supports documents larger than the query pad");
    assert_eq!(spawn_count(&host), 0);
    assert!(host.storage().is_empty());
}

#[test]
fn sql_document_formatter_declines_unsafe_and_invalid_edits_without_mutating_query_state() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    let options = FormatOptions { tab_size: 4, insert_spaces: true };
    let format = |text: &str, language: &str, range| {
        let document = Document { uri: host.uri("scratch.sql"), language: language.into(), version: 1, text: text.into() };
        host.format(document, range, options).unwrap()
    };
    let portable = "SELECT '😀', 2 FROM orders;";
    let dialect_specific = "SELECT 1, 2 FROM orders /*!50100 WHERE id > 1 */;";
    assert!(!format(portable, "sql", None).is_empty());
    assert!(format(dialect_specific, "sql", None).is_empty());
    assert!(format(portable, "text", None).is_empty());
    assert!(format("CREATE TABLE unsupported (id INTEGER);", "sql", None).is_empty());
    assert!(format(&format!("SELECT '{}', 2 FROM orders;", "x".repeat(129 * 1024)), "sql", None).is_empty());
    for invalid in [Range::line(0, 9, 20), Range::line(0, 16, 10), Range::line(99, 0, 1)] {
        assert!(format(portable, "sql", Some(invalid)).is_empty(), "{invalid:?}");
    }
    assert_eq!(spawn_count(&host), 0);

    driver_response(&host, "objects", json!({"objects":[]}));
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    let draft = "SELECT 'existing tab stays unchanged';";
    edit_active_query(&host, draft);
    let before = host.calls().len();
    let storage = host.storage();
    assert!(!format(dialect_specific, "sql", None).is_empty(), "active SQLite can safely format the ordinary block comment");
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(draft));
    assert_eq!(host.storage(), storage);
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::WriteFile { .. } | Call::SecretGet(_))));
}

#[test]
fn query_draft_formatting_and_restoration_are_local_to_each_tab() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    host.answer_pick(&[1]);
    click(&host, "configure-query-recovery");
    let format = "Format SQL draft";
    let restore = "Restore SQL before formatting";
    let choose = |label| {
        let index = connection_landing_action(&query_action_labels(&host), label);
        host.answer_pick(&[index]);
        click(&host, "query-actions");
    };
    let draft = || workspace(|workspace| workspace.queries.active().draft.clone()).unwrap();
    let original = "select  'keep  inner space', {{lookup}}   from orders where id= 7;";
    edit_active_query(&host, original);
    driver_response(&host, "query", json!({"grid":grid("cached result before formatting")}));
    click(&host, "run");
    let before = spawn_count(&host);
    assert!(!query_action_labels(&host).iter().any(|label| label == restore));
    choose(format);
    let formatted = draft();
    assert_ne!(formatted, original);
    let nonspace = |sql: &str| sql.chars().filter(|character| !character.is_whitespace()).collect::<String>();
    assert_eq!(nonspace(&formatted), nonspace(original));
    assert!(formatted.contains("'keep  inner space'") && formatted.contains("{{lookup}}"));
    let output = rendered(&host);
    assert!(output.contains("Results from previous statement") && output.contains("cached result before formatting"), "{output}");
    edit_active_query(&host, &formatted);
    assert!(query_action_labels(&host).iter().any(|label| label == restore));

    click(&host, "new-query-tab");
    let other = "select  name  from orders   where id=2;";
    edit_active_query(&host, other);
    assert!(!query_action_labels(&host).iter().any(|label| label == restore));
    choose(format);
    let other_formatted = draft();
    assert_ne!(other_formatted, other);

    click(&host, "query-tab-1");
    assert_eq!(draft(), formatted);
    choose(restore);
    assert_eq!(draft(), original);
    let output = rendered(&host);
    assert!(output.contains("Query results") && output.contains("cached result before formatting") && !output.contains("Results from previous statement"));
    assert!(!query_action_labels(&host).iter().any(|label| label == restore));

    click(&host, "query-tab-2");
    assert_eq!(draft(), other_formatted);
    assert!(query_action_labels(&host).iter().any(|label| label == restore));
    let edited = "select name from orders where id = 3;";
    edit_active_query(&host, edited);
    assert!(!query_action_labels(&host).iter().any(|label| label == restore));
    click(&host, "restore-query-format");
    assert_eq!(draft(), edited);
    click(&host, "query-tab-1");
    choose(format);
    assert_eq!(spawn_count(&host), before);

    let stored = host.storage();
    let original_json = serde_json::to_string(original).unwrap();
    let formatted_json = serde_json::to_string(&formatted).unwrap();
    assert!(stored.values().any(|bytes| String::from_utf8_lossy(bytes).contains(&formatted_json)));
    assert!(stored.values().all(|bytes| !String::from_utf8_lossy(bytes).contains(&original_json)));
    host.reload::<DatabaseManager>().unwrap();
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    assert_eq!(draft(), formatted);
    assert!(!query_action_labels(&host).iter().any(|label| label == restore));
    assert!(!rendered(&host).contains("cached result before formatting"));
}

#[test]
fn query_draft_formatting_refuses_unsupported_and_incomplete_sql_without_editing_the_draft() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let format = "Format SQL draft";
    let restore = "Restore SQL before formatting";
    let before = spawn_count(&host);
    assert!(!query_action_labels(&host).iter().any(|label| label == format || label == restore));
    for sql in ["CREATE TABLE sample (id INTEGER);", "SELECT 'unterminated"] {
        edit_active_query(&host, sql);
        let index = connection_landing_action(&query_action_labels(&host), format);
        host.answer_pick(&[index]);
        click(&host, "query-actions");
        assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(sql));
        assert!(SESSION.with(|session| session.borrow().error.is_some()));
        assert!(!query_action_labels(&host).iter().any(|label| label == restore));
    }

    let max = format!("SELECT '{}';", "x".repeat(query_tabs::EDITOR_LIMIT - "SELECT '';".len()));
    edit_active_query(&host, &max);
    assert!(query_action_labels(&host).iter().any(|label| label == format));
    assert_eq!(spawn_count(&host), before);
}

#[test]
fn query_preview_time_limit_is_scoped_to_the_connection_session() {
    let host = MockHost::new();
    host.file("alpha.db", Vec::new()).file("beta.db", Vec::new());
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "query", json!({"grid":grid("complete preview")}));
    driver_response(&host, "explain", json!({"grid":grid("complete plan")}));
    driver_response(&host, "export-query-csv", json!({"transfer":{"rows":1}}));
    host.activate::<DatabaseManager>().unwrap();
    let open = |index| {
        host.answer_pick(&[index]);
        click(&host, "open-file");
        click(&host, "query");
    };
    let set_limit = |input, previous| {
        let index = connection_landing_action(&query_action_labels(&host), "Set preview time limit…");
        let before = host.calls().len();
        host.answer_pick(&[index]).answer_input(input);
        click(&host, "query-actions");
        let calls = host.calls();
        assert!(calls[before..].iter().any(|call| matches!(call, Call::InputBox(options)
            if options.title.as_deref() == Some("SQL preview time limit")
                && options.placeholder.as_deref() == Some("Default (12 seconds)")
                && options.value.as_deref() == Some(previous))));
        assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_))));
    };

    open(0);
    edit_active_query(&host, "SELECT 23");
    click(&host, "run");
    assert!(last_driver_request(&host, "query").get("query_timeout_seconds").is_none());
    set_limit(" 37 ", "");
    assert!(rendered(&host).contains("Preview time limit · 37 s"));
    for rejected in ["0", "91", "+6", "2.5", "９"] {
        set_limit(rejected, "37");
        assert!(rendered(&host).contains("Preview time limit · 37 s"), "{rejected}");
    }
    click(&host, "explain");
    assert_eq!(last_driver_request(&host, "explain")["query_timeout_seconds"], 37);

    let binding = json!({"required_parameters":["customer"]});
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(binding.to_string().into_bytes()));
    host.active_document("scratch.sql", "sql", "SELECT {{customer}}").selections(&[Range::line(0, 0, 19)]);
    host.answer_pick(&[5]);
    let before = host.ran().len();
    host.command("run-editor-sql-in-new-tab", Value::Null).unwrap();
    let commands = host.ran();
    let queries: Vec<Value> = commands[before..]
        .iter()
        .filter(|command| command.args == ["query"])
        .map(|command| serde_json::from_slice(command.stdin.as_deref().unwrap()).unwrap())
        .collect();
    assert_eq!(queries.len(), 2);
    for request in &queries {
        assert_eq!(request["sql"], "SELECT {{customer}}");
        assert_eq!(request["query_timeout_seconds"], 37);
    }
    assert!(queries[0].get("parameters").is_none());
    assert_eq!(queries[1]["parameters"], json!({"customer":{"kind":"null"}}));

    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(br#"{"error":"SQL preview deadline expired"}"#.to_vec()));
    edit_active_query(&host, "SELECT 99");
    click(&host, "run");
    let output = rendered(&host);
    assert!(output.contains("SQL preview deadline expired") && output.contains("complete preview"), "{output}");
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("whole-query.csv");
    click(&host, "export-query-csv");
    let export = last_driver_request(&host, "export-query-csv");
    assert_eq!(export["sql"], "SELECT {{customer}}");
    assert!(export.get("query_timeout_seconds").is_none());

    open(1);
    assert!(!rendered(&host).contains("Preview time limit ·"));
    set_limit("90", "");
    edit_active_query(&host, "SELECT 90");
    click(&host, "explain");
    assert_eq!(last_driver_request(&host, "explain")["query_timeout_seconds"], 90);
    host.answer_pick(&[0]);
    click(&host, "switch-connection");
    assert!(rendered(&host).contains("Preview time limit · 37 s"));
    set_limit(" \t ", "37");
    click(&host, "run");
    assert!(last_driver_request(&host, "query").get("query_timeout_seconds").is_none());

    set_limit("1", "");
    click(&host, "run");
    assert_eq!(last_driver_request(&host, "query")["query_timeout_seconds"], 1);
    assert!(host.storage().is_empty());
    host.answer_pick(&[1]);
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());
    open(0);
    assert!(!rendered(&host).contains("Preview time limit ·"));
    edit_active_query(&host, "SELECT 1");
    click(&host, "run");
    assert!(last_driver_request(&host, "query").get("query_timeout_seconds").is_none());
}

#[test]
fn preview_row_limit_is_connection_local_and_preserved_across_query_retries() {
    let host = MockHost::new();
    host.file("alpha.db", Vec::new()).file("beta.db", Vec::new());
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "query", json!({"grid":grid("default preview")}));
    driver_response(&host, "explain", json!({"grid":grid("plan")}));
    driver_response(&host, "export-query-preview-csv", json!({"transfer":{"rows":1000}}));
    host.activate::<DatabaseManager>().unwrap();

    let open = |index| {
        host.answer_pick(&[index]);
        click(&host, "open-file");
        click(&host, "query");
    };
    let limit = |choice| {
        let index = connection_landing_action(&query_action_labels(&host), "Set preview row limit…");
        let before = spawn_count(&host);
        host.answer_pick(&[index]).answer_pick(&[choice]);
        click(&host, "query-actions");
        assert_eq!(spawn_count(&host), before);
    };
    open(0);
    edit_active_query(&host, "SELECT 1");
    click(&host, "run");
    assert!(last_driver_request(&host, "query").get("query_row_limit").is_none());

    limit(3);
    click(&host, "explain");
    assert!(last_driver_request(&host, "explain").get("query_row_limit").is_none());
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(br#"{"required_parameters":["customer"]}"#.to_vec()));
    let rows = (0..1000).map(|number| json!([{"kind":"text","text":number.to_string()}])).collect::<Vec<_>>();
    let preview = json!({"grid":{"columns":["id"],"rows":rows,"more_rows":true,"hidden_columns":0}});
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(preview.to_string().into_bytes()));
    host.active_document("scratch.sql", "sql", "SELECT {{customer}}").selections(&[Range::line(0, 0, 19)]);
    host.answer_pick(&[5]);
    let before = host.ran().len();
    host.command("run-editor-sql-in-new-tab", Value::Null).unwrap();
    let commands = host.ran();
    let requests: Vec<Value> = commands[before..]
        .iter()
        .filter(|command| command.args == ["query"])
        .map(|command| serde_json::from_slice(command.stdin.as_deref().unwrap()).unwrap())
        .collect();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|request| request["query_row_limit"] == 1000));
    assert_eq!(requests[1]["parameters"], json!({"customer":{"kind":"null"}}));
    assert!(rendered(&host).contains("First 1000 rows"));
    host.answer_input("query-preview.csv");
    click(&host, "export-query-preview-csv");
    let export = last_driver_request(&host, "export-query-preview-csv");
    assert_eq!(export["preview_csv"]["rows"], 1000);
    let csv = export["preview_csv"]["text"].as_str().unwrap();
    assert_eq!(csv.lines().count(), 1001);
    assert!(csv.ends_with(r#""999""#));
    for key in ["query_row_limit", "sql", "parameters", "source"] {
        assert!(export.get(key).is_none(), "{key}");
    }

    open(1);
    edit_active_query(&host, "SELECT 1");
    click(&host, "run");
    assert!(last_driver_request(&host, "query").get("query_row_limit").is_none());
    limit(0);
    click(&host, "run");
    assert_eq!(last_driver_request(&host, "query")["query_row_limit"], 50);
    host.answer_pick(&[0]);
    click(&host, "switch-connection");
    edit_active_query(&host, "SELECT 1");
    click(&host, "run");
    assert_eq!(last_driver_request(&host, "query")["query_row_limit"], 1000);
    limit(1);
    click(&host, "run");
    assert!(last_driver_request(&host, "query").get("query_row_limit").is_none());
    assert!(host.storage().is_empty());
}

#[test]
fn query_tab_rename_and_duplicate_keep_drafts_without_rerunning_and_restore_with_recovery() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let draft = "  SELECT 'Week 📅'\r\n";
    driver_response(&host, "query", json!({"grid":grid("original tab result")}));
    edit_active_query(&host, draft);
    click(&host, "run");
    host.answer_pick(&[1]);
    click(&host, "configure-query-recovery");
    let before = spawn_count(&host);
    let labels = || connection_landing_menu(&host, "query-tab-actions", "SQL tab actions");
    assert_eq!(labels(), ["Rename query tab…", "Duplicate query tab", "Close query tab…"]);

    let baseline = host.storage();
    let before_rename = host.calls().len();
    host.answer_pick(&[0]).dismiss_input();
    click(&host, "query-tab-actions");
    let calls = host.calls();
    assert!(calls[before_rename..].iter().any(|call| matches!(call, Call::InputBox(options)
        if options.title.as_deref() == Some("Rename SQL tab") && options.value.as_deref() == Some("Query 1"))));
    assert_eq!(host.storage(), baseline);

    let title = "Weekly report";
    host.answer_pick(&[0]).answer_input(title);
    click(&host, "query-tab-actions");
    assert_eq!(workspace(|workspace| workspace.queries.active().title.clone()).as_deref(), Some(title));
    assert!(rendered(&host).contains("original tab result"));
    assert_ne!(host.storage(), baseline);

    host.answer_pick(&[1]);
    click(&host, "query-tab-actions");
    let copied_title = "Copy of Weekly report";
    let assert_copy = || {
        workspace(|workspace| {
            assert_eq!(workspace.queries.tabs.len(), 2);
            let tab = workspace.queries.active();
            assert_eq!(tab.title, copied_title);
            assert_eq!(tab.draft, draft);
            assert!(tab.result.is_none());
            assert_eq!(workspace.queries.tabs[0].title, title);
            assert_eq!(workspace.queries.tabs[0].draft, draft);
        })
        .unwrap();
    };
    assert_copy();
    assert_eq!(spawn_count(&host), before);
    click(&host, "query-tab-1");
    assert!(rendered(&host).contains("original tab result"));
    click(&host, "query-tab-2");

    host.reload::<DatabaseManager>().unwrap();
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    assert_copy();
    assert!(!rendered(&host).contains("original tab result"));
    for _ in 2..query_tabs::MAX_TABS {
        click(&host, "new-query-tab");
    }
    assert_eq!(labels(), ["Rename query tab…", "Close query tab…", "Move tab left"]);
    let before = spawn_count(&host);
    click(&host, "duplicate-query-tab");
    assert_eq!(spawn_count(&host), before);
    assert_eq!(workspace(|workspace| workspace.queries.tabs.len()), Some(query_tabs::MAX_TABS));
}

#[test]
fn moving_sql_tabs_keeps_the_active_result_and_restores_the_visual_order() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    host.answer_pick(&[1]);
    click(&host, "configure-query-recovery");
    let order = |ids: &[u64]| {
        let output = rendered(&host);
        let offsets: Vec<_> = ids.iter().map(|id| output.find(&format!(r#""key":"query-tab-{id}""#)).unwrap()).collect();
        assert!(offsets.windows(2).all(|pair| pair[0] < pair[1]), "{output}");
    };
    let menu = || connection_landing_menu(&host, "query-tab-actions", "SQL tab actions");
    let choose = |label| {
        host.answer_pick(&[connection_landing_action(&menu(), label)]);
        click(&host, "query-tab-actions");
    };
    edit_active_query(&host, "SELECT 'first draft'");
    click(&host, "new-query-tab");
    let second = "SELECT 'moved draft'";
    edit_active_query(&host, second);
    driver_response(&host, "query", json!({"grid":grid("result retained through reordering")}));
    click(&host, "run");
    click(&host, "new-query-tab");
    edit_active_query(&host, "SELECT 'third draft'");
    click(&host, "query-tab-2");
    order(&[1, 2, 3]);
    let before = spawn_count(&host);
    assert_eq!(menu(), ["Rename query tab…", "Duplicate query tab", "Close query tab…", "Move tab left", "Move tab right"]);
    choose("Move tab left");
    order(&[2, 1, 3]);
    assert!(!menu().iter().any(|label| label == "Move tab left"));
    click(&host, "move-query-tab-left");
    order(&[2, 1, 3]);
    choose("Move tab right");
    choose("Move tab right");
    order(&[1, 3, 2]);
    assert!(!menu().iter().any(|label| label == "Move tab right"));
    assert_eq!(workspace(|workspace| workspace.queries.active().id), Some(2));
    assert!(rendered(&host).contains("result retained through reordering"));

    click(&host, "new-query-tab");
    edit_active_query(&host, "SELECT 'closed draft is session only'");
    host.answer_pick(&[1]);
    click(&host, "close-query-tab");
    assert!(menu().iter().any(|label| label == "Reopen last closed tab"));
    assert_eq!(spawn_count(&host), before);
    host.reload::<DatabaseManager>().unwrap();
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    let output = rendered(&host);
    let recovered: Vec<_> = ["Query 1", "Query 3", "Query 2"].iter().map(|title| output.find(&format!(r#""label":"{title}""#)).unwrap()).collect();
    assert!(recovered.windows(2).all(|pair| pair[0] < pair[1]), "{output}");
    assert!(output.contains(second) && !output.contains("result retained through reordering") && !output.contains("closed draft is session only"));
    assert!(!menu().iter().any(|label| label == "Reopen last closed tab"));
}

#[test]
fn reopening_sql_tabs_recovers_drafts_in_lifo_order_without_reusing_old_editors() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    host.answer_pick(&[1]);
    click(&host, "configure-query-recovery");
    let first = "  SELECT 'first 📅';\r\n";
    let second = "SELECT {{second}};";
    edit_active_query(&host, first);
    host.answer_input("Weekly draft");
    click(&host, "rename-query-tab");
    driver_response(&host, "query", json!({"grid":grid("discarded closed-tab result")}));
    click(&host, "run");
    click(&host, "new-query-tab");
    edit_active_query(&host, second);
    let before = spawn_count(&host);
    host.answer_pick(&[1]);
    click(&host, "close-query-tab");
    host.answer_pick(&[0]);
    click(&host, "close-query-tab");
    assert!(rendered(&host).contains("discarded closed-tab result"));
    host.answer_pick(&[1]);
    click(&host, "close-query-tab");
    assert_eq!(workspace(|workspace| workspace.queries.tabs.len()), Some(1));
    assert!(workspace(|workspace| workspace.queries.active().draft.is_empty()).unwrap());
    let placeholder = workspace(|workspace| workspace.queries.active().id).unwrap();

    let menu = || connection_landing_menu(&host, "query-tab-actions", "SQL tab actions");
    let reopen = || {
        host.answer_pick(&[connection_landing_action(&menu(), "Reopen last closed tab")]);
        click(&host, "query-tab-actions");
    };
    reopen();
    let check_active = |count, title, draft| {
        workspace(|workspace| {
            let tab = workspace.queries.active();
            assert_eq!(workspace.queries.tabs.len(), count);
            assert_eq!(tab.title, title);
            assert_eq!(tab.draft, draft);
            assert!(tab.result.is_none());
            tab.id
        })
        .unwrap()
    };
    let first_reopened = check_active(1, "Weekly draft", first);
    assert!(first_reopened > placeholder, "use a new editor identity");
    assert!(!rendered(&host).contains("discarded closed-tab result"));
    submit_text(&host, "sql-input-1-1", "SELECT 'stale editor'");
    check_active(1, "Weekly draft", first);
    reopen();
    assert!(check_active(2, "Query 2", second) > first_reopened);
    assert!(!menu().iter().any(|label| label == "Reopen last closed tab"));
    assert_eq!(spawn_count(&host), before);

    host.reload::<DatabaseManager>().unwrap();
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    check_active(2, "Query 2", second);
    assert!(rendered(&host).contains("Weekly draft"));
    assert!(!menu().iter().any(|label| label == "Reopen last closed tab"));
}

#[test]
fn query_draft_recovery_restores_only_the_opted_in_connection_and_can_be_cleared() {
    let host = MockHost::new();
    host.file("alpha.db", Vec::new()).file("beta.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "query", json!({"grid":grid("transient query result")}));
    let open = |index| {
        host.reload::<DatabaseManager>().unwrap();
        let before = host.ran().len();
        host.answer_pick(&[index]);
        click(&host, "open-file");
        click(&host, "query");
        assert!(host.ran()[before..].iter().all(|command| command.args != ["query"] && command.args != ["explain"]));
    };
    let configure = "Configure draft recovery…";
    let choose_recovery = |confirm, title_part: &str, expected: &str| {
        let index = connection_landing_action(&query_action_labels(&host), configure);
        let before = host.calls().len();
        host.answer_pick(&[index]).answer_pick(&[confirm]);
        click(&host, "query-actions");
        let calls = host.calls();
        let items = calls[before..]
            .iter()
            .find_map(|call| match call {
                Call::QuickPick { items, options } if options.title.as_deref().is_some_and(|title| title.contains(title_part)) => Some(items),
                _ => None,
            })
            .unwrap();
        assert!(items.iter().map(|item| item.label.as_str()).eq(["Cancel", expected]));
        assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_))));
    };
    let read_tabs = || {
        workspace(|workspace| {
            let queries = &workspace.queries;
            (queries.active().title.clone(), queries.active().draft.clone())
        })
        .unwrap()
    };
    let first_sql = "  SELECT 'first draft'\r\n";
    let active_sql = "  SELECT 'résumé', {{customer}}\n";
    let custom_title = "Customer report";

    open(0);
    edit_active_query(&host, first_sql);
    click(&host, "run");
    let baseline = host.storage();
    choose_recovery(0, "SQL text can contain sensitive literals", "Keep draft tabs on this device");
    assert_eq!(host.storage(), baseline);
    choose_recovery(1, "SQL text can contain sensitive literals", "Keep draft tabs on this device");
    assert_ne!(host.storage(), baseline);

    let before = spawn_count(&host);
    host.answer_pick(&[0]).answer_input(custom_title);
    click(&host, "saved-queries");
    host.answer_pick(&[1]).answer_pick(&[0]);
    click(&host, "saved-queries");
    edit_active_query(&host, active_sql);
    assert_eq!(read_tabs(), (custom_title.into(), active_sql.into()));
    click(&host, "new-query-tab");
    edit_active_query(&host, "SELECT 'closed draft sentinel'");
    host.answer_pick(&[1]);
    click(&host, "close-query-tab");
    assert_eq!(read_tabs(), (custom_title.into(), active_sql.into()));
    assert_eq!(spawn_count(&host), before);

    let saved = host.storage();
    assert!(saved.values().all(|bytes| !String::from_utf8_lossy(bytes).contains("transient query result")));
    assert!(saved.values().all(|bytes| !String::from_utf8_lossy(bytes).contains("closed draft sentinel")));
    let before_close = host.calls().len();
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());
    assert!(host.calls()[before_close..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    open(1);
    assert_eq!(read_tabs(), ("Query 1".into(), String::new()));
    edit_active_query(&host, "SELECT 'other connection'");
    assert_eq!(host.storage(), saved);

    open(0);
    assert_eq!(read_tabs(), (custom_title.into(), active_sql.into()));
    let output = rendered(&host);
    assert!(!output.contains("transient query result") && !output.contains("closed draft sentinel"));
    click(&host, "query-tab-1");
    assert_eq!(read_tabs(), ("Query 1".into(), first_sql.into()));
    assert!(workspace(|workspace| workspace.queries.active().result.is_none()).unwrap());
    click(&host, "query-tab-2");
    assert_eq!(read_tabs(), (custom_title.into(), active_sql.into()));

    choose_recovery(1, "delete the saved SQL from this device", "Turn off and clear saved drafts");
    assert!(host.storage().values().all(|bytes| !String::from_utf8_lossy(bytes).contains("résumé")));
    assert_eq!(read_tabs(), (custom_title.into(), active_sql.into()));
    let disabled = host.storage();
    edit_active_query(&host, "SELECT 'after disabling recovery'");
    assert_eq!(host.storage(), disabled);
    open(0);
    assert_eq!(read_tabs(), ("Query 1".into(), String::new()));
    assert!(!rendered(&host).contains(custom_title));
}

#[test]
fn query_draft_recovery_preserves_newer_saved_tabs_after_a_conflicting_edit() {
    struct DraftRecoveryFixture;

    const RECOVERY_KEY: &str = "sqlite-query-draft-recovery";
    impl Extension for DraftRecoveryFixture {
        fn activate(ctx: Context) -> Result<()> {
            DatabaseManager::activate(ctx)?;
            ctx.command("replace-recovery-fixture", async |ctx, record| ctx.storage().set_json(RECOVERY_KEY, &record));
            Ok(())
        }
    }

    let host = MockHost::new();
    host.file("orders.db", Vec::new());
    host.activate::<DraftRecoveryFixture>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    let open = || {
        host.answer_pick(&[0]);
        click(&host, "open-file");
        click(&host, "query");
    };
    open();
    edit_active_query(&host, "SELECT 'original draft'");
    host.answer_pick(&[1]);
    click(&host, "configure-query-recovery");
    let mut newer: Value = serde_json::from_slice(&host.storage()[RECOVERY_KEY]).unwrap();
    let record = &mut newer["files"][0]["recovery"];
    let revision = record["revision"].as_u64().unwrap();
    record["revision"] = json!(if revision == 1 { 2 } else { 1 });
    let newer_draft = "SELECT 'draft saved by another window'";
    record["snapshot"]["tabs"][0]["draft"] = json!(newer_draft);
    host.command("replace-recovery-fixture", newer).unwrap();
    let saved = host.storage();
    let before = spawn_count(&host);

    let local_draft = "SELECT 'edits from the stale window'";
    edit_active_query(&host, local_draft);
    assert_eq!(host.storage(), saved);
    assert!(rendered(&host).contains(local_draft));
    host.answer_pick(&[0]);
    click(&host, "configure-query-recovery");
    assert_eq!(host.storage(), saved);
    assert_eq!(spawn_count(&host), before);

    host.reload::<DraftRecoveryFixture>().unwrap();
    open();
    let output = rendered(&host);
    assert!(output.contains(newer_draft) && !output.contains(local_draft), "{output}");
    assert_eq!(host.storage(), saved);
}

#[test]
fn persistent_query_history_is_opt_in_and_reopens_only_successful_run_statements() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "query");
    let baseline = host.storage();
    let configure = "Configure query history…";
    let enable = "Keep recent queries on this device…";
    let clear = "Clear saved history…";
    let disable = "Turn off and clear saved history…";
    let old_sql = "SELECT 'before opting in'";
    let recent_sql = "SELECT 'second successful statement'";
    let parameterized_sql = " \tSELECT {{customer}} AS lookup\r\n";
    let param = json!({"required_parameters":["customer"]});
    let grid = json!({"grid":grid("display-only result value")});
    let fixture = |operation: &str, response: &Value| {
        host.process_once(PROGRAM, &[operation], ProcessFixture::ok(response.to_string().into_bytes()));
    };
    let run = |sql| {
        fixture("query", &grid);
        edit_active_query(&host, sql);
        click(&host, "run");
    };
    let reopen = || {
        host.reload::<DatabaseManager>().unwrap();
        host.answer_pick(&[0]);
        click(&host, "saved-profiles");
        click(&host, "query");
    };

    run(old_sql);
    assert_eq!(host.storage(), baseline);
    let menu = query_action_labels(&host);
    let index = menu.iter().position(|label| label == configure).unwrap();
    host.answer_pick(&[u32::try_from(index).unwrap()]).answer_pick(&[0]).answer_pick(&[0]);
    click(&host, "query-actions");
    assert_eq!(host.storage(), baseline);
    choose_query_history_setting(&host, enable, 1);
    assert_ne!(host.storage(), baseline);
    assert_eq!(recent_query_labels(&host), [old_sql]);

    let run_with_parameter = || {
        fixture("query", &param);
        fixture("query", &grid);
        host.answer_pick(&[1]).answer_input("transient history parameter");
        edit_active_query(&host, parameterized_sql);
        click(&host, "run");
        let request = last_driver_request(&host, "query");
        assert_eq!(request["parameters"]["customer"]["text"], "transient history parameter", "{request} {}", rendered(&host));
    };
    run_with_parameter();
    run(recent_sql);
    run_with_parameter();
    fixture("explain", &json!({"grid":{"columns":["Plan"],"rows":[],"more_rows":false,"hidden_columns":0}}));
    edit_active_query(&host, "SELECT 'plan only statement'");
    click(&host, "explain");
    fixture("query", &json!({"error":"Failed history fixture"}));
    edit_active_query(&host, "SELECT 'failed statement'");
    click(&host, "run");
    assert!(rendered(&host).contains("Failed history fixture"));
    fixture("query", &param);
    host.answer_pick(&[]);
    edit_active_query(&host, "SELECT {{customer}} AS cancelled_statement");
    click(&host, "run");
    assert!(rendered(&host).contains("Query cancelled."));
    assert_eq!(recent_query_labels(&host), [view::label(parameterized_sql), recent_sql.into(), old_sql.into()]);
    let saved = host.storage();
    for bytes in saved.values() {
        let content = String::from_utf8_lossy(bytes);
        for excluded in [old_sql, "transient history parameter", "display-only result value", "plan only statement", "failed statement", "cancelled_statement"]
        {
            assert!(!content.contains(excluded), "{excluded} leaked to durable history");
        }
    }

    reopen();
    assert!(query_action_labels(&host).iter().any(|label| label == "Recent queries…"));
    assert_eq!(recent_query_labels(&host), [view::label(parameterized_sql), recent_sql.into()]);
    let before_select = host.calls().len();
    host.answer_pick(&[0]);
    click(&host, "history");
    assert_eq!(workspace(|workspace| workspace.queries.active().draft.clone()).as_deref(), Some(parameterized_sql));
    assert!(host.calls()[before_select..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::InputBox(_) | Call::SecretGet(_))));
    assert_eq!(host.storage(), saved);

    choose_query_history_setting(&host, clear, 1);
    assert!(recent_query_labels(&host).is_empty());
    reopen();
    assert!(query_action_labels(&host).iter().all(|label| label != "Recent queries…"));
    let clear_sql = "SELECT 'recorded after clearing'";
    run(clear_sql);
    reopen();
    assert_eq!(recent_query_labels(&host), [clear_sql]);

    choose_query_history_setting(&host, disable, 1);
    assert!(recent_query_labels(&host).is_empty());
    run("SELECT 'after disabling'");
    reopen();
    assert!(query_action_labels(&host).iter().all(|label| label != "Recent queries…"));
    assert!(recent_query_labels(&host).is_empty());
}

#[test]
fn persistent_query_history_separates_local_and_ssh_sqlite_at_the_same_path() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "query", json!({"grid":grid("fixture result")}));
    let open = || {
        host.answer_pick(&[0]);
        click(&host, "open-file");
        click(&host, "query");
    };
    let ssh = "a".repeat(64);
    let local_sql = "SELECT 'local history'";
    let remote_sql = "SELECT 'ssh history'";
    open();
    choose_query_history_setting(&host, "Keep recent queries on this device…", 1);
    edit_active_query(&host, local_sql);
    click(&host, "run");
    let local_stored = host.storage();
    let stale = event_path(&host, "configure-query-history");

    host.remote_workspace(Some(&ssh));
    let before = host.calls().len();
    host.view_event(VIEW, json!({"click":{"path":stale}})).unwrap();
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
    assert_eq!(host.storage(), local_stored);

    open();
    assert!(query_action_labels(&host).iter().all(|label| label != "Recent queries…"));
    edit_active_query(&host, "SELECT 'SSH before opt-in'");
    click(&host, "run");
    assert_eq!(host.storage(), local_stored);
    choose_query_history_setting(&host, "Keep recent queries on this device…", 1);
    edit_active_query(&host, remote_sql);
    click(&host, "run");

    for (id, sql) in [(Some(ssh.as_str()), remote_sql), (None, local_sql)] {
        if let Some(id) = id {
            host.remote_workspace(Some(id));
        } else {
            host.local_workspace();
        }
        host.reload::<DatabaseManager>().unwrap();
        open();
        assert_eq!(recent_query_labels(&host), [sql]);
    }
}

#[test]
fn query_timing_and_copied_sql_follow_the_successful_result_in_each_tab() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    let executed = " SELECT {{customer}} AS label\n";
    let explained = "SELECT * FROM orders";
    let copy_executed = "Copy executed SQL";
    let copy_explained = "Copy explained SQL";
    let copy_from_actions = |label| {
        let menu = query_result_action_labels(&host);
        let index = menu.iter().position(|item| item == label).unwrap();
        let before = host.calls().len();
        host.answer_pick(&[u32::try_from(index).unwrap()]);
        click(&host, "query-result-actions");
        assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::InputBox(_) | Call::SecretGet(_))));
    };

    click(&host, "query");
    assert!(query_result_action_labels(&host).iter().all(|label| label != copy_executed && label != copy_explained));
    click(&host, "copy-executed-query");
    assert_eq!(host.clipboard(), None);

    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(br#"{"required_parameters":["customer"]}"#.to_vec()));
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(json!({"grid":grid("timed first result"),"query_elapsed_ms":37}).to_string().into_bytes()));
    host.answer_pick(&[1]).answer_input("transient parameter value");
    edit_active_query(&host, executed);
    click(&host, "run");
    assert_eq!(last_driver_request(&host, "query")["parameters"]["customer"]["text"], "transient parameter value");
    assert!(rendered(&host).contains("Preview in 37 ms"));

    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(br#"{"error":"Fixture rerun failed","query_elapsed_ms":78}"#.to_vec()));
    edit_active_query(&host, "SELECT 'edited draft'");
    click(&host, "run");
    let output = rendered(&host);
    assert!(output.contains("Fixture rerun failed") && output.contains("timed first result") && output.contains("Preview in 37 ms"));
    assert!(!output.contains("78 ms"));
    copy_from_actions(copy_executed);
    assert_eq!(host.clipboard().as_deref(), Some(executed));

    click(&host, "new-query-tab");
    driver_response(&host, "explain", json!({"grid":grid("timed plan"),"query_elapsed_ms":0}));
    edit_active_query(&host, explained);
    click(&host, "explain");
    let output = rendered(&host);
    assert!(output.contains("Plan in <1 ms") && !output.contains("Preview in 37 ms"), "{output}");
    edit_active_query(&host, "SELECT 'different plan draft'");
    copy_from_actions(copy_explained);
    assert_eq!(host.clipboard().as_deref(), Some(explained));

    driver_response(&host, "query", json!({"grid":grid("legacy untimed result")}));
    click(&host, "run");
    let output = rendered(&host);
    assert!(output.contains("legacy untimed result") && !output.contains("Preview in") && !output.contains("Plan in"), "{output}");

    click(&host, "query-tab-1");
    assert!(rendered(&host).contains("Preview in 37 ms"));
    copy_from_actions(copy_executed);
    assert_eq!(host.clipboard().as_deref(), Some(executed));
}

#[test]
fn displayed_query_csv_uses_the_previous_output_and_skips_database_execution() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "query");
    let executed = "SELECT {{customer}} AS label";
    let edited = "SELECT 'edited draft'";
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(br#"{"required_parameters":["customer"]}"#.to_vec()));
    driver_response(
        &host,
        "query",
        json!({"grid":{
            "columns":["id","amount"],
            "rows":[[{"kind":"text","text":"a,\"b\"\nnext"},{"kind":"text","text":"=SUM(A1)"}],
                    [{"kind":"text","text":"-42"},{"kind":"blob","text":"<BLOB 2 bytes>"}]],
            "more_rows":true,
            "hidden_columns":2
        }}),
    );
    driver_response(&host, "export-query-preview-csv", json!({"transfer":{"rows":2}}));
    host.answer_pick(&[1]).answer_input("transient private value");
    change_text(&host, "sql-input-1-1", executed);
    click(&host, "run");
    assert_eq!(last_driver_request(&host, "query")["parameters"]["customer"]["text"], "transient private value");
    change_text(&host, "sql-input-1-1", edited);
    assert!(rendered(&host).contains("Results from previous statement"));
    click(&host, "csv");
    let csv_text = "\"id\",\"amount\"\r\n\"a,\"\"b\"\"\nnext\",\"'=SUM(A1)\"\r\n\"-42\",\"<BLOB 2 bytes>\"";
    assert_eq!(host.clipboard().as_deref(), Some(csv_text));
    let scope = connection_scope(&host);
    let menu = query_result_action_labels(&host);
    assert!(menu.iter().any(|label| label == "Export query results to CSV…"));
    let export = u32::try_from(menu.iter().position(|label| label == "Save displayed output as CSV…").unwrap()).unwrap();

    let before = host.calls().len();
    host.answer_pick(&[export]).dismiss_input();
    click(&host, "query-result-actions");
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::InputBox(options) if options.value.as_deref() == Some("query-preview.csv"))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::SecretGet(_))));

    let before = host.calls().len();
    host.answer_pick(&[export]).answer_input("reports/displayed.csv");
    click(&host, "query-result-actions");
    let request = last_driver_request(&host, "export-query-preview-csv");
    assert_eq!(request["preview_csv"], json!({"text":csv_text,"rows":2}));
    assert_eq!(request["transfer"], json!({"path":"reports/displayed.csv"}));
    for field in ["source", "sql", "parameters", "object"] {
        assert!(request.get(field).is_none(), "{field} was included in the displayed CSV request");
    }
    let calls = host.calls();
    assert_eq!(calls[before..].iter().filter(|call| matches!(call, Call::QuickPick { .. })).count(), 1);
    assert_eq!(calls[before..].iter().filter(|call| matches!(call, Call::InputBox(_))).count(), 1);
    assert_eq!(calls[before..].iter().filter(|call| matches!(call, Call::Spawn(_))).count(), 1);
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::SecretGet(_) | Call::WriteClipboard(_))));
    assert_eq!(connection_scope(&host), scope);
    let output = rendered(&host);
    assert!(
        output.contains("Saved 2 displayed rows to reports/displayed.csv.") && output.contains("Results from previous statement") && output.contains(edited)
    );
    assert_eq!(host.clipboard().as_deref(), Some(csv_text));
}

#[test]
fn displayed_query_csv_requires_an_active_result_and_can_save_explain_headers() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    let action = "Save displayed output as CSV…";
    let assert_inert = || {
        let before = host.calls().len();
        click(&host, "export-query-preview-csv");
        assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
    };
    click(&host, "query");
    assert!(!query_result_action_labels(&host).iter().any(|label| label == action));
    assert_inert();

    driver_response(&host, "explain", json!({"grid":{"columns":["Plan"],"rows":[],"more_rows":false,"hidden_columns":0}}));
    driver_response(&host, "export-query-preview-csv", json!({"transfer":{"rows":0}}));
    change_text(&host, "sql-input-1-1", "SELECT * FROM orders");
    click(&host, "explain");
    assert!(rendered(&host).contains("Estimated query plan"));
    let menu = query_result_action_labels(&host);
    assert!(menu.iter().all(|label| !label.starts_with("Export query results")));
    let export = u32::try_from(menu.iter().position(|label| label == action).unwrap()).unwrap();
    host.answer_pick(&[export]).answer_input("plan.csv");
    click(&host, "query-result-actions");
    let request = last_driver_request(&host, "export-query-preview-csv");
    assert_eq!(request["preview_csv"], json!({"text":"\"Plan\"","rows":0}));
    assert!(rendered(&host).contains("Saved 0 displayed rows to plan.csv."));

    host.workspace_folders(&[]);
    assert!(!query_result_action_labels(&host).iter().any(|label| label == action));
    assert_inert();
    host.workspace_folders(&["file:///work"]);
    click(&host, "new-query-tab");
    assert!(!query_result_action_labels(&host).iter().any(|label| label == action));
    assert_inert();
}

fn query_result_grid_path(host: &MockHost) -> Vec<String> {
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    event_path(host, &format!("grid-{epoch}"))
}

fn select_query_result_rows(host: &MockHost, path: &[String], rows: &[&str]) {
    host.view_event(VIEW, json!({"select":{"path":path,"rows":rows}})).unwrap();
}

fn assert_query_selection_actions_are_inert(host: &MockHost) {
    let before = host.calls().len();
    click(host, "copy-selected-query-rows");
    click(host, "save-selected-query-rows");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_) | Call::WriteClipboard(_))));
}

fn query_result_filter_key() -> String {
    workspace(|workspace| format!("query-result-filter-{}-{}", workspace.generation, workspace.queries.active().id)).unwrap()
}

#[test]
fn query_preview_columns_scope_filter_sort_inspection_and_displayed_exports() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let sql = "SELECT * FROM orders";
    let make_row = |values: [&str; 4]| values.map(|text| json!({"kind":"text","text":text}));
    driver_response(
        &host,
        "query",
        json!({"grid":{
            "columns":["same","internal","same","score"],
            "rows":[make_row(["private first","hidden sentinel","second alpha","10"]),make_row(["private second","also hidden","second beta","2"])],
            "more_rows":false,"hidden_columns":0
        }}),
    );
    edit_active_query(&host, sql);
    click(&host, "run");
    let before = spawn_count(&host);
    host.answer_pick(&[3]);
    click(&host, "sort-query-preview");
    assert!(rendered(&host).contains("Sorted by internal"));
    let original_path = query_result_grid_path(&host);
    select_query_result_rows(&host, &original_path, &["0"]);
    click(&host, "inspect-query-row");
    assert!(rendered(&host).contains("close-query-inspection"));

    let before_picker = host.calls().len();
    host.answer_pick(&[3, 2, 2]);
    click(&host, "choose-query-columns");
    let calls = host.calls();
    let items = calls[before_picker..]
        .iter()
        .find_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref() == Some("Choose query preview columns") && options.many => Some(items),
            _ => None,
        })
        .unwrap();
    assert!(items.iter().map(|item| item.label.as_str()).eq(["same", "internal", "same", "score"]));
    assert!(items.iter().all(|item| item.picked));
    assert!(items.iter().map(|item| item.detail.as_deref()).eq([Some("Column 1"), Some("Column 2"), Some("Column 3"), Some("Column 4")]));
    let path = query_result_grid_path(&host);
    assert_ne!(path, original_path);
    let output = rendered(&host);
    assert!(output.contains(r#""columns":["same","score"]"#) && output.contains("Showing 2 of 4 columns."));
    for hidden in ["private first", "hidden sentinel", "Sorted by internal", "close-query-inspection"] {
        assert!(!output.contains(hidden), "{hidden} remained visible");
    }
    select_query_result_rows(&host, &original_path, &["0"]);
    assert_query_selection_actions_are_inert(&host);

    change_text(&host, &query_result_filter_key(), "hidden sentinel");
    assert!(rendered(&host).contains("No preview rows match this filter."));
    change_text(&host, &query_result_filter_key(), "second");
    assert!(rendered(&host).contains("second alpha") && rendered(&host).contains("second beta"));
    assert_eq!(
        connection_landing_menu(&host, "sort-query-preview", "Sort preview rows"),
        ["Original result order", "same · Ascending", "same · Descending", "score · Ascending", "score · Descending"]
    );
    host.answer_pick(&[3]);
    click(&host, "sort-query-preview");
    select_query_result_rows(&host, &query_result_grid_path(&host), &["0"]);
    click(&host, "inspect-query-row");
    assert_eq!(connection_landing_menu(&host, "inspect-query-cell-column", "Choose a result column"), ["same", "score"]);
    click(&host, "copy-query-cell");
    assert_eq!(host.clipboard().as_deref(), Some("second alpha"));
    click(&host, "close-query-inspection");
    let displayed = "\"same\",\"score\"\r\n\"second beta\",\"2\"\r\n\"second alpha\",\"10\"";
    let selected = "\"same\",\"score\"\r\n\"second alpha\",\"10\"";
    click(&host, "copy-selected-query-rows");
    assert_eq!(host.clipboard().as_deref(), Some(selected));
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(displayed));
    assert_eq!(spawn_count(&host), before);

    driver_response(&host, "export-query-preview-csv", json!({"transfer":{"rows":2}}));
    host.answer_input("visible-preview.csv");
    click(&host, "export-query-preview-csv");
    let export = last_driver_request(&host, "export-query-preview-csv");
    assert_eq!(export["preview_csv"], json!({"text":displayed,"rows":2}));
    host.process_once(PROGRAM, &["export-query-preview-csv"], ProcessFixture::ok(br#"{"transfer":{"rows":1}}"#.to_vec()));
    host.answer_input("visible-selection.csv");
    click(&host, "save-selected-query-rows");
    let export = last_driver_request(&host, "export-query-preview-csv");
    assert_eq!(export["preview_csv"], json!({"text":selected,"rows":1}));

    for (operation, path) in [("export-query-csv", "whole.csv"), ("export-query-jsonl", "whole.jsonl")] {
        driver_response(&host, operation, json!({"transfer":{"rows":2}}));
        host.answer_pick(&[1]).answer_input(path);
        click(&host, operation);
        let export = last_driver_request(&host, operation);
        assert_eq!(export["sql"], sql);
        assert_eq!(export["transfer"], json!({"path":path}));
        assert!(export.get("preview_csv").is_none() && export.get("filters").is_none() && export.get("sorts").is_none());
    }
}

#[test]
fn query_preview_columns_survive_tab_switches_and_reset_after_successful_results() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let choose = |indices| {
        host.answer_pick(indices);
        click(&host, "choose-query-columns");
    };
    let original_columns = r#""columns":["id","amount"]"#;
    let projected_columns = r#""columns":["amount"]"#;
    driver_response(&host, "query", json!({"grid":grid("first result")}));
    driver_response(&host, "explain", json!({"grid":grid("plan result")}));
    edit_active_query(&host, "SELECT * FROM orders");
    click(&host, "run");
    choose(&[1]);
    let path = query_result_grid_path(&host);
    let before_picker = host.calls().len();
    choose(&[]);
    assert!(host.calls()[before_picker..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Choose query preview columns") && items.iter().map(|item| item.picked).eq([false, true]))));
    select_query_result_rows(&host, &path, &["0"]);
    click(&host, "inspect-query-row");
    for unchanged in [&[][..], &[99][..], &[0, 99][..], &[1][..]] {
        choose(unchanged);
        let output = rendered(&host);
        assert!(output.contains(projected_columns) && output.contains("close-query-inspection"), "{output}");
        assert_eq!(query_result_grid_path(&host), path);
    }
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(br#"{"error":"Projection rerun failed"}"#.to_vec()));
    click(&host, "run");
    assert!(rendered(&host).contains(projected_columns));

    click(&host, "new-query-tab");
    edit_active_query(&host, "SELECT 2");
    click(&host, "explain");
    assert!(rendered(&host).contains(original_columns));
    choose(&[0]);
    assert!(rendered(&host).contains(r#""columns":["id"]"#));
    click(&host, "query-tab-1");
    assert!(rendered(&host).contains(projected_columns));
    click(&host, "reset-query-columns");
    assert!(rendered(&host).contains(original_columns));
    choose(&[1]);
    click(&host, "run");
    assert!(rendered(&host).contains(original_columns));
    click(&host, "query-tab-2");
    assert!(rendered(&host).contains(r#""columns":["id"]"#));
    click(&host, "explain");
    assert!(rendered(&host).contains(original_columns));
}

#[test]
fn query_preview_filter_changes_visible_rows_and_csv_without_rerunning_the_query() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let statement = "SELECT id, amount FROM orders";
    edit_active_query(&host, statement);
    driver_response(
        &host,
        "query",
        json!({"grid":{
            "columns":["id","amount"],
            "rows":[[{"kind":"text","text":"1"},{"kind":"text","text":"ÖZET_%[0] first"}],
                    [{"kind":"text","text":"2"},{"kind":"text","text":"ÖZET_x[0] decoy"}],
                    [{"kind":"text","text":"3"},{"kind":"text","text":"prefix özet_%[0] second"}],
                    [{"kind":"text","text":"4"},{"kind":"null","text":""}]],
            "more_rows":true,"hidden_columns":0
        }}),
    );
    click(&host, "run");
    let field = query_result_filter_key();
    let previous_grid = query_result_grid_path(&host);
    assert!(!rendered(&host).contains(&field));
    click(&host, "toggle-query-result-search");
    assert!(rendered(&host).contains("Find rows") && rendered(&host).contains(&field));
    select_query_result_rows(&host, &previous_grid, &["0"]);
    let before = spawn_count(&host);
    change_text(&host, &field, "öZET_%[0]");
    assert_eq!(spawn_count(&host), before);
    let filtered_grid = query_result_grid_path(&host);
    assert_ne!(filtered_grid, previous_grid);
    let output = rendered(&host);
    assert!(output.contains("ÖZET_%[0] first") && output.contains("prefix özet_%[0] second"), "{output}");
    assert!(!output.contains("ÖZET_x[0] decoy") && !output.contains(r#""key":"1""#), "{output}");
    assert!(output.contains(r#""key":"0""#) && output.contains(r#""key":"2""#), "{output}");
    assert_query_selection_actions_are_inert(&host);

    select_query_result_rows(&host, &previous_grid, &["0"]);
    assert_query_selection_actions_are_inert(&host);
    select_query_result_rows(&host, &filtered_grid, &["1", "3", "999"]);
    assert_query_selection_actions_are_inert(&host);
    select_query_result_rows(&host, &filtered_grid, &["2", "1", "2"]);
    click(&host, "copy-selected-query-rows");
    let selected = "\"id\",\"amount\"\r\n\"3\",\"prefix özet_%[0] second\"";
    assert_eq!(host.clipboard().as_deref(), Some(selected));
    let displayed = "\"id\",\"amount\"\r\n\"1\",\"ÖZET_%[0] first\"\r\n\"3\",\"prefix özet_%[0] second\"";
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(displayed));
    assert_eq!(spawn_count(&host), before);

    driver_response(&host, "export-query-preview-csv", json!({"transfer":{"rows":2}}));
    host.answer_input("filtered-preview.csv");
    click(&host, "export-query-preview-csv");
    let cached_export = last_driver_request(&host, "export-query-preview-csv");
    assert_eq!(cached_export["preview_csv"], json!({"text":displayed,"rows":2}));
    assert_eq!(cached_export["transfer"]["path"], "filtered-preview.csv");

    driver_response(&host, "export-query-csv", json!({"transfer":{"rows":201}}));
    host.answer_pick(&[1]).answer_input("whole-query.csv");
    click(&host, "export-query-csv");
    let full_export = last_driver_request(&host, "export-query-csv");
    assert_eq!(full_export["sql"], statement);
    assert_eq!(full_export["transfer"]["path"], "whole-query.csv");
    for field in ["preview_csv", "filters", "row"] {
        assert!(full_export.get(field).is_none(), "the whole-query export included {field}");
    }
    let before = spawn_count(&host);
    submit_text(&host, &field, "nUlL");
    let output = rendered(&host);
    assert!(output.contains(r#""key":"3""#) && output.contains(r#""text":"NULL""#), "{output}");
    assert!(!output.contains("ÖZET_%[0] first"));
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some("\"id\",\"amount\"\r\n\"4\",\"\""));
    assert_eq!(spawn_count(&host), before);
}

#[test]
fn query_preview_filter_is_per_tab_and_remains_after_rerunning() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let run_result = |operation: &str, button: &str, sql: &str, first: &str, second: &str| {
        let response = json!({"grid":{
            "columns":["month"],"rows":[[{"kind":"text","text":first}],[{"kind":"text","text":second}]],
            "more_rows":false,"hidden_columns":0
        }});
        host.process_once(PROGRAM, &[operation], ProcessFixture::ok(response.to_string().into_bytes()));
        edit_active_query(&host, sql);
        click(&host, button);
    };
    run_result("query", "run", "SELECT 'first query'", "January first", "February first");
    let first_filter = query_result_filter_key();
    change_text(&host, &first_filter, "JAN");
    let output = rendered(&host);
    assert!(output.contains("January first") && !output.contains("February first"), "{output}");

    click(&host, "new-query-tab");
    run_result("explain", "explain", "SELECT 'second query'", "January plan", "February plan");
    let second_filter = query_result_filter_key();
    assert_ne!(first_filter, second_filter);
    let output = rendered(&host);
    assert!(output.contains("January plan") && output.contains("February plan"), "{output}");
    let before = spawn_count(&host);
    submit_text(&host, &second_filter, "FEB");
    change_text(&host, &first_filter, "irrelevant stale filter");
    submit_text(&host, &first_filter, "irrelevant stale submit");
    let output = rendered(&host);
    assert!(output.contains("February plan") && !output.contains("January plan"), "{output}");
    click(&host, "query-tab-1");
    let output = rendered(&host);
    assert!(output.contains("January first") && !output.contains("February first"), "{output}");
    assert_eq!(query_result_filter_key(), first_filter);
    assert_eq!(spawn_count(&host), before);

    run_result("query", "run", "SELECT 'changed first query'", "January rerun", "March rerun");
    let output = rendered(&host);
    assert!(output.contains("January rerun") && !output.contains("March rerun"), "{output}");
    assert_eq!(last_driver_request(&host, "query")["sql"], "SELECT 'changed first query'");
    assert_eq!(spawn_count(&host), before + 1);
    click(&host, "query-tab-2");
    let output = rendered(&host);
    assert!(output.contains("February plan") && !output.contains("January plan"), "{output}");
    assert_eq!(query_result_filter_key(), second_filter);
    assert_eq!(spawn_count(&host), before + 1);
}

#[test]
fn query_preview_sort_preserves_row_identity_and_orders_the_visible_csv() {
    fn rows_for_grid<'a>(node: &'a Value, key: &str) -> Option<&'a [Value]> {
        let children = node["children"].as_array()?;
        if node["key"] == key && node.pointer("/element/table").is_some() {
            return Some(children);
        }
        children.iter().find_map(|child| rows_for_grid(child, key))
    }

    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let statement = "SELECT id, score, bucket FROM orders";
    let result = json!({"grid":{
        "columns":["id","score","bucket"],
        "rows":[[{"kind":"text","text":"30"},{"kind":"text","text":"10"},{"kind":"text","text":"keep first"}],
                [{"kind":"text","text":"10"},{"kind":"text","text":"2"},{"kind":"text","text":"omit"}],
                [{"kind":"text","text":"20"},{"kind":"text","text":"2"},{"kind":"text","text":"keep tie"}],
                [{"kind":"text","text":"40"},{"kind":"null","text":""},{"kind":"text","text":"keep null"}]],
        "more_rows":true,"hidden_columns":0
    }});
    driver_response(&host, "query", result.clone());
    driver_response(&host, "explain", result);
    edit_active_query(&host, statement);
    click(&host, "run");
    assert!(query_result_action_labels(&host).iter().any(|label| label == "Sort preview…"));
    let path = query_result_grid_path(&host);
    select_query_result_rows(&host, &path, &["0", "2"]);
    let before = spawn_count(&host);
    assert_eq!(
        connection_landing_menu(&host, "sort-query-preview", "Sort preview rows"),
        ["Original result order", "id · Ascending", "id · Descending", "score · Ascending", "score · Descending", "bucket · Ascending", "bucket · Descending"]
    );
    let sort = |index| {
        host.answer_pick(&[index]);
        click(&host, "sort-query-preview");
    };
    let header = "\"id\",\"score\",\"bucket\"";
    let first = "\"30\",\"10\",\"keep first\"";
    let second = "\"10\",\"2\",\"omit\"";
    let third = "\"20\",\"2\",\"keep tie\"";
    let fourth = "\"40\",\"\",\"keep null\"";
    let original = [header, first, second, third, fourth].join("\r\n");
    let ascending = [header, second, third, first, fourth].join("\r\n");
    let selected = [header, third, first].join("\r\n");
    sort(3);
    let view = host.render(VIEW).unwrap();
    let sorted_path = query_result_grid_path(&host);
    let rendered_rows = rows_for_grid(&view, sorted_path.last().unwrap()).unwrap();
    assert!(rendered_rows.iter().map(|row| row["key"].as_str().unwrap()).eq(["1", "2", "0", "3"]));
    assert!(view.to_string().contains("Sorted by score · Ascending"));

    host.answer_pick(&[]);
    click(&host, "sort-query-preview");
    assert!(rendered(&host).contains("Sorted by score · Ascending"));
    click(&host, "copy-selected-query-rows");
    assert_eq!(host.clipboard().as_deref(), Some(selected.as_str()), "the pre-sort selection is preserved");
    select_query_result_rows(&host, &query_result_grid_path(&host), &["0"]);
    click(&host, "copy-selected-query-rows");
    assert_eq!(host.clipboard(), Some([header, first].join("\r\n")), "row key 0 still refers to the first physical row");
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(ascending.as_str()));
    sort(4);
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(original.as_str()), "descending keeps original tie order and leaves NULL last");
    sort(0);
    assert!(!rendered(&host).contains("Sorted by score"));
    sort(3);
    select_query_result_rows(&host, &query_result_grid_path(&host), &["2", "0"]);
    assert_eq!(spawn_count(&host), before);

    host.process_once(PROGRAM, &["export-query-preview-csv"], ProcessFixture::ok(br#"{"transfer":{"rows":2}}"#.to_vec()));
    driver_response(&host, "export-query-preview-csv", json!({"transfer":{"rows":3}}));
    host.answer_input("sorted-selection.csv");
    click(&host, "save-selected-query-rows");
    assert_eq!(last_driver_request(&host, "export-query-preview-csv")["preview_csv"], json!({"text":selected,"rows":2}));

    let filtered = [header, third, first, fourth].join("\r\n");
    let field = query_result_filter_key();
    change_text(&host, &field, "KEEP");
    assert_eq!(spawn_count(&host), before + 1);
    host.answer_input("sorted-filtered-preview.csv");
    click(&host, "export-query-preview-csv");
    assert_eq!(last_driver_request(&host, "export-query-preview-csv")["preview_csv"], json!({"text":filtered,"rows":3}));
    change_text(&host, &field, "");
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(ascending.as_str()), "clearing the filter keeps the selected sort");

    driver_response(&host, "export-query-csv", json!({"transfer":{"rows":201}}));
    host.answer_pick(&[1]).answer_input("whole-query.csv");
    click(&host, "export-query-csv");
    let full_export = last_driver_request(&host, "export-query-csv");
    assert_eq!(full_export["sql"], statement);
    assert_eq!(full_export["transfer"]["path"], "whole-query.csv");
    for field in ["preview_csv", "sorts", "filters"] {
        assert!(full_export.get(field).is_none(), "the full query request included {field}");
    }
    assert_eq!(spawn_count(&host), before + 3);

    click(&host, "new-query-tab");
    edit_active_query(&host, "SELECT 'other tab'");
    click(&host, "explain");
    assert!(!query_result_action_labels(&host).iter().any(|label| label == "Sort preview…"), "Explain has no preview sort");
    let before = host.calls().len();
    click(&host, "sort-query-preview");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    click(&host, "query-tab-1");
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(ascending.as_str()), "returning to the tab preserves its sort");
    click(&host, "run");
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(original.as_str()), "a new successful run starts with the driver's order");

    let one_row = json!({"grid":grid("single result")});
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(one_row.to_string().into_bytes()));
    click(&host, "run");
    assert!(!query_result_action_labels(&host).iter().any(|label| label == "Sort preview…"), "one row has no preview sort");
    assert!(connection_landing_menu(&host, "sort-query-preview", "Sort preview rows").is_empty());
}

#[test]
fn query_preview_sort_keys_compose_and_keep_existing_selection() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let text = |text: &str| json!({"kind":"text","text":text});
    let number = |value: Option<&str>| value.map_or_else(|| json!({"kind":"null","text":""}), text);
    let rows = [("11", "A", Some("2")), ("22", "b", Some("10")), ("33", "a", Some("10")), ("44", "b", Some("2")), ("55", "A", None), ("66", "a", Some("2"))]
        .map(|(id, bucket, score)| [text(id), text(bucket), number(score)]);
    driver_response(&host, "query", json!({"grid":{"columns":["id","bucket","score"],"rows":rows,"more_rows":false,"hidden_columns":0}}));
    edit_active_query(&host, "SELECT id, bucket, score FROM orders");
    click(&host, "run");
    let before = spawn_count(&host);

    let select_sort = |label| connection_landing_action(&connection_landing_menu(&host, "sort-query-preview", "Sort preview rows"), label);
    let choose = |label| {
        host.answer_pick(&[select_sort(label)]);
        click(&host, "sort-query-preview");
    };
    let copied_ids = |action| {
        click(&host, action);
        host.clipboard().unwrap().lines().skip(1).map(|line| line.split(',').next().unwrap().trim_matches('"').to_owned()).collect::<Vec<_>>()
    };
    select_query_result_rows(&host, &query_result_grid_path(&host), &["0", "2", "3"]);
    choose("bucket · Ascending");
    let add = select_sort("Add sort key…");
    host.answer_pick(&[add]).answer_pick(&[]);
    click(&host, "sort-query-preview");
    assert_eq!(copied_ids("csv"), ["11", "33", "55", "66", "22", "44"], "cancelling preserves the first key");
    host.answer_pick(&[add]).answer_pick(&[3]);
    click(&host, "sort-query-preview");
    assert_eq!(copied_ids("csv"), ["33", "11", "66", "55", "22", "44"]);
    assert_eq!(copied_ids("copy-selected-query-rows"), ["33", "11", "44"]);
    let output = rendered(&host);
    assert!(output.contains("Sorted by bucket · Ascending, score · Descending"));

    let manage = select_sort("Manage sort keys…");
    host.answer_pick(&[manage]).answer_pick(&[1]).answer_pick(&[0]).answer_pick(&[2]);
    click(&host, "sort-query-preview");
    assert_eq!(copied_ids("csv"), ["11", "66", "33", "55", "44", "22"], "the secondary direction can change independently");
    host.answer_pick(&[manage]).answer_pick(&[1]).answer_pick(&[0]).answer_pick(&[3]);
    click(&host, "sort-query-preview");
    host.answer_pick(&[manage]).answer_pick(&[1]).answer_pick(&[1]);
    click(&host, "sort-query-preview");
    assert_eq!(copied_ids("csv"), ["33", "22", "11", "66", "44", "55"], "moving a key changes its precedence");
    assert_eq!(copied_ids("copy-selected-query-rows"), ["33", "11", "44"]);
    change_text(&host, &query_result_filter_key(), "b");
    assert_eq!(copied_ids("csv"), ["22", "44"]);
    change_text(&host, &query_result_filter_key(), "");

    host.answer_pick(&[0, 2]);
    click(&host, "choose-query-columns");
    assert_eq!(copied_ids("csv"), ["22", "33", "11", "44", "66", "55"], "hiding a column removes only its sort key");
    assert!(rendered(&host).contains("Sorted by score · Descending"));
    click(&host, "reset-query-columns");
    choose("Original result order");
    assert_eq!(copied_ids("csv"), ["11", "22", "33", "44", "55", "66"]);
    choose("bucket · Ascending");
    host.answer_pick(&[select_sort("Add sort key…")]).answer_pick(&[3]);
    click(&host, "sort-query-preview");
    host.answer_pick(&[select_sort("Manage sort keys…")]).answer_pick(&[1]).answer_pick(&[2]);
    click(&host, "sort-query-preview");
    assert_eq!(copied_ids("csv"), ["11", "33", "55", "66", "22", "44"], "removing a key keeps the primary order");
    assert_eq!(spawn_count(&host), before, "sorting and filtering a preview never re-run its SQL");
}

#[test]
fn query_workspace_groups_actions_and_releases_result_space_when_find_closes() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let editor = rendered(&host);
    for key in ["explain", "saved-queries", "sql-file-actions", "query-tab-actions", "columns", "indexes", "compare-actions"] {
        assert!(!editor.contains(&format!(r#""key":"{key}""#)), "{key} should be in a menu");
    }
    let query_menu = query_action_labels(&host);
    for expected in ["Explain plan", "Saved queries…", "SQL files…", "Tab actions…"] {
        assert!(query_menu.iter().any(|label| label == expected), "{query_menu:?}");
    }
    assert!(connection_landing_menu(&host, "schema-actions", "Schema").iter().any(|label| label == "Compare…"));

    let rows = json!({"grid":{"columns":["id","note"],"rows":[
        [{"kind":"text","text":"1"},{"kind":"text","text":"keep"}],
        [{"kind":"text","text":"2"},{"kind":"text","text":"other"}]
    ],"more_rows":false,"hidden_columns":0}});
    driver_response(&host, "query", rows);
    edit_active_query(&host, "SELECT id, note FROM orders");
    click(&host, "run");
    let field = query_result_filter_key();
    let result = rendered(&host);
    assert!(result.contains("query-result-actions") && result.contains("toggle-query-result-search"));
    assert!(!result.contains(&field) && !result.contains("query-selection-actions"));
    let result_menu = query_result_action_labels(&host);
    for expected in ["Filter columns…", "Sort preview…", "Choose columns…", "Save displayed output as CSV…"] {
        assert!(result_menu.iter().any(|label| label == expected), "{result_menu:?}");
    }
    assert!(query_action_labels(&host).iter().all(|label| !label.contains("as CSV")));
    let before = spawn_count(&host);
    let original = query_result_grid_path(&host);
    click(&host, "toggle-query-result-search");
    assert_eq!(query_result_grid_path(&host), original);
    change_text(&host, &field, "keep");
    select_query_result_rows(&host, &query_result_grid_path(&host), &["0"]);
    assert!(rendered(&host).contains("1 selected"));
    click(&host, "toggle-query-result-search");
    let result = rendered(&host);
    assert!(result.contains("2 rows returned") && !result.contains(&field) && !result.contains("query-selection-actions"), "{result}");
    assert_eq!(spawn_count(&host), before);
}

#[test]
fn query_result_focus_retains_the_latest_draft_and_preview_and_rejects_stale_editor_events() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    assert!(!rendered(&host).contains("toggle-query-editor"));
    click(&host, "toggle-query-editor");
    assert!(rendered(&host).contains("sql-input-1-1"));

    driver_response(
        &host,
        "query",
        json!({"grid":{"columns":["id"],"rows":[[{"kind":"text","text":"1"}],[{"kind":"text","text":"2"}]],"more_rows":false,"hidden_columns":0}}),
    );
    edit_active_query(&host, "SELECT id FROM orders");
    click(&host, "run");
    let original_editor = "sql-input-1-1";
    let edited = "SELECT id FROM orders ORDER BY id DESC";
    change_text(&host, original_editor, edited);
    change_text(&host, &query_result_filter_key(), "2");
    let path = query_result_grid_path(&host);
    select_query_result_rows(&host, &path, &["1"]);
    let before = spawn_count(&host);

    status("Preview copied.");
    click(&host, "toggle-query-editor");
    let view = rendered(&host);
    assert!(
        view.contains("Show SQL editor") && view.contains("Matched 1 of 2 preview rows") && view.contains("1 selected") && view.contains("Preview copied."),
        "{view}"
    );
    assert!(!view.contains("code-input") && !view.contains("\"key\":\"run\""), "{view}");
    assert_eq!(query_result_grid_path(&host), path);
    click(&host, "copy-selected-query-rows");
    assert_eq!(host.clipboard().as_deref(), Some("\"id\"\r\n\"2\""));
    change_text(&host, original_editor, "SELECT 'stale change'");
    submit_text(&host, original_editor, "SELECT 'stale submit'");
    click(&host, "run");
    assert_eq!(spawn_count(&host), before);
    assert!(!query_action_labels(&host).iter().any(|item| item == "Format SQL draft"));

    click(&host, "new-query-tab");
    assert!(rendered(&host).contains("sql-input-1-2"));
    click(&host, "query-tab-1");
    assert!(rendered(&host).contains("Show SQL editor"));
    click(&host, "toggle-query-editor");
    let key = workspace(|workspace| workspace.queries.active().editor_key(workspace.generation)).unwrap();
    assert_ne!(key, original_editor);
    let view = rendered(&host);
    assert!(view.contains("Focus results") && view.contains(&key) && view.contains(edited), "{view}");
    change_text(&host, original_editor, "SELECT 'stale after restore'");
    submit_text(&host, original_editor, "SELECT 'stale after restore'");
    assert_eq!(spawn_count(&host), before);
    assert!(rendered(&host).contains(edited) && !rendered(&host).contains("stale after restore"));
    change_text(&host, &key, "SELECT 5");
    click(&host, "run");
    assert_eq!(last_driver_request(&host, "query")["sql"], "SELECT 5");
}

#[test]
fn query_preview_column_filters_use_physical_columns_and_compose_with_search_and_sort() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let text = |value: &str| json!({"kind":"text","text":value});
    let value_null = json!({"kind":"null","text":""});
    let rows = [
        [text("11"), text("hold"), text("paid"), text("100")],
        [text("22"), text("paid"), text("PAID"), text("100.00000000000000001")],
        [text("33"), text("paid"), text("void"), text("500")],
        [text("44"), text("void"), text("paid"), text("110")],
        [text("55"), text("paid"), value_null, text("900")],
        [text("66"), text("void"), text("paid"), json!({"kind":"truncated","text":"130…"})],
    ];
    driver_response(&host, "query", json!({"grid":{"columns":["id","status","status","amount"],"rows":rows,"more_rows":false,"hidden_columns":0}}));
    driver_response(&host, "explain", json!({"grid":grid("plan preview")}));
    edit_active_query(&host, "SELECT id, a.status, b.status, amount FROM orders");
    click(&host, "run");
    let before = spawn_count(&host);
    let path = query_result_grid_path(&host);
    select_query_result_rows(&host, &path, &["2"]);

    host.answer_pick(&[2]).answer_pick(&[1]).answer_input("Paid");
    click(&host, "filter-query-preview");
    assert_ne!(query_result_grid_path(&host), path);
    select_query_result_rows(&host, &path, &["2"]);
    assert_query_selection_actions_are_inert(&host);
    let copied_ids = || {
        click(&host, "csv");
        host.clipboard().unwrap().lines().skip(1).map(|line| line.split(',').next().unwrap().trim_matches('"').to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(copied_ids(), ["11", "22", "44", "66"]);

    host.answer_pick(&[0]).answer_pick(&[3]).answer_pick(&[3]).answer_input("not a number");
    click(&host, "filter-query-preview");
    assert_eq!(copied_ids(), ["11", "22", "44", "66"], "an invalid number leaves the previous conditions active");
    host.answer_pick(&[0]).answer_pick(&[3]).answer_pick(&[3]).answer_input("100");
    click(&host, "filter-query-preview");
    assert!(rendered(&host).contains("Matched 2 of 6 preview rows"));
    assert_eq!(copied_ids(), ["22", "44"]);

    host.answer_pick(&[8]);
    click(&host, "sort-query-preview");
    assert_eq!(copied_ids(), ["44", "22"]);
    change_text(&host, &query_result_filter_key(), "void");
    assert_eq!(copied_ids(), ["44"]);
    change_text(&host, &query_result_filter_key(), "missing");
    assert!(rendered(&host).contains("No preview rows match this filter."));
    change_text(&host, &query_result_filter_key(), "");
    assert_eq!(copied_ids(), ["44", "22"]);

    host.answer_pick(&[0, 3]);
    click(&host, "choose-query-columns");
    assert_eq!(copied_ids(), ["55", "33", "44", "22"], "hiding a column drops only its condition");
    click(&host, "reset-query-columns");
    assert_eq!(copied_ids(), ["55", "33", "44", "22"]);
    host.answer_pick(&[3]);
    click(&host, "filter-query-preview");
    assert_eq!(copied_ids(), ["55", "33", "66", "44", "22", "11"]);
    host.answer_pick(&[2]).answer_pick(&[7]);
    click(&host, "filter-query-preview");
    assert_eq!(copied_ids(), ["55"]);
    host.answer_pick(&[1]).answer_pick(&[0]).answer_pick(&[2]).answer_pick(&[8]);
    click(&host, "filter-query-preview");
    assert_eq!(copied_ids(), ["33", "66", "44", "22", "11"]);
    host.answer_pick(&[2]).answer_pick(&[0]);
    click(&host, "filter-query-preview");
    assert_eq!(copied_ids(), ["55", "33", "66", "44", "22", "11"]);
    assert_eq!(spawn_count(&host), before);

    click(&host, "explain");
    assert!(!rendered(&host).contains("filter-query-preview"));
}

#[test]
fn query_cell_inspection_copies_exact_cached_values_by_column_position() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    let multiline = " first line\r\nsecond line\n";
    let clipped = "cached prefix…";
    let blob = "<BLOB 27 bytes>";
    driver_response(
        &host,
        "query",
        json!({"grid":{
            "columns":["same","same","preview","binary","missing"],
            "rows":[[{"kind":"text","text":multiline},{"kind":"text","text":""},{"kind":"truncated","text":clipped},
                     {"kind":"blob","text":blob},{"kind":"null","text":""}],
                    [{"kind":"text","text":"other row"},{"kind":"text","text":"other field"},{"kind":"text","text":"complete"},
                     {"kind":"null","text":""},{"kind":"null","text":""}]],
            "more_rows":false,"hidden_columns":0
        }}),
    );
    click(&host, "query");
    edit_active_query(&host, "SELECT * FROM orders");
    click(&host, "run");
    let before = spawn_count(&host);
    let path = query_result_grid_path(&host);
    let opened = || rendered(&host).contains("close-query-inspection");
    let inspect = || click(&host, "inspect-query-row");
    let choose = |index| {
        host.answer_pick(&[index]);
        click(&host, "inspect-query-cell-column");
    };

    inspect();
    assert!(!opened());
    select_query_result_rows(&host, &path, &["0", "1"]);
    inspect();
    assert!(!opened());
    select_query_result_rows(&host, &path, &["0"]);
    assert!(connection_landing_menu(&host, "query-selection-actions", "Selected rows").iter().any(|label| label == "Inspect cell"));
    inspect();
    assert!(opened());
    click(&host, "copy-query-cell");
    assert_eq!(host.clipboard().as_deref(), Some(multiline));

    let before_picker = host.calls().len();
    click(&host, "inspect-query-cell-column");
    let calls = host.calls();
    let items = calls[before_picker..]
        .iter()
        .find_map(|call| match call {
            Call::QuickPick { items, options } if options.title.as_deref() == Some("Choose a result column") => Some(items),
            _ => None,
        })
        .unwrap();
    assert!(items.iter().map(|item| (item.label.as_str(), item.detail.as_deref())).eq([
        ("same", Some("Column 1 · Text")),
        ("same", Some("Column 2 · Text")),
        ("preview", Some("Column 3 · Truncated text preview")),
        ("binary", Some("Column 4 · Binary preview")),
        ("missing", Some("Column 5 · SQL NULL")),
    ]));
    for (index, expected) in [(1, ""), (2, clipped), (3, blob)] {
        choose(index);
        click(&host, "copy-query-cell");
        assert_eq!(host.clipboard().as_deref(), Some(expected));
    }
    choose(4);
    let calls = host.calls().len();
    click(&host, "copy-query-cell");
    assert!(host.calls()[calls..].iter().all(|call| !matches!(call, Call::WriteClipboard(_))));
    assert_eq!(host.clipboard().as_deref(), Some(blob));
    click(&host, "close-query-inspection");
    assert!(!opened());
    inspect();
    click(&host, "copy-query-cell");
    assert_eq!(host.clipboard().as_deref(), Some(multiline), "reopening starts at the first column");
    assert_eq!(spawn_count(&host), before);
}

#[test]
fn query_cell_inspection_tracks_physical_rows_and_closes_when_the_preview_changes() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    driver_response(
        &host,
        "query",
        json!({"grid":{
            "columns":["label","score"],
            "rows":[[{"kind":"text","text":"first cached row"},{"kind":"text","text":"10"}],
                    [{"kind":"text","text":"second cached row"},{"kind":"text","text":"2"}]],
            "more_rows":false,"hidden_columns":0
        }}),
    );
    click(&host, "query");
    edit_active_query(&host, "SELECT label, score FROM orders");
    click(&host, "run");
    let before = spawn_count(&host);
    let select = |rows: &[&str]| select_query_result_rows(&host, &query_result_grid_path(&host), rows);
    let opened = || rendered(&host).contains("close-query-inspection");
    let inspect = || {
        click(&host, "inspect-query-row");
        assert!(opened());
    };
    select(&["0"]);
    inspect();
    host.answer_pick(&[3]);
    click(&host, "sort-query-preview");
    assert!(rendered(&host).contains("Sorted by score · Ascending"));
    assert!(opened());
    click(&host, "copy-query-cell");
    assert_eq!(host.clipboard().as_deref(), Some("first cached row"));

    select(&["1"]);
    assert!(!opened());
    inspect();
    click(&host, "copy-query-cell");
    assert_eq!(host.clipboard().as_deref(), Some("second cached row"));
    select(&["0", "1"]);
    assert!(!opened());
    select(&["0"]);
    inspect();
    change_text(&host, &query_result_filter_key(), "second");
    assert!(!opened());
    select(&["1"]);
    inspect();
    click(&host, "new-query-tab");
    assert!(!opened());
    click(&host, "query-tab-1");
    assert!(!opened());
    select(&["1"]);
    inspect();
    assert_eq!(spawn_count(&host), before);

    click(&host, "run");
    assert!(!opened());
    assert_eq!(spawn_count(&host), before + 1);
}

#[test]
fn selected_query_rows_export_distinct_visible_rows_in_grid_order() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    add_fixture_server(&host);
    click(&host, "query");
    driver_response(
        &host,
        "query",
        json!({"grid":{
            "columns":["id","result"],
            "rows":[[{"kind":"text","text":"1"},{"kind":"text","text":"retained, \"quoted\""}],
                    [{"kind":"text","text":"2"},{"kind":"text","text":"middle\nline"}],
                    [{"kind":"text","text":"3"},{"kind":"text","text":"=SUM(A1)"}]],
            "more_rows":true,
            "hidden_columns":1
        }}),
    );
    edit_active_query(&host, "SELECT id, result FROM orders");
    click(&host, "run");
    let path = query_result_grid_path(&host);
    assert_query_selection_actions_are_inert(&host);
    assert!(rendered(&host).contains(r#""selection":"many""#));
    select_query_result_rows(&host, &path, &["2", "0", "2", "999"]);
    let output = rendered(&host);
    assert!(output.contains("query-selection-actions"), "{output}");
    assert!(connection_landing_menu(&host, "query-selection-actions", "Selected rows").iter().any(|label| label == "Save selected rows…"));

    let selected_csv = "\"id\",\"result\"\r\n\"1\",\"retained, \"\"quoted\"\"\"\r\n\"3\",\"'=SUM(A1)\"";
    click(&host, "copy-selected-query-rows");
    assert_eq!(host.clipboard().as_deref(), Some(selected_csv));
    assert!(rendered(&host).contains("Selected rows copied as CSV."));

    let before = host.calls().len();
    host.dismiss_input();
    click(&host, "save-selected-query-rows");
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::InputBox(options) if options.value.as_deref() == Some("query-selection.csv"))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_) | Call::SecretGet(_))));

    host.process_once(PROGRAM, &["export-query-preview-csv"], ProcessFixture::ok(br#"{"transfer":{"rows":2}}"#.to_vec()));
    driver_response(&host, "export-query-preview-csv", json!({"transfer":{"rows":3}}));
    let before = host.calls().len();
    host.answer_input("selection.csv");
    click(&host, "save-selected-query-rows");
    let request = last_driver_request(&host, "export-query-preview-csv");
    assert_eq!(request["preview_csv"], json!({"rows":2,"text":selected_csv}));
    assert_eq!(request["transfer"], json!({"path":"selection.csv"}));
    for field in ["source", "sql", "parameters", "object"] {
        assert!(request.get(field).is_none(), "{field} was included in the selected CSV request");
    }
    let calls = host.calls();
    assert_eq!(calls[before..].iter().filter(|call| matches!(call, Call::Spawn(_))).count(), 1);
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::SecretGet(_) | Call::QuickPick { .. })));
    assert!(rendered(&host).contains("Saved 2 selected rows to selection.csv."));
    assert_eq!(query_result_grid_path(&host), path);
    assert_eq!(host.clipboard().as_deref(), Some(selected_csv));

    let full_csv = "\"id\",\"result\"\r\n\"1\",\"retained, \"\"quoted\"\"\"\r\n\"2\",\"middle\nline\"\r\n\"3\",\"'=SUM(A1)\"";
    host.answer_input("full.csv");
    click(&host, "export-query-preview-csv");
    assert_eq!(last_driver_request(&host, "export-query-preview-csv")["preview_csv"], json!({"rows":3,"text":full_csv}));
    click(&host, "csv");
    assert_eq!(host.clipboard().as_deref(), Some(full_csv));
    select_query_result_rows(&host, &path, &[]);
    assert_query_selection_actions_are_inert(&host);
    assert_eq!(host.clipboard().as_deref(), Some(full_csv));
}

#[test]
fn query_row_selection_rejects_stale_grids_after_results_tabs_and_connections_change() {
    let host = MockHost::new();
    host.file("alpha/orders.db", Vec::new()).file("beta/orders.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[]}));
    driver_response(&host, "query", json!({"grid":grid("run result")}));
    driver_response(&host, "explain", json!({"grid":grid("plan result")}));
    let open = |index| {
        host.answer_pick(&[index]);
        click(&host, "open-file");
        click(&host, "query");
    };
    let run = |sql| {
        edit_active_query(&host, sql);
        click(&host, "run");
    };
    open(0);
    run("SELECT 'first result'");
    let run_path = query_result_grid_path(&host);
    select_query_result_rows(&host, &run_path, &["0"]);
    click(&host, "copy-selected-query-rows");
    let run_csv = "\"id\",\"amount\"\r\n\"1\",\"run result\"";
    assert_eq!(host.clipboard().as_deref(), Some(run_csv));

    edit_active_query(&host, "SELECT * FROM orders");
    click(&host, "explain");
    let plan_path = query_result_grid_path(&host);
    assert_ne!(plan_path, run_path);
    assert!(rendered(&host).contains("Estimated query plan") && rendered(&host).contains(r#""selection":"many""#));
    select_query_result_rows(&host, &run_path, &["0"]);
    assert_query_selection_actions_are_inert(&host);
    assert_eq!(host.clipboard().as_deref(), Some(run_csv));
    select_query_result_rows(&host, &plan_path, &["0"]);
    click(&host, "copy-selected-query-rows");
    let plan_csv = "\"id\",\"amount\"\r\n\"1\",\"plan result\"";
    assert_eq!(host.clipboard().as_deref(), Some(plan_csv));

    click(&host, "new-query-tab");
    run("SELECT 'second tab'");
    let tab_path = query_result_grid_path(&host);
    assert_eq!(tab_path[0], plan_path[0]);
    assert_ne!(tab_path, plan_path);
    select_query_result_rows(&host, &plan_path, &["0"]);
    assert_query_selection_actions_are_inert(&host);
    assert_eq!(host.clipboard().as_deref(), Some(plan_csv));
    select_query_result_rows(&host, &tab_path, &["0"]);
    click(&host, "copy-selected-query-rows");
    assert_eq!(host.clipboard().as_deref(), Some(run_csv));

    open(1);
    run("SELECT 'other workspace'");
    let workspace_path = query_result_grid_path(&host);
    assert_ne!(workspace_path[0], tab_path[0]);
    select_query_result_rows(&host, &tab_path, &["0"]);
    assert_query_selection_actions_are_inert(&host);
    assert_eq!(host.clipboard().as_deref(), Some(run_csv));
}

#[test]
fn query_and_csv_prompt_separately_and_never_save_parameter_values() {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    click(&host, "query");
    let sql = "SELECT {{customer}} AS first, {{customer}} AS second, {{missing}} AS empty";
    let description = json!({"required_parameters":["customer","missing"]});
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(description.to_string().into_bytes()));
    driver_response(&host, "query", json!({"grid":grid("fixture result without supplied values")}));
    driver_response(&host, "export-query-csv", json!({"transfer":{"rows":12}}));
    host.answer_pick(&[1]).answer_input("temporary value").answer_pick(&[5]);
    change_text(&host, "sql-input-1-1", sql);
    click(&host, "run");
    let runs = host.ran();
    let requests: Vec<Value> =
        runs.iter().filter(|command| command.args == ["query"]).map(|command| serde_json::from_slice(command.stdin.as_ref().unwrap()).unwrap()).collect();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].get("parameters").is_none());
    assert_eq!(requests[1]["sql"], sql);
    assert_eq!(requests[1]["parameters"], json!({"customer":{"kind":"text","text":"temporary value"},"missing":{"kind":"null"}}));
    assert!(rendered(&host).contains("fixture result without supplied values"));
    assert!(!rendered(&host).contains("temporary value"));
    assert!(host.storage().is_empty() && host.secrets().is_empty());
    assert!(host.calls().iter().any(|call| matches!(call, Call::InputBox(options) if options.password)));

    host.answer_pick(&[1]).answer_pick(&[0]).answer_input("fresh export value").answer_pick(&[5]).answer_input("parameterized.csv");
    click(&host, "export-query-csv");
    let exported = last_driver_request(&host, "export-query-csv");
    assert_eq!(exported["sql"], sql);
    assert_eq!(exported["parameters"]["customer"]["text"], "fresh export value");
    assert_eq!(exported["transfer"]["path"], "parameterized.csv");
    assert!(rendered(&host).contains("Exported 12 rows"));
}

#[test]
fn jsonl_query_export_prompts_for_fresh_parameters_and_retains_the_displayed_result() {
    let mut data = grid("table page");
    data["more_rows"] = json!(true);
    let host = table_browser_fixture(json!({"grid":data}));
    click(&host, "next");
    click(&host, "query");
    let sql = "SELECT {{customer}} AS lookup, {{missing}} AS empty";
    let draft = "SELECT amount FROM orders;";
    let description = json!({"required_parameters":["customer","missing"]});
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(description.to_string().into_bytes()));
    driver_response(&host, "query", json!({"grid":grid("previous executed result")}));
    driver_response(&host, "export-query-jsonl", json!({"transfer":{"rows":12}}));
    host.answer_pick(&[1]).answer_input("original masked input").answer_pick(&[5]);
    submit_text(&host, "sql-input-1-1", sql);
    assert_eq!(last_driver_request(&host, "query")["parameters"]["customer"]["text"], "original masked input");
    change_text(&host, "sql-input-1-1", draft);
    let scope = connection_scope(&host);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);

    let before = spawn_count(&host);
    let before_cancel = host.calls().len();
    host.answer_pick(&[0]);
    click(&host, "export-query-jsonl");
    assert_eq!(spawn_count(&host), before);
    assert!(host.calls()[before_cancel..].iter().all(|call| !matches!(call, Call::InputBox(_))));

    let before_parameter_cancel = host.calls().len();
    host.answer_pick(&[1]).answer_pick(&[1]).dismiss_input();
    click(&host, "export-query-jsonl");
    assert_eq!(spawn_count(&host), before);
    let inputs: Vec<_> = host.calls()[before_parameter_cancel..]
        .iter()
        .filter_map(|call| match call {
            Call::InputBox(options) => Some((options.password, options.value.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(inputs, [(true, None)], "dismissing a masked parameter stops before the destination prompt");

    let before_export = host.calls().len();
    host.answer_pick(&[1]).answer_pick(&[1]).answer_input("fresh masked input").answer_pick(&[5]).answer_input("query-results.jsonl");
    click(&host, "export-query-jsonl");
    assert_eq!(spawn_count(&host), before + 1);
    assert!(
        host.calls()[before_export..].iter().any(|call| matches!(call, Call::InputBox(options) if options.value.as_deref() == Some("query-results.jsonl")))
    );
    let exported = last_driver_request(&host, "export-query-jsonl");
    assert_eq!(exported["sql"], sql);
    assert_eq!(exported["parameters"], json!({"customer":{"kind":"text","text":"fresh masked input"},"missing":{"kind":"null"}}));
    assert_eq!(exported["transfer"], json!({"path":"query-results.jsonl"}));
    for field in ["object", "page", "filters", "sorts"] {
        assert!(exported.get(field).is_none(), "{field} was sent for a query export");
    }
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    assert_eq!(workspace(|workspace| (workspace.pane, workspace.page)), Some((Pane::Query, 1)));
    let output = rendered(&host);
    assert!(output.contains("Exported 12 rows to query-results.jsonl.") && output.contains("previous executed result") && output.contains(draft), "{output}");
    assert!(!output.contains("masked input"));
    assert!(host.storage().is_empty() && host.secrets().is_empty());
}

#[test]
fn cancelling_bound_query_prompt_preserves_last_result_and_never_executes() {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    click(&host, "query");
    driver_response(&host, "query", json!({"grid":grid("previous result")}));
    submit_text(&host, "sql-input-1-1", "SELECT 1");
    let description = json!({"required_parameters":["value"]});
    host.process_once(PROGRAM, &["query"], ProcessFixture::ok(description.to_string().into_bytes()));
    host.answer_pick(&[0]).dismiss_input();
    let before = spawn_count(&host);
    submit_text(&host, "sql-input-1-1", "SELECT {{value}}");
    assert_eq!(spawn_count(&host), before + 1);
    let output = rendered(&host);
    assert!(output.contains("Query cancelled.") && output.contains("previous result") && output.contains("Results from previous statement"));
    assert_eq!(workspace(|workspace| workspace.history.clone()).unwrap(), ["SELECT 1"]);
}

#[test]
fn query_csv_export_reexecutes_the_result_statement_after_confirmation() {
    let mut data = grid("42");
    data["more_rows"] = json!(true);
    let host = table_browser_fixture(json!({"grid":data}));
    click(&host, "next");
    let scope = connection_scope(&host).expect("active connection");
    click(&host, "query");
    let original = "SELECT amount FROM orders;";
    let draft = "SELECT edited_draft FROM orders;";
    driver_response(&host, "query", json!({"grid":grid("stored result 42")}));
    driver_response(&host, "export-query-csv", json!({"transfer":{"rows":37}}));
    change_text(&host, "sql-input-1-1", original);
    click(&host, "run");
    change_text(&host, "sql-input-1-1", draft);
    let output = rendered(&host);
    assert!(output.contains("Results from previous statement") && output.contains("stored result 42") && output.contains(draft), "{output}");
    let before = spawn_count(&host);
    let before_cancel = host.calls().len();
    host.answer_pick(&[0]);
    click(&host, "export-query-csv");
    assert_eq!(spawn_count(&host), before);
    assert!(host.calls()[before_cancel..].iter().all(|call| !matches!(call, Call::InputBox(_))));

    let before_dismissal = host.calls().len();
    host.answer_pick(&[1]).dismiss_input();
    click(&host, "export-query-csv");
    assert_eq!(spawn_count(&host), before);
    assert!(
        host.calls()[before_dismissal..]
            .iter()
            .any(|call| { matches!(call, Call::InputBox(options) if options.value.as_deref() == Some("query-results.csv")) })
    );

    let export = query_csv_export_pick_index(&host).expect("export query result action");
    host.answer_pick(&[export]).answer_pick(&[1]).answer_input("query-results.csv");
    click(&host, "query-result-actions");
    assert_eq!(spawn_count(&host), before + 1);
    let request = last_driver_request(&host, "export-query-csv");
    assert_eq!(request["sql"], original);
    assert_eq!(request["transfer"]["path"], "query-results.csv");
    for field in ["object", "page", "filters", "sorts"] {
        assert!(request.get(field).is_none(), "{request}");
    }
    assert_eq!(connection_scope(&host).as_deref(), Some(scope.as_str()));
    assert_eq!(workspace(|workspace| (workspace.pane, workspace.page)), Some((Pane::Query, 1)));
    let output = rendered(&host);
    assert!(
        output.contains("query-results.csv")
            && output.contains("Results from previous statement")
            && output.contains("stored result 42")
            && output.contains(draft),
        "{output}"
    );
}

#[test]
fn query_csv_exports_are_unavailable_without_an_executed_query_result() {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    driver_response(&host, "explain", json!({"grid":grid("SCAN orders")}));
    driver_response(&host, "query", json!({"grid":grid("executed result")}));
    let assert_inert = || {
        let before = host.calls().len();
        click(&host, "export-query-csv");
        assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
    };
    click(&host, "query");
    assert!(query_csv_export_pick_index(&host).is_none());
    assert_inert();
    change_text(&host, "sql-input-1-1", "SELECT amount FROM orders");
    click(&host, "explain");
    assert!(rendered(&host).contains("Estimated query plan"));
    assert!(query_csv_export_pick_index(&host).is_none());
    assert_inert();

    click(&host, "run");
    assert!(query_csv_export_pick_index(&host).is_some());
    click(&host, "data");
    assert_inert();
}

#[test]
fn stages_sql_and_applies_only_after_confirmation() {
    let host = MockHost::new();
    host.file("archive.db", Vec::new()).file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    let mut data = grid("42");
    data["columns"].as_array_mut().unwrap().push(json!("note"));
    data["rows"][0].as_array_mut().unwrap().push(json!({"kind":"text","text":"independent field"}));
    driver_response(&host, "data", json!({"grid":data}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host.answer_pick(&[1]);
    click(&host, "open-file");
    host.answer_pick(&[1]);
    click(&host, "enable-edits");

    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "0");
    host.answer_pick(&[0]).answer_pick(&[0]).answer_input("84");
    driver_response(
        &host,
        "plan",
        json!({
            "updates":[{"sql":"UPDATE orders SET amount = ? WHERE id = ?","args":["84","1"],"guard":amount_update_guard()}],
            "change_digest":ROW_CHANGE_RECEIPT
        }),
    );
    click(&host, "edit-row");
    assert!(rendered(&host).contains("Review (1)"));
    assert_pending_switch_is_blocked(&host);
    click(&host, "review-edits");
    let output = rendered(&host);
    assert!(output.contains("UPDATE orders SET amount") && output.contains("Verify stored values before applying"), "{output}");

    let before_cancel = host.calls().iter().filter(|call| matches!(call, Call::Spawn(_))).count();
    host.answer_pick(&[0]);
    click(&host, "apply");
    assert_eq!(host.calls().iter().filter(|call| matches!(call, Call::Spawn(_))).count(), before_cancel);

    host.answer_pick(&[1]);
    driver_response(&host, "apply", json!({}));
    click(&host, "apply");
    assert!(rendered(&host).contains("Applied 1 staged change."));
    let request = last_driver_request(&host, "apply");
    assert_eq!(request["changes"][0]["kind"], "update");
    assert_eq!(request["changes"][0]["original"]["note"], json!({"kind":"text","text":"independent field"}));
    assert_eq!(request["reviewed_change_digest"], ROW_CHANGE_RECEIPT);
}

#[test]
fn update_rejects_an_incomplete_or_different_guard_snapshot() {
    let mut incomplete = amount_update_guard();
    incomplete["original"].as_object_mut().unwrap().remove("amount");
    let mut mismatched = amount_update_guard();
    mismatched["original"]["amount"]["text"] = json!("different value");
    for guard in [Value::Null, incomplete, mismatched] {
        let host = table_browser_fixture(json!({"grid":grid("42")}));
        host.answer_pick(&[1]);
        click(&host, "enable-edits");
        let epoch = SESSION.with(|session| session.borrow().grid_epoch);
        select_row(&host, &format!("grid-{epoch}"), "0");
        driver_response(
            &host,
            "plan",
            json!({"updates":[{"sql":"UPDATE orders SET amount = ? WHERE id = ?","args":["84","1"],"guard":guard}],"change_digest":ROW_CHANGE_RECEIPT}),
        );
        host.answer_pick(&[0]).answer_pick(&[0]).answer_input("84");
        click(&host, "edit-row");
        assert_eq!(last_driver_request(&host, "plan")["changes"][0]["column"], "amount");
        let output = rendered(&host);
        assert!(output.contains("complete change plan") && !output.contains("Review (1)"), "{output}");
    }
}

fn assert_staged_row_requires_review_and_confirmation(host: &MockHost, sql: &str, change: &Value) {
    let planned = last_driver_request(host, "plan");
    assert_eq!(planned["object"], json!({"schema":"","name":"orders","kind":"table"}));
    assert_eq!(&planned["changes"], change);
    assert!(planned.get("reviewed_change_digest").is_none());
    assert!(rendered(host).contains("Review (1)"));
    let before_apply = spawn_count(host);
    assert!(host.calls().iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["apply"])));
    let before_review = host.calls().len();
    click(host, "apply");
    assert_eq!(spawn_count(host), before_apply, "the batch cannot be applied from the data pane");
    assert!(host.calls()[before_review..].iter().all(|call| !matches!(call, Call::QuickPick { .. })), "the data pane cannot start the confirmation");

    click(host, "review-edits");
    assert!(rendered(host).contains(sql));
    host.answer_pick(&[0]);
    click(host, "apply");
    assert_eq!(spawn_count(host), before_apply, "cancelling review never starts a write");
    assert!(rendered(host).contains(sql));

    driver_response(host, "apply", json!({}));
    host.answer_pick(&[1]);
    click(host, "apply");
    let applied = last_driver_request(host, "apply");
    assert_eq!(applied["object"], planned["object"]);
    assert_eq!(&applied["changes"], change);
    assert_eq!(applied["reviewed_change_digest"], ROW_CHANGE_RECEIPT);
    let output = rendered(host);
    assert!(output.contains("Applied 1 staged change.") && !output.contains("Review (1)"), "{output}");
}

#[test]
fn row_apply_blocks_retry_after_an_unknown_commit_until_discard() {
    let sql = "UPDATE orders SET amount = ? WHERE id = ?";
    let response = |body: Value| ProcessFixture::ok(body.to_string().into_bytes());
    let cases = [
        ("ambiguous response", response(json!({"change_outcome_unknown":true,"error":"The connection was lost during commit."})), true),
        ("process exit", ProcessFixture::failed(1, b"driver exited".to_vec()), true),
        ("confirmed rollback", response(json!({"error":"The edit conflicted and was rolled back."})), false),
    ];
    for (case, failure, unknown) in cases {
        let host = table_browser_fixture(json!({"grid":grid("42")}));
        host.answer_pick(&[1]);
        click(&host, "enable-edits");
        driver_response(&host, "plan", json!({"updates":[{"sql":sql,"args":["84","1"],"guard":amount_update_guard()}],"change_digest":ROW_CHANGE_RECEIPT}));
        let stage_and_review = || {
            let epoch = SESSION.with(|session| session.borrow().grid_epoch);
            select_row(&host, &format!("grid-{epoch}"), "0");
            host.answer_pick(&[0]).answer_pick(&[0]).answer_input("84");
            click(&host, "edit-row");
            click(&host, "review-edits");
        };
        stage_and_review();
        host.process(PROGRAM, &["apply"], failure);
        let before = spawn_count(&host);
        host.answer_pick(&[1]);
        click(&host, "apply");
        assert_eq!(spawn_count(&host), before + 1, "{case}");
        let output = rendered(&host);
        assert!(output.contains(sql) && output.contains("Staged changes (1)"), "{case}: {output}");
        assert_eq!(output.contains("Commit outcome unknown"), unknown, "{case}: {output}");

        let before_retry = host.calls().len();
        if !unknown {
            host.answer_pick(&[1]);
        }
        click(&host, "apply");
        assert_eq!(spawn_count(&host), before + if unknown { 1 } else { 2 }, "{case}");
        if unknown {
            assert!(host.calls()[before_retry..].iter().all(|call| !matches!(call, Call::QuickPick { .. })), "{case}");
            assert!(rendered(&host).contains("Commit outcome unknown"));
            let before_remove = host.calls().len();
            click(&host, "remove-staged-change");
            assert!(
                host.calls()[before_remove..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))),
                "an uncertain batch cannot be edited: {case}"
            );
            let output = rendered(&host);
            assert!(output.contains("Commit outcome unknown") && output.contains(sql), "{case}: {output}");
        }

        host.answer_pick(&[1]);
        click(&host, "discard");
        let output = rendered(&host);
        assert!(output.contains("Rows 1–1") && !output.contains("Review (1)") && !output.contains("Commit outcome unknown"), "{case}: {output}");
        stage_and_review();
        let output = rendered(&host);
        assert!(output.contains(sql) && !output.contains("Commit outcome unknown"), "{case}: {output}");
    }
}

const INSERT_AMOUNT_SQL: &str = "INSERT INTO orders (amount) VALUES (?)";

fn staged_batch_fixture() -> (MockHost, Value) {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    let changes = json!([
        {"kind":"update","column":"amount","original":amount_update_guard()["original"],"replacement":{"kind":"text","text":"84"}},
        {"kind":"insert","values":{"amount":{"kind":"text","text":"25"}}}
    ]);
    // The mock has one response per operation. Seed the already reviewed batch so a
    // different plan or error can be returned for the removal request.
    workspace(|workspace| {
        workspace.changes = serde_json::from_value(changes.clone()).unwrap();
        workspace.updates = serde_json::from_value(json!([
            {"sql":"UPDATE orders SET amount = ? WHERE id = ?","args":["84","1"],"guard":amount_update_guard()},
            {"sql":INSERT_AMOUNT_SQL,"args":["25"]}
        ]))
        .unwrap();
        workspace.change_digest = ROW_CHANGE_RECEIPT.into();
    })
    .expect("connected table");
    click(&host, "review-edits");
    (host, changes)
}

#[test]
fn discarding_changes_asks_first_and_keeps_them_on_cancel() {
    let (host, _) = staged_batch_fixture();
    let staged = || workspace(|workspace| workspace.changes.len()).unwrap();
    assert_eq!(staged(), 2);
    host.answer_pick(&[0]);
    click(&host, "discard");
    assert_eq!(staged(), 2);
    assert!(rendered(&host).contains("Staged changes (2)"));
    assert!(host.calls().iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Discard 2 staged changes?") && items.last().map(|item| item.label.as_str()) == Some("Discard Changes"))));
    host.answer_pick(&[1]);
    click(&host, "discard");
    assert_eq!(staged(), 0);
    assert!(!rendered(&host).contains("Staged changes"));
}

#[test]
fn discarding_one_change_uses_the_singular() {
    let (host, changes) = staged_batch_fixture();
    workspace(|workspace| workspace.changes = serde_json::from_value(json!([changes[0]])).unwrap());
    host.answer_pick(&[0]);
    click(&host, "discard");
    assert!(host.calls().iter().any(|call| matches!(call, Call::QuickPick { options, .. } if options.title.as_deref() == Some("Discard 1 staged change?"))));
}

#[test]
fn discarding_a_row_draft_asks_first() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"},{"schema":"","name":"archive","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("42")}));
    insert_columns_fixture(&host);
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    host.answer_pick(&[2]).answer_pick(&[0]).answer_input("84").answer_pick(&[]);
    click(&host, "insert-row");
    click(&host, "refresh");
    assert_eq!(inspect_amount_insert_prefill(&host).as_deref(), Some("84"));

    host.answer_pick(&[0]);
    click(&host, "discard-insert-draft");
    assert_eq!(inspect_amount_insert_prefill(&host).as_deref(), Some("84"));
    assert!(host.calls().iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Discard this row draft?") && items.last().map(|item| item.label.as_str()) == Some("Discard Draft"))));
    host.answer_pick(&[1]);
    click(&host, "discard-insert-draft");
    assert_eq!(inspect_amount_insert_prefill(&host), None);
}

#[test]
fn removing_a_staged_change_replans_and_removing_the_last_clears_the_batch() {
    let (host, changes) = staged_batch_fixture();
    let new_receipt = "b".repeat(64);
    driver_response(&host, "plan", json!({"updates":[{"sql":INSERT_AMOUNT_SQL,"args":["25"]}],"change_digest":new_receipt}));
    host.answer_pick(&[0]);
    click(&host, "remove-staged-change");
    assert_eq!(last_driver_request(&host, "plan")["changes"], json!([changes[1]]));
    let output = rendered(&host);
    assert!(output.contains("Staged changes (1)") && output.contains(INSERT_AMOUNT_SQL) && !output.contains("UPDATE orders"), "{output}");
    assert_eq!(workspace(|workspace| workspace.change_digest.clone()).as_deref(), Some(new_receipt.as_str()));
    let count_plans = || host.calls().iter().filter(|call| matches!(call, Call::Spawn(command) if command.args == ["plan"])).count();
    assert_eq!(count_plans(), 1);

    host.answer_pick(&[0]);
    click(&host, "remove-staged-change");
    let output = rendered(&host);
    assert!(!output.contains("Review (1)") && !output.contains("Staged changes"), "{output}");
    assert_eq!(count_plans(), 1, "an empty batch needs no new plan");
    assert!(host.calls().iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["apply"])));
    assert_eq!(workspace(|workspace| workspace.change_digest.is_empty()), Some(true));
}

#[test]
fn rejected_staged_removal_keeps_the_original_batch_and_review_receipt() {
    let (host, changes) = staged_batch_fixture();
    driver_response(&host, "plan", json!({"error":"The new plan could not be prepared."}));
    host.answer_pick(&[0]);
    click(&host, "remove-staged-change");
    assert_eq!(last_driver_request(&host, "plan")["changes"], json!([changes[1]]));
    let output = rendered(&host);
    assert!(
        output.contains("The new plan could not be prepared.")
            && output.contains("Staged changes (2)")
            && output.contains("UPDATE orders")
            && output.contains(INSERT_AMOUNT_SQL),
        "{output}"
    );

    driver_response(&host, "apply", json!({}));
    host.answer_pick(&[1]);
    click(&host, "apply");
    let request = last_driver_request(&host, "apply");
    assert_eq!(request["changes"], changes);
    assert_eq!(request["reviewed_change_digest"], ROW_CHANGE_RECEIPT);
}

#[test]
fn refreshing_the_row_plan_replaces_the_receipt_without_applying() {
    let host = table_browser_fixture(json!({"grid": grid("42")}));
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    let original =
        BTreeMap::from([("id".into(), Cell { kind: CellKind::Text, text: "1".into() }), ("amount".into(), Cell { kind: CellKind::Text, text: "42".into() })]);
    workspace(|workspace| {
        workspace.changes.push(Change::Update {
            column: "amount".into(),
            original: original.clone(),
            replacement: Cell { kind: CellKind::Text, text: "84".into() },
        });
        workspace.change_digest = "old-receipt".into();
    });
    driver_response(
        &host,
        "plan",
        json!({
            "updates":[{
                "sql":"UPDATE orders SET amount = ? WHERE id = ?",
                "args":["84","1"],
                "guard":{"sql":"SELECT id, amount FROM orders WHERE id = ?","args":["1"],"original":original}
            }],
            "change_digest":"new-receipt"
        }),
    );
    driver_response(&host, "apply", json!({}));
    click(&host, "review-edits");
    let before = spawn_count(&host);
    click(&host, "refresh-change-plan");
    assert_eq!(spawn_count(&host), before + 1);
    assert!(rendered(&host).contains("Change plan refreshed."));
    assert!(!host.calls().iter().any(|call| matches!(call, Call::Spawn(command) if command.args == ["apply"])));
    host.answer_pick(&[1]);
    click(&host, "apply");
    assert_eq!(last_driver_request(&host, "apply")["reviewed_change_digest"], "new-receipt");
}

fn insert_columns_fixture(host: &MockHost) {
    let metadata_row = |name: &str, nullable: &str, primary: &str| {
        let text = |value: &str| json!({"kind":"text","text":value});
        json!([text(name), text("INTEGER"), text(nullable), {"kind":"null","text":""}, text(primary), text("")])
    };
    driver_response(
        host,
        "columns",
        json!({"grid":{
            "columns":["Column","Type","Nullable","Default","PK order","Generated"],
            "rows":[metadata_row("id", "No", "1"),metadata_row("amount", "Yes", "")],
            "more_rows":false,
            "hidden_columns":0
        }}),
    );
}

fn inspect_amount_insert_prefill(host: &MockHost) -> Option<String> {
    let before = host.calls().len();
    host.answer_pick(&[2]).answer_pick(&[0]).dismiss_input().answer_pick(&[]);
    click(host, "insert-row");
    host.calls()[before..]
        .iter()
        .find_map(|call| match call {
            Call::InputBox(options) => Some(options.value.clone()),
            _ => None,
        })
        .expect("amount input in the insert form")
}

#[test]
fn duplicate_row_seeds_only_fresh_writable_values_and_uses_insert_review() {
    let columns = ["id", "amount", "note", "generated", "identity", "payload", "partial"];
    let cached = ["1", "stale grid amount", "stale grid note", "generated preview", "identity preview", "binary preview", "clipped preview"];
    let cells = |values: [&str; 7]| values.map(|text| json!({"kind":"text","text":text}));
    let host = table_browser_fixture(json!({"grid":{
        "columns":columns,
        "rows":[cells(cached),cells(["2","another row","","","","",""])],
        "more_rows":false,"hidden_columns":0
    }}));
    let grid = format!("grid-{}", SESSION.with(|session| session.borrow().table_key));
    let before = spawn_count(&host);
    select_row(&host, &grid, "0");
    click(&host, "duplicate-row");
    assert_eq!(spawn_count(&host), before, "read-only browsing cannot duplicate rows");
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    assert!(data_action_labels(&host).iter().any(|label| label == "Duplicate row…"));

    let before = host.calls().len();
    select_rows(&host, &grid, &["0", "1"]);
    click(&host, "duplicate-row");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    let stale = ["connection-0", "duplicate-row"];
    host.view_event(VIEW, json!({"click":{"path":stale}})).unwrap();
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    select_row(&host, &grid, "0");

    let metadata_row = |name, data_type, nullable, primary, generated| {
        let cell = |text| json!({"kind":"text","text":text});
        json!([cell(name),cell(data_type),cell(nullable),{"kind":"null","text":""},cell(primary),cell(generated)])
    };
    driver_response(
        &host,
        "columns",
        json!({"grid":{
            "columns":["Column","Type","Nullable","Default","PK order","Generated"],
            "rows":[metadata_row("id","INTEGER","No","1",""),metadata_row("amount","TEXT","No","",""),
                    metadata_row("note","TEXT","Yes","",""),metadata_row("generated","TEXT","No","","Yes"),
                    metadata_row("identity","INTEGER","No","",""),metadata_row("payload","BLOB","Yes","",""),
                    metadata_row("partial","TEXT","Yes","","")],
            "more_rows":false,"hidden_columns":0
        }}),
    );
    let fresh = "current € value\nwith its complete second line";
    let inspected =
        |name, data_type, kind, text: &str, bytes, truncated| json!({"name":name,"type":data_type,"kind":kind,"text":text,"bytes":bytes,"truncated":truncated});
    let mut identity = inspected("identity", "INTEGER", "text", "14", 2, false);
    identity["identity"] = json!(true);
    driver_response(
        &host,
        "inspect-row",
        json!({"row_inspection":{"columns":[
            inspected("id","INTEGER","text","1",1,false),
            inspected("amount","TEXT","text",fresh,fresh.len(),false),
            inspected("note","TEXT","null","",0,false),
            inspected("generated","TEXT","text","generated",9,false),
            identity,
            inspected("payload","BLOB","blob","deadbeef",4,false),
            inspected("partial","TEXT","text","visible prefix",8192,true)
        ],"hidden_columns":0}}),
    );
    let before = host.calls().len();
    host.answer_pick(&[]);
    click(&host, "duplicate-row");
    let calls = host.calls();
    let operations: Vec<_> = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) => command.args.first().map(String::as_str),
            _ => None,
        })
        .collect();
    assert_eq!(operations, ["inspect-row", "columns"]);
    assert!(calls[before..].iter().any(|call| matches!(call, Call::QuickPick { options, .. } if options.title.as_deref() == Some("Insert row"))));
    let inspect = last_driver_request(&host, "inspect-row");
    assert_eq!(inspect["row"]["id"], json!({"kind":"text","text":"1"}));
    assert_eq!(inspect["object"]["name"], "orders");
    assert!(inspect.get("page").is_none());
    let wanted = json!({"amount":{"kind":"text","text":fresh},"note":{"kind":"null","text":""}});
    assert_eq!(workspace(|workspace| json!(workspace.insert_drafts.get(workspace.object().unwrap()))), Some(wanted.clone()));
    let before = spawn_count(&host);
    click(&host, "duplicate-row");
    assert_eq!(spawn_count(&host), before, "an unfinished insert draft cannot be replaced by duplication");
    assert_eq!(workspace(|workspace| json!(workspace.insert_drafts.get(workspace.object().unwrap()))), Some(wanted.clone()));

    let sql = "INSERT INTO orders (amount, note) VALUES (?, ?)";
    driver_response(&host, "plan", json!({"updates":[{"sql":sql,"args":[fresh,Value::Null]}],"change_digest":ROW_CHANGE_RECEIPT}));
    host.answer_pick(&[0]);
    click(&host, "insert-row");
    let plan = last_driver_request(&host, "plan");
    assert_eq!(plan["changes"], json!([{"kind":"insert","values":wanted}]));
    assert!(rendered(&host).contains("Review (1)"));
    click(&host, "review-edits");
    assert!(rendered(&host).contains(sql));
    assert!(host.ran().iter().all(|command| command.args != ["apply"]));
}

#[test]
fn stages_a_row_insert_with_omitted_defaults_and_applies_only_after_review() {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    insert_columns_fixture(&host);
    let sql = "INSERT INTO orders (amount) VALUES (?)";
    driver_response(&host, "plan", json!({"updates":[{"sql":sql,"args":["84"]}],"change_digest":ROW_CHANGE_RECEIPT}));
    host.answer_pick(&[2]).answer_pick(&[0]).answer_input("84").answer_pick(&[0]);
    click(&host, "insert-row");
    let change = json!([{"kind":"insert","values":{"amount":{"kind":"text","text":"84"}}}]);
    assert_eq!(inspect_amount_insert_prefill(&host), None, "a successfully staged insert clears the form draft");
    assert_staged_row_requires_review_and_confirmation(&host, sql, &change);
}

#[test]
fn insert_draft_survives_failed_planning_and_form_dismissal() {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    insert_columns_fixture(&host);
    driver_response(&host, "plan", json!({"error":"A column required by the table is missing."}));
    host.answer_pick(&[2]).answer_pick(&[0]).answer_input("84").answer_pick(&[0]);
    click(&host, "insert-row");
    assert_eq!(last_driver_request(&host, "plan")["changes"][0]["values"]["amount"]["text"], "84");
    let output = rendered(&host);
    assert!(output.contains("A column required by the table is missing.") && !output.contains("Review (1)"), "{output}");
    assert_eq!(inspect_amount_insert_prefill(&host).as_deref(), Some("84"));

    let before = host.calls().len();
    host.answer_pick(&[2]).answer_pick(&[0]).answer_input("91").answer_pick(&[]);
    click(&host, "insert-row");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["plan"])));
    assert_eq!(inspect_amount_insert_prefill(&host).as_deref(), Some("91"));
    host.answer_pick(&[0]);
    click(&host, "insert-row");
    assert_eq!(last_driver_request(&host, "plan")["changes"][0]["values"]["amount"]["text"], "91");
}

#[test]
fn insert_drafts_follow_their_table_through_refresh_navigation_and_discard() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"},{"schema":"","name":"archive","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("42")}));
    insert_columns_fixture(&host);
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    host.answer_pick(&[2]).answer_pick(&[0]).answer_input("84").answer_pick(&[]);
    click(&host, "insert-row");

    click(&host, "refresh");
    assert_eq!(inspect_amount_insert_prefill(&host).as_deref(), Some("84"));
    select_row(&host, "database-objects", "object-1");
    assert_eq!(last_driver_request(&host, "data")["object"]["name"], "archive");
    assert_eq!(inspect_amount_insert_prefill(&host), None);
    host.answer_pick(&[2]).answer_pick(&[0]).answer_input("13").answer_pick(&[]);
    click(&host, "insert-row");
    select_row(&host, "database-objects", "object-0");
    assert_eq!(inspect_amount_insert_prefill(&host).as_deref(), Some("84"));

    let before = spawn_count(&host);
    host.answer_pick(&[1]);
    click(&host, "discard-insert-draft");
    assert_eq!(spawn_count(&host), before);
    assert_eq!(inspect_amount_insert_prefill(&host), None);
    select_row(&host, "database-objects", "object-1");
    assert_eq!(inspect_amount_insert_prefill(&host).as_deref(), Some("13"));
}

#[test]
fn stages_a_selected_row_delete_with_the_full_original_snapshot() {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "0");
    let original = json!({"amount":{"kind":"text","text":"42"},"id":{"kind":"text","text":"1"}});
    let sql = "DELETE FROM orders WHERE id = ?";
    driver_response(
        &host,
        "plan",
        json!({
            "updates":[{"sql":sql,"args":["1"],"guard":{"sql":"SELECT id, amount FROM orders WHERE id = ?","args":["1"],"original":original}}],
            "change_digest":ROW_CHANGE_RECEIPT
        }),
    );
    let before = host.calls().len();
    click(&host, "delete-row");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. })), "the selected row goes directly into review");
    let change = json!([{"kind":"delete","original":original}]);
    assert_staged_row_requires_review_and_confirmation(&host, sql, &change);
}

fn staged_update_on_multi_row_page(third_kind: &str) -> (MockHost, Value, Value) {
    let host = table_browser_fixture(json!({"grid":{
        "columns":["id","amount"],
        "rows":[[{"kind":"text","text":"1"},{"kind":"text","text":"42"}],
                [{"kind":"text","text":"2"},{"kind":"text","text":"51"}],
                [{"kind":"text","text":"3"},{"kind":third_kind,"text":"74"}]],
        "more_rows":false,"hidden_columns":0
    }}));
    assert!(!data_action_labels(&host).iter().any(|label| label == "Rows: Delete multiple rows…"));
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "1");
    let original = json!({"id":{"kind":"text","text":"2"},"amount":{"kind":"text","text":"51"}});
    let updates = json!({
        "sql":"UPDATE orders SET amount = ? WHERE id = ?","args":["84","2"],
        "guard":{"sql":"SELECT id, amount FROM orders WHERE id = ?","args":["2"],"original":original}
    });
    let first_plan = json!({"updates":[updates],"change_digest":ROW_CHANGE_RECEIPT});
    host.process_once(PROGRAM, &["plan"], ProcessFixture::ok(first_plan.to_string().into_bytes()));
    host.answer_pick(&[0]).answer_pick(&[0]).answer_input("84");
    click(&host, "edit-row");
    assert!(rendered(&host).contains("Review (1)"));
    (host, json!({"kind":"update","column":"amount","original":original,"replacement":{"kind":"text","text":"84"}}), updates)
}

#[test]
fn stages_multiple_deletes_in_page_order_in_one_plan_and_applies_only_after_review() {
    let (host, prior, update) = staged_update_on_multi_row_page("text");
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_rows(&host, &format!("grid-{epoch}"), &["2", "0"]);
    let before_single = host.calls().len();
    click(&host, "edit-row");
    click(&host, "delete-row");
    assert!(host.calls()[before_single..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::Spawn(_))));
    let action = data_action_labels(&host).iter().position(|label| label == "Rows: Delete multiple rows…").expect("multiple visible editable rows");
    let action = u32::try_from(action).unwrap();
    let before = host.calls().len();
    host.answer_pick(&[]);
    click(&host, "delete-multiple-rows");
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Choose rows to stage for deletion") && options.many
            && items.iter().map(|item| item.label.as_str()).eq(["Row 1","Row 2","Row 3"])
            && items.iter().map(|item| item.picked).eq([true,false,true]))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_))));
    assert!(rendered(&host).contains("Review (1)"));

    let delete_sql = "DELETE FROM orders WHERE id = ?";
    let mut statements = vec![update];
    let mut changes = vec![prior];
    for (id, amount) in [("1", "42"), ("3", "74")] {
        let original = json!({"id":{"kind":"text","text":id},"amount":{"kind":"text","text":amount}});
        changes.push(json!({"kind":"delete","original":original}));
        statements.push(json!({"sql":delete_sql,"args":[id],"guard":{
            "sql":"SELECT id, amount FROM orders WHERE id = ?","args":[id],"original":original
        }}));
    }
    let digest = "b".repeat(64);
    driver_response(&host, "plan", json!({"updates":statements,"change_digest":digest}));
    let before_plan = spawn_count(&host);
    host.answer_pick(&[action]).answer_pick(&[2, 0, 2]);
    click(&host, "data-actions");
    assert_eq!(spawn_count(&host), before_plan + 1);
    let planned = last_driver_request(&host, "plan");
    assert_eq!(planned["object"], json!({"schema":"","name":"orders","kind":"table"}));
    assert_eq!(planned["changes"], json!(changes));
    assert!(planned.get("reviewed_change_digest").is_none());
    let output = rendered(&host);
    assert!(output.contains("Staged 2 rows for deletion.") && output.contains("Staged changes (3)") && output.contains(delete_sql), "{output}");
    assert!(host.calls().iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["apply"])));

    host.answer_pick(&[0]);
    click(&host, "apply");
    assert_eq!(spawn_count(&host), before_plan + 1);
    assert!(rendered(&host).contains("Staged changes (3)"));
    driver_response(&host, "apply", json!({}));
    host.answer_pick(&[1]);
    click(&host, "apply");
    let applied = last_driver_request(&host, "apply");
    assert_eq!(applied["object"], planned["object"]);
    assert_eq!(applied["changes"], planned["changes"]);
    assert_eq!(applied["reviewed_change_digest"], digest);
    assert!(rendered(&host).contains("Applied 3 staged changes."));
}

#[test]
fn incomplete_multi_row_delete_keeps_the_previous_change_plan() {
    for (kind, selected, error) in [
        ("blob", 2, "Deleting a row requires a complete preview of all its values."),
        ("truncated", 2, "Deleting a row requires a complete preview of all its values."),
        ("text", 999, "Choose rows from the currently displayed page."),
    ] {
        let (host, prior, _) = staged_update_on_multi_row_page(kind);
        let before = spawn_count(&host);
        host.answer_pick(&[0, selected]);
        click(&host, "delete-multiple-rows");
        assert_eq!(spawn_count(&host), before, "{kind}");
        let output = rendered(&host);
        assert!(output.contains(error) && output.contains("Review (1)"), "{output}");
        assert_eq!(workspace(|workspace| json!(workspace.changes)), Some(json!([prior])));
        assert_eq!(workspace(|workspace| workspace.change_digest.clone()).as_deref(), Some(ROW_CHANGE_RECEIPT));
    }
}

#[test]
fn rejected_multi_row_delete_plan_preserves_the_original_batch_and_digest() {
    let (host, prior, _) = staged_update_on_multi_row_page("text");
    driver_response(&host, "plan", json!({"error":"The deletion plan could not be prepared."}));
    let before = spawn_count(&host);
    host.answer_pick(&[2, 0]);
    click(&host, "delete-multiple-rows");
    assert_eq!(spawn_count(&host), before + 1);
    let attempted = last_driver_request(&host, "plan");
    assert_eq!(attempted["changes"].as_array().unwrap().len(), 3);
    assert_eq!(attempted["changes"][0], prior);
    assert_eq!(attempted["changes"][1]["original"]["id"]["text"], "1");
    assert_eq!(attempted["changes"][2]["original"]["id"]["text"], "3");
    let output = rendered(&host);
    assert!(output.contains("The deletion plan could not be prepared.") && output.contains("Review (1)"), "{output}");
    assert_eq!(workspace(|workspace| json!(workspace.changes)), Some(json!([prior])));
    assert_eq!(workspace(|workspace| workspace.change_digest.clone()).as_deref(), Some(ROW_CHANGE_RECEIPT));
    click(&host, "review-edits");
    let output = rendered(&host);
    assert!(output.contains("Staged changes (1)") && output.contains("UPDATE orders SET amount") && !output.contains("DELETE FROM"), "{output}");
}

fn multiple_row_update_grid(second_amount_kind: &str) -> Value {
    json!({
        "columns":["id","amount","checksum"],
        "rows":[[{"kind":"text","text":"1"},{"kind":"text","text":"42"},{"kind":"blob","text":"binary preview"}],
                [{"kind":"text","text":"2"},{"kind":second_amount_kind,"text":"51"},{"kind":"text","text":"checksum two"}],
                [{"kind":"text","text":"3"},{"kind":"text","text":"74"},{"kind":"text","text":"checksum three"}]],
        "more_rows":false,"hidden_columns":0
    })
}

fn multiple_row_update_metadata(nullable: &str) -> Value {
    let row = |name: &str, nullable: &str, primary: &str, generated: &str| {
        let text = |value| json!({"kind":"text","text":value});
        json!([text(name),text("INTEGER"),text(nullable),{"kind":"null","text":""},text(primary),text(generated)])
    };
    json!({"grid":{
        "columns":["Column","Type","Nullable","Default","PK order","Generated"],
        "rows":[row("id","No","1",""),row("amount",nullable,"",""),row("checksum","No","","Yes")],
        "more_rows":false,"hidden_columns":0
    }})
}

fn amount_edit_original(id: &str, amount: &str) -> Value {
    json!({"id":{"kind":"text","text":id},"amount":{"kind":"text","text":amount}})
}

fn amount_edit_statement(original: &Value, replacement: &str) -> Value {
    let id = &original["id"]["text"];
    json!({
        "sql":"UPDATE orders SET amount = ? WHERE id = ?","args":[replacement,id],
        "guard":{"sql":"SELECT id, amount FROM orders WHERE id = ?","args":[id],"original":original}
    })
}

#[test]
fn multiple_row_update_uses_one_plan_and_replaces_matching_key_edits_only() {
    let host = table_browser_fixture(json!({"grid":multiple_row_update_grid("text")}));
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    driver_response(&host, "columns", multiple_row_update_metadata("Yes"));
    let mut old_updates = Vec::new();
    for (index, id, amount, replacement) in [("1", "2", "51", "81"), ("2", "3", "74", "84")] {
        old_updates.push(amount_edit_statement(&amount_edit_original(id, amount), replacement));
        let response = json!({"updates":old_updates,"change_digest":ROW_CHANGE_RECEIPT});
        host.process_once(PROGRAM, &["plan"], ProcessFixture::ok(response.to_string().into_bytes()));
        let epoch = SESSION.with(|session| session.borrow().grid_epoch);
        select_row(&host, &format!("grid-{epoch}"), index);
        host.answer_pick(&[0]).answer_pick(&[0]).answer_input(replacement);
        click(&host, "edit-row");
    }
    let previous = last_driver_request(&host, "plan")["changes"].clone();
    assert_eq!(previous[0]["original"]["checksum"]["text"], "checksum two");
    assert!(rendered(&host).contains("Review (2)"));
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_rows(&host, &format!("grid-{epoch}"), &["1", "0"]);
    let action = data_action_labels(&host).iter().position(|label| label == "Update multiple rows…").expect("multiple editable rows");
    let action = u32::try_from(action).unwrap();

    let before = spawn_count(&host);
    host.answer_pick(&[]);
    click(&host, "update-multiple-rows");
    assert_eq!(spawn_count(&host), before);
    host.answer_pick(&[0, 1]).answer_pick(&[0]).answer_pick(&[0]).dismiss_input();
    click(&host, "update-multiple-rows");
    assert_eq!(spawn_count(&host), before + 1, "only column metadata is read upon value cancellation");
    assert_eq!(workspace(|workspace| json!(workspace.changes)), Some(previous.clone()));
    assert_eq!(workspace(|workspace| workspace.change_digest.clone()).as_deref(), Some(ROW_CHANGE_RECEIPT));

    let first = amount_edit_original("1", "42");
    let second = amount_edit_original("2", "51");
    let statements = json!([old_updates[1], amount_edit_statement(&first, "99"), amount_edit_statement(&second, "99")]);
    let digest = "b".repeat(64);
    driver_response(&host, "plan", json!({"updates":statements,"change_digest":digest}));
    let before = host.calls().len();
    host.answer_pick(&[action]).answer_pick(&[1, 0, 1]).answer_pick(&[0]).answer_pick(&[0]).answer_input("99");
    click(&host, "data-actions");
    let calls = host.calls();
    let operations = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) => command.args.first().map(String::as_str),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(operations, ["columns", "plan"]);
    assert!(calls[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Choose rows to stage for editing") && options.many
            && items.iter().map(|item| item.label.as_str()).eq(["Row 1","Row 2","Row 3"])
            && items.iter().map(|item| item.picked).eq([true,true,false]))));
    assert!(calls[before..].iter().any(|call| matches!(call, Call::QuickPick { items, options }
        if options.title.as_deref() == Some("Choose a column for the selected rows")
            && items.iter().map(|item| item.label.as_str()).eq(["amount"]))));
    assert!(calls[before..].iter().any(|call| matches!(call, Call::QuickPick { items, .. }
        if items.iter().map(|item| item.label.as_str()).eq(["Enter value","Set NULL"]))));
    assert!(calls[before..].iter().any(|call| matches!(call, Call::InputBox(options) if options.prompt.as_deref() == Some("Replacement value"))));
    let planned = last_driver_request(&host, "plan");
    assert_eq!(
        planned["changes"],
        json!([
            previous[1],
            {"kind":"update","column":"amount","original":first,"replacement":{"kind":"text","text":"99"}},
            {"kind":"update","column":"amount","original":second,"replacement":{"kind":"text","text":"99"}}
        ])
    );
    assert!(planned.get("reviewed_change_digest").is_none());
    let output = rendered(&host);
    assert!(output.contains("Staged 2 rows for update.") && output.contains("Staged changes (3)"), "{output}");
    let before = spawn_count(&host);
    host.answer_pick(&[0]);
    click(&host, "apply");
    assert_eq!(spawn_count(&host), before);
    driver_response(&host, "apply", json!({}));
    host.answer_pick(&[1]);
    click(&host, "apply");
    let applied = last_driver_request(&host, "apply");
    assert_eq!(applied["changes"], planned["changes"]);
    assert_eq!(applied["reviewed_change_digest"], digest);
}

#[test]
fn multiple_row_update_blocks_invalid_preview_and_unavailable_null() {
    let host = table_browser_fixture(json!({"grid":multiple_row_update_grid("blob")}));
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    driver_response(&host, "columns", multiple_row_update_metadata("No"));
    let before = host.calls().len();
    host.answer_pick(&[0, 1]);
    click(&host, "update-multiple-rows");
    let calls = host.calls();
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["plan"] || command.args == ["apply"])));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::InputBox(_))));
    assert!(rendered(&host).contains("No visible writable column has a complete value in every selected row."));
    assert_eq!(workspace(|workspace| workspace.changes.len()), Some(0));

    let before = host.calls().len();
    host.answer_pick(&[2, 0]).answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "update-multiple-rows");
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::QuickPick { items, .. }
        if items.iter().map(|item| item.label.as_str()).eq(["Enter value"]))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["plan"] || command.args == ["apply"])));
    assert_eq!(workspace(|workspace| workspace.changes.len()), Some(0));

    let mut missing_key = multiple_row_update_metadata("Yes");
    missing_key["grid"]["rows"][0][4]["text"] = json!("");
    host.process_once(PROGRAM, &["columns"], ProcessFixture::ok(missing_key.to_string().into_bytes()));
    let before = host.calls().len();
    host.answer_pick(&[0, 2]);
    click(&host, "update-multiple-rows");
    assert!(rendered(&host).contains("Changing several rows needs a complete primary key for every selected row."));
    let calls = host.calls();
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(command) if command.args != ["columns"])));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::InputBox(_))));
    assert_eq!(workspace(|workspace| workspace.changes.len()), Some(0));
}

#[test]
fn multiple_row_update_is_unavailable_for_a_read_only_profile() {
    let host = server_table_fixture(json!({"grid":multiple_row_update_grid("text")}));
    assert!(!data_action_labels(&host).iter().any(|label| label == "Update multiple rows…"));
    let before = host.calls().len();
    click(&host, "enable-edits");
    click(&host, "update-multiple-rows");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
}

#[test]
fn read_only_profiles_cannot_stage_row_inserts_or_deletes() {
    let host = server_table_fixture(json!({"grid":grid("42")}));
    assert_eq!(last_driver_request(&host, "data")["source"]["read_only"], true);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "0");

    let before = host.calls().len();
    click(&host, "enable-edits");
    click(&host, "insert-row");
    click(&host, "delete-row");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
    assert!(!rendered(&host).contains("Review (1)"));
}

#[test]
fn row_inspector_uses_the_selected_row_without_enabling_writes_or_resetting_data() {
    let mut data = grid("preview amount");
    data["rows"][0][1]["kind"] = json!("truncated");
    data["more_rows"] = json!(true);
    let host = server_table_fixture(json!({"grid":data}));
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    host.answer_pick(&[0]).answer_pick(&[1]);
    click(&host, "add-sort");
    click(&host, "next");
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    let sorts = json!([{"column":"id","direction":"desc"}]);
    assert_table_browser_request(&host, 1, &filters, &sorts);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "0");
    let inspected_value = "Complete amount value\nfor inspection";
    driver_response(
        &host,
        "inspect-row",
        json!({"row_inspection":{"columns":[
            {"name":"id","type":"integer","kind":"text","text":"1","bytes":1,"truncated":false},
            {"name":"amount","type":"text","kind":"text","text":inspected_value,"bytes":inspected_value.len(),"truncated":false},
            {"name":"notes","type":"text","kind":"text","text":"Clipped notes","bytes":9000,"truncated":true}
        ],"hidden_columns":0}}),
    );
    let before = host.calls().len();
    click(&host, "inspect-row");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. })));
    let request = last_driver_request(&host, "inspect-row");
    assert_eq!(request["source"]["read_only"], true);
    assert_eq!(request["object"]["schema"], "public");
    assert_eq!(request["object"]["name"], "orders");
    assert_eq!(request["row"], json!({"id":{"kind":"text","text":"1"},"amount":{"kind":"truncated","text":"preview amount"}}));
    assert!(request.get("page").is_none());
    assert!(rendered(&host).contains("Row inspector"));
    assert_eq!(workspace(|workspace| workspace.edit_enabled), Some(false));

    host.answer_pick(&[1]);
    click(&host, "inspect-field");
    let output = rendered(&host);
    assert!(output.contains("Complete amount value"), "{output}");
    click(&host, "copy-inspected-field");
    assert!(host.calls().iter().any(|call| matches!(call, Call::WriteClipboard(text) if text == inspected_value)));
    host.answer_pick(&[2]);
    click(&host, "inspect-field");
    let before_copy = host.calls().len();
    click(&host, "copy-inspected-field");
    assert!(host.calls()[before_copy..].iter().all(|call| !matches!(call, Call::WriteClipboard(_))));

    click(&host, "back-from-inspection");
    let output = rendered(&host);
    assert!(output.contains("Rows 51–51") && output.contains("preview amount") && !output.contains("Row inspector"), "{output}");
    assert_eq!(workspace(|workspace| workspace.edit_enabled), Some(false));
    click(&host, "next");
    assert_table_browser_request(&host, 2, &filters, &sorts);
    assert!(host.calls().iter().all(|call| !matches!(call, Call::Spawn(command) if command.args == ["plan"] || command.args == ["apply"])));
}

#[test]
fn inspector_field_export_reuses_the_original_row_and_keeps_the_data_page() {
    let mut data = grid("first row");
    data["rows"].as_array_mut().unwrap().push(json!([{"kind":"text","text":"9"},{"kind":"truncated","text":"grid-only preview"}]));
    data["more_rows"] = json!(true);
    let host = server_table_fixture(json!({"grid":data}));
    click(&host, "next");
    assert_table_browser_request(&host, 1, &Value::Null, &Value::Null);
    let scope = connection_scope(&host);
    let assert_export_is_inert = || {
        let before = host.calls().len();
        click(&host, "export-inspected-field");
        assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
    };
    assert_export_is_inert();

    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "1");
    driver_response(
        &host,
        "inspect-row",
        json!({"row_inspection":{"columns":[
            {"name":"id","type":"integer","kind":"text","text":"9","bytes":1,"truncated":false},
            {"name":"amount","type":"text","kind":"text","text":"INSPECTOR_TEXT_PREVIEW","bytes":9000,"truncated":true},
            {"name":"attachment","type":"bytea","kind":"blob","text":"deadbeef","bytes":9000,"truncated":true},
            {"name":"missing","type":"text","kind":"null","text":"","bytes":0,"truncated":false}
        ],"hidden_columns":0}}),
    );
    click(&host, "inspect-row");
    let original = json!({"id":{"kind":"text","text":"9"},"amount":{"kind":"truncated","text":"grid-only preview"}});
    assert_eq!(last_driver_request(&host, "inspect-row")["row"], original);
    driver_response(&host, "export-field", json!({"field_export":{"bytes":9000}}));
    host.answer_pick(&[1]);
    click(&host, "inspect-field");
    let before_export = spawn_count(&host);
    host.dismiss_input();
    click(&host, "export-inspected-field");
    assert_eq!(spawn_count(&host), before_export);
    host.answer_input("../escape.txt");
    click(&host, "export-inspected-field");
    assert_eq!(spawn_count(&host), before_export);
    assert!(rendered(&host).contains("INSPECTOR_TEXT_PREVIEW"));

    for (index, name, kind, path, preview) in
        [(1, "amount", "text", "amount.txt", "INSPECTOR_TEXT_PREVIEW"), (2, "attachment", "blob", "attachment.bin", "deadbeef")]
    {
        host.answer_pick(&[index]);
        click(&host, "inspect-field");
        host.answer_input(path);
        click(&host, "export-inspected-field");
        let request = last_driver_request(&host, "export-field");
        assert_eq!(request["source"]["read_only"], true);
        assert_eq!(request["object"], json!({"schema":"public","name":"orders","kind":"table"}));
        assert_eq!(request["row"], original);
        assert_eq!(request["field"], name);
        assert_eq!(request["field_kind"], kind);
        assert_eq!(request["transfer"], json!({"path":path}));
        assert!(!request.to_string().contains(preview), "{request}");
        assert!(request.get("page").is_none());
        let output = rendered(&host);
        assert!(output.contains(path) && output.contains(preview), "{output}");
        assert_eq!(workspace(|workspace| workspace.page), Some(1));
    }
    assert_eq!(spawn_count(&host), before_export + 2);

    host.answer_pick(&[3]);
    click(&host, "inspect-field");
    let output = rendered(&host);
    assert!(output.contains("SQL NULL") && !output.contains("export-inspected-field"), "{output}");
    assert_export_is_inert();
    click(&host, "back-from-inspection");
    assert_eq!(connection_scope(&host), scope);
    let output = rendered(&host);
    assert!(output.contains("Rows 51–52") && output.contains("grid-only preview"), "{output}");
    assert_export_is_inert();
}

#[test]
fn row_deletion_rejects_incomplete_original_rows() {
    for issue in ["truncated cell", "hidden column"] {
        let mut data = grid("42");
        if issue == "truncated cell" {
            data["rows"][0][1]["kind"] = json!("truncated");
        } else {
            data["hidden_columns"] = json!(1);
        }
        let host = table_browser_fixture(json!({"grid":data}));
        host.answer_pick(&[1]);
        click(&host, "enable-edits");
        let epoch = SESSION.with(|session| session.borrow().grid_epoch);
        select_row(&host, &format!("grid-{epoch}"), "0");
        let before = spawn_count(&host);
        click(&host, "delete-row");
        assert_eq!(spawn_count(&host), before, "{issue}");
        assert!(!rendered(&host).contains("Review (1)"), "{issue}");
    }
}

#[test]
fn extracts_utf16_ranges_without_splitting_emoji() {
    let text = "SELECT '😀';\nSELECT 2;";
    assert_eq!(selection(text, Range::line(0, 8, 10)), Some("😀"));
    assert_eq!(selection(text, Range::line(0, 8, 9)), None);
}

#[test]
fn csv_escapes_cells_and_formula_prefixes() {
    let grid: Grid = serde_json::from_value(json!({
        "columns":["a","b"], "rows":[[{"kind":"text","text":"=1+1"}, {"kind":"text","text":"a,\"b\""}]],
        "more_rows":false, "hidden_columns":0
    }))
    .unwrap();
    assert_eq!(csv(&grid, None, None), "\"a\",\"b\"\r\n\"'=1+1\",\"a,\"\"b\"\"\"");
}

#[test]
fn column_comparison_pages_remote_catalog_and_copies_complete_changed_metadata() {
    let host = table_browser_fixture(json!({"grid":grid("order data")}));
    host.file("archive.db", Vec::new());
    let source = json!({"schema":"","name":"orders","kind":"table"});
    let earlier = json!({"schema":"","name":"archive_orders_00","kind":"table"});
    let peer = json!({"schema":"","name":"z_orders_1100","kind":"table"});
    let first_page = json!({"objects":[earlier],"more_objects":true});
    host.process_once(PROGRAM, &["search-objects"], ProcessFixture::ok(first_page.to_string().into_bytes()));
    driver_response(&host, "search-objects", json!({"objects":[peer]}));
    let long = "prefix".repeat(65);
    let left_tail = format!("{long}source-end");
    let right_tail = format!("{long}comparison-end");
    let column = |name: &str, default: Option<&str>| json!({"name":name,"type":"text","nullable":true,"default":default,"primary_key":0,"options":""});
    let snapshot = |object: &Value, columns: &[Value]| json!({"snapshot":{"engine":"sqlite","tables":[{"object":object,"columns":columns,"facets":{},"foreign_keys":[]}]}});
    let before = snapshot(&source, &[column("amount", Some(&left_tail)), column("memo", None)]);
    let after = snapshot(&peer, &[column("memo", None), column("amount", Some(&right_tail))]);
    host.process_once(PROGRAM, &["compare-columns"], ProcessFixture::ok(before.to_string().into_bytes()));
    driver_response(&host, "compare-columns", after);
    host.answer_pick(&[0]).answer_pick(&[0]).answer_pick(&[1]).answer_pick(&[2]);
    click(&host, "compare");

    let request = last_driver_request(&host, "search-objects");
    assert_eq!(request["object_search"], json!({"query":"orders","after":earlier}));
    assert_eq!(last_driver_request(&host, "compare-columns")["object"], peer);
    let output = rendered(&host);
    assert!(output.contains("Column differences (2)") && output.contains("Shared column order") && output.contains("Default"), "{output}");
    assert_eq!(workspace(|workspace| workspace.object().unwrap().name.clone()).as_deref(), Some("orders"));
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "0");
    click(&host, &format!("copy-column-difference-{epoch}"));
    let text = host.clipboard().unwrap();
    assert!(text.contains(&left_tail) && text.contains(&right_tail));
    assert!(text.contains("archive.db · z_orders_1100"));
}

#[test]
fn csv_import_previews_then_uses_the_reviewed_file_identity() {
    let host = MockHost::new();
    host.file("archive.db", Vec::new()).file("orders.db", Vec::new()).file("incoming.csv", b"id,amount\n1,42\n".to_vec()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("42")}));
    driver_response(
        &host,
        "preview-import-csv",
        json!({"transfer":{
            "rows":1, "fields":["id","amount"], "digest":"fixture-reviewed-hash", "preview":grid("42")
        }}),
    );
    driver_response(&host, "import-csv", json!({"transfer":{"rows":1}}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host.answer_pick(&[1]);
    click(&host, "open-file");
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    host.answer_pick(&[0]);
    click(&host, "preview-import-csv");
    let view = rendered(&host);
    assert!(view.contains("Review CSV import") && view.contains("incoming.csv"));
    assert_pending_switch_is_blocked(&host);
    assert!(rendered(&host).contains("Review CSV import"));

    host.answer_pick(&[1]);
    click(&host, "apply-import-csv");
    assert!(rendered(&host).contains("Imported 1 row"));
    let envelope = host
        .calls()
        .into_iter()
        .find_map(|call| match call {
            Call::Spawn(command) if command.args == ["import-csv"] => command.stdin.map(|input| serde_json::from_slice::<Value>(&input).unwrap()),
            _ => None,
        })
        .expect("import driver request");
    assert_eq!(envelope["transfer"]["reviewed_digest"], "fixture-reviewed-hash");
    assert_eq!(envelope["transfer"]["path"], "incoming.csv");
}

#[test]
fn jsonl_import_preserves_the_reviewed_format_and_blocks_unconfirmed_replay() {
    for (response, committed) in
        [(json!({"transfer":{"rows":2}}), true), (json!({"change_outcome_unknown":true,"error":"Connection closed during commit."}), false)]
    {
        let host = table_browser_fixture(json!({"grid":grid("order data")}));
        host.manifest(include_str!("../codeyard-extension.toml"));
        host.file("a.csv", b"id\n1\n".to_vec()).file("z.jsonl", b"{\"id\":1}\n{\"id\":2}\n".to_vec());
        driver_response(&host, "preview-import-jsonl", json!({"transfer":{"rows":2,"fields":["id"],"digest":"review-token","preview":grid("1")}}));
        driver_response(&host, "import-jsonl", response);
        host.answer_pick(&[1]);
        click(&host, "enable-edits");
        host.answer_pick(&[0]);
        click(&host, "preview-import-jsonl");
        let output = rendered(&host);
        assert!(output.contains("Review JSON Lines import") && output.contains("z.jsonl"), "{output}");
        assert_eq!(last_driver_request(&host, "preview-import-jsonl")["transfer"]["path"], "z.jsonl");

        let before = spawn_count(&host);
        click(&host, "apply-import-csv");
        assert_eq!(spawn_count(&host), before, "the review only accepts its retained format");
        host.answer_pick(&[1]);
        click(&host, "apply-import-jsonl");
        assert_eq!(last_driver_request(&host, "import-jsonl")["transfer"], json!({"path":"z.jsonl","reviewed_digest":"review-token"}));
        let output = rendered(&host);
        if committed {
            assert!(output.contains("Imported 2 rows") && !output.contains("Review JSON Lines import"), "{output}");
        } else {
            assert!(output.contains("Commit outcome is unknown") && output.contains("Close review"), "{output}");
            let before_retry = spawn_count(&host);
            click(&host, "apply-import-jsonl");
            assert_eq!(spawn_count(&host), before_retry);
            click(&host, "cancel-import");
            assert!(rendered(&host).contains("order data"));
        }
    }
}

#[test]
fn sql_document_completion_offers_keywords_and_functions_without_a_database() {
    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    let keyword = complete_sql_document(&host, "sel", "ct_old", None);
    let select = keyword.items.iter().find(|item| item.label == "SELECT").expect("SELECT completion");
    assert_eq!(select.kind, CompletionKind::Keyword);
    assert_eq!(select.insert_text.as_deref(), Some("SELECT"));
    assert_eq!(select.range, Some(Range::line(0, 0, 9)));

    let function = complete_sql_document(&host, "SELECT '😀', coa", "", None);
    let coalesce = function.items.iter().find(|item| item.label.starts_with("COALESCE(")).expect("COALESCE completion");
    assert_eq!(coalesce.kind, CompletionKind::Function);
    assert_eq!(coalesce.insert_text.as_deref(), Some("COALESCE("));
    assert_eq!(coalesce.range, Some(Range::line(0, 13, 16)));
    assert!(!coalesce.snippet);
    for (prefix, suffix) in [("SELECT 'sel", "'"), ("-- sel", ""), ("SELECT /* sel", " */ 1")] {
        assert!(complete_sql_document(&host, prefix, suffix, None).items.is_empty(), "{prefix}{suffix}");
    }
    assert_eq!(spawn_count(&host), 0);
    assert!(host.storage().is_empty());
}

fn complete_sql_document(host: &MockHost, prefix: &str, suffix: &str, trigger: Option<&str>) -> CompletionList {
    let line = u32::try_from(prefix.bytes().filter(|&byte| byte == b'\n').count()).unwrap();
    let column = u32::try_from(prefix.rsplit('\n').next().unwrap().encode_utf16().count()).unwrap();
    let document = Document { uri: host.uri("scratch.sql"), language: "sql".into(), version: 1, text: format!("{prefix}{suffix}") };
    host.completion(document, Position::new(line, column), trigger).unwrap()
}

#[test]
fn sql_document_space_trigger_offers_only_local_and_connected_relations() {
    let host = MockHost::new();
    host.file("local.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    let space = |prefix, suffix| complete_sql_document(&host, prefix, suffix, Some(" ")).items;

    assert!(space("SELECT * FROM ", "").is_empty());
    let local = space("WITH recent AS (SELECT 1 AS id) SELECT * FROM ", "");
    assert_eq!(local.iter().map(|item| item.label.as_str()).collect::<Vec<_>>(), ["recent"]);
    assert_eq!(spawn_count(&host), 0);

    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"local_orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("fixture row")}));
    driver_response(&host, "sql-catalog", json!({"sql_catalog":{"tables":[{"schema":"","name":"local_orders","columns":["local_total"]}],"truncated":false}}));
    host.answer_pick(&[0]);
    click(&host, "open-file");
    let before = spawn_count(&host);
    let prefix = "SELECT '😀' FROM local_orders JOIN ";
    let items = space(prefix, "");
    let caret = u32::try_from(prefix.encode_utf16().count()).unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].kind, CompletionKind::Class);
    assert_eq!(items[0].insert_text.as_deref(), Some(r#""local_orders""#));
    assert_eq!(items[0].range, Some(Range::line(0, caret, caret)));

    for (prefix, suffix) in [
        ("SELECT ", ""),
        ("SELECT * FROM local_orders WHERE ", ""),
        ("SELECT 'FROM ", "'"),
        ("SELECT 1 -- JOIN ", ""),
        ("SELECT 1 /* FROM ", " */"),
        ("SELECT a IS DISTINCT FROM ", ""),
    ] {
        assert!(space(prefix, suffix).is_empty(), "{prefix:?}");
    }
    assert!(complete_sql_document(&host, "SELECT ", "", None).items.iter().any(|item| item.kind == CompletionKind::Keyword));
    assert_eq!(spawn_count(&host), before);
}

#[test]
fn sql_document_completion_replaces_utf16_tokens_and_isolates_connection_catalogs() {
    let host = MockHost::new();
    host.file("local.db", Vec::new());
    host.activate::<DatabaseManager>().unwrap();
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"local_orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("fixture row")}));
    driver_response(&host, "sql-catalog", json!({"sql_catalog":{"tables":[{"schema":"","name":"local_orders","columns":["local_total"]}],"truncated":false}}));
    host.answer_pick(&[0]);
    click(&host, "open-file");
    click(&host, "query");
    let local = || complete_sql_document(&host, "SELECT o.lo", " FROM local_orders AS o", None);
    let contains_local = |items: CompletionList| items.items.iter().any(|item| item.insert_text.as_deref() == Some(r#""local_total""#));
    let before = spawn_count(&host);
    assert!(contains_local(local()));
    assert_eq!(spawn_count(&host), before);

    for (operation, response) in [
        ("objects", json!({"objects":[{"schema":"sales","name":"orders","kind":"table"}]})),
        ("sql-catalog", json!({"sql_catalog":{"tables":[{"schema":"sales","name":"orders","columns":["total_amount"]}],"truncated":false}})),
    ] {
        host.process_once(PROGRAM, &[operation], ProcessFixture::ok(response.to_string().into_bytes()));
    }
    add_fixture_server(&host);
    click(&host, "query");
    assert_eq!(workspace(|workspace| workspace.source.engine()), Some(driver::Engine::Postgres), "{}", rendered(&host));
    let before = spawn_count(&host);
    let relation_prefix = r#"SELECT '😀' FROM "sales"."#;
    let prefix = format!("{relation_prefix}ord");
    let relation = complete_sql_document(&host, &prefix, "_old", Some("."));
    let orders = relation
        .items
        .iter()
        .find(|item| item.insert_text.as_deref() == Some(r#""orders""#))
        .unwrap_or_else(|| panic!("qualified table completion missing: {relation:?}"));
    let utf16 = |text: &str| u32::try_from(text.encode_utf16().count()).unwrap();
    assert_eq!(orders.range, Some(Range::line(0, utf16(relation_prefix), utf16(&prefix) + 4)));

    let member_prefix = "SELECT '😀', o.";
    let prefix = format!("{member_prefix}\"tot");
    let member = complete_sql_document(&host, &prefix, r#"_old" FROM "sales"."orders" AS o"#, Some("\""));
    let amount = member.items.iter().find(|item| item.insert_text.as_deref() == Some(r#""total_amount""#)).expect("alias-qualified column completion");
    assert_eq!(amount.range, Some(Range::line(0, utf16(member_prefix), utf16(&prefix) + 5)));
    assert!(!contains_local(local()));
    assert_eq!(spawn_count(&host), before);

    host.answer_pick(&[0]);
    click(&host, "switch-connection");
    let before = spawn_count(&host);
    assert!(contains_local(local()));
    let sales = || complete_sql_document(&host, "SELECT o.tot", " FROM sales.orders AS o", None);
    assert!(!sales().items.iter().any(|item| item.insert_text.as_deref() == Some(r#""total_amount""#)));
    assert_eq!(spawn_count(&host), before);
    click(&host, "disconnect");
    assert!(connection_scope(&host).is_none());
    let before = spawn_count(&host);
    assert!(!contains_local(local()));
    assert!(complete_sql_document(&host, "sel", "", None).items.iter().any(|item| item.label == "SELECT"));
    assert_eq!(spawn_count(&host), before);
}

#[test]
fn sql_document_completion_uses_cached_write_targets() {
    let host = MockHost::new();
    host.file("shop.db", Vec::new()).answer_pick(&[0]);
    driver_response(
        &host,
        "objects",
        json!({"objects":[
            {"schema":"","name":"buyers","kind":"table"},
            {"schema":"","name":"orders","kind":"table"}
        ]}),
    );
    driver_response(&host, "data", json!({"grid":grid("42")}));
    driver_response(
        &host,
        "sql-catalog",
        json!({"sql_catalog":{"tables":[
            {"schema":"","name":"buyers","columns":["customer_email"]},
            {"schema":"","name":"orders","columns":["total_amount"]}
        ],"truncated":false}}),
    );
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    let before = spawn_count(&host);
    for prefix in ["UPDATE ", "INSERT INTO "] {
        let prefix = format!("{prefix}ord");
        let completions = complete_sql_document(&host, &prefix, "_old", None);
        let first = completions.items.first().expect("target completion");
        assert_eq!(first.insert_text.as_deref(), Some(r#""orders""#));
        let caret = u32::try_from(prefix.len()).unwrap();
        assert_eq!(first.range, Some(Range::line(0, caret - 3, caret + 4)));
    }
    let statement = "UPDATE orders AS o SET total_amount = 1 WHERE o.";
    let completions = complete_sql_document(&host, statement, "", Some("."));
    let first = completions.items.first().expect("target alias column completion");
    assert_eq!(first.insert_text.as_deref(), Some(r#""total_amount""#));
    let caret = u32::try_from(statement.len()).unwrap();
    assert_eq!(first.range, Some(Range::line(0, caret, caret)));
    assert!(completions.items.iter().all(|item| item.insert_text.as_deref() != Some(r#""customer_email""#)));
    assert_eq!(spawn_count(&host), before);
}

#[test]
fn navigator_filters_objects_and_opens_the_selected_table() {
    let host = MockHost::new();
    host.file("shop.db", Vec::new()).answer_pick(&[0]);
    driver_response(
        &host,
        "objects",
        json!({"objects":[
            {"schema":"public","name":"customers","kind":"table"},
            {"schema":"public","name":"orders","kind":"table"}
        ]}),
    );
    driver_response(&host, "data", json!({"grid":grid("42")}));
    driver_response(
        &host,
        "sql-catalog",
        json!({"sql_catalog":{"tables":[{"schema":"public","name":"customers","columns":["customer_email"]}],"truncated":false}}),
    );
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    assert!(rendered(&host).contains("public.customers"));
    change_text(&host, "object-search", "ord");
    let filtered = host.render(VIEW).unwrap();
    assert!(!filtered.to_string().contains("\"key\":\"object-0\""));
    assert!(filtered.to_string().contains("\"key\":\"object-1\""));
    select_row(&host, "database-objects", "object-1");
    let output = rendered(&host);
    assert!(output.contains("public.orders") && output.contains("Current · table"));
    click(&host, "query");
    let output = rendered(&host);
    assert!(output.contains("code-suggestions") && output.contains("SELECT") && output.contains("amount"), "{output}");
    assert!(output.contains(r#"\"public\".\"orders\""#), "{output}");
    assert!(output.contains("public.customers.customer_email"), "{output}");
    let before = spawn_count(&host);
    click(&host, "query");
    assert_eq!(spawn_count(&host), before, "the connection reuses its catalog");
    click(&host, "refresh");
    assert_eq!(spawn_count(&host), before + 2, "refresh reloads the objects and completion catalog");
}

#[test]
fn background_sql_catalog_supports_document_completion_from_the_data_pane() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("table preview remains visible")}));
    let catalog = |column| json!({"sql_catalog":{"tables":[{"schema":"","name":"orders","columns":[column]}],"truncated":false}});
    for response in [catalog("initial_total"), catalog("refreshed_total"), json!({"error":"Schema suggestions unavailable"})] {
        host.process_once(PROGRAM, &["sql-catalog"], ProcessFixture::ok(response.to_string().into_bytes()));
    }
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Data));
    assert!(rendered(&host).contains("table preview remains visible"));
    let catalog_calls = || host.ran().iter().filter(|command| command.args == ["sql-catalog"]).count();
    let offers = |prefix, column| {
        let before = spawn_count(&host);
        let items = complete_sql_document(&host, prefix, " FROM orders AS o", None);
        assert_eq!(spawn_count(&host), before, "document completion should only read cached metadata");
        items.items.iter().any(|item| item.insert_text.as_deref() == Some(column))
    };
    assert_eq!(catalog_calls(), 1);
    assert!(offers("SELECT o.ini", r#""initial_total""#));

    host.command("refresh-sql-suggestions", Value::Null).unwrap();
    assert_eq!(catalog_calls(), 2);
    assert!(offers("SELECT o.ref", r#""refreshed_total""#));
    assert!(!offers("SELECT o.ini", r#""initial_total""#));
    host.command("refresh-sql-suggestions", Value::Null).unwrap();
    assert_eq!(catalog_calls(), 3);
    assert!(offers("SELECT o.ref", r#""refreshed_total""#), "a failed refresh leaves the last good metadata");

    assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Data));
    assert!(rendered(&host).contains("table preview remains visible"));
    assert_ne!(last_driver_request(&host, "sql-catalog")["object"], Value::Null);
    click(&host, "query");
    assert!(rendered(&host).contains("orders.refreshed_total"));
    assert_eq!(catalog_calls(), 3, "the SQL pane reuses the complete cached result");
}

#[test]
fn completion_retries_and_reprioritizes_a_partial_catalog_after_selecting_an_object() {
    let host = MockHost::new();
    host.file("wide.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"},{"schema":"","name":"receipts","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("42")}));
    for response in [
        json!({"error":"Catalog lookup timed out"}),
        json!({"sql_catalog":{"tables":[{"schema":"","name":"orders","columns":["order_total"]}],"truncated":true}}),
        json!({"error":"Catalog lookup timed out"}),
        json!({"sql_catalog":{"tables":[{"schema":"","name":"receipts","columns":["receipt_total"]}],"truncated":true}}),
    ] {
        host.process_once(PROGRAM, &["sql-catalog"], ProcessFixture::ok(response.to_string().into_bytes()));
    }
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");

    click(&host, "query");
    assert!(rendered(&host).contains("orders.order_total"));
    assert_eq!(last_driver_request(&host, "sql-catalog")["object"]["name"], "orders");

    select_row(&host, "database-objects", "object-1");
    assert_eq!(last_driver_request(&host, "sql-catalog")["object"]["name"], "receipts");
    let cached = complete_sql_document(&host, "SELECT o.ord", " FROM orders AS o", None);
    assert!(cached.items.iter().any(|item| item.insert_text.as_deref() == Some(r#""order_total""#)));

    click(&host, "query");
    assert!(rendered(&host).contains("receipts.receipt_total"));
    assert_eq!(last_driver_request(&host, "sql-catalog")["object"]["name"], "receipts");
    let before = spawn_count(&host);
    click(&host, "query");
    assert_eq!(spawn_count(&host), before);
}

#[test]
fn postgres_query_view_refreshes_the_search_path_preference_for_a_shared_table_name() {
    fn suggestions(node: &Value) -> Option<&[Value]> {
        node.pointer("/element/code-suggestions/items")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .or_else(|| node.get("children")?.as_array()?.iter().find_map(suggestions))
    }

    let host = MockHost::new();
    host.activate::<DatabaseManager>().unwrap();
    driver_response(
        &host,
        "objects",
        json!({"objects":[
            {"schema":"archive","name":"orders","kind":"table"}, {"schema":"public","name":"orders","kind":"table"}
        ]}),
    );
    driver_response(&host, "data", json!({"grid":grid("42")}));
    for preferred in ["public", "archive"] {
        let catalog = json!({"sql_catalog":{"truncated":false,"tables":[
            {"schema":"archive","name":"orders","columns":["total_archived"],"unqualified_visible":preferred == "archive"},
            {"schema":"public","name":"orders","columns":["total_current"],"unqualified_visible":preferred == "public"}
        ]}});
        host.process_once(PROGRAM, &["sql-catalog"], ProcessFixture::ok(catalog.to_string().into_bytes()));
    }
    add_fixture_server(&host);
    click(&host, "query");
    for preferred in ["public", "archive"] {
        let view = host.render(VIEW).unwrap();
        let items = suggestions(&view).unwrap();
        let hints: Vec<_> = items.iter().filter(|item| item["label"] == "orders").map(|item| item["insert_text"].as_str().unwrap()).collect();
        assert_eq!(hints, [format!(r#""{preferred}"."orders""#)]);
        for qualified in ["public.orders.total_current", "archive.orders.total_archived"] {
            assert!(items.iter().any(|item| item["label"] == qualified));
        }
        if preferred == "public" {
            click(&host, "refresh");
        }
    }
}

#[test]
fn navigator_search_opens_objects_outside_the_initial_catalog_and_pages_by_identity() {
    let host = MockHost::new();
    host.file("wide.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"a_first","kind":"table"}],"more_objects":true}));
    driver_response(&host, "data", json!({"grid":grid("42")}));
    let late = json!({"schema":"","name":"z_1100","kind":"table"});
    driver_response(&host, "search-objects", json!({"objects":[late],"more_objects":true}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    submit_text(&host, "object-search", "z_");
    assert_eq!(last_driver_request(&host, "search-objects")["object_search"], json!({"query":"z_"}));
    let result_key = workspace(|workspace| workspace.object_row_key(0)).unwrap();
    select_row(&host, "database-objects", &result_key);
    assert_eq!(last_driver_request(&host, "data")["object"], late);
    click(&host, "search-next");
    assert_eq!(last_driver_request(&host, "search-objects")["object_search"], json!({"query":"z_","after":late}));
    let before = spawn_count(&host);
    select_row(&host, "database-objects", &result_key);
    assert_eq!(spawn_count(&host), before, "selection from the old page is ignored");
    click(&host, "search-previous");
    assert_eq!(last_driver_request(&host, "search-objects")["object_search"], json!({"query":"z_"}));
    click(&host, "refresh");
    assert_eq!(last_driver_request(&host, "data")["object"], late, "refresh preserves selection beyond the initial catalog");
    click(&host, "reset-object-search");
    assert_eq!(workspace(|workspace| workspace.object().map(|object| object.name.clone())).flatten().as_deref(), Some("z_1100"));
}

#[test]
fn failed_object_search_keeps_the_applied_page_and_selection() {
    let host = table_browser_fixture(json!({"grid":grid("42")}));
    let object = workspace(|workspace| workspace.object().cloned()).flatten().unwrap();
    workspace(|workspace| {
        let mut page = object_catalog::SearchPage::default();
        page.query = "orders".into();
        page.objects.push(object.clone());
        workspace.object_catalog = Some(page);
    });
    driver_response(&host, "search-objects", json!({"error":"Catalog temporarily unavailable"}));
    submit_text(&host, "object-search", "new search");
    let output = rendered(&host);
    assert!(output.contains("Catalog temporarily unavailable") && output.contains(&object.label()), "{output}");
    assert_eq!(workspace(|workspace| workspace.object_catalog.as_ref().unwrap().query.clone()).as_deref(), Some("orders"));
    assert_eq!(workspace(|workspace| workspace.object().cloned()).flatten(), Some(object));
}

fn scoped_relationships_fixture(host: &MockHost, limited: bool) {
    driver_response(host, "schema-snapshot", json!({"error":"Full schema exceeds the catalog limit."}));
    driver_response(
        host,
        "object-relationships",
        json!({"snapshot":{"engine":"sqlite","relationships_limited":limited,"tables":[
            {"object":{"schema":"","name":"orders","kind":"table"},"columns":[],"facets":{},"foreign_keys":[
                {"name":"order_company", "target_schema":"", "target_name":"z_companies_1100",
                 "columns":[{"from":"company_id","to":"id"}],"on_update":"NO ACTION","on_delete":"RESTRICT","match":"NONE"}
            ]},
            {"object":{"schema":"","name":"z_companies_1100","kind":"table"},"columns":[],"facets":{},"foreign_keys":[]}
        ]}}),
    );
}

fn current_relationship_action(prefix: &str) -> String {
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    format!("{prefix}-{epoch}")
}

#[test]
fn relationships_use_focused_metadata_and_open_peers_outside_the_navigator() {
    let host = table_browser_fixture(json!({"grid":grid("order row")}));
    scoped_relationships_fixture(&host, true);
    click(&host, "relationships");
    let request = last_driver_request(&host, "object-relationships");
    assert_eq!(request["object"], json!({"schema":"","name":"orders","kind":"table"}));
    assert!(host.ran().iter().all(|command| command.args != ["schema-snapshot"]));
    let output = rendered(&host);
    assert!(output.contains("z_companies_1100") && output.contains("company_id") && output.contains("Open related object"));
    assert!(output.contains(r#""banner":{"text":"Some foreign-key details are hidden from the current account.","tone":"warning"}"#), "{output}");
    let open = current_relationship_action("open-related-object");
    let copy = current_relationship_action("copy-diagram");
    click(&host, &copy);
    assert!(host.clipboard().unwrap().contains("z_companies_1100"));

    host.answer_pick(&[0]);
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(json!({"grid":grid("company row")}).to_string().into_bytes()));
    click(&host, &open);
    assert_eq!(last_driver_request(&host, "data")["object"]["name"], "z_companies_1100");
    assert!(rendered(&host).contains("company row"));
    assert!(!rendered(&host).contains("foreign-key details are hidden"));
    assert_eq!(workspace(|workspace| workspace.object().unwrap().name.clone()).as_deref(), Some("z_companies_1100"));
    let before = host.calls().len();
    click(&host, &open);
    click(&host, &copy);
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::WriteClipboard(_))));
}

#[test]
fn relationships_distinguish_limited_visibility_from_an_empty_catalog() {
    let host = table_browser_fixture(json!({"grid":grid("order row")}));
    let snapshot = json!({"engine":"sqlite","tables":[
        {"object":{"schema":"","name":"orders","kind":"table"},"columns":[],"facets":{},"foreign_keys":[]}
    ]});
    let mut limited = snapshot.clone();
    limited["relationships_limited"] = true.into();
    let response = json!({"snapshot":limited});
    host.process_once(PROGRAM, &["object-relationships"], ProcessFixture::ok(response.to_string().into_bytes()));
    driver_response(&host, "object-relationships", json!({"snapshot":snapshot}));

    click(&host, "relationships");
    let output = rendered(&host);
    assert!(output.contains("No foreign keys are visible. Some foreign-key details are hidden from the current account."), "{output}");
    assert!(!output.contains("No visible foreign keys found for this object."), "{output}");

    click(&host, "relationships");
    let output = rendered(&host);
    assert!(output.contains("No visible foreign keys found for this object."), "{output}");
    assert!(!output.contains("foreign-key details are hidden"), "{output}");
}

#[test]
fn permission_change_while_opening_a_relationship_peer_keeps_the_focal_view() {
    let host = table_browser_fixture(json!({"grid":grid("order row")}));
    scoped_relationships_fixture(&host, false);
    click(&host, "relationships");
    let open = current_relationship_action("open-related-object");
    let denied = json!({"error":"Permission changed before opening the peer."});
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(denied.to_string().into_bytes()));
    host.answer_pick(&[0]);
    click(&host, &open);
    let output = rendered(&host);
    assert!(output.contains("Permission changed before opening the peer") && output.contains("Open related object"));
    assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Relationships));
    assert_eq!(workspace(|workspace| workspace.object().unwrap().name.clone()).as_deref(), Some("orders"));

    click(&host, "relationships");
    assert_ne!(open, current_relationship_action("open-related-object"));
    let before = host.calls().len();
    click(&host, &open);
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. })));
}

#[test]
fn connection_menu_creates_a_scoped_sqlite_backup() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("42")}));
    driver_response(&host, "backup-sqlite", json!({"backup":{"bytes":4096}}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host.answer_pick(&[2]).answer_input("safe-copy.sqlite");
    click(&host, "connection-actions");
    assert!(rendered(&host).contains("SQLite snapshot saved to safe-copy.sqlite"));
    let calls = host.calls();
    let command = calls
        .iter()
        .find_map(|call| match call {
            Call::Spawn(command) if command.args == ["backup-sqlite"] => Some(command),
            _ => None,
        })
        .expect("backup driver request");
    assert_eq!(command.cwd.as_deref(), Some("file:///work"));
    let payload: Value = serde_json::from_slice(command.stdin.as_deref().unwrap()).unwrap();
    assert_eq!(payload["transfer"]["path"], "safe-copy.sqlite");
}

#[test]
fn verified_sqlite_backup_uses_the_current_file_and_keeps_the_data_page() {
    let mut data = grid("retained table data");
    data["more_rows"] = json!(true);
    let host = table_browser_fixture(json!({"grid":data}));
    host.answer_pick(&[1]).answer_pick(&[5]).answer_input("10");
    click(&host, "add-filter");
    click(&host, "next");
    let filters = json!([{"column":"amount","operator":"greater_than","term":"10"}]);
    assert_table_browser_request(&host, 1, &filters, &Value::Null);
    let scope = connection_scope(&host);
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    let menu = active_connection_labels(&host);
    assert!(menu.iter().any(|label| label == "Back up SQLite database…"));
    let backup = connection_landing_action(&menu, "Create verified SQLite backup…");

    let before = host.calls().len();
    host.dismiss_input();
    click(&host, "backup-sqlite-verified");
    let calls = host.calls();
    assert!(calls[before..].iter().any(|call| matches!(call, Call::InputBox(options)
        if options.value.as_deref() == Some("orders-verified-backup.sqlite3"))));
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::Spawn(_))));
    assert!(rendered(&host).contains("Page 2"));
    for path in ["../outside.sqlite3", "copy.txt"] {
        host.answer_input(path);
        click(&host, "backup-sqlite-verified");
        let output = rendered(&host);
        assert!(output.contains("Enter a workspace-relative backup path ending in .db, .sqlite or .sqlite3.") && output.contains("Page 2"), "{output}");
        assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::Spawn(_))));
    }

    driver_response(&host, "backup-sqlite-verified", json!({"backup":{"bytes":8192,"verified":true}}));
    let before = host.calls().len();
    host.answer_pick(&[backup]).answer_input("snapshots/orders.sqlite3");
    click(&host, "connection-actions");
    let calls = host.calls();
    let commands = calls[before..]
        .iter()
        .filter_map(|call| match call {
            Call::Spawn(command) => Some(command),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].args, ["backup-sqlite-verified"]);
    assert_eq!(commands[0].cwd.as_deref(), Some("file:///work"));
    let request = last_driver_request(&host, "backup-sqlite-verified");
    assert_eq!(request["source"]["engine"], "sqlite");
    assert_eq!(request["source"]["path"], driver::path(&host.uri("orders.db")));
    assert_eq!(request["transfer"], json!({"path":"snapshots/orders.sqlite3"}));
    for field in ["object", "sql", "page", "filters", "parameters", "changes"] {
        assert!(request.get(field).is_none(), "{field} was included in the backup request");
    }
    let output = rendered(&host);
    assert!(
        output.contains("Verified SQLite backup saved to snapshots/orders.sqlite3 · 8192 bytes.")
            && output.contains("Page 2")
            && output.contains("retained table data"),
        "{output}"
    );
    assert_eq!(connection_scope(&host), scope);
    assert_eq!(SESSION.with(|session| session.borrow().grid_epoch), epoch);
    assert!(calls[before..].iter().all(|call| !matches!(call, Call::WriteFile { .. } | Call::DeleteFile(_) | Call::Rename { .. })));
    click(&host, "next");
    assert_table_browser_request(&host, 2, &filters, &Value::Null);
}

#[test]
fn verified_sqlite_backup_rejects_failed_or_unproven_driver_results() {
    let host = table_browser_fixture(json!({"grid":grid("table preview")}));
    click(&host, "query");
    let draft = "SELECT 'retain SQL draft'";
    edit_active_query(&host, draft);
    let unproven = "The driver did not confirm the SQLite backup integrity check.";
    for (reply, error) in [
        (json!({"error":"The backup copy did not pass the integrity check."}), "The backup copy did not pass the integrity check."),
        (json!({}), "The driver did not return a SQLite backup result."),
        (json!({"backup":{"bytes":4096}}), unproven),
        (json!({"backup":{"bytes":4096,"verified":false}}), unproven),
    ] {
        host.process_once(PROGRAM, &["backup-sqlite-verified"], ProcessFixture::ok(reply.to_string().into_bytes()));
        let before = spawn_count(&host);
        host.answer_input("candidate.sqlite3");
        click(&host, "backup-sqlite-verified");
        assert_eq!(spawn_count(&host), before + 1);
        let output = rendered(&host);
        assert!(output.contains(error) && output.contains(draft) && !output.contains("Verified SQLite backup saved"), "{output}");
        assert_eq!(workspace(|workspace| workspace.pane), Some(Pane::Query));
    }
}

#[test]
fn verified_sqlite_backup_is_unavailable_for_server_connections() {
    let host = server_table_fixture(json!({"grid":grid("server table preview")}));
    assert!(!active_connection_labels(&host).iter().any(|label| label == "Create verified SQLite backup…"));
    let before = host.calls().len();
    click(&host, "backup-sqlite-verified");
    assert!(host.calls()[before..].iter().all(|call| !matches!(call, Call::QuickPick { .. } | Call::InputBox(_) | Call::Spawn(_))));
    assert!(!rendered(&host).contains("Verified SQLite backup saved"));
}

#[test]
fn an_empty_database_shows_an_empty_state_not_a_blank_pane() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[]}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    let output = rendered(&host);
    assert!(output.contains("No tables or views"), "{output}");
    assert!(output.contains("Run SQL to create one, or open another database."), "{output}");
}

#[test]
fn a_failed_data_load_shows_the_error_and_retry() {
    let host = MockHost::new();
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(json!({"error":"Initial table is unavailable."}).to_string().into_bytes()));
    driver_response(&host, "data", json!({"grid":grid("recovered")}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    let output = rendered(&host);
    assert!(output.contains("Initial table is unavailable."), "{output}");
    assert!(output.contains("Couldn't load data"), "{output}");
    assert!(output.contains(r#""key":"retry-data""#) && output.contains(r#""label":"Retry""#), "{output}");

    click(&host, "retry-data");
    let output = rendered(&host);
    assert!(output.contains("recovered") && !output.contains("Couldn't load data"), "{output}");
}

fn staged_update_fixture(api_version: Option<&str>) -> MockHost {
    let host = MockHost::new();
    if let Some(version) = api_version {
        host.api_version(version);
    }
    host.file("orders.db", Vec::new()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("42")}));
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    let epoch = SESSION.with(|session| session.borrow().grid_epoch);
    select_row(&host, &format!("grid-{epoch}"), "0");
    driver_response(
        &host,
        "plan",
        json!({"updates":[{"sql":"UPDATE orders SET amount = ? WHERE id = ?","args":["84","1"],"guard":amount_update_guard()}],"change_digest":ROW_CHANGE_RECEIPT}),
    );
    host.answer_pick(&[0]).answer_pick(&[0]).answer_input("84");
    click(&host, "edit-row");
    host
}

#[test]
fn staged_changes_show_why_browsing_is_locked() {
    let host = staged_update_fixture(None);
    let output = rendered(&host);
    assert!(output.contains("1 staged change. Apply or discard it to browse other tables."), "{output}");
    assert!(output.contains(r#""tone":"warning""#), "{output}");
    assert!(output.contains(r#""hint":"Apply or discard the staged changes first.""#), "{output}");
}

#[test]
fn an_older_host_gets_the_lock_banner_without_hints() {
    let host = staged_update_fixture(Some("1.3.0"));
    let output = rendered(&host);
    assert!(output.contains("1 staged change. Apply or discard it to browse other tables."), "{output}");
    assert!(!output.contains(r#""hint""#), "{output}");
}

#[test]
fn a_pending_import_says_how_to_continue() {
    let host = MockHost::new();
    host.file("archive.db", Vec::new()).file("orders.db", Vec::new()).file("incoming.csv", b"id,amount\n1,42\n".to_vec()).answer_pick(&[0]);
    driver_response(&host, "objects", json!({"objects":[{"schema":"","name":"orders","kind":"table"}]}));
    driver_response(&host, "data", json!({"grid":grid("42")}));
    driver_response(
        &host,
        "preview-import-csv",
        json!({"transfer":{"rows":1, "fields":["id","amount"], "digest":"fixture-reviewed-hash", "preview":grid("42")}}),
    );
    host.activate::<DatabaseManager>().unwrap();
    click(&host, "open-file");
    host.answer_pick(&[1]);
    click(&host, "open-file");
    host.answer_pick(&[1]);
    click(&host, "enable-edits");
    host.answer_pick(&[0]);
    click(&host, "preview-import-csv");
    assert!(rendered(&host).contains("Finish or cancel the import to continue."));
}

#[test]
fn change_review_rows_describe_each_change() {
    use crate::change_review::{ReviewRow, rows};
    let text = |text: &str| Cell { kind: CellKind::Text, text: text.into() };
    let original: std::collections::BTreeMap<_, _> = [("id".to_owned(), text("7")), ("name".to_owned(), text("Ann"))].into();
    let update = Change::Update { column: "name".into(), original: original.clone(), replacement: text("Anna") };
    let row = |op, column: &str, old: &str, new: &str| ReviewRow { op, key: "id=7".into(), column: column.into(), old: old.into(), new: new.into() };
    assert_eq!(rows(std::slice::from_ref(&update)), [row("Update", "name", "Ann", "Anna")]);
    let two =
        rows(&[update, Change::Update { column: "name".into(), original: original.clone(), replacement: Cell { kind: CellKind::Null, text: String::new() } }]);
    assert_eq!(two[1].new, "NULL");
    let deleted = rows(&[Change::Delete { original }]);
    assert_eq!((deleted[0].op, deleted[0].key.as_str(), deleted[0].old.as_str()), ("Delete", "id=7", "id=7, name=Ann"));
    let inserted = rows(&[Change::Insert { values: [("name".to_owned(), text("Bo"))].into() }]);
    assert_eq!((inserted[0].op, inserted[0].column.as_str(), inserted[0].new.as_str()), ("Insert", "name", "Bo"));
}

#[test]
fn the_review_shows_readable_rows_above_the_sql() {
    let host = staged_update_fixture(None);
    click(&host, "review-edits");
    let output = rendered(&host);
    let table = output.find("review-rows").expect("a change table");
    let sql = output.find("UPDATE orders SET amount").expect("the SQL");
    assert!(table < sql && output.contains(r#""Update""#) && output.contains("id=1") && output.contains("42") && output.contains("84"), "{output}");
    assert!(output.contains(r#""SQL""#), "{output}");
}

fn fail_next_data_load(host: &MockHost) {
    host.process_once(PROGRAM, &["data"], ProcessFixture::ok(json!({"error":"Table is unavailable."}).to_string().into_bytes()));
}

#[test]
fn retry_reloads_the_data_while_changes_stay_staged() {
    let host = staged_update_fixture(None);
    click(&host, "review-edits");
    fail_next_data_load(&host);
    click(&host, "data");
    let output = rendered(&host);
    assert!(output.contains("Couldn't load data") && output.contains(r#""key":"retry-data""#), "{output}");
    assert!(output.contains("1 staged change."), "{output}");

    click(&host, "retry-data");
    let output = rendered(&host);
    assert!(!output.contains("Couldn't load data") && output.contains("42"), "{output}");
    assert!(output.contains("1 staged change.") && output.contains("Review (1)"), "{output}");
}

#[test]
fn a_failed_refresh_of_the_same_rows_keeps_them_and_shows_the_error() {
    let host = table_browser_fixture(json!({"grid":grid("kept row")}));
    fail_next_data_load(&host);
    click(&host, "refresh");
    let output = rendered(&host);
    assert!(output.contains("kept row") && output.contains("Table is unavailable."), "{output}");
    assert!(!output.contains("Couldn't load data"), "{output}");
}

fn find_node<'a>(node: &'a Value, matches: &dyn Fn(&Value) -> bool) -> Option<&'a Value> {
    if matches(node) {
        return Some(node);
    }
    node["children"].as_array()?.iter().find_map(|child| find_node(child, matches))
}

fn table_cells(host: &MockHost) -> Vec<Value> {
    let tree = host.render(VIEW).unwrap();
    let table = find_node(&tree, &|node| node["key"].as_str().is_some_and(|key| key.starts_with("grid-"))).expect("a grid table").clone();
    table["children"].as_array().unwrap().iter().flat_map(|row| row["children"].as_array().unwrap().clone()).collect()
}

fn busy_starts() -> usize {
    SESSION.with(|session| session.borrow().busy_starts)
}

fn set_error(message: &str) {
    SESSION.with(|session| session.borrow_mut().error = Some(message.into()));
}

fn shown_error() -> Option<String> {
    SESSION.with(|session| session.borrow().error.clone())
}

#[test]
fn a_picker_does_not_show_busy_or_clear_the_error() {
    let host = staged_update_fixture(None);
    set_error("An earlier failure.");
    let starts = busy_starts();
    host.answer_pick(&[0]);
    click(&host, "discard");
    assert!(host.calls().iter().any(|call| matches!(call, Call::QuickPick { options, .. } if options.title.as_deref() == Some("Discard 1 staged change?"))));
    assert_eq!(busy_starts(), starts, "busy never starts while only a picker is open");
    assert_eq!(shown_error().as_deref(), Some("An earlier failure."));
    assert!(rendered(&host).contains("An earlier failure."));
    assert_eq!(workspace(|workspace| workspace.changes.len()), Some(1));

    host.answer_pick(&[]);
    click(&host, "data-actions");
    assert_eq!(busy_starts(), starts, "a dismissed action menu runs nothing");
    assert_eq!(shown_error().as_deref(), Some("An earlier failure."));
    click(&host, "review-edits");
    click(&host, "refresh-change-plan");
    assert_eq!(busy_starts(), starts + 1, "a request shows busy");
    assert_eq!(shown_error(), None, "and clears the earlier error as it starts");
}

#[test]
fn a_second_click_while_a_picker_is_open_is_ignored() {
    let host = table_browser_fixture(json!({"grid":grid("first")}));
    let spawns = spawn_count(&host);
    let picks = host.calls().iter().filter(|call| matches!(call, Call::QuickPick { .. })).count();
    SESSION.with(|session| session.borrow_mut().acting = true);
    click(&host, "refresh");
    click(&host, "data-actions");
    SESSION.with(|session| session.borrow_mut().acting = false);
    assert_eq!(spawn_count(&host), spawns, "no request runs while another click is still being handled");
    assert_eq!(host.calls().iter().filter(|call| matches!(call, Call::QuickPick { .. })).count(), picks);
}

#[test]
fn a_selection_while_a_picker_is_open_is_recorded() {
    let host = two_object_fixture(&["a", "b", "c"]);
    let key = rendered_table_key(&host);
    SESSION.with(|session| session.borrow_mut().acting = true);
    select_row(&host, &key, "1");
    SESSION.with(|session| session.borrow_mut().acting = false);
    assert_eq!(selected_data(&host), [1]);
    assert_eq!(workspace(|workspace| workspace.selection_dropped), Some(false));
    next_data(&host, keyed_rows(&["a", "b", "c"]));
    click(&host, "refresh");
    assert_eq!(rendered_table_key(&host), key, "the selection the host shows was recorded, so the refresh keeps the table");
}

#[test]
fn an_error_stays_until_dismissed_or_the_next_operation_runs() {
    let host = table_browser_fixture(json!({"grid":grid("kept row")}));
    fail_next_data_load(&host);
    click(&host, "refresh");
    assert_eq!(shown_error().as_deref(), Some("Table is unavailable."));
    click(&host, "toggle-data-find");
    assert_eq!(shown_error().as_deref(), Some("Table is unavailable."), "an action that runs nothing keeps the error");
    let output = rendered(&host);
    assert!(output.contains(r#""key":"dismiss-error""#), "{output}");

    click(&host, "dismiss-error");
    let output = rendered(&host);
    assert!(!output.contains("Table is unavailable.") && !output.contains("dismiss-error"), "{output}");
    assert!(output.contains("kept row"), "{output}");

    fail_next_data_load(&host);
    click(&host, "refresh");
    assert_eq!(shown_error().as_deref(), Some("Table is unavailable."));
    click(&host, "refresh");
    assert_eq!(shown_error(), None, "the next operation clears the error when it starts");
    assert!(rendered(&host).contains("kept row"));
}

#[test]
fn dismissing_a_load_error_keeps_retry() {
    let host = staged_update_fixture(None);
    click(&host, "review-edits");
    fail_next_data_load(&host);
    click(&host, "data");
    click(&host, "dismiss-error");
    let output = rendered(&host);
    assert!(!output.contains("Table is unavailable."), "{output}");
    assert!(output.contains("Couldn't load data") && output.contains(r#""key":"retry-data""#), "{output}");
    assert!(!output.contains("The error is shown above."), "{output}");
    click(&host, "retry-data");
    assert!(!rendered(&host).contains("Couldn't load data"));
}

#[test]
fn success_shows_a_check_icon_with_its_text() {
    let host = table_browser_fixture(json!({"grid":grid("row")}));
    SESSION.with(|session| session.borrow_mut().status = Some("Copied 1 row.".into()));
    let tree = host.render(VIEW).unwrap();
    let status = find_node(&tree, &|node| {
        node["element"]["row"].is_object()
            && node["children"].as_array().is_some_and(|children| children.iter().any(|child| child["element"]["text"]["text"] == "Copied 1 row."))
    })
    .unwrap_or_else(|| panic!("no status row in {tree}"));
    let children = status["children"].as_array().unwrap();
    assert_eq!(children[0]["element"]["icon"]["icon"], "circle-check");
    assert_eq!(children[0]["element"]["icon"]["tone"], "success");
    assert_eq!(children[1]["element"]["text"]["tone"], "success");
}

#[test]
fn progress_names_the_operation() {
    assert_eq!(activity::progress_label("data"), "Loading rows…");
    assert_eq!(activity::progress_label("query"), "Running query…");
    assert_eq!(activity::progress_label("explain"), "Running query…");
    assert_eq!(activity::progress_label("apply"), "Applying changes…");
    assert_eq!(activity::progress_label("import-csv"), "Applying changes…");
    assert_eq!(activity::progress_label("columns"), "Working…");
    let host = table_browser_fixture(json!({"grid":grid("row")}));
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        session.busy = true;
        session.operation = "query";
    });
    let output = rendered(&host);
    SESSION.with(|session| session.borrow_mut().busy = false);
    assert!(output.contains(r#""label":"Running query…""#), "{output}");
}

#[test]
fn cancel_shows_cancelling_at_once_and_disables_the_button() {
    let host = table_browser_fixture(json!({"grid":grid("row")}));
    let control = query_control::QueryControl::default();
    let start = |control: &query_control::QueryControl| {
        SESSION.with(|session| {
            let mut session = session.borrow_mut();
            session.busy = true;
            session.operation = "query";
            session.active_query = Some((control.clone(), "Cancel query"));
        });
    };
    start(&control);
    let cancel_button = |host: &MockHost| {
        let tree = host.render(VIEW).unwrap();
        find_node(&tree, &|node| node["key"] == "cancel-query").map(|node| node["element"]["button"].clone())
    };
    let button = cancel_button(&host).expect("a cancel button while the query runs");
    assert_eq!(button["label"], "Cancel query");
    assert!(button.get("disabled").is_none_or(|disabled| disabled == false));

    let invalidated = host.invalidated().len();
    click(&host, "cancel-query");
    assert!(host.invalidated().len() > invalidated, "the view redraws at once");
    let button = cancel_button(&host).unwrap();
    assert_eq!(button["label"], "Cancelling…");
    assert_eq!(button["disabled"], true);
    assert!(pin_cancelled(&control));

    let control = query_control::QueryControl::default();
    start(&control);
    SESSION.with(|session| session.borrow_mut().cancelling = false);
    host.view_event(VIEW, json!({"cancel":{"path":[]}})).unwrap();
    assert!(pin_cancelled(&control), "Escape while a query runs cancels it");
    assert_eq!(cancel_button(&host).unwrap()["label"], "Cancelling…");

    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        session.busy = false;
        session.active_query = None;
        session.cancelling = false;
    });
    set_error("Keep me.");
    host.view_event(VIEW, json!({"cancel":{"path":[]}})).unwrap();
    assert_eq!(shown_error().as_deref(), Some("Keep me."), "Escape with nothing running does nothing");
}

fn pin_cancelled(control: &query_control::QueryControl) -> bool {
    let mut work = std::pin::pin!(control.clone().run(std::future::pending::<Result<()>>()));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    matches!(work.as_mut().poll(&mut cx), std::task::Poll::Ready(Err(Error::Cancelled)))
}

#[test]
fn null_empty_and_the_word_null_render_differently() {
    let host = table_browser_fixture(json!({"grid":{
        "columns":["a","b","c"],
        "rows":[[{"kind":"null","text":""},{"kind":"text","text":""},{"kind":"text","text":"NULL"}]],
        "more_rows":false,"hidden_columns":0
    }}));
    let cells = table_cells(&host);
    let null = &cells[0];
    assert!(null["element"]["row"].is_object(), "{null}");
    let parts = null["children"].as_array().unwrap();
    assert_eq!(parts[0]["element"]["icon"]["icon"], "circle-slash-2");
    assert_eq!(parts[0]["element"]["icon"]["label"], "SQL NULL");
    assert_eq!(parts[0]["element"]["icon"]["tone"], "muted");
    assert_eq!(parts[1]["element"]["text"], json!({"text":"NULL","tone":"muted"}));
    assert_eq!(cells[1]["element"]["text"], json!({"text":"‹empty›","tone":"muted"}));
    assert_eq!(cells[2]["element"]["text"], json!({"text":"NULL"}));
}

#[test]
fn an_empty_metadata_cell_is_not_marked_empty() {
    let host = table_browser_fixture(json!({"grid":grid("row")}));
    driver_response(
        &host,
        "columns",
        json!({"grid":{"columns":["name","default"],"rows":[[{"kind":"text","text":"id"},{"kind":"text","text":""}]],"more_rows":false,"hidden_columns":0}}),
    );
    host.answer_pick(&[0]);
    click(&host, "schema-actions");
    let cells = table_cells(&host);
    assert_eq!(cells[0]["element"]["text"], json!({"text":"id"}));
    assert_eq!(cells[1]["element"]["text"], json!({"text":""}), "an empty default means none, not an empty string");
}

#[test]
fn an_earlier_success_goes_when_an_action_fails_before_any_request() {
    let host = table_browser_fixture(json!({"grid":grid("row")}));
    SESSION.with(|session| session.borrow_mut().status = Some("Copied 3 rows.".into()));
    host.answer_input("not a page");
    click(&host, "jump-page");
    assert!(shown_error().is_some_and(|error| error.contains("Enter a page number")), "{:?}", shown_error());
    let output = rendered(&host);
    assert!(!output.contains("Copied 3 rows.") && !output.contains("circle-check"), "{output}");
}

#[test]
fn a_failed_reload_keeps_the_success_of_its_own_action() {
    let host = staged_update_fixture(None);
    click(&host, "review-edits");
    host.answer_pick(&[1]);
    driver_response(&host, "apply", json!({}));
    fail_next_data_load(&host);
    click(&host, "apply");
    let output = rendered(&host);
    assert!(output.contains("Applied 1 staged change.") && output.contains("Table is unavailable."), "{output}");
}
