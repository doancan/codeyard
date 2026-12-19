//! `cargo audit` findings as problems on `Cargo.toml` lines. Pure: the report text in, diagnostics out; running the tool is
//! `workbench_cargo_audit.rs`.

use std::collections::{HashMap, HashSet, VecDeque};

use serde_json::Value;

use super::deps::manifest::{self, Dep, Kind};
use crate::i18n::{t, tf};
use crate::lsp::Diagnostic;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindingKind {
    Vulnerability,
    Unmaintained,
    Unsound,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub id: Option<String>,
    pub title: String,
    pub package: String,
    pub version: String,
    pub kind: FindingKind,
    pub patched: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditError {
    NotInstalled,
    NoDatabase,
    Failed(String),
}

/// An advisory database last fetched longer ago than this is called out: a scan against it can miss what was found since.
pub const STALE_DATABASE_DAYS: u64 = 30;

const MS_PER_DAY: i64 = 24 * 60 * 60 * 1000;

/// How many days old the database is when it is older than `STALE_DATABASE_DAYS`: `fetched_ms` is when it was last fetched (Unix
/// epoch milliseconds, 0 when the file system keeps none), `now_ms` is now.
pub fn stale_database_days(fetched_ms: i64, now_ms: i64) -> Option<u64> {
    if fetched_ms <= 0 {
        return None;
    }
    let days = u64::try_from((now_ms - fetched_ms) / MS_PER_DAY).ok()?;
    (days > STALE_DATABASE_DAYS).then_some(days)
}

/// A manifest of the workspace: where it is and what it says.
pub struct ManifestFile {
    pub path: String,
    pub text: String,
}

/// What `cargo audit --json` printed. It exits non-zero when it finds something, so a readable report counts whatever the
/// exit code was; without one, the error text says what is missing.
pub fn interpret(stdout: &str, stderr: &str) -> Result<Vec<Finding>, AuditError> {
    match serde_json::from_str::<Value>(stdout) {
        Ok(report) if report.is_object() => Ok(parse_report(&report)),
        _ => Err(failure(stdout, stderr)),
    }
}

fn failure(stdout: &str, stderr: &str) -> AuditError {
    if stderr.contains("no such command") {
        return AuditError::NotInstalled;
    }
    if stderr.contains("advisory database") {
        return AuditError::NoDatabase;
    }
    let first = |text: &str| text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string);
    AuditError::Failed(first(stderr).or_else(|| first(stdout)).unwrap_or_else(|| crate::i18n::t("cargo audit printed no report").to_string()))
}

/// Tolerant of the tool's version: a missing section or field is skipped, a warning kind it does not know is `Other`.
fn parse_report(report: &Value) -> Vec<Finding> {
    let vulnerabilities = report["vulnerabilities"]["list"].as_array().into_iter().flatten().map(|v| (FindingKind::Vulnerability, v));
    let warnings = report["warnings"].as_object().into_iter().flat_map(|kinds| kinds.values()).filter_map(Value::as_array).flatten().map(|w| {
        let kind = match w["kind"].as_str() {
            Some("unmaintained") => FindingKind::Unmaintained,
            Some("unsound") => FindingKind::Unsound,
            _ => FindingKind::Other,
        };
        (kind, w)
    });
    vulnerabilities.chain(warnings).filter_map(|(kind, entry)| finding(kind, entry)).collect()
}

fn finding(kind: FindingKind, entry: &Value) -> Option<Finding> {
    let text = |value: &Value| value.as_str().map(str::to_string);
    let advisory = &entry["advisory"];
    Some(Finding {
        id: text(&advisory["id"]),
        title: text(&advisory["title"]).unwrap_or_default(),
        package: text(&entry["package"]["name"])?,
        version: text(&entry["package"]["version"])?,
        kind,
        patched: entry["versions"]["patched"].as_array().into_iter().flatten().filter_map(text).collect(),
    })
}

/// A package of `Cargo.lock` and the packages it depends on, as indexes into the list.
struct Node {
    name: String,
    version: String,
    /// Workspace members and path dependencies have none.
    from_registry: bool,
    deps: Vec<usize>,
}

/// The dependency edges of a `Cargo.lock`; empty when the text is not one.
struct Graph {
    nodes: Vec<Node>,
}

