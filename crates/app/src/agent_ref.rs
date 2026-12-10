//! What is saved of an agent terminal (Claude Code, Codex, Antigravity) so a restart can find it again: which CLI, which
//! account, which history and, once known, which conversation. Never its environment or arguments: those hold the
//! account's folders and settings, and a provider's tokens may be among them. The account's environment is built again
//! from the CLI's own setup when the agent has to be started again.

use serde::{Deserialize, Serialize};

/// The providers and history modes a saved agent may name (`Provider::key`, `HistoryMode::key`).
const PROVIDERS: [&str; 3] = ["claude", "codex", "antigravity"];
const MODES: [&str; 2] = ["private", "shared"];
/// Accounts per CLI (the Agents panel's `MAX_PROFILES`).
const MAX_PROFILES: u32 = 64;
const MAX_ID: usize = 128;

/// An agent terminal's CLI, account (`profile`), history mode and conversation id (`None` until the CLI has one).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct AgentRef {
    pub provider: String,
    pub profile: u32,
    pub mode: String,
    pub session_id: Option<String>,
}

impl AgentRef {
    /// The value if it is one the app could have written; a hand-edited file may hold anything. The id ends up as a
    /// program argument and in a file name, so it must look like an id: letters, digits, `-` and `_`, never a leading `-`.
    pub fn sanitized(self) -> Option<Self> {
        let id_ok =
            |id: &str| !id.is_empty() && id.len() <= MAX_ID && !id.starts_with('-') && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        let known = PROVIDERS.contains(&self.provider.as_str()) && MODES.contains(&self.mode.as_str()) && self.profile < MAX_PROFILES;
        let session_id = self.session_id.filter(|id| id_ok(id));
        known.then_some(Self { session_id, ..self })
    }
}

/// Each provider's CLI by file name (`Provider::executable` looks for these).
pub const CLIS: [(&str, &str); 3] = [("claude", "claude"), ("codex", "codex"), ("antigravity", "agy")];

/// The file name of `provider`'s CLI (without the platform's executable suffix).
pub fn cli_name(provider: &str) -> Option<&'static str> {
    CLIS.iter().find(|(key, _)| *key == provider).map(|(_, name)| *name)
}

/// What could not be read from a terminal the Agents panel of 0.14.0 saved (`migrate_0_14`); never saved itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Legacy {
    #[default]
    No,
    /// An agent whose account (`profile`) or history mode (`mode`) its arguments do not name: they are the ones the panel had
    /// chosen for its project, which it started with (`Workbench::settle_legacy_agent`).
    Unsettled { profile: bool, mode: bool },
    /// An agent whose conversation is not known: a shell that says so takes its place.
    Lost,
}

