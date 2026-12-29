//! "Test: Run Test at Cursor" / "Run Tests in File": builds the shell command that runs the
//! test at the cursor (or all in the file). No test runner of our own; the project's own
//! command (cargo, go, jest / vitest, pytest) runs in the task terminal, so output, rerun
//! and Problems scanning take the same path as tasks.
//!
//! Plain text only (no file reads): lookup uses the root-relative path and the file text.

use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestRun {
    pub label: String,
    pub command: String,
    /// The test as its runner names it in its output (`module::tests::name`, `TestName`, `path.py::Class::test`, the
    /// JavaScript test's title), or the file for a whole-file run.
    pub id: String,
}

/// A test found in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    /// 0-based line of its definition.
    pub line: usize,
    pub name: String,
    pub run: TestRun,
}

/// Every test the planners would find in a file (`package_json` for JavaScript runners). The file is read once: a file with
/// thousands of tests costs about as much as one with a few.
pub fn cases(rel: &str, text: &str, package_json: Option<&str>, family: Family) -> Vec<Case> {
    let ext = rel.rsplit_once('.').map(|(_, e)| e).unwrap_or_default();
    let starts: &Regex = match ext {
        "rs" => &RUST_FN,
        "go" => &GO_TEST,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => &JS_CASE,
        "py" => &PY_DEF,
        _ => return Vec::new(),
    };
    let src = Source::new(rel, text, package_json, family);
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Case> = Vec::new();
    for (i, line) in src.lines.iter().enumerate() {
        // A `describe` block is a group, not a test.
        if !starts.is_match(line) || JS_CASE.captures(line).is_some_and(|c| &c[1] == "describe") {
            continue;
        }
        if let Some(run) = src.plan(i, false)
            && seen.insert(run.id.clone())
        {
            let name = run.label.trim_start_matches("test: ").to_string();
            out.push(Case { line: i, name, run });
        }
    }
    out
}

pub fn cases_in_crate(rel: &str, text: &str, package_json: Option<&str>, context: Option<&crate::cargo_project::CrateContext>, family: Family) -> Vec<Case> {
    let Some(context) = context.filter(|_| rel.ends_with(".rs")) else { return cases(rel, text, package_json, family) };
    let mut found = cases(&context.relative, text, package_json, family);
    for case in &mut found {
        use_manifest(&mut case.run, &context.manifest, family);
    }
    found
}

pub fn plan_in_crate(
    rel: &str,
    text: &str,
    cursor: usize,
    whole_file: bool,
    package_json: Option<&str>,
    context: Option<&crate::cargo_project::CrateContext>,
    family: Family,
) -> Option<TestRun> {
    let Some(context) = context.filter(|_| rel.ends_with(".rs")) else { return plan(rel, text, cursor, whole_file, package_json, family) };
    let mut run = plan(&context.relative, text, cursor, whole_file, package_json, family)?;
    use_manifest(&mut run, &context.manifest, family);
    if whole_file {
        run.label = format!("test: {rel}");
        run.id = rel.to_string();
    }
    Some(run)
}

fn use_manifest(run: &mut TestRun, manifest: &str, family: Family) {
    if let Some(tail) = run.command.strip_prefix("cargo test") {
        run.command = format!("cargo test --manifest-path {}{tail}", shell_word(manifest, family));
    }
}

/// A file split into lines once, with what every planner looks up around a line.
struct Source<'a> {
    rel: &'a str,
    lines: Vec<&'a str>,
    /// Per line, the `mod x {` (Rust) or `class Test…` (Python) lines that enclose it, outermost first (worked out when first
    /// needed, so a plan for one test at the cursor does not pay for the whole table).
    blocks: std::cell::OnceCell<Vec<Vec<usize>>>,
    /// The JavaScript runner, from package.json.
    runner: Option<&'static str>,
    /// The shell the command is typed into.
    family: Family,
}

