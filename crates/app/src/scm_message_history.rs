//! Source Control: ↑ / ↓ in the commit message box bring back the messages committed earlier in this session, per
//! repository, like the search box's history.

use std::collections::HashMap;

use gpui::Context;

use super::ScmPanel;

gpui::actions!(scm, [CommitMessageOlder, CommitMessageNewer]);

/// Messages kept per repository; the oldest go first.
const MAX_MESSAGES: usize = 50;

/// The committed messages of each repository (by worktree root), newest last, and where ↑ / ↓ stand.
#[derive(Default)]
pub(crate) struct MessageHistory {
    by_repo: HashMap<String, Vec<String>>,
    browsing: Option<Browsing>,
}

/// A walk through one repository's messages: the entry on screen and the text the box held before the walk.
struct Browsing {
    repo: String,
    at: usize,
    draft: String,
}

impl MessageHistory {
    /// Remembers a committed message; the same message again moves to the end. A blank one is not kept.
    pub(crate) fn record(&mut self, repo: &str, message: &str) {
        self.browsing = None;
        let message = message.trim();
        if message.is_empty() {
            return;
        }
        let list = self.by_repo.entry(repo.to_string()).or_default();
        list.retain(|m| m != message);
        list.push(message.to_string());
        let extra = list.len().saturating_sub(MAX_MESSAGES);
        list.drain(..extra);
    }

    /// The text for the box after ↑ (`older`) or ↓, or `None` when the box stays as it is. `current` is the box's
    /// text: a recalled message the user has changed, or another repository, starts a new walk from that text, and ↓
    /// past the newest message gives it back.
    pub(crate) fn step(&mut self, repo: &str, older: bool, current: &str) -> Option<String> {
        let list = self.by_repo.get(repo).filter(|l| !l.is_empty())?;
        let walking = self.browsing.as_ref().filter(|b| b.repo == repo && list.get(b.at).is_some_and(|m| m == current));
        let Some(walk) = walking else {
            if !older {
                return None;
            }
            self.browsing = Some(Browsing { repo: repo.to_string(), at: list.len() - 1, draft: current.to_string() });
            return list.last().cloned();
        };
        match (older, walk.at) {
            (true, 0) => None,
            (true, at) => {
                let at = at - 1;
                self.browsing.as_mut()?.at = at;
                list.get(at).cloned()
            }
            (false, at) if at + 1 < list.len() => {
                self.browsing.as_mut()?.at = at + 1;
                list.get(at + 1).cloned()
            }
            (false, _) => self.browsing.take().map(|b| b.draft),
        }
    }
}

impl ScmPanel {
    /// ↑ / ↓ in the commit message box: the selected repository's earlier messages, with the caret at the end.
    pub(super) fn step_message_history(&mut self, older: bool, cx: &mut Context<Self>) {
        let Some(repo) = self.status.as_ref().map(|s| s.root.clone()) else { return };
        let current = self.message.read(cx).text().to_string();
        let Some(text) = self.message_history.step(&repo, older, &current) else { return };
        self.message.update(cx, |m, cx| {
            m.set_text(&text, cx);
            m.move_to(text.len(), cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history(repo: &str, messages: &[&str]) -> MessageHistory {
        let mut h = MessageHistory::default();
        for m in messages {
            h.record(repo, m);
        }
        h
    }

    #[test]
    fn up_walks_back_and_down_returns_to_the_draft() {
        let mut h = history("/r", &["ilk", "ikinci\n\nGövde satırı", "üçüncü"]);
        assert_eq!(h.step("/r", false, "taslak"), None, "↓ before any ↑ leaves the box alone");
        assert_eq!(h.step("/r", true, "taslak").as_deref(), Some("üçüncü"));
        assert_eq!(h.step("/r", true, "üçüncü").as_deref(), Some("ikinci\n\nGövde satırı"));
        assert_eq!(h.step("/r", true, "ikinci\n\nGövde satırı").as_deref(), Some("ilk"));
        assert_eq!(h.step("/r", true, "ilk"), None, "the oldest stays");
        assert_eq!(h.step("/r", false, "ilk").as_deref(), Some("ikinci\n\nGövde satırı"));
        assert_eq!(h.step("/r", false, "ikinci\n\nGövde satırı").as_deref(), Some("üçüncü"));
        assert_eq!(h.step("/r", false, "üçüncü").as_deref(), Some("taslak"), "past the newest: the unsent text comes back");
        assert_eq!(h.step("/r", false, "taslak"), None);
    }

    #[test]
    fn an_edited_message_starts_a_new_walk_from_the_edit() {
        let mut h = history("/r", &["a", "b"]);
        assert_eq!(h.step("/r", true, "").as_deref(), Some("b"));
        assert_eq!(h.step("/r", true, "b düzeltildi").as_deref(), Some("b"), "the edit becomes the draft");
        assert_eq!(h.step("/r", false, "b").as_deref(), Some("b düzeltildi"));
    }

    #[test]
    fn each_repository_has_its_own_messages() {
        let mut h = history("/a", &["a1"]);
        h.record("/b", "b1");
        assert_eq!(h.step("/a", true, "").as_deref(), Some("a1"));
        assert_eq!(h.step("/b", true, "a1").as_deref(), Some("b1"), "another repository starts its own walk");
        assert_eq!(h.step("/c", true, "x"), None, "no messages: nothing happens");
    }

    #[test]
    fn records_are_trimmed_deduplicated_and_capped() {
        let mut h = history("/r", &["  tekrar  ", "başka", "tekrar", "   "]);
        assert_eq!(h.step("/r", true, "").as_deref(), Some("tekrar"), "the same message moves to the end, blank is skipped");
        assert_eq!(h.step("/r", true, "tekrar").as_deref(), Some("başka"));
        assert_eq!(h.step("/r", true, "başka"), None, "two messages, no duplicate");
        let mut h = MessageHistory::default();
        for i in 0..MAX_MESSAGES + 5 {
            h.record("/r", &format!("m{i}"));
        }
        let mut seen = 0;
        let mut text = String::new();
        while let Some(next) = h.step("/r", true, &text) {
            text = next;
            seen += 1;
        }
        assert_eq!((seen, text.as_str()), (MAX_MESSAGES, "m5"), "the oldest are dropped");
    }
}
