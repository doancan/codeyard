//! `cargo tree` questions about the dependency graph: why a crate is in it, and which crates are built in two versions.
//! The command lines and the reading of the answer are here; running Cargo is the workbench's job.

use super::manifest::Kind;
use super::valid_crate_name;

/// What Cargo said.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Tree(String),
    /// Cargo succeeded and printed nothing (no duplicates).
    Nothing,
    /// Cargo is missing or refused; the text says what to do or what it said.
    Failed(String),
}

/// A crate name, or `name@version` (what Cargo asks for when a crate is in the graph in two versions).
fn valid_spec(spec: &str) -> bool {
    let (name, version) = spec.split_once('@').map_or((spec, None), |(n, v)| (n, Some(v)));
    valid_crate_name(name)
        && version
            .is_none_or(|v| v.starts_with(|c: char| c.is_ascii_digit()) && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+')))
}

/// The edges the question follows: those of the table the dependency is written in.
fn edge(kind: Kind) -> &'static str {
    match kind {
        Kind::Normal => "normal",
        Kind::Dev => "dev",
        Kind::Build => "build",
    }
}

/// `cargo tree --offline --color never -i <crate> -e <edge>` (never colour: `CARGO_TERM_COLOR=always` in the environment would put
/// escape codes in the page): who depends on the crate, up to the packages of the workspace. Offline so the
/// question never reaches for the network (or rewrites `Cargo.lock` from the index). `None` when `spec` is no crate name, so
/// nothing a manifest says can reach the command line as an option.
pub fn why_args(spec: &str, kind: Kind) -> Option<Vec<String>> {
    valid_spec(spec).then(|| ["tree", "--offline", "--color", "never", "-i", spec, "-e", edge(kind)].map(String::from).to_vec())
}

/// `cargo tree --offline -d`: the crates that appear in more than one version, each with its dependents.
pub fn duplicates_args() -> Vec<String> {
    ["tree", "--offline", "--color", "never", "-d"].map(String::from).to_vec()
}

/// The `name@version` specifications Cargo lists when a name matches several packages ("the specification `rand` is
/// ambiguous"); empty for any other failure.
pub fn ambiguous_specs(failure: &str) -> Vec<String> {
    if !failure.contains("is ambiguous") {
        return Vec::new();
    }
    failure
        .lines()
        .skip_while(|line| !line.contains("following specifications"))
        .skip(1)
        .map(str::trim)
        .take_while(|line| valid_spec(line) && line.contains('@'))
        .map(String::from)
        .collect()
}

/// What to do when `cargo tree` cannot answer from what is on disk: it is asked offline.
fn offline_hint(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let stale =
        lower.contains("--offline") || lower.contains("failed to select a version") || lower.contains("no matching package") || lower.contains("cargo.lock");
    stale.then(|| {
        crate::i18n::t(
            "Cargo answers from what is on disk. Run `cargo fetch` in the project folder in a terminal to update Cargo.lock and the index, then ask again.",
        )
        .to_string()
    })
}

/// The answers for each version of one crate as one: the trees one after another, nothing when none has dependents.
pub fn combine(answers: Vec<Answer>) -> Answer {
    let trees: Vec<String> = answers.into_iter().filter_map(|a| if let Answer::Tree(tree) = a { Some(tree) } else { None }).collect();
    if trees.is_empty() { Answer::Nothing } else { Answer::Tree(trees.join("\n\n")) }
}

/// A why-answer that lists the crate alone has no dependents: Cargo found it, but not in the normal graph (a dev, build or
/// other platform's dependency), which is what the question is about.
pub fn why_answer(answer: Answer) -> Answer {
    match answer {
        Answer::Tree(tree) if tree.lines().count() <= 1 => Answer::Nothing,
        other => other,
    }
}

