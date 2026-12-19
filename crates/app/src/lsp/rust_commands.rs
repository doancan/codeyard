//! The commands rust-analyzer asks the client to carry out: the actions under a hover and the Run and Debug code lenses
//! name them (`rust-analyzer.runSingle` and the others). The client says which it can carry out when it starts the server;
//! this file turns a command and its arguments into what to do. No UI and no I/O.

use serde_json::Value;

use super::{Runnable, parse_locations, parse_runnables};

pub const RUN_SINGLE: &str = "rust-analyzer.runSingle";
pub const DEBUG_SINGLE: &str = "rust-analyzer.debugSingle";
pub const SHOW_REFERENCES: &str = "rust-analyzer.showReferences";
pub const GOTO_LOCATION: &str = "rust-analyzer.gotoLocation";

/// The commands the client carries out itself, as it tells the server.
pub const CLIENT_COMMANDS: [&str; 4] = [RUN_SINGLE, DEBUG_SINGLE, SHOW_REFERENCES, GOTO_LOCATION];

/// A place in a file: (path, (line, UTF-16 column)).
pub type Target = (String, (u32, u32));

/// What a command asks the client to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientCommand {
    Run(Runnable),
    Debug(Runnable),
    /// Several places to choose from (references, implementations).
    Locations(Vec<Target>),
    Goto(Target),
}

/// One link under a hover: what it says and what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverAction {
    pub title: String,
    pub command: ClientCommand,
}

/// The command `name` with `arguments`; `None` for a command the client does not carry out itself and for arguments of a
/// shape it does not know.
pub fn client_command(name: &str, arguments: &Value) -> Option<ClientCommand> {
    let runnable = || parse_runnables(&Value::Array(arguments.as_array()?.iter().take(1).cloned().collect())).into_iter().next();
    match name {
        RUN_SINGLE => runnable().map(ClientCommand::Run),
        DEBUG_SINGLE => runnable().map(ClientCommand::Debug),
        SHOW_REFERENCES => Some(parse_locations(arguments.get(2)?)).filter(|places| !places.is_empty()).map(ClientCommand::Locations),
        GOTO_LOCATION => parse_locations(arguments.get(0)?).into_iter().next().map(ClientCommand::Goto),
        _ => None,
    }
}

/// The links of a `textDocument/hover` answer (its `actions`): a group's title comes before each command's own (`Go to `
/// and `Square`). Commands the client cannot carry out are left out.
pub fn parse_hover_actions(hover: &Value) -> Vec<HoverAction> {
    let Some(groups) = hover["actions"].as_array() else { return Vec::new() };
    groups
        .iter()
        .flat_map(|group| {
            let prefix = group["title"].as_str().unwrap_or_default();
            group["commands"].as_array().into_iter().flatten().filter_map(move |link| {
                let command = client_command(link["command"].as_str()?, &link["arguments"])?;
                let title = format!("{prefix}{}", link["title"].as_str()?).trim().to_string();
                (!title.is_empty()).then_some(HoverAction { title, command })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    fn hover_test() -> Value {
        fixture(include_str!("../../testdata/rust-analyzer/hover-test.json"))
    }

    #[test]
    fn a_test_hover_offers_run_and_debug() {
        let actions = parse_hover_actions(&hover_test());
        assert_eq!(actions.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["▶︎ Run Test", "⚙︎ Debug"]);
        let (ClientCommand::Run(run), ClientCommand::Debug(debug)) = (&actions[0].command, &actions[1].command) else { panic!("{actions:?}") };
        assert_eq!(run, debug);
        assert_eq!(run.label, "test tests::adds_up");
        assert_eq!(run.line(), Some(14));
    }

    #[test]
    fn a_hover_without_actions_offers_none() {
        assert!(parse_hover_actions(&fixture(include_str!("../../testdata/rust-analyzer/hover-add.json"))).is_empty());
        assert!(parse_hover_actions(&Value::Null).is_empty());
        assert!(parse_hover_actions(&json!({ "actions": null })).is_empty());
        assert!(parse_hover_actions(&json!({ "actions": "run" })).is_empty());
        assert!(parse_hover_actions(&json!({ "actions": [{ "commands": null }, 3, { "commands": [7] }] })).is_empty());
    }

    #[test]
    fn implementations_and_the_type_to_go_to_come_from_the_server() {
        let navigation = fixture(include_str!("../../testdata/rust-analyzer/hover-navigation.json"));
        let [implementations] = &parse_hover_actions(&navigation["trait"])[..] else { panic!("one action expected") };
        assert_eq!(implementations.title, "1 implementation");
        assert_eq!(implementations.command, ClientCommand::Locations(vec![("/work/demo/src/lib.rs".into(), (6, 15))]));
        // The group's title comes first: `Go to ` and `Square`.
        let [goto] = &parse_hover_actions(&navigation["local"])[..] else { panic!("one action expected") };
        assert_eq!(goto.title, "Go to Square");
        assert_eq!(goto.command, ClientCommand::Goto(("/work/demo/src/lib.rs".into(), (4, 11))));
    }

    #[test]
    fn unknown_commands_and_odd_arguments_are_left_out() {
        let runnable = hover_test()["actions"][0]["commands"][0]["arguments"][0].clone();
        let hover = json!({ "actions": [{ "commands": [
            { "title": "Open", "command": "rust-analyzer.somethingNew", "arguments": [] },
            { "title": "No arguments", "command": RUN_SINGLE },
            { "title": "Not a runnable", "command": RUN_SINGLE, "arguments": ["x"] },
            { "title": "Not a list", "command": SHOW_REFERENCES, "arguments": ["u", {}, {}] },
            { "title": "Empty list", "command": SHOW_REFERENCES, "arguments": ["u", {}, []] },
            { "title": "Missing", "command": GOTO_LOCATION, "arguments": [] },
            { "command": GOTO_LOCATION, "arguments": [] },
            { "title": "Kept", "command": DEBUG_SINGLE, "arguments": [runnable] },
        ] }] });
        let actions = parse_hover_actions(&hover);
        assert_eq!(actions.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["Kept"]);
        assert!(client_command(RUN_SINGLE, &json!({ "label": "not in a list" })).is_none());
    }
}
