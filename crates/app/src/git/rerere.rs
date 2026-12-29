//! What `rerere` did during a merge, rebase or pull: the conflicts git resolved by itself with a resolution recorded earlier.
//! Git says so in one line per file ("Resolved 'f' using previous resolution.", or "Staged" with `rerere.autoUpdate`); the agent
//! runs git with `LC_ALL=C`, so those lines are in English.

use crate::i18n::tf;

/// A file whose conflict git resolved from a recorded resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reused {
    pub path: String,
    /// `rerere.autoUpdate`: the result is staged too, so the file is no longer listed as a conflict.
    pub staged: bool,
}

/// How many file names the note lists.
const NAMED: usize = 5;

/// The files git's output says rerere resolved.
pub fn reused_resolutions(output: &str) -> Vec<Reused> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let (staged, rest) = if let Some(rest) = line.strip_prefix("Resolved '") { (false, rest) } else { (true, line.strip_prefix("Staged '")?) };
            let path = rest.strip_suffix("' using previous resolution.")?;
            (!path.is_empty()).then(|| Reused { path: path.to_string(), staged })
        })
        .collect()
}

/// The sentence that tells the user, or `None` when rerere did nothing.
pub fn reused_note(reused: &[Reused]) -> Option<String> {
    if reused.is_empty() {
        return None;
    }
    let mut files = reused.iter().take(NAMED).map(|r| r.path.as_str()).collect::<Vec<_>>().join(", ");
    if reused.len() > NAMED {
        files = tf("{0} and {1} more", &[&files, &(reused.len() - NAMED)]);
    }
    Some(if reused.iter().all(|r| r.staged) {
        tf("Git reused a recorded resolution (rerere) and staged it for: {}. Check the result before you commit.", &[&files])
    } else {
        tf("Git reused a recorded resolution (rerere) for: {}. Those files are resolved but not staged: check them, then stage them.", &[&files])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{has_unmerged, merge_abort, merge_in_progress, merge_with_reused, repo};

    #[test]
    fn rerere_lines_are_read_and_told() {
        let out = "Auto-merging f\nCONFLICT (content): Merge conflict in f\nResolved 'f' using previous resolution.\nStaged 'dir/g h.rs' using previous resolution.\nAutomatic merge failed; fix conflicts and then commit the result.\n";
        assert_eq!(reused_resolutions(out), [Reused { path: "f".into(), staged: false }, Reused { path: "dir/g h.rs".into(), staged: true }]);
        assert!(reused_resolutions("Recorded preimage for 'f'\nRecorded resolution for 'f'.").is_empty(), "recording is not reusing");
        assert_eq!(reused_note(&[]), None);
        assert!(reused_note(&reused_resolutions(out)).unwrap().contains("not staged"));
        let staged = [Reused { path: "f".into(), staged: true }];
        assert!(reused_note(&staged).unwrap().contains("staged it for: f"));
        let many: Vec<Reused> = (0..7).map(|i| Reused { path: format!("f{i}"), staged: true }).collect();
        assert!(reused_note(&many).unwrap().contains("f4 and 2 more"));
    }

    /// The same conflict twice with `rerere.enabled`: the second merge stops with the file resolved, and says so. With
    /// `rerere.autoUpdate` nothing is left unmerged, and the merge still counts as stopped (it waits for its commit).
    #[test]
    fn a_merge_resolved_by_rerere_is_reported() {
        let Some((dir, run)) = repo("rerere-merge") else { return };
        let host = host::local();
        let root = dir.to_string_lossy().into_owned();
        run(&["config", "rerere.enabled", "true"]).unwrap();
        // `repo` starts with f.txt committed as "base".
        let write = |text: &str| std::fs::write(dir.join("f.txt"), text).unwrap();
        run(&["checkout", "-q", "-b", "other"]).unwrap();
        write("theirs\n");
        run(&["commit", "-q", "-am", "theirs"]).unwrap();
        run(&["checkout", "-q", "main"]).unwrap();
        write("mine\n");
        run(&["commit", "-q", "-am", "mine"]).unwrap();
        // First time: a plain conflict, resolved by hand and recorded.
        assert_eq!(merge_with_reused(&host, &root, "other"), Ok((true, Vec::new())));
        write("both\n");
        run(&["add", "f.txt"]).unwrap();
        run(&["commit", "-q", "--no-edit"]).unwrap();
        run(&["reset", "-q", "--hard", "HEAD~1"]).unwrap();
        // Again: rerere resolves it.
        let (stopped, reused) = merge_with_reused(&host, &root, "other").unwrap();
        assert!(stopped && has_unmerged(&host, &root).unwrap());
        assert_eq!(reused, [Reused { path: "f.txt".into(), staged: false }]);
        assert_eq!(std::fs::read_to_string(dir.join("f.txt")).unwrap(), "both\n");
        merge_abort(&host, &root).unwrap();
        // With autoUpdate the file is staged as well: nothing unmerged, but the merge is still waiting.
        run(&["config", "rerere.autoUpdate", "true"]).unwrap();
        let (stopped, reused) = merge_with_reused(&host, &root, "other").unwrap();
        assert!(stopped && merge_in_progress(&host, &root).unwrap() && !has_unmerged(&host, &root).unwrap());
        assert_eq!(reused, [Reused { path: "f.txt".into(), staged: true }]);
        merge_abort(&host, &root).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
