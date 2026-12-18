//! The Cargo tasks a workspace offers in *Tasks: Run Task…*: `cargo run` for each binary and example of each member, then
//! `bench`, `doc`, `fmt --check` and `clippy --fix`. Pure command builders over `cargo metadata`; every command that builds
//! carries the user's `rust.profile`, `rust.target`, `rust.targetDir` and the features that package (or the workspace)
//! actually declares, because Cargo refuses a feature the selected package does not have.

use crate::cargo_project::{BuildOptions, CargoTarget, PackageFeatures, TargetKind};
use crate::task_run::{Family, shell_word as quoted};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CargoTask {
    pub label: String,
    pub command: String,
}

/// The tasks and how many were left out (see `command`).
#[derive(Debug, PartialEq, Eq)]
pub struct CargoTasks {
    pub tasks: Vec<CargoTask>,
    pub left_out: usize,
}

/// One shell word: a flag stays as it is, a value is quoted when the shell could read it differently.
fn shell_word(arg: &str, family: Family) -> String {
    let name = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'));
    let flag = name.is_some_and(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'));
    if flag { arg.to_string() } else { quoted(arg, family) }
}

/// The command line, or `None` when a value holds `${`: the task runner expands `${name}` in a task's line whatever the
/// quotes around it, and it has no escape, so such a value cannot reach Cargo as written.
fn command(words: &[&str], flags: &[String], family: Family) -> Option<String> {
    let values = words.iter().copied().chain(flags.iter().map(String::as_str));
    if values.clone().any(|value| value.contains("${")) {
        return None;
    }
    let mut line = vec!["cargo".to_string()];
    line.extend(values.map(|value| shell_word(value, family)));
    Some(line.join(" "))
}

fn declares(package: &PackageFeatures, feature: &str) -> bool {
    package.features.iter().any(|f| f.name == feature)
}

/// The user's features that `package` declares.
fn features_of(package: &str, packages: &[PackageFeatures], build: &BuildOptions) -> Vec<String> {
    let Some(package) = packages.iter().find(|p| p.name == package) else { return Vec::new() };
    build.features.iter().filter(|f| declares(package, f)).cloned().collect()
}

/// The user's features as `--workspace` takes them: plain in a workspace of one package, `package/feature` for each package
/// that declares the feature otherwise (a feature no package declares is left out).
fn workspace_features(packages: &[PackageFeatures], build: &BuildOptions) -> Vec<String> {
    if let [only] = packages {
        return features_of(&only.name, packages, build);
    }
    build.features.iter().flat_map(|f| packages.iter().filter(|p| declares(p, f)).map(move |p| format!("{}/{f}", p.name))).collect()
}

/// `cargo run` for one binary or example. A label names the package only when the workspace has several. The outer `None` is a
/// target that is not run, the inner one a task left out because a value holds `${`.
fn run_task(target: &CargoTarget, many_packages: bool, packages: &[PackageFeatures], build: &BuildOptions, family: Family) -> Option<Option<CargoTask>> {
    let (selector, what) = match target.kind {
        TargetKind::Binary => ("--bin", "run"),
        TargetKind::Example => ("--example", "run example"),
        TargetKind::LibraryTest | TargetKind::IntegrationTest => return None,
    };
    let scoped = BuildOptions { features: features_of(&target.package, packages, build), ..build.clone() };
    let flags = scoped.flags(&target.features);
    let label = if many_packages { format!("cargo: {what} {} / {}", target.package, target.name) } else { format!("cargo: {what} {}", target.name) };
    Some(command(&["run", "-p", &target.package, selector, &target.name], &flags, family).map(|command| CargoTask { label, command }))
}

/// The tasks for the members' binaries and examples, then the workspace-wide ones, quoted for `family` (the shell that runs
/// them: `Cmd` on a Windows host, `Posix` elsewhere).
pub fn tasks(targets: &[CargoTarget], packages: &[PackageFeatures], build: &BuildOptions, family: Family) -> CargoTasks {
    let many = packages.len() > 1;
    let scoped = BuildOptions { features: workspace_features(packages, build), ..build.clone() };
    let flags = scoped.flags(&[]);
    let generic = [
        ("cargo: bench", command(&["bench", "--workspace"], &flags, family)),
        ("cargo: doc", command(&["doc", "--workspace", "--no-deps"], &flags, family)),
        ("cargo: fmt --check", command(&["fmt", "--all", "--check"], &[], family)),
        ("cargo: clippy --fix", command(&["clippy", "--workspace", "--fix", "--allow-dirty", "--allow-staged"], &flags, family)),
    ]
    .into_iter()
    .map(|(label, command)| command.map(|command| CargoTask { label: label.into(), command }));
    let attempts: Vec<Option<CargoTask>> = targets.iter().filter_map(|t| run_task(t, many, packages, build, family)).chain(generic).collect();
    let left_out = attempts.iter().filter(|a| a.is_none()).count();
    CargoTasks { tasks: attempts.into_iter().flatten().collect(), left_out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cargo_project::Feature;

    fn package(name: &str, features: &[&str]) -> PackageFeatures {
        PackageFeatures {
            name: name.into(),
            manifest: format!("/w/{name}/Cargo.toml"),
            default: Vec::new(),
            features: features.iter().map(|f| Feature { name: (*f).into(), enables: Vec::new() }).collect(),
        }
    }

    fn target(package: &str, name: &str, kind: TargetKind, required: &[&str]) -> CargoTarget {
        CargoTarget {
            package: package.into(),
            name: name.into(),
            manifest: None,
            kind,
            features: required.iter().map(|f| (*f).into()).collect(),
            declared_features: None,
            build: BuildOptions::default(),
        }
    }

    fn options(features: &[&str]) -> BuildOptions {
        BuildOptions {
            features: features.iter().map(|f| (*f).into()).collect(),
            profile: Some("release".into()),
            target: Some("aarch64-apple-darwin".into()),
            ..Default::default()
        }
    }

    fn shown(tasks: &[CargoTask]) -> Vec<(&str, &str)> {
        tasks.iter().map(|t| (t.label.as_str(), t.command.as_str())).collect()
    }

    #[test]
    fn a_workspace_gets_a_run_task_per_binary_and_example_and_the_generic_ones() {
        let packages = [package("server", &["tls"]), package("cli", &["tls", "color"])];
        let targets = [
            target("cli", "cli", TargetKind::Binary, &[]),
            target("cli", "demo", TargetKind::Example, &[]),
            target("server", "serverd", TargetKind::Binary, &["tls"]),
            target("server", "tests", TargetKind::IntegrationTest, &[]),
            target("server", "server", TargetKind::LibraryTest, &[]),
        ];
        let tasks = tasks(&targets, &packages, &options(&["tls", "color", "nope"]), Family::Posix).tasks;
        assert_eq!(
            shown(&tasks),
            [
                ("cargo: run cli / cli", "cargo run -p cli --bin cli --features tls,color --profile release --target aarch64-apple-darwin"),
                ("cargo: run example cli / demo", "cargo run -p cli --example demo --features tls,color --profile release --target aarch64-apple-darwin"),
                ("cargo: run server / serverd", "cargo run -p server --bin serverd --features tls --profile release --target aarch64-apple-darwin"),
                ("cargo: bench", "cargo bench --workspace --features server/tls,cli/tls,cli/color --profile release --target aarch64-apple-darwin"),
                ("cargo: doc", "cargo doc --workspace --no-deps --features server/tls,cli/tls,cli/color --profile release --target aarch64-apple-darwin"),
                ("cargo: fmt --check", "cargo fmt --all --check"),
                (
                    "cargo: clippy --fix",
                    "cargo clippy --workspace --fix --allow-dirty --allow-staged --features server/tls,cli/tls,cli/color --profile release --target aarch64-apple-darwin"
                ),
            ]
        );
    }

    #[test]
    fn a_single_package_uses_plain_names_and_no_package_in_the_label() {
        let packages = [package("app", &["tls"])];
        let tasks = tasks(
            &[target("app", "app", TargetKind::Binary, &["cli"])],
            &packages,
            &BuildOptions { features: vec!["tls".into(), "x".into()], ..Default::default() },
            Family::Posix,
        )
        .tasks;
        assert_eq!(tasks[0].label, "cargo: run app");
        assert_eq!(tasks[0].command, "cargo run -p app --bin app --features cli,tls");
        assert_eq!(tasks[1].command, "cargo bench --workspace --features tls");
    }

    #[test]
    fn no_binaries_leaves_the_generic_tasks_and_defaults_add_no_flags() {
        let tasks = tasks(&[target("lib", "lib", TargetKind::LibraryTest, &[])], &[package("lib", &[])], &BuildOptions::default(), Family::Posix).tasks;
        assert_eq!(
            shown(&tasks),
            [
                ("cargo: bench", "cargo bench --workspace"),
                ("cargo: doc", "cargo doc --workspace --no-deps"),
                ("cargo: fmt --check", "cargo fmt --all --check"),
                ("cargo: clippy --fix", "cargo clippy --workspace --fix --allow-dirty --allow-staged"),
            ]
        );
    }

    #[test]
    fn the_defaults_off_the_output_folder_and_hostile_values_are_carried_safely() {
        let build =
            BuildOptions { no_default_features: true, target_dir: Some("out dir/ğ".into()), profile: Some("x; touch pwned".into()), ..Default::default() };
        let tasks = tasks(&[target("a", "a", TargetKind::Binary, &[])], &[package("a", &[])], &build, Family::Posix).tasks;
        assert_eq!(tasks[0].command, "cargo run -p a --bin a --no-default-features --profile 'x; touch pwned' --target-dir 'out dir/ğ'");
        assert!(tasks[1].command.starts_with("cargo bench --workspace --no-default-features"));
        assert_eq!(tasks[3].command, "cargo fmt --all --check", "fmt does not build, so it takes no build flags");
    }

    /// The value that matters, as `cmd /c` gets it (a Windows host runs a detected task through cmd.exe, never PowerShell).
    fn cmd_line(target_dir: &str) -> String {
        let build = BuildOptions { target_dir: Some(target_dir.into()), ..Default::default() };
        tasks(&[target("a", "a", TargetKind::Binary, &[])], &[package("a", &[])], &build, Family::Cmd).tasks[0].command.clone()
    }

    #[test]
    fn windows_hosts_get_cmd_quoting_for_every_value() {
        for (value, quoted) in [
            (r"C:\my work\target", r#""C:\my work\target""#),
            ("100%", r#""100"^%"""#),
            (r#"a"b"#, r#""a""b""#),
            (r"C:\my work\", r#""C:\my work\\""#),
            ("^&|", r#""^&|""#),
            ("ğüş", "ğüş"),
            ("", r#""""#),
            (r"C:\plain\dir", r"C:\plain\dir"),
        ] {
            assert_eq!(cmd_line(value), format!("cargo run -p a --bin a --target-dir {quoted}"), "{value}");
        }
        // Flags and fixed words stay bare, and cmd gets no single quotes.
        let build = BuildOptions { profile: Some("it's".into()), ..Default::default() };
        let line = &tasks(&[target("a", "a", TargetKind::Binary, &[])], &[package("a", &[])], &build, Family::Cmd).tasks[0].command;
        assert_eq!(line, "cargo run -p a --bin a --profile it's");
    }

    #[test]
    fn a_value_with_variable_syntax_leaves_its_tasks_out_instead_of_expanding() {
        let build = BuildOptions { target_dir: Some("${workspaceFolder}/out".into()), ..Default::default() };
        for family in [Family::Posix, Family::Cmd] {
            let got = tasks(&[target("a", "a", TargetKind::Binary, &[])], &[package("a", &[])], &build, family);
            assert_eq!(shown(&got.tasks), [("cargo: fmt --check", "cargo fmt --all --check")]);
            assert_eq!(got.left_out, 4, "run, bench, doc and clippy carry the value");
        }
        let clean = tasks(&[target("a", "a", TargetKind::Binary, &[])], &[package("a", &[])], &BuildOptions::default(), Family::Posix);
        assert_eq!(clean.left_out, 0);
    }
}