impl<'a> Source<'a> {
    fn new(rel: &'a str, text: &'a str, package_json: Option<&str>, family: Family) -> Self {
        let lines: Vec<&str> = text.lines().collect();
        Source { rel, lines, blocks: std::cell::OnceCell::new(), runner: js_runner(package_json), family }
    }

    /// The blocks that enclose line `i`.
    fn blocks(&self, i: usize) -> &[usize] {
        let table = self.blocks.get_or_init(|| match self.rel.rsplit_once('.').map(|(_, e)| e) {
            Some("rs") => enclosing(&self.lines, &RUST_MOD),
            Some("py") => enclosing(&self.lines, &PY_CLASS),
            _ => Vec::new(),
        });
        table.get(i).map_or(&[], Vec::as_slice)
    }

    fn plan(&self, cursor: usize, whole_file: bool) -> Option<TestRun> {
        let cursor = cursor.min(self.lines.len().saturating_sub(1));
        let rel = self.rel;
        match rel.rsplit_once('.').map(|(_, e)| e)? {
            "rs" => rust(self, cursor, whole_file),
            "go" if rel.ends_with("_test.go") => go(self, cursor, whole_file),
            "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" => js(self, cursor, whole_file),
            "py" => python(self, cursor, whole_file),
            _ => None,
        }
    }
}

/// For each line, the lines matching `block` that enclose it, outermost first: walking up from the line, the nearest block
/// less indented than the line, then the nearest less indented than that block, and so on. Found in one pass with a stack
/// (a block line drops the ones at its indentation or deeper, which can no longer be the nearest for anything below).
fn enclosing(lines: &[&str], block: &Regex) -> Vec<Vec<usize>> {
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut out = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let want = indent(line);
        out.push(stack.iter().filter(|(_, ind)| *ind < want).map(|(j, _)| *j).collect());
        if block.is_match(line) {
            let ind = indent(line);
            stack.retain(|(_, d)| *d < ind);
            stack.push((i, ind));
        }
    }
    out
}

// Test names, folder and file names come from the repository (`crates/$(cmd)/src/a.rs` is a legal path), and the command
// is typed into the shell the host runs: a POSIX shell, which may be fish (see `shell_quote`), or on Windows `cmd`.
use crate::task_run::{Family, shell_word};

/// `s` as one word of a command line for `family`: always quoted for a POSIX shell, quoted when needed for the others.
fn quote(s: &str, family: Family) -> String {
    match family {
        Family::Posix => crate::shell_quote::quote(s),
        Family::Cmd | Family::PowerShell => shell_word(s, family),
    }
}

/// The program planned Python test commands start with.
pub const PYTHON: &str = "python3";

/// The Python a host runs tests with: `python3` where that is its usual name; on Windows the first that `works` (is
/// there and runs) of `python`, which a virtual environment and the python.org installer provide, and `py`, the
/// installer's launcher.
pub fn python_for(windows: bool, works: impl Fn(&str) -> bool) -> &'static str {
    if !windows {
        return PYTHON;
    }
    ["python", "py"].into_iter().find(|program| works(program)).unwrap_or(PYTHON)
}