/// 0.14.0 saved the Agents panel's terminal as an ordinary one: the CLI as its program and the account's settings and the
/// conversation among its arguments; run again like that, the CLI would start bare, on the default account. Such a terminal
/// (its program is a provider's CLI, launched with one of the panel's arguments) becomes the agent its arguments name, else a
/// shell that says the conversation is lost; either way its program and arguments are dropped, so they are never run or
/// saved again. `None`: not an agent's terminal.
pub fn migrate_0_14(shell: Option<&str>, args: &[String]) -> Option<(Option<AgentRef>, Legacy)> {
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|at| args.get(at + 1)).map(String::as_str);
    let stem = shell.and_then(|s| std::path::Path::new(s).file_stem()).and_then(|s| s.to_str()).unwrap_or_default();
    let provider = CLIS.iter().find(|(_, name)| *name == stem).map(|(key, _)| *key)?;
    // Only what 0.14.0's Agents panel launched: a terminal profile of the user's own that runs the CLI (0.15 saves its program
    // too), or any other program, is left as it is.
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let pair = |a: &str, b: &str| args.windows(2).any(|w| w[0] == a && w[1] == b);
    let launched =
        ["--settings", "--no-daemon", "--session-id", "--resume", "--conversation"].iter().any(|f| has(f)) || pair("auth", "login") || pair("acp", "--login");
    if !launched {
        return None;
    }
    let session_id = match provider {
        "claude" => value("--session-id").or_else(|| value("--resume").and_then(|p| std::path::Path::new(p).file_stem()?.to_str())),
        "codex" => value("resume"),
        _ => value("--conversation"),
    };
    // Claude Code's history folder names its mode and, for private history, its account: `…/profiles/<n>/projects/<key>-private`
    // or `…/shared/<key>` (`Project::history`), the parent of its memory folder and of its transcripts.
    let history = (provider == "claude")
        .then(|| {
            let memory = value("--settings")
                .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                .and_then(|v| v.get("autoMemoryDirectory")?.as_str().map(std::path::PathBuf::from));
            let from_memory = memory.as_deref().and_then(std::path::Path::parent).and_then(history_of);
            from_memory.or_else(|| value("--resume").and_then(|p| std::path::Path::new(p).parent()).and_then(history_of))
        })
        .flatten();
    let (profile, mode) = match (provider, history) {
        ("claude", Some((profile, mode))) => (profile, Some(mode)),
        ("claude", None) => (None, None),
        // Only Claude Code has a shared history: the others always ran in the private one.
        _ => (None, Some("private")),
    };
    let agent = AgentRef {
        provider: provider.to_owned(),
        profile: profile.unwrap_or(0),
        mode: mode.unwrap_or("private").to_owned(),
        session_id: session_id.map(str::to_owned),
    }
    .sanitized()
    .filter(|a| a.session_id.is_some());
    Some(match agent {
        Some(agent) if profile.is_none() || mode.is_none() => (Some(agent), Legacy::Unsettled { profile: profile.is_none(), mode: mode.is_none() }),
        Some(agent) => (Some(agent), Legacy::No),
        None => (None, Legacy::Lost),
    })
}

/// The account (`None`: not named) and mode a Claude Code history folder belongs to.
fn history_of(dir: &std::path::Path) -> Option<(Option<u32>, &'static str)> {
    let name = |p: Option<&std::path::Path>| p.and_then(std::path::Path::file_name).and_then(|n| n.to_str()).map(str::to_owned);
    let parent = dir.parent();
    if name(parent).as_deref() == Some("shared") {
        return Some((None, "shared"));
    }
    let profile_dir = parent.filter(|_| name(parent).as_deref() == Some("projects")).and_then(std::path::Path::parent)?;
    let private = name(Some(dir)).is_some_and(|n| n.ends_with("-private"));
    let profile = name(Some(profile_dir)).and_then(|n| n.parse::<u32>().ok()).filter(|_| name(profile_dir.parent()).as_deref() == Some("profiles"))?;
    private.then_some((Some(profile), "private"))
}

/// What a restart does with a saved terminal whose process is gone.
#[derive(Clone, PartialEq, Debug)]
pub enum Revive {
    /// A new shell: a plain terminal, or an agent whose conversation is not known (it says so).
    Shell,
    /// The agent started again on its conversation, with its account and history.
    Resume(AgentRef),
}

/// An agent is resumed only when its conversation id is known; nothing else is guessed (no "continue the last one").
pub fn revive_plan(saved: &crate::terminal_session::SavedTerminal) -> Revive {
    match &saved.agent {
        Some(agent) if agent.session_id.is_some() => Revive::Resume(agent.clone()),
        _ => Revive::Shell,
    }
}