impl Graph {
    fn parse(lock_text: &str) -> Self {
        let Ok(doc) = toml::from_str::<toml::Table>(lock_text) else { return Self { nodes: Vec::new() } };
        let packages: Vec<&toml::Value> = doc.get("package").and_then(|p| p.as_array()).into_iter().flatten().collect();
        let field = |p: &toml::Value, key: &str| p.get(key).and_then(|v| v.as_str()).map(str::to_string);
        let mut nodes: Vec<Node> = packages
            .iter()
            .filter_map(|p| {
                Some(Node {
                    name: field(p, "name")?,
                    version: field(p, "version").unwrap_or_default(),
                    from_registry: p.get("source").is_some(),
                    deps: Vec::new(),
                })
            })
            .collect();
        let named: Vec<(String, String)> = nodes.iter().map(|n| (n.name.clone(), n.version.clone())).collect();
        for (node, package) in nodes.iter_mut().zip(packages.iter().filter(|p| field(p, "name").is_some())) {
            for dep in package.get("dependencies").and_then(|d| d.as_array()).into_iter().flatten().filter_map(|d| d.as_str()) {
                // "name", "name version" or "name version (source)": the version is there only when the name is ambiguous.
                let mut words = dep.split(' ');
                let (name, version) = (words.next().unwrap_or_default(), words.next());
                node.deps.extend(named.iter().enumerate().filter(|(_, (n, v))| n == name && version.is_none_or(|want| want == v)).map(|(i, _)| i));
            }
        }
        Self { nodes }
    }

    fn find(&self, name: &str, version: &str) -> Vec<usize> {
        (0..self.nodes.len()).filter(|&i| self.nodes[i].name == name && self.nodes[i].version == version).collect()
    }

    /// For every package that depends on `targets`, its next step towards the nearest of them.
    fn steps_towards(&self, targets: &[usize]) -> HashMap<usize, usize> {
        let mut dependents: HashMap<usize, Vec<usize>> = HashMap::new();
        for (i, node) in self.nodes.iter().enumerate() {
            for &dep in &node.deps {
                dependents.entry(dep).or_default().push(i);
            }
        }
        let mut next = HashMap::new();
        let mut queue: VecDeque<usize> = targets.iter().copied().collect();
        let mut seen: HashSet<usize> = queue.iter().copied().collect();
        while let Some(at) = queue.pop_front() {
            for &parent in dependents.get(&at).into_iter().flatten() {
                if seen.insert(parent) {
                    next.insert(parent, at);
                    queue.push_back(parent);
                }
            }
        }
        next
    }

    /// The names from `start` down to the vulnerable package.
    fn chain(&self, start: usize, next: &HashMap<usize, usize>) -> Vec<String> {
        let mut names = vec![self.nodes[start].name.clone()];
        let mut at = start;
        while let Some(&step) = next.get(&at) {
            names.push(self.nodes[step].name.clone());
            at = step;
        }
        names
    }
}

struct Parsed<'a> {
    file: &'a ManifestFile,
    /// The `[package]` name, which the lock file knows the crate by.
    package: Option<String>,
    deps: Vec<Dep>,
}

fn parse_manifests(files: &[ManifestFile]) -> Vec<Parsed<'_>> {
    files
        .iter()
        .filter_map(|file| {
            let deps = manifest::parse(&file.text).ok()?.deps;
            let package = toml::from_str::<toml::Table>(&file.text).ok().and_then(|doc| doc.get("package")?.get("name")?.as_str().map(str::to_string));
            Some(Parsed { file, package, deps })
        })
        .collect()
}

/// A line to mark: where, and what it is in the manifest.
struct Hit {
    manifest: usize,
    dep: Option<usize>,
    /// The direct dependency down to the vulnerable crate; one name when it is the direct dependency itself.
    chain: Vec<String>,
}