/// `command` started with `python` instead of the planned one.
pub fn with_python(command: &str, python: &str) -> String {
    match command.strip_prefix(PYTHON).filter(|rest| rest.starts_with(' ')) {
        Some(rest) => format!("{python}{rest}"),
        None => command.to_string(),
    }
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

static RUST_FN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(?:r#)?(\w+)").unwrap());
static RUST_TEST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#\[\s*(?:(?:\w+::)*test\s*(?:\]|\()|(?:test_case|rstest)\b)").unwrap());
static RUST_MOD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*\{").unwrap());
static GO_TEST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^func\s+(Test\w*)\s*\(").unwrap());
static JS_CASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^\s*(it|test|describe)(?:\.\w+)*\(\s*(?:'((?:[^'\\]|\\.)*)'|"((?:[^"\\]|\\.)*)"|`([^`]*)`)"#).unwrap());
static PY_DEF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)(?:async\s+)?def\s+(test\w*)\s*\(").unwrap());
static PY_CLASS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)class\s+(Test\w*)").unwrap());

/// `rel`: root-relative path, `text`: file contents, `cursor`: 0-based line.
/// `whole_file`: all tests in the file. `package_json`: the root package.json (for JS). `family`: the shell that runs the command.
pub fn plan(rel: &str, text: &str, cursor: usize, whole_file: bool, package_json: Option<&str>, family: Family) -> Option<TestRun> {
    Source::new(rel, text, package_json, family).plan(cursor, whole_file)
}

fn rust(src: &Source, cursor: usize, whole_file: bool) -> Option<TestRun> {
    let (rel, lines) = (src.rel, &src.lines);
    // Unquoted where plain, as `cargo_args` reads the command back for the same shell.
    let word = |s: &str| shell_word(s, src.family);
    // `crates/app/src/x.rs` → `-p app`; `tests/x.rs` → `--test x`.
    let parts: Vec<&str> = rel.split('/').collect();
    let (pkg, inner) = match parts.as_slice() {
        ["crates", name, rest @ ..] => (Some(*name), rest.to_vec()),
        rest => (None, rest.to_vec()),
    };
    let mut base = String::from("cargo test");
    if let Some(p) = pkg {
        base.push_str(&format!(" -p {}", word(p)));
    }
    let stem = inner.last()?.trim_end_matches(".rs");
    let integration = inner.first() == Some(&"tests") && inner.len() == 2;
    if integration {
        base.push_str(&format!(" --test {}", word(stem)));
    }
    // The file's module path: src/foo/bar.rs → foo::bar; lib.rs / main.rs / mod.rs yield their own folder.
    let module: Vec<&str> = if integration || inner.first() != Some(&"src") {
        Vec::new()
    } else {
        let mut m: Vec<&str> = inner[1..inner.len() - 1].to_vec();
        if !matches!(stem, "lib" | "main" | "mod") {
            m.push(stem);
        }
        m
    };
    if whole_file {
        let command = if module.is_empty() { base } else { format!("{base} {}", word(&format!("{}::", module.join("::")))) };
        return Some(TestRun { label: format!("test: {rel}"), command, id: rel.to_string() });
    }
    // The nearest #[test] function at (or above) the cursor.
    for i in (0..=cursor).rev() {
        let Some(c) = RUST_FN.captures(lines[i]) else { continue };
        let is_test = (0..i)
            .rev()
            .map(|j| lines[j].trim())
            .take_while(|l| l.starts_with("#[") || l.starts_with("///") || l.is_empty() || l.starts_with("//"))
            .any(|l| RUST_TEST.is_match(l));
        if !is_test {
            // Cursor is in a non-test function: running a test above it would be wrong.
            return None;
        }
        // Enclosing `mod x {` blocks, outermost first.
        let mut path: Vec<String> = module.iter().map(|s| s.to_string()).collect();
        path.extend(src.blocks(i).iter().filter_map(|&j| RUST_MOD.captures(lines[j]).map(|m| m[1].to_string())));
        path.push(c[1].to_string());
        let id = path.join("::");
        return Some(TestRun { label: format!("test: {}", &c[1]), command: format!("{base} {} -- --exact", word(&id)), id });
    }
    None
}

fn go(src: &Source, cursor: usize, whole_file: bool) -> Option<TestRun> {
    let (rel, lines, family) = (src.rel, &src.lines, src.family);
    let dir = rel.rsplit_once('/').map_or(".", |(d, _)| d);
    let pkg = if dir == "." { "./.".to_string() } else { shell_word(&format!("./{dir}"), family) };
    if whole_file {
        let all: Vec<String> = lines.iter().filter_map(|l| GO_TEST.captures(l).map(|c| c[1].to_string())).collect();
        if all.is_empty() {
            return None;
        }
        return Some(TestRun {
            label: format!("test: {rel}"),
            command: format!("go test {pkg} -run {}", quote(&format!("^({})$", all.join("|")), family)),
            id: rel.to_string(),
        });
    }
    let name = (0..=cursor).rev().find_map(|i| GO_TEST.captures(lines[i]).map(|c| c[1].to_string()))?;
    Some(TestRun { label: format!("test: {name}"), command: format!("go test {pkg} -run {}", quote(&format!("^{name}$"), family)), id: name })
}

/// The command of a JavaScript runner this app does not know by name.
const NPM_TEST: &str = "npm test --";

/// A regular expression for the title a test gets from `source`, the text between its quotes in the file: escapes are
/// resolved, `${…}` of a template stands for anything, and the rest is meant literally.
fn js_name_pattern(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(ch) = rest.chars().next() {
        if rest.starts_with("${")
            && let Some(end) = rest.find('}')
        {
            out.push_str(".*");
            rest = &rest[end + 1..];
            continue;
        }
        rest = &rest[ch.len_utf8()..];
        let ch = match (ch, rest.chars().next()) {
            // `\n`, `\u…` and the like: whatever the character is.
            ('\\', Some(c)) if c.is_ascii_alphanumeric() => {
                let len = match c {
                    'u' if rest.starts_with("u{") => rest.find('}').map_or(1, |end| end + 1),
                    'u' => 5,
                    'x' => 3,
                    _ => 1,
                };
                rest = rest.get(len..).unwrap_or_default();
                out.push_str(".*");
                continue;
            }
            ('\\', Some(c)) => {
                rest = &rest[c.len_utf8()..];
                c
            }
            _ => ch,
        };
        if r"\.+*?()|[]{}^$".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// The project's JavaScript test runner, from the root package.json.
pub fn js_runner(package_json: Option<&str>) -> Option<&'static str> {
    let pkg: serde_json::Value = package_json.and_then(|p| serde_json::from_str(p).ok()).unwrap_or_default();
    let has = |n: &str| ["dependencies", "devDependencies"].iter().any(|k| pkg[*k].get(n).is_some());
    if has("vitest") {
        Some("npx vitest run")
    } else if has("jest") || has("ts-jest") {
        Some("npx jest")
    } else if pkg["scripts"]["test"].is_string() {
        Some(NPM_TEST)
    } else {
        None
    }
}

fn js(src: &Source, cursor: usize, whole_file: bool) -> Option<TestRun> {
    let (rel, lines, family) = (src.rel, &src.lines, src.family);
    let runner = src.runner?;
    if whole_file {
        return Some(TestRun { label: format!("test: {rel}"), command: format!("{runner} {}", quote(rel, family)), id: rel.to_string() });
    }
    // Nearest it/test; if none, the nearest describe.
    let case = |kinds: &[&str]| {
        (0..=cursor).rev().find_map(|i| {
            let c = JS_CASE.captures(lines[i])?;
            kinds.contains(&&c[1]).then(|| c.get(2).or(c.get(3)).or(c.get(4)).map(|m| m.as_str().to_string()).unwrap_or_default())
        })
    };
    let name = case(&["it", "test"]).or_else(|| case(&["describe"]))?;
    // Jest and Vitest read `-t` as a regular expression; what another runner makes of it is not known.
    let filter = if runner == NPM_TEST { name.clone() } else { js_name_pattern(&name) };
    Some(TestRun { label: format!("test: {name}"), command: format!("{runner} {} -t {}", quote(rel, family), quote(&filter, family)), id: name })
}

fn python(src: &Source, cursor: usize, whole_file: bool) -> Option<TestRun> {
    let (rel, lines, family) = (src.rel, &src.lines, src.family);
    if whole_file {
        return Some(TestRun { label: format!("test: {rel}"), command: format!("{PYTHON} -m pytest {}", quote(rel, family)), id: rel.to_string() });
    }
    let (i, def) = (0..=cursor).rev().find_map(|i| PY_DEF.captures(lines[i]).map(|c| (i, (c[1].len(), c[2].to_string()))))?;
    // If inside a class (indent > 0), the nearest less-indented `class Test…` above.
    let mut id = rel.to_string();
    if def.0 > 0
        && let Some(class) = src.blocks(i).last().and_then(|&j| PY_CLASS.captures(lines[j]).map(|c| c[2].to_string()))
    {
        id.push_str(&format!("::{class}"));
    }
    id.push_str(&format!("::{}", def.1));
    Some(TestRun { label: format!("test: {}", def.1), command: format!("{PYTHON} -m pytest {}", quote(&id, family)), id })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plan for a POSIX shell, the form most tests read.
    fn plan(rel: &str, text: &str, cursor: usize, whole_file: bool, package_json: Option<&str>) -> Option<TestRun> {
        super::plan(rel, text, cursor, whole_file, package_json, Family::Posix)
    }

    fn cases(rel: &str, text: &str, package_json: Option<&str>) -> Vec<Case> {
        super::cases(rel, text, package_json, Family::Posix)
    }

    /// The one-pass block lookup gives what walking up from each line gave, on random nesting of every shape.
    #[test]
    fn enclosing_blocks_match_walking_up_from_each_line() {
        fn walk_up(lines: &[&str], block: &Regex, i: usize) -> Vec<usize> {
            let (mut at, mut want, mut out) = (i, indent(lines[i]), Vec::new());
            while at > 0 && want > 0 {
                at -= 1;
                if block.is_match(lines[at]) && indent(lines[at]) < want {
                    out.insert(0, at);
                    want = indent(lines[at]);
                }
            }
            out
        }
        let mut seed = 7u64;
        let mut next = move || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        for _ in 0..300 {
            let lines: Vec<String> = (0..(5 + next() % 60))
                .map(|_| {
                    let pad = " ".repeat(next() % 5 * 2);
                    match next() % 5 {
                        0 => format!("{pad}mod m{} {{", next() % 9),
                        1 => format!("{pad}class TestC{}:", next() % 9),
                        2 => String::new(),
                        _ => format!("{pad}fn f() {{}}"),
                    }
                })
                .collect();
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            for block in [&*RUST_MOD, &*PY_CLASS] {
                for (i, fast) in enclosing(&lines, block).into_iter().enumerate() {
                    assert_eq!(fast, walk_up(&lines, block, i), "line {i} of {lines:#?}");
                }
            }
        }
    }

    const RUST: &str = "pub fn helper() {}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn adds_up() {\n        assert_eq!(1 + 1, 2);\n    }\n\n    fn not_a_test() {}\n\n    #[tokio::test]\n    async fn async_one() {}\n}\n";

    #[test]
    fn rust_test_at_cursor_uses_full_path_and_package() {
        let r = plan("crates/app/src/problems.rs", RUST, 8, false, None).unwrap();
        assert_eq!(r.command, "cargo test -p app problems::tests::adds_up -- --exact");
        let r = plan("src/lib.rs", RUST, 14, false, None).unwrap();
        assert_eq!(r.command, "cargo test tests::async_one -- --exact", "lib.rs is the root module; async attribute ends in ::test");
        let r = plan("src/foo/bar.rs", RUST, 7, false, None).unwrap();
        assert_eq!(r.command, "cargo test foo::bar::tests::adds_up -- --exact");
        let r = plan("tests/api.rs", "#[test]\nfn works() {}\n", 1, false, None).unwrap();
        assert_eq!(r.command, "cargo test --test api works -- --exact");
    }

    #[test]
    fn rust_cursor_outside_a_test_finds_nothing_and_file_mode_filters_by_module() {
        assert_eq!(plan("src/lib.rs", RUST, 0, false, None), None, "not a test function");
        assert_eq!(plan("src/lib.rs", RUST, 11, false, None), None, "not_a_test is not a test");
        assert_eq!(plan("crates/app/src/find.rs", RUST, 0, true, None).unwrap().command, "cargo test -p app find::");
        assert_eq!(plan("src/main.rs", RUST, 0, true, None).unwrap().command, "cargo test");
    }

    /// Paths come from the repository: whatever a folder is called, it stays one word of the command.
    #[test]
    fn hostile_path_segments_are_quoted() {
        let r = plan("crates/$(touch x)/src/a.rs", "#[test]\nfn t() {}\n", 1, false, None).unwrap();
        assert_eq!(r.command, "cargo test -p '$(touch x)' a::t -- --exact");
        let r = plan("crates/app/src/$(id)/`x`.rs", "#[test]\nfn t() {}\n", 1, true, None).unwrap();
        assert_eq!(r.command, "cargo test -p app '$(id)::`x`::'");
        let r = plan("tests/a;b.rs", "#[test]\nfn t() {}\n", 1, false, None).unwrap();
        assert_eq!(r.command, "cargo test --test 'a;b' t -- --exact");
        let r = plan("pkg/$(id)/a_test.go", "func TestA(t *testing.T) {}\n", 0, false, None).unwrap();
        assert_eq!(r.command, "go test './pkg/$(id)' -run '^TestA$'");
    }

    #[test]
    fn go_tests() {
        let src = "package x\n\nfunc TestA(t *testing.T) {\n\tt.Log(1)\n}\n\nfunc TestB(t *testing.T) {}\n";
        assert_eq!(plan("pkg/x/a_test.go", src, 3, false, None).unwrap().command, "go test ./pkg/x -run '^TestA$'");
        assert_eq!(plan("pkg/x/a_test.go", src, 0, true, None).unwrap().command, "go test ./pkg/x -run '^(TestA|TestB)$'");
        assert_eq!(plan("a_test.go", src, 3, false, None).unwrap().command, "go test ./. -run '^TestA$'");
        assert_eq!(plan("pkg/x/a.go", src, 3, false, None), None, "not a _test.go file");
    }

    #[test]
    fn js_picks_runner_from_package_json_and_escapes_names() {
        let src = "describe('math', () => {\n  it(\"adds it's\", () => {\n    expect(1).toBe(1);\n  });\n  test.only(`subtracts`, () => {});\n});\n";
        let vitest = r#"{ "devDependencies": { "vitest": "^1" } }"#;
        let jest = r#"{ "devDependencies": { "jest": "^29" } }"#;
        assert_eq!(plan("src/m.test.ts", src, 2, false, Some(vitest)).unwrap().command, r#"npx vitest run 'src/m.test.ts' -t 'adds it'"'"'s'"#);
        assert_eq!(plan("src/m.test.ts", src, 4, false, Some(jest)).unwrap().command, "npx jest 'src/m.test.ts' -t 'subtracts'");
        assert_eq!(plan("src/m.test.ts", src, 0, false, Some(jest)).unwrap().command, "npx jest 'src/m.test.ts' -t 'math'", "describe when there is no it");
        assert_eq!(plan("src/m.test.ts", src, 0, true, Some(r#"{ "scripts": { "test": "mocha" } }"#)).unwrap().command, "npm test -- 'src/m.test.ts'");
        assert_eq!(plan("src/m.test.ts", src, 2, false, Some("{}")), None, "unknown runner");
        assert_eq!(plan("src/m.test.ts", src, 2, false, None), None);
    }

    /// `-t` takes a regular expression in Jest and Vitest: a title with special characters still names its own test. The id
    /// (what the Testing view keys results by) stays the title.
    #[test]
    fn js_titles_are_matched_literally() {
        let jest = r#"{ "devDependencies": { "jest": "^29" } }"#;
        // PowerShell's quotes keep a backslash as it is, so the pattern can be read here.
        let run = |src: &str, pj: &str| super::plan("m.test.ts", src, 0, false, Some(pj), Family::PowerShell).unwrap();
        let r = run("it('adds (1 + 1) [fast]? $5.00', () => {});", jest);
        assert_eq!(r.command, r"npx jest m.test.ts -t 'adds \(1 \+ 1\) \[fast\]\? \$5\.00'");
        assert_eq!(r.id, "adds (1 + 1) [fast]? $5.00");
        assert_eq!(js_name_pattern(r"it\'s \\ here"), r"it's \\ here");
        assert_eq!(js_name_pattern("çift ${a.b} ğ"), "çift .* ğ");
        assert_eq!(js_name_pattern(r"a\u{1F600}b\n"), "a.*b.*");
        let mocha = run("it('a (b)', () => {});", r#"{ "scripts": { "test": "mocha" } }"#);
        assert_eq!(mocha.command, "npm test -- m.test.ts -t 'a (b)'", "not known to read a pattern");
    }

    #[test]
    fn python_class_and_function() {
        let src = "def test_top():\n    pass\n\nclass TestUser:\n    def helper(self):\n        pass\n\n    def test_name(self):\n        assert True\n";
        assert_eq!(plan("t/test_u.py", src, 8, false, None).unwrap().command, "python3 -m pytest 't/test_u.py::TestUser::test_name'");
        assert_eq!(plan("t/test_u.py", src, 1, false, None).unwrap().command, "python3 -m pytest 't/test_u.py::test_top'");
        assert_eq!(plan("t/test_u.py", src, 0, true, None).unwrap().command, "python3 -m pytest 't/test_u.py'");
    }

    /// A Windows host runs a test command with `cmd`, which takes neither single quotes nor `^` outside double quotes: Go,
    /// A Rust test in a member whose folder has a space: cmd and PowerShell get their own quotes, and the Cargo options and
    /// the nextest command are read back from them unchanged.
    #[test]
    fn a_rust_test_in_a_folder_with_a_space_is_quoted_for_the_windows_shells() {
        let src = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n}\n";
        let context = crate::cargo_project::CrateContext { manifest: "my tool/Cargo.toml".into(), relative: "src/lib.rs".into() };
        let run = |family| plan_in_crate("my tool/src/lib.rs", src, 3, false, None, Some(&context), family).unwrap().command;
        assert_eq!(run(Family::Posix), "cargo test --manifest-path 'my tool/Cargo.toml' tests::adds -- --exact");
        assert_eq!(run(Family::Cmd), r#"cargo test --manifest-path "my tool/Cargo.toml" tests::adds -- --exact"#);
        assert_eq!(run(Family::PowerShell), "cargo test --manifest-path 'my tool/Cargo.toml' tests::adds -- --exact");
        for family in [Family::Posix, Family::Cmd, Family::PowerShell] {
            assert_eq!(crate::cargo_args::selection(&run(family), family).unwrap(), ["--manifest-path", "my tool/Cargo.toml"], "{family:?}");
        }
        assert_eq!(
            crate::rust_toolchain::nextest::convert(&run(Family::Cmd), true, false).as_deref(),
            Some(r#"cargo nextest run --no-fail-fast --manifest-path "my tool/Cargo.toml" tests::adds -- --exact"#)
        );
    }

    /// A Windows host runs the Python it has; elsewhere `python3` stays.
    #[test]
    fn python_tests_start_the_python_the_host_has() {
        assert_eq!(python_for(false, |_| true), "python3");
        assert_eq!(python_for(true, |p| p == "python"), "python");
        assert_eq!(python_for(true, |p| p == "py"), "py", "only the launcher is installed");
        assert_eq!(python_for(true, |_| false), "python3", "nothing answers: the planned name, whose error the run shows");
        assert_eq!(with_python("python3 -m pytest t/test_u.py", "py"), "py -m pytest t/test_u.py");
        assert_eq!(with_python("cargo test", "py"), "cargo test");
        assert_eq!(with_python("python3x -m pytest", "py"), "python3x -m pytest");
    }

    /// JavaScript and Python commands are quoted for the shell that runs them.
    #[test]
    fn commands_are_quoted_for_cmd_and_powershell() {
        let go = "package x\n\nfunc TestA(t *testing.T) {}\nfunc TestB(t *testing.T) {}\n";
        let run =
            |rel: &str, src: &str, line: usize, whole: bool, pj: Option<&str>, family: Family| super::plan(rel, src, line, whole, pj, family).unwrap().command;
        assert_eq!(run("pkg/x/a_test.go", go, 2, false, None, Family::Cmd), r#"go test ./pkg/x -run "^TestA$""#);
        assert_eq!(run("pkg/x/a_test.go", go, 0, true, None, Family::Cmd), r#"go test ./pkg/x -run "^(TestA|TestB)$""#);
        assert_eq!(run("my pkg/a_test.go", go, 2, false, None, Family::Cmd), r#"go test "./my pkg" -run "^TestA$""#);
        assert_eq!(run("pkg/x/a_test.go", go, 2, false, None, Family::PowerShell), "go test ./pkg/x -run '^TestA$'");

        let jest = Some(r#"{ "devDependencies": { "jest": "^29" } }"#);
        let js = "it(`say \"hi\" to 100% & more`, () => {});\nit(\"it's\", () => {});\n";
        assert_eq!(run("src/m.test.ts", js, 0, false, jest, Family::Cmd), r#"npx jest src/m.test.ts -t "say ""hi"" to 100"^%" & more""#);
        assert_eq!(run("src/m.test.ts", js, 1, false, jest, Family::Cmd), "npx jest src/m.test.ts -t it's");
        assert_eq!(run("src/m.test.ts", js, 1, false, jest, Family::PowerShell), "npx jest src/m.test.ts -t 'it''s'");
        assert_eq!(run("my tests/m.test.ts", js, 0, true, jest, Family::Cmd), r#"npx jest "my tests/m.test.ts""#);

        let py = "class TestUser:\n    def test_name(self):\n        pass\n";
        assert_eq!(run("t/test_u.py", py, 1, false, None, Family::Cmd), "python3 -m pytest t/test_u.py::TestUser::test_name");
        assert_eq!(run("my tests/test_u.py", py, 0, true, None, Family::Cmd), r#"python3 -m pytest "my tests/test_u.py""#);
        assert_eq!(super::cases("t/test_u.py", py, None, Family::Cmd)[0].run.command, "python3 -m pytest t/test_u.py::TestUser::test_name");
    }

    #[test]
    fn every_test_of_a_file_is_listed_with_its_runner_id() {
        let ids = |rel: &str, src: &str, pj: Option<&str>| cases(rel, src, pj).into_iter().map(|c| (c.line, c.run.id)).collect::<Vec<_>>();
        assert_eq!(ids("crates/app/src/problems.rs", RUST, None), vec![(7, "problems::tests::adds_up".into()), (14, "problems::tests::async_one".into())]);
        let go = "package x\n\nfunc TestA(t *testing.T) {}\nfunc helper() {}\nfunc TestB(t *testing.T) {}\n";
        assert_eq!(ids("pkg/a_test.go", go, None), vec![(2, "TestA".into()), (4, "TestB".into())]);
        let py = "def test_top():\n    pass\n\nclass TestUser:\n    def helper(self):\n        pass\n\n    def test_name(self):\n        assert True\n";
        assert_eq!(ids("t/test_u.py", py, None), vec![(0, "t/test_u.py::test_top".into()), (7, "t/test_u.py::TestUser::test_name".into())]);
        let js = "describe('math', () => {\n  it('adds', () => {});\n  test('subtracts', () => {});\n});\n";
        assert_eq!(ids("m.test.ts", js, Some(r#"{ "devDependencies": { "jest": "1" } }"#)), vec![(1, "adds".into()), (2, "subtracts".into())]);
    }

    #[test]
    fn unknown_languages_have_no_plan() {
        assert_eq!(plan("README.md", "# x", 0, false, None), None);
        assert_eq!(plan("Makefile", "all:", 0, true, None), None);
    }
}