/// The conversation an agent started: the one id in `after` that was not in `before`. Two or more new ids (another
/// session of the same account and folder started meanwhile) give `None`, so an agent never takes another's conversation.
pub fn new_session_id(before: &[String], after: &[String]) -> Option<String> {
    let mut new = after.iter().filter(|id| !before.contains(id));
    let first = new.next()?;
    new.all(|id| id == first).then(|| first.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_session::{SavedTerminal, SavedTerminals};

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn agent_ref_round_trips_without_env_or_args() {
        let agent = AgentRef { provider: "claude".into(), profile: 1, mode: "shared".into(), session_id: Some("0f3c-aa_9".into()) };
        let terminal = SavedTerminal { cwd: Some("/p".into()), agent: Some(agent.clone()), ..Default::default() };
        let json = SavedTerminals { version: 1, active: 0, terminals: vec![terminal], session: None }.to_json().unwrap();
        let back = SavedTerminals::parse(&json, 0).unwrap();
        assert_eq!(back.terminals[0].agent, Some(agent));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let saved = &value["terminals"][0];
        assert_eq!(saved["agent"].as_object().map(|o| o.len()), Some(4), "provider, profile, mode and session id only: {saved}");
        assert!(saved.get("env").is_none() && saved["args"].is_null() && saved["shell"].is_null(), "{saved}");
    }

    #[test]
    fn a_saved_agent_is_resumed_only_with_its_id() {
        let agent = AgentRef { provider: "codex".into(), profile: 2, mode: "shared".into(), session_id: Some("019a-77".into()) };
        let saved = SavedTerminal { agent: Some(agent.clone()), ..Default::default() };
        assert_eq!(revive_plan(&saved), Revive::Resume(agent.clone()));
        let unknown = SavedTerminal { agent: Some(AgentRef { session_id: None, ..agent }), ..Default::default() };
        assert_eq!(revive_plan(&unknown), Revive::Shell);
        assert_eq!(revive_plan(&SavedTerminal::default()), Revive::Shell);
    }

    #[test]
    fn codex_id_is_kept_only_when_one_new_session_appeared() {
        let before = ids(&["a", "b"]);
        assert_eq!(new_session_id(&before, &ids(&["c", "a", "b"])), Some("c".into()));
        assert_eq!(new_session_id(&before, &ids(&["a", "b"])), None, "nothing new yet");
        // Two sessions started at once: neither agent takes an id that may be the other's.
        assert_eq!(new_session_id(&before, &ids(&["c", "d", "a", "b"])), None);
        assert_eq!(new_session_id(&[], &ids(&["c"])), Some("c".into()));
    }

    #[test]
    fn old_saved_terminals_without_agent_still_parse() {
        let old = r#"{"version":1,"active":0,"terminals":[{"cwd":"/p","shell":null,"args":null,"color":null,"title":null}]}"#;
        let saved = SavedTerminals::parse(old, 0).unwrap();
        assert_eq!(saved.terminals.len(), 1);
        assert_eq!(saved.terminals[0].agent, None);
        // And no `agent` key is written for a plain terminal.
        assert!(!saved.to_json().unwrap().contains("agent"));
    }

    #[test]
    fn a_hand_edited_agent_is_dropped_or_loses_its_id() {
        let parse = |agent: &str| {
            let text = format!(r#"{{"version":1,"active":0,"terminals":[{{"cwd":null,"shell":null,"args":null,"color":null,"title":null,"agent":{agent}}}]}}"#);
            SavedTerminals::parse(&text, 0).unwrap().terminals.remove(0).agent
        };
        assert_eq!(parse(r#"{"provider":"bash","profile":0,"mode":"private","session_id":null}"#), None);
        assert_eq!(parse(r#"{"provider":"codex","profile":64,"mode":"private","session_id":null}"#), None);
        assert_eq!(parse(r#"{"provider":"codex","profile":0,"mode":"public","session_id":null}"#), None);
        let flag = parse(r#"{"provider":"claude","profile":0,"mode":"private","session_id":"--dangerously-skip-permissions"}"#).unwrap();
        assert_eq!(flag.session_id, None, "an id that reads as a flag is not kept");
        let path = parse(r#"{"provider":"claude","profile":0,"mode":"private","session_id":"../../x"}"#).unwrap();
        assert_eq!(path.session_id, None);
    }

    /// The Agents panel's terminal as 0.14.0 saved it: an ordinary terminal with the CLI as its program and the account's
    /// settings and conversation among its arguments (`v0.14.0:crates/app/src/workbench_agent_panel.rs`, `launch_agent`).
    fn saved_0_14(shell: &str, args: serde_json::Value) -> SavedTerminal {
        let text = serde_json::json!({
            "version": 1, "active": 0, "session": "ab12",
            "terminals": [{"cwd": "/Users/me/p", "shell": shell, "args": args, "color": null, "title": "Claude Code · Account 3",
                "token": {"pty": 4, "instance": "0f", "secret": "aa"}}],
        });
        SavedTerminals::parse(&text.to_string(), 0).unwrap().terminals.remove(0)
    }

    const STORE: &str = "/Users/me/Library/Application Support/com.codeyard.app/agents/claude";
    const KEY56: &str = "1f9a3c0e5b7d2f4a6c8e0b1d3f5a7c9e1b3d5f7a9c0e2b4d6f8a0c2e";

    fn settings(memory: &str) -> String {
        serde_json::json!({"autoMemoryDirectory": memory, "statusLine": {"type": "command", "command": "/x capture claude /y"}}).to_string()
    }

    #[test]
    fn a_claude_tab_of_0_14_is_migrated_to_its_agent_with_account_and_conversation() {
        let id = "5b0c2a3e-1111-4222-8333-944455556666";
        let memory = format!("{STORE}/profiles/2/projects/{KEY56}-private/memory");
        let t = saved_0_14("/opt/homebrew/bin/claude", serde_json::json!(["--settings", settings(&memory), "--session-id", id]));
        let want = AgentRef { provider: "claude".into(), profile: 2, mode: "private".into(), session_id: Some(id.into()) };
        assert_eq!(t.agent, Some(want.clone()));
        assert_eq!((t.shell.as_deref(), t.args.as_ref()), (None, None), "never run again as a bare CLI");
        assert_eq!(t.legacy, Legacy::No, "everything is known");
        assert!(t.token.is_some(), "a live one is still taken back");
        assert_eq!(revive_plan(&t), Revive::Resume(want));

        // Resumed by its transcript (canonical path), in the shared history: the account is the one the panel had chosen.
        let transcript = format!("/private{STORE}/shared/{KEY56}abcdefgh/{id}.jsonl");
        let shared = format!("{STORE}/shared/{KEY56}abcdefgh/memory");
        let t = saved_0_14("/usr/local/bin/claude", serde_json::json!(["--settings", settings(&shared), "--resume", transcript]));
        let agent = t.agent.clone().unwrap();
        assert_eq!((agent.provider.as_str(), agent.mode.as_str(), agent.session_id.as_deref()), ("claude", "shared", Some(id)));
        assert_eq!(t.legacy, Legacy::Unsettled { profile: true, mode: false });
        assert_eq!((t.shell.as_deref(), t.args.as_ref()), (None, None));
    }

    #[test]
    fn a_codex_or_antigravity_tab_of_0_14_is_migrated_by_its_resumed_id() {
        let t = saved_0_14("/opt/homebrew/bin/codex", serde_json::json!(["--no-daemon", "resume", "019a-77aa"]));
        assert_eq!(t.agent, Some(AgentRef { provider: "codex".into(), profile: 0, mode: "private".into(), session_id: Some("019a-77aa".into()) }));
        assert_eq!(t.legacy, Legacy::Unsettled { profile: true, mode: false }, "Codex's account was only in its environment");
        assert_eq!((t.shell.as_deref(), t.args.as_ref()), (None, None));
        let t = saved_0_14("/Users/me/.local/bin/agy", serde_json::json!(["--settings", "{\"statusLine\":{}}", "--conversation", "c0ffee"]));
        assert_eq!(t.agent.as_ref().map(|a| (a.provider.as_str(), a.session_id.as_deref())), Some(("antigravity", Some("c0ffee"))));
    }

    #[test]
    fn a_0_14_agent_whose_conversation_is_not_known_becomes_a_shell_that_says_so() {
        for (shell, args) in [
            ("/opt/homebrew/bin/codex", serde_json::json!(["--no-daemon"])),
            ("/opt/homebrew/bin/codex", serde_json::json!(["--no-daemon", "login"])),
            ("/opt/homebrew/bin/claude", serde_json::json!(["auth", "login"])),
            ("/opt/homebrew/bin/claude", serde_json::json!(["--session-id", "--dangerously-skip-permissions"])),
            ("/opt/homebrew/bin/codex", serde_json::json!(["--no-daemon", "resume"])),
            ("/opt/homebrew/bin/agy", serde_json::json!(["acp", "--login"])),
        ] {
            let t = saved_0_14(shell, args.clone());
            assert_eq!(t.agent, None, "{args}");
            assert_eq!(t.legacy, Legacy::Lost, "{args}");
            assert_eq!((t.shell.as_deref(), t.args.as_ref()), (None, None), "{args}");
            assert_eq!(revive_plan(&t), Revive::Shell);
        }
        // A plain program keeps what it ran.
        let t = saved_0_14("/bin/zsh", serde_json::json!(["-l"]));
        assert_eq!((t.shell.as_deref(), t.legacy), (Some("/bin/zsh"), Legacy::No));
        assert_eq!(t.args, Some(vec!["-l".to_string()]));
    }

    /// Only the shapes 0.14.0's Agents panel launched are migrated: a terminal profile of the user's own that runs a CLI (0.15
    /// saves it with its program too), or another program whose arguments happen to read `resume`, is left as it is.
    #[test]
    fn a_terminal_of_the_users_own_that_runs_a_cli_is_not_taken_for_an_agent() {
        for (shell, args) in [
            ("/opt/homebrew/bin/claude", serde_json::json!([])),
            ("/opt/homebrew/bin/codex", serde_json::json!([])),
            ("/opt/homebrew/bin/claude", serde_json::json!(["--model", "opus"])),
            ("/opt/homebrew/bin/codex", serde_json::json!(["resume", "019a-77aa"])),
            ("/usr/bin/foo", serde_json::json!(["resume", "x"])),
            ("/opt/wrapped/my-claude", serde_json::json!(["--session-id", "0f3c-aa"])),
        ] {
            let t = saved_0_14(shell, args.clone());
            assert_eq!((t.agent.as_ref(), t.legacy), (None, Legacy::No), "{shell} {args}");
            assert_eq!(t.shell.as_deref(), Some(shell), "{args}");
            let want: Vec<String> = serde_json::from_value(args.clone()).unwrap();
            assert_eq!(t.args, Some(want), "re-saved unchanged");
            let json = SavedTerminals { version: 1, active: 0, terminals: vec![t.clone()], session: None }.to_json().unwrap();
            assert_eq!(SavedTerminals::parse(&json, 0).unwrap().terminals[0].shell, t.shell, "and again");
        }
    }

    #[test]
    fn a_migrated_agent_is_saved_without_its_cli_and_arguments() {
        let memory = format!("{STORE}/profiles/1/projects/{KEY56}-private/memory");
        let t = saved_0_14("/opt/homebrew/bin/claude", serde_json::json!(["--settings", settings(&memory), "--session-id", "0f3c-aa"]));
        let json = SavedTerminals { version: 1, active: 0, terminals: vec![t], session: None }.to_json().unwrap();
        assert!(!json.contains("--settings") && !json.contains("autoMemoryDirectory") && !json.contains("bin/claude"), "{json}");
        assert!(!json.contains("legacy"), "what was inferred is not saved: {json}");
        assert_eq!(SavedTerminals::parse(&json, 0).unwrap().terminals[0].agent.as_ref().map(|a| a.profile), Some(1));
    }
}