/// The answer of a finished `cargo tree`.
pub fn answer(ok: bool, stdout: &str, stderr: &str) -> Answer {
    match (ok, stdout.trim()) {
        (true, "") => Answer::Nothing,
        (true, tree) => Answer::Tree(tree.to_string()),
        (false, _) => {
            let text = crate::cargo_project::explain_failure(&format!("{stderr}{stdout}"));
            Answer::Failed(match offline_hint(&text) {
                Some(hint) => format!("{text}\n{hint}"),
                None => text,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_cargo_tree_inverted_over_normal_edges() {
        assert_eq!(why_args("serde_json", Kind::Normal).unwrap(), ["tree", "--offline", "--color", "never", "-i", "serde_json", "-e", "normal"]);
        assert_eq!(duplicates_args(), ["tree", "--offline", "--color", "never", "-d"]);
    }

    #[test]
    fn the_edge_kind_follows_the_dependency_table() {
        let edge = |kind| why_args("tempfile", kind).unwrap()[7].clone();
        assert_eq!((edge(Kind::Normal), edge(Kind::Dev), edge(Kind::Build)), ("normal".into(), "dev".into(), "build".into()));
    }

    #[test]
    fn a_crate_in_two_versions_is_asked_by_each_version() {
        let failure = "error: There are multiple `rand` packages in your project, and the specification `rand` is ambiguous.\nPlease re-run this command with one of the following specifications:\n  rand@0.7.3\n  rand@0.8.5\n";
        assert_eq!(ambiguous_specs(failure), ["rand@0.7.3", "rand@0.8.5"]);
        assert_eq!(why_args("rand@0.8.5", Kind::Normal).unwrap()[5], "rand@0.8.5");
        assert!(ambiguous_specs("error: package ID specification `zzz` did not match any packages").is_empty());
        assert_eq!(why_args("rand@--git", Kind::Normal), None);
        assert_eq!(why_args("rand@", Kind::Normal), None);
        assert_eq!(combine(vec![Answer::Nothing, Answer::Tree("a".into()), Answer::Tree("b".into())]), Answer::Tree("a\n\nb".into()));
        assert_eq!(combine(vec![Answer::Nothing]), Answer::Nothing);
    }

    #[test]
    fn a_stale_lock_or_index_says_how_to_fix_it() {
        let Answer::Failed(text) = answer(false, "", "error: attempting to make an HTTP request, but --offline was specified") else {
            panic!("expected a failure")
        };
        assert!(text.contains("cargo fetch"), "{text}");
        let Answer::Failed(other) = answer(false, "", "error: package ID specification `zzz` did not match any packages") else { panic!("expected a failure") };
        assert!(!other.contains("cargo fetch"), "{other}");
    }

    #[test]
    fn a_crate_listed_alone_has_no_dependents() {
        assert_eq!(why_answer(Answer::Tree("dev-a v0.2.0".into())), Answer::Nothing);
        let with_dependent = Answer::Tree("serde v1.0.0\n└── app v0.1.0".into());
        assert_eq!(why_answer(with_dependent), Answer::Tree("serde v1.0.0\n└── app v0.1.0".into()));
        assert_eq!(why_answer(Answer::Failed("x".into())), Answer::Failed("x".into()));
    }

    #[test]
    fn a_name_that_could_be_an_option_or_a_shell_word_is_refused() {
        for bad in ["", "-p", "--offline", "a b", "a;b", "$(id)", "ğ", "1abc", "serde@", &"x".repeat(65)] {
            assert_eq!(why_args(bad, Kind::Normal), None, "{bad:?}");
        }
    }

    #[test]
    fn the_answer_is_the_tree_nothing_or_the_failure_with_its_hint() {
        assert_eq!(answer(true, "serde v1.0.0\n└── app v0.1.0\n\n", ""), Answer::Tree("serde v1.0.0\n└── app v0.1.0".into()));
        assert_eq!(answer(true, "  \n", "warning: x"), Answer::Nothing);
        assert_eq!(
            answer(false, "", "error: package ID specification `zzz` did not match any packages\n"),
            Answer::Failed("error: package ID specification `zzz` did not match any packages".into())
        );
        let Answer::Failed(missing) = answer(false, "", "No such file or directory (os error 2): cargo") else { panic!("expected a failure") };
        assert!(missing.starts_with("Cargo was not found."), "{missing}");
    }
}
