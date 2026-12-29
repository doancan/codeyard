//! What programs say about their own work (OSC 7501, the program status protocol): an agent works, waits for the person, is
//! done. Pure: reads the reports and keeps the newest of each part of a program, within fixed limits, since any program can
//! send them. Nothing here is guessed from what the screen shows.

use crate::texttools::{base64_decode, strip_unsafe};

/// Parts of a program (subagents, tasks) remembered for one terminal; the oldest goes first.
const MAX_RECORDS: usize = 256;
const MAX_ID: usize = 128;
const MAX_ID_LEVELS: usize = 8;
const MAX_ID_LEVEL: usize = 32;
/// Longest message, encoded and decoded.
const MAX_MESSAGE_ENCODED: usize = 2732;
const MAX_MESSAGE: usize = 2048;
/// Characters of a message shown.
const MESSAGE_SHOWN: usize = 300;

/// The answer to `OSC 7501;?`: what is understood here.
pub const SUPPORTED: &str = "\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";

/// What a program is doing, least urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum AgentState {
    Idle,
    Working,
    Done,
    Failed,
    /// It goes on only when the person acts.
    Waiting(Need),
}

/// What a waiting program needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    #[default]
    Unsaid,
    Question,
    SignIn,
    Permission,
}

impl AgentState {
    /// Something would be lost if the program ended now.
    pub fn is_busy(self) -> bool {
        matches!(self, AgentState::Working | AgentState::Waiting(_))
    }
}

/// One `OSC 7501`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatusReport {
    /// `?`: does the terminal understand reports?
    Query,
    /// Part `id` of the program (empty: the whole) is in `state`; `app` is how the program names itself.
    State { id: String, state: AgentState, message: Option<String>, app: Option<String> },
    /// Part `id` and what is below it is gone; without an id, everything.
    Clear { id: Option<String> },
}

impl StatusReport {
    /// The text after `7501;`: `key=value` pairs separated by `:`. A broken pair is skipped, of a repeated one the last counts.
    pub fn parse(text: &str) -> Option<Self> {
        if text == "?" {
            return Some(StatusReport::Query);
        }
        let (mut state, mut kind, mut id, mut message, mut app) = (None, None, None, None, None);
        for (key, value) in text.split(':').filter_map(|pair| pair.split_once('=')) {
            if !value.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b)) {
                continue;
            }
            match key {
                "state" => state = Some(value),
                "kind" => kind = Some(value),
                "id" if is_id(value) => id = Some(value.to_string()),
                "msg" => message = Some(value),
                "app" if value.len() <= MAX_ID => app = Some(value.to_string()),
                _ => {}
            }
        }
        let state = match state? {
            "clear" => return Some(StatusReport::Clear { id }),
            "idle" => AgentState::Idle,
            "working" => AgentState::Working,
            "done" => AgentState::Done,
            "error" => AgentState::Failed,
            "blocked" => AgentState::Waiting(match kind {
                Some("permission") => Need::Permission,
                Some("question") => Need::Question,
                Some("auth") => Need::SignIn,
                _ => Need::Unsaid,
            }),
            _ => return None,
        };
        let message = match message {
            // A message that is not clean text makes the whole report untrustworthy.
            Some(encoded) => Some(decode_message(encoded)?).filter(|m| !m.is_empty()),
            None => None,
        };
        Some(StatusReport::State { id: id.unwrap_or_default(), state, message, app })
    }
}

fn is_id(id: &str) -> bool {
    let is_level = |level: &str| (1..=MAX_ID_LEVEL).contains(&level.len()) && level.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b));
    id.len() <= MAX_ID && id.split('/').count() <= MAX_ID_LEVELS && id.split('/').all(is_level)
}

fn decode_message(encoded: &str) -> Option<String> {
    if encoded.len() > MAX_MESSAGE_ENCODED {
        return None;
    }
    let text = base64_decode(encoded)?;
    (text.len() <= MAX_MESSAGE && !text.chars().any(char::is_control)).then(|| strip_unsafe(&text).chars().take(MESSAGE_SHOWN).collect())
}

/// The state of a terminal's program, from the reports of its parts.
#[derive(Default)]
pub struct AgentStatus {
    /// Oldest report first.
    parts: Vec<(String, AgentState)>,
    app: Option<String>,
}

impl AgentStatus {
    /// The most urgent state of any part; `None`: nothing was reported.
    pub fn state(&self) -> Option<AgentState> {
        self.parts.iter().map(|(_, state)| *state).max()
    }

    /// The program that reports, by its own name.
    pub fn app(&self) -> Option<&str> {
        self.app.as_deref()
    }

    pub fn set(&mut self, id: String, state: AgentState, app: Option<String>) {
        self.app = app.or(self.app.take());
        self.parts.retain(|(part, _)| *part != id);
        if self.parts.len() == MAX_RECORDS {
            self.parts.remove(0);
        }
        self.parts.push((id, state));
    }

