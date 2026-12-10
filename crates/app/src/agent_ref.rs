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
}