/// Where each finding is marked: the dependency lines that bring the crate in, else the first line of the root manifest, else
/// (no manifest could be read or parsed) the first line of the lock file, so every finding is marked somewhere.
pub fn place(findings: &[Finding], lock_path: &str, lock_text: &str, manifests: &[ManifestFile]) -> Vec<(String, Diagnostic)> {
    let parsed = parse_manifests(manifests);
    let graph = Graph::parse(lock_text);
    let mut out = Vec::new();
    for finding in findings {
        let mut hits = hits_by_lock(finding, &graph, &parsed);
        if hits.is_empty() {
            hits = parsed
                .iter()
                .enumerate()
                .flat_map(|(manifest, p)| {
                    entries_naming(&p.deps, &finding.package, false).map(move |dep| Hit { manifest, dep: Some(dep), chain: vec![finding.package.clone()] })
                })
                .collect();
        }
        if hits.is_empty() && parsed.is_empty() {
            out.push((lock_path.to_string(), diagnostic(finding, lock_text, None, &[])));
            continue;
        }
        if hits.is_empty() {
            hits.push(Hit { manifest: 0, dep: None, chain: Vec::new() });
        }
        let mut marked = HashSet::new();
        for hit in hits {
            let p = &parsed[hit.manifest];
            if marked.insert((hit.manifest, hit.dep)) {
                out.push((p.file.path.clone(), diagnostic(finding, &p.file.text, hit.dep.map(|i| &p.deps[i]), &hit.chain)));
            }
        }
    }
    out
}

/// The entries of `deps` that name `package`: one per table it is in (`[dependencies]`, a `[target.…]` table, dev, build), or only
/// the shared `[workspace.dependencies]` one.
fn entries_naming<'a>(deps: &'a [Dep], package: &'a str, workspace_table_only: bool) -> impl Iterator<Item = usize> + 'a {
    deps.iter().enumerate().filter(move |(_, d)| d.package == package && (!workspace_table_only || d.in_workspace_table)).map(|(i, _)| i)
}

fn hits_by_lock(finding: &Finding, graph: &Graph, parsed: &[Parsed<'_>]) -> Vec<Hit> {
    let targets = graph.find(&finding.package, &finding.version);
    let next = graph.steps_towards(&targets);
    let mut hits = Vec::new();
    for node in graph.nodes.iter().filter(|n| !n.from_registry) {
        let Some(manifest) = parsed.iter().position(|p| p.package.as_deref() == Some(node.name.as_str())) else { continue };
        for &direct in node.deps.iter().filter(|d| targets.contains(d) || next.contains_key(d)) {
            let chain = graph.chain(direct, &next);
            let name = &graph.nodes[direct].name;
            let own = entries_naming(&parsed[manifest].deps, name, false).map(move |dep| (manifest, dep));
            // The shared `[workspace.dependencies]` entry is the other place the crate is named.
            let shared = parsed.iter().enumerate().flat_map(|(m, p)| entries_naming(&p.deps, name, true).map(move |dep| (m, dep)));
            hits.extend(own.into_iter().chain(shared).map(|(manifest, dep)| Hit { manifest, dep: Some(dep), chain: chain.clone() }));
        }
    }
    hits
}

/// A problem on the line of `dep` in `text`, or on its first line.
fn diagnostic(finding: &Finding, text: &str, dep: Option<&Dep>, chain: &[String]) -> Diagnostic {
    let (span, kind) = match dep {
        Some(dep) => (dep.key_span.clone(), dep.kind),
        None => (0..text.find('\n').unwrap_or(text.len()), Kind::Normal),
    };
    Diagnostic {
        start: schema::doc::position(text, span.start),
        end: schema::doc::position(text, span.end),
        severity: if finding.kind == FindingKind::Vulnerability { 1 } else { 2 },
        message: message(finding, chain, kind),
        source: Some("cargo audit".into()),
        code: finding.id.clone(),
        code_href: finding.id.as_ref().map(|id| format!("https://rustsec.org/advisories/{id}")),
        ..Default::default()
    }
}

fn message(finding: &Finding, chain: &[String], kind: Kind) -> String {
    let (package, version) = (&finding.package, &finding.version);
    let mut text = if !finding.patched.is_empty() {
        tf("{} ({} {}). Fixed in: {}", &[&finding.title, package, version, &finding.patched.join(", ")])
    } else if finding.kind == FindingKind::Vulnerability {
        tf("{} ({} {}). No fixed version is known", &[&finding.title, package, version])
    } else {
        tf("{} ({} {} in Cargo.lock)", &[&finding.title, package, version])
    };
    if chain.len() > 1 {
        text = format!("{text} {}", tf("(via {})", &[&chain.join(" → ")]));
    }
    match kind {
        Kind::Normal => text,
        Kind::Dev => format!("{text} [{}]", t("dev dependency")),
        Kind::Build => format!("{text} [{}]", t("build dependency")),
    }
}

#[cfg(test)]
#[path = "cargo_audit_tests.rs"]
mod tests;
