//! `cargo tree` questions about the dependency graph: why a crate is in it, and which crates are built in two versions.
//! The command lines and the reading of the answer are here; running Cargo is the workbench's job.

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

/// `cargo tree -i <crate> -e normal`: who depends on the crate, up to the packages of the workspace. `None` when `name` is no
/// crate name, so nothing a manifest says can reach the command line as an option.
pub fn why_args(name: &str) -> Option<Vec<String>> {
    valid_crate_name(name).then(|| ["tree", "-i", name, "-e", "normal"].map(String::from).to_vec())
}

/// `cargo tree -d`: the crates that appear in more than one version, each with its dependents.
pub fn duplicates_args() -> Vec<String> {
    ["tree", "-d"].map(String::from).to_vec()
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
        (false, _) => Answer::Failed(crate::cargo_project::explain_failure(&format!("{stderr}{stdout}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_cargo_tree_inverted_over_normal_edges() {
        assert_eq!(why_args("serde_json").unwrap(), ["tree", "-i", "serde_json", "-e", "normal"]);
        assert_eq!(duplicates_args(), ["tree", "-d"]);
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
        for bad in ["", "-p", "--offline", "a b", "a;b", "$(id)", "ğ", "1abc", "serde@1.0", &"x".repeat(65)] {
            assert_eq!(why_args(bad), None, "{bad:?}");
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
