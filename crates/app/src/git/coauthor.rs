//! `Co-authored-by` trailers: the people who wrote commits in this repository, to pick from, and adding one to a message the
//! way `git interpret-trailers` places it.

use host::Host;

use super::git_ok;

/// How many recent commits the list of authors is read from.
const COMMITS_READ: &str = "2000";

/// The trailer's key, as GitHub and GitLab read it.
pub const CO_AUTHORED_BY: &str = "Co-authored-by";

/// `Name <email>` of everyone who authored one of the last commits on any branch, most recent first, once each (`.mailmap`
/// applied), without the user committing here.
pub fn coauthors(host: &dyn Host, root: &str) -> Result<Vec<String>, String> {
    let out = git_ok(host, root, &["log", "--all", "--no-merges", "-n", COMMITS_READ, "--format=%aN <%aE>"])?;
    let (_, me) = super::identity(host, root)?;
    let me = me.map(|e| format!("<{}>", e.to_lowercase()));
    let mut seen = std::collections::HashSet::new();
    Ok(out
        .lines()
        .map(str::trim)
        .filter(|who| !who.is_empty() && !who.starts_with('<'))
        .filter(|who| me.as_deref().is_none_or(|me| !who.to_lowercase().ends_with(me)))
        .filter(|who| seen.insert(who.to_lowercase()))
        .map(str::to_string)
        .collect())
}

/// `message` with `key: value` as its last trailer. A last paragraph made of trailers (`Signed-off-by:`…) gets one more line;
/// otherwise the trailer starts a paragraph of its own. Already there (in any case): the message as it was.
pub fn add_trailer(message: &str, key: &str, value: &str) -> String {
    let line = format!("{key}: {value}");
    let body = message.trim_end();
    if body.lines().any(|l| l.trim().eq_ignore_ascii_case(&line)) {
        return message.to_string();
    }
    let is_trailer =
        |l: &str| l.split_once(':').is_some_and(|(k, v)| !k.is_empty() && !v.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    // The subject is never a trailer block, even when it looks like one ("fix: …").
    let last = body.rsplit_once("\n\n").map(|(_, p)| p);
    let trailers = last.is_some_and(|p| p.lines().all(is_trailer));
    match (body.is_empty(), trailers) {
        // Nothing to go with yet: the subject is left for the user to write above it.
        (true, _) => format!("\n\n{line}"),
        (false, true) => format!("{body}\n{line}"),
        (false, false) => format!("{body}\n\n{line}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::repo;

    #[test]
    fn a_trailer_joins_the_last_block_of_trailers_or_starts_one() {
        let by = |m: &str| add_trailer(m, CO_AUTHORED_BY, "Ada <ada@example.com>");
        assert_eq!(by("Fix the parser"), "Fix the parser\n\nCo-authored-by: Ada <ada@example.com>");
        assert_eq!(by("Fix the parser\n\nIt broke on tabs.\n"), "Fix the parser\n\nIt broke on tabs.\n\nCo-authored-by: Ada <ada@example.com>");
        assert_eq!(
            by("Fix\n\nBody.\n\nSigned-off-by: Me <me@example.com>"),
            "Fix\n\nBody.\n\nSigned-off-by: Me <me@example.com>\nCo-authored-by: Ada <ada@example.com>"
        );
        assert_eq!(by("fix: a subject with a colon"), "fix: a subject with a colon\n\nCo-authored-by: Ada <ada@example.com>", "a subject is no trailer");
        assert_eq!(by(""), "\n\nCo-authored-by: Ada <ada@example.com>");
        let once = by("Fix");
        assert_eq!(by(&once), once, "added once");
        assert_eq!(add_trailer(&once, CO_AUTHORED_BY, "Bob <bob@example.com>"), format!("{once}\nCo-authored-by: Bob <bob@example.com>"));
    }

    #[test]
    fn coauthors_are_the_recent_authors_once_each_without_me() {
        let Some((dir, run)) = repo("coauthors") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        let commit = |author: &str, file: &str| {
            std::fs::write(dir.join(file), file).unwrap();
            run(&["add", "-A"]).unwrap();
            run(&["commit", "-q", "-m", file, "--author", author]).unwrap();
        };
        commit("Ada Lovelace <ada@example.com>", "a");
        commit("Grace Hopper <grace@example.com>", "b");
        commit("Ada Lovelace <ADA@example.com>", "c");
        run(&["config", "user.email", "me@example.com"]).unwrap();
        commit("Me <me@example.com>", "d");
        let list = coauthors(&host, &root).unwrap();
        assert_eq!(list.iter().filter(|w| w.to_lowercase().contains("ada@example.com")).count(), 1, "{list:?}");
        assert_eq!(list[0], "Ada Lovelace <ADA@example.com>", "most recent first: {list:?}");
        assert!(list.contains(&"Grace Hopper <grace@example.com>".to_string()));
        assert!(!list.iter().any(|w| w.contains("me@example.com")), "not the user: {list:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
