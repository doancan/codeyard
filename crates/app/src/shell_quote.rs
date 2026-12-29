//! Quoting for commands typed into the user's shell (tasks, tests, pasted paths). The result reads the same in POSIX shells
//! (sh, bash, zsh, dash) and in fish; `host::ssh::sh_quote` says how.

/// `s` as one shell word, always quoted.
pub fn quote(s: &str) -> String {
    host::ssh::sh_quote(s)
}

/// `s` as one shell word: left as it is when nothing in it means anything to a shell, quoted otherwise.
pub fn word(s: &str) -> String {
    let plain = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | ':' | '-' | '+' | ',' | '@' | '=' | '%'));
    if plain && !s.starts_with('-') { s.to_string() } else { quote(s) }
}

/// `s` for the inside of a single-quoted string that is already open (and stays open after it).
pub fn in_single(s: &str) -> String {
    host::ssh::in_single_quotes(s)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const HOSTILE: &[&str] = &[
        "plain",
        "two words",
        "doesn't crash",
        r"\'; touch p; #",
        r"\\'; touch p; #",
        "'; touch p; '",
        r"a\b",
        r"ends with \",
        r#"say "hi" $HOME `id` $(id) !! ; | & > <"#,
        "",
        "-n",
        "tab\there",
    ];

    /// `shell` on the `PATH` or where it is usually installed (`CODEYARD_FISH` points at a fish that is elsewhere).
    fn installed(shell: &str) -> Option<std::path::PathBuf> {
        let given = (shell == "fish").then(|| std::env::var_os("CODEYARD_FISH")).flatten().map(std::path::PathBuf::from);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let usual = ["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"].map(std::path::PathBuf::from);
        given.into_iter().chain(std::env::split_paths(&path).chain(usual).map(|dir| dir.join(shell))).find(|p| p.is_file())
    }

    /// Every hostile name comes back from the shell exactly as it went in, and nothing else runs.
    fn round_trip(shell: &str) {
        let Some(program) = installed(shell) else { return crate::test_sshd::skip_unusable(shell, &format!("{shell} is not installed")) };
        let dir = crate::test_tmp::root().join(format!("codeyard-quote-{shell}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |script: String, want: &str| {
            // An empty home: the user's startup files have no part in this.
            let out = std::process::Command::new(&program)
                .args(["-c", &script])
                .current_dir(&dir)
                .env("HOME", &dir)
                .env_remove("ZDOTDIR")
                .env_remove("XDG_CONFIG_HOME")
                .env_remove("ENV")
                .env_remove("BASH_ENV")
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{shell}: {script}");
        };
        for s in HOSTILE {
            run(format!("printf '%s' {}", quote(s)), s);
            run(format!("printf '%s' {}", word(s)), s);
            run(format!("printf '%s' 'x{}y'", in_single(s)), &format!("x{s}y"));
            // Pasted and dropped files, on this computer and on a host.
            if let Some(path) = crate::terminal_paste::quote_path(s, crate::task_run::Family::Posix) {
                run(format!("printf '%s' {path}"), s);
            }
        }
        assert!(!dir.join("p").exists(), "{shell} ran an injected command");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hostile_names_are_one_word_in_sh() {
        round_trip("sh");
    }

    #[test]
    fn hostile_names_are_one_word_in_bash() {
        round_trip("bash");
    }

    #[test]
    fn hostile_names_are_one_word_in_zsh() {
        round_trip("zsh");
    }

    #[test]
    fn hostile_names_are_one_word_in_fish() {
        round_trip("fish");
    }

    #[test]
    fn a_word_is_quoted_only_when_it_has_to_be() {
        assert_eq!(word("src/a.rs"), "src/a.rs");
        assert_eq!(word("-rf"), "'-rf'", "a leading dash is never bare");
        assert_eq!(word(""), "''");
    }
}
