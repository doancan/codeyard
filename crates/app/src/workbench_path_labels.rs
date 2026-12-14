//! Tab and breadcrumb labels derived from paths.

/// Folder hint for same-named tabs: the shortest folder suffix that tells them apart
/// (`server/src/main.rs` and `client/src/main.rs` -> "server/src", "client/src"). `None` for a unique name.
pub(crate) fn twin_hints(paths: &[String]) -> Vec<Option<String>> {
    let split = |p: &str| -> (String, Vec<String>) {
        let mut parts: Vec<String> = p.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect();
        let name = parts.pop().unwrap_or_default();
        (name, parts)
    };
    let all: Vec<(String, Vec<String>)> = paths.iter().map(|p| split(p)).collect();
    all.iter()
        .enumerate()
        .map(|(i, (name, dirs))| {
            let twins: Vec<&Vec<String>> = all.iter().enumerate().filter(|(j, (n, _))| *j != i && n == name).map(|(_, (_, d))| d).collect();
            if twins.is_empty() {
                return None;
            }
            let suffix = |d: &[String], n: usize| d[d.len().saturating_sub(n)..].join("/");
            // Shortest distinguishing suffix; the whole path if none separates them (e.g. one is the tail of the other).
            let n = (1..=dirs.len()).find(|&n| twins.iter().all(|t| suffix(t, n) != suffix(dirs, n))).unwrap_or(dirs.len());
            let hint = suffix(dirs, n);
            Some(if hint.is_empty() {
                "/".to_string()
            } else if n < dirs.len() && n > 1 {
                format!("…/{hint}")
            } else {
                hint
            })
        })
        .collect()
}

/// Breadcrumb items: (name, absolute path). The root is only cut at a folder boundary:
/// with root `/a/b`, `/a/bc/x` is not under the root and the full path is shown.
pub(crate) fn crumb_paths(root: Option<&str>, path: &str) -> Vec<(String, String)> {
    let root = root.map(|r| r.trim_end_matches('/')).filter(|r| path.strip_prefix(r).is_some_and(|rest| rest.starts_with('/')));
    let mut abs = root.unwrap_or("").to_string();
    let rel = root.map_or(path, |r| &path[r.len()..]);
    rel.split('/')
        .filter(|s| !s.is_empty())
        .map(|part| {
            abs = format!("{abs}/{part}");
            (part.to_string(), abs.clone())
        })
        .collect()
}