    pub fn clear(&mut self, id: Option<&str>) {
        match id {
            Some(id) => self.parts.retain(|(part, _)| part.strip_prefix(id).is_none_or(|below| !below.is_empty() && !below.starts_with('/'))),
            None => self.parts.clear(),
        }
        if self.parts.is_empty() {
            self.app = None;
        }
    }

    /// The program is gone without a word (it was killed): nothing works or waits any more. A result stays to be read.
    pub fn program_ended(&mut self) {
        self.parts.retain(|(_, state)| matches!(state, AgentState::Done | AgentState::Failed));
        self.app = None;
    }

    /// The person typed: a result was read. Whether there was one.
    pub fn answered(&mut self) -> bool {
        let mut read = false;
        for (_, state) in &mut self.parts {
            if matches!(state, AgentState::Done | AgentState::Failed) {
                *state = AgentState::Idle;
                read = true;
            }
        }
        read
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texttools::base64_encode;

    fn state(text: &str) -> Option<AgentState> {
        match StatusReport::parse(text)? {
            StatusReport::State { state, .. } => Some(state),
            _ => None,
        }
    }

    #[test]
    fn reports_are_read_and_broken_ones_ignored() {
        assert_eq!(StatusReport::parse("?"), Some(StatusReport::Query));
        assert_eq!(state("state=working:app=claude-code"), Some(AgentState::Working));
        assert_eq!(state("state=blocked:kind=permission"), Some(AgentState::Waiting(Need::Permission)));
        assert_eq!(state("state=blocked:kind=later"), Some(AgentState::Waiting(Need::Unsaid)), "a kind of a later version");
        assert_eq!(state("state=working:state=done"), Some(AgentState::Done), "the last one counts");
        assert_eq!(state("state=working:st ate:x=a b:=:progress=40"), Some(AgentState::Working), "broken pairs are skipped");
        for nothing in ["", "app=claude-code", "state=", "state=dancing", "STATE=working", "state"] {
            assert_eq!(StatusReport::parse(nothing), None, "{nothing:?}");
        }
        assert_eq!(StatusReport::parse("state=clear:id=a/b"), Some(StatusReport::Clear { id: Some("a/b".into()) }));
    }

    #[test]
    fn messages_are_clean_text_or_the_report_is_dropped() {
        let message = |text: &str| match StatusReport::parse(&format!("state=done:msg={}", base64_encode(text))) {
            Some(StatusReport::State { message, .. }) => message,
            _ => Some("dropped".into()),
        };
        assert_eq!(message("Değişiklik hazır").as_deref(), Some("Değişiklik hazır"));
        assert_eq!(message(""), None);
        assert_eq!(message("a\x1b[31m").as_deref(), Some("dropped"));
        assert_eq!(message("Sil\u{202e}txt.exe\u{200b}?").as_deref(), Some("Siltxt.exe?"), "nothing reorders or hides in it");
        assert_eq!(message("\u{200b}\u{2066}"), None, "nothing to read");
        assert_eq!(message(&"ş".repeat(1000)).map(|m| m.chars().count()), Some(MESSAGE_SHOWN));
        assert_eq!(message(&"x".repeat(3000)).as_deref(), Some("dropped"));
        assert_eq!(StatusReport::parse("state=done:msg=/w"), None, "not UTF-8");
    }

    #[test]
    fn the_most_urgent_part_decides() {
        let mut status = AgentStatus::default();
        assert_eq!(status.state(), None);
        status.set("main".into(), AgentState::Working, Some("claude-code".into()));
        status.set("main/a".into(), AgentState::Waiting(Need::Question), None);
        status.set("mainly".into(), AgentState::Idle, None);
        assert_eq!(status.state(), Some(AgentState::Waiting(Need::Question)));
        status.set("main/a".into(), AgentState::Done, None);
        assert_eq!(status.state(), Some(AgentState::Done));
        status.clear(Some("main"));
        assert_eq!(status.state(), Some(AgentState::Idle), "what is below goes too, a longer name does not");
        status.clear(None);
        assert_eq!(status.state(), None);
    }

    #[test]
    fn an_ended_program_leaves_only_its_result_until_the_person_types() {
        let mut status = AgentStatus::default();
        status.set("a".into(), AgentState::Waiting(Need::Permission), None);
        status.set("b".into(), AgentState::Failed, None);
        status.program_ended();
        assert_eq!(status.state(), Some(AgentState::Failed));
        assert!(status.answered());
        assert_eq!(status.state(), Some(AgentState::Idle));
        assert!(!status.answered());
    }

    #[test]
    fn a_hostile_program_cannot_grow_it() {
        let mut status = AgentStatus::default();
        for n in 0..10_000 {
            status.set(n.to_string(), AgentState::Working, None);
        }
        assert_eq!(status.parts.len(), MAX_RECORDS);
        for id in ["x".repeat(33), "a/".repeat(9) + "a", "a//b".into(), "a/".into(), String::new()] {
            assert!(!is_id(&id), "{id}");
        }
    }
}
