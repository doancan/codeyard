//! The glob patterns of settings (`files.exclude`, `search.exclude`, file associations): `*`, `?` and `**`. The matcher
//! is the extension platform's (`ext_manifest::glob`, linear in time since a pattern can come from a project file), so
//! the wildcards mean the same here as in an extension's `read`.

pub use ext_manifest::glob::{name_matches, path_matches};

/// Is the path excluded: a pattern without "/" matches the name at every level (".git", "*.log"), one with it
/// ("**/node_modules", "build/out") matches the root-relative path; everything
/// under a matching folder is excluded too.
pub fn is_excluded(excludes: &[String], rel_path: &str) -> bool {
    let path = rel_path.trim_matches('/');
    excludes.iter().any(|e| {
        if e.trim_end_matches('/').contains('/') {
            path.match_indices('/').any(|(i, _)| path_matches(e, &path[..i])) || path_matches(e, path)
        } else {
            path.split('/').any(|part| name_matches(e, part))
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn nested_excludes_match_directory_boundaries_and_unicode() {
        let patterns = ["src/şablon".to_string(), "*.tmp".to_string()];
        assert!(super::is_excluded(&patterns, "src/şablon/öğe.rs"));
        assert!(!super::is_excluded(&patterns, "src/şablonlar/öğe.rs"));
        assert!(super::is_excluded(&patterns, "/src/cache.tmp/file"));
        assert!(!super::is_excluded(&[], "src/lib.rs"));
    }
}
