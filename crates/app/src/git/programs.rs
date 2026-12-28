//! Which programs a repository's settings make git run. The settings are read as bytes and judged here: a pattern given to
//! `git config` is matched in the language of the machine and misses names that are empty or not valid UTF-8.

use host::Host;

/// A repository has a few kilobytes of settings. More than this is not read to its end (the host cuts long output off).
const MAX_BYTES: usize = 1024 * 1024;

/// The transports that cannot reach a repository on this disk by themselves.
const NETWORK: [&str; 4] = ["https", "http", "ssh", "git"];

/// A repository's settings, as far as Restricted Mode is concerned.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Settings {
    /// The repository's own settings that name a program, or that could not be judged.
    pub(super) programs: Vec<String>,
    /// `-c` values that leave only the network transports, as far as the user's own settings allow them.
    pub(super) transports: Vec<String>,
}

/// The settings in force in `dir`. Reading them runs nothing. An error means they could not be read, which callers treat like
/// a program.
pub(super) fn settings(host: &dyn Host, dir: &str) -> Result<Settings, String> {
    let out = super::git(host, dir, &["config", "--includes", "--show-scope", "--null", "--list"])?;
    if out.ok() {
        return parse(&out.stdout, true);
    }
    // Git before 2.26 has no scopes: the repository's settings alone, and the user's are not known.
    const USAGE: i32 = 129;
    if out.code != Some(USAGE) {
        return Err(super::failure_text(&out));
    }
    let out = super::git(host, dir, &["config", "--includes", "--local", "--null", "--list"])?;
    if out.ok() { parse(&out.stdout, false) } else { Err(super::failure_text(&out)) }
}

/// The settings that name a program in a file the repository brings (`.lfsconfig`).
pub(super) fn programs_in_file(host: &dyn Host, dir: &str, file: &str) -> Result<Vec<String>, String> {
    let out = super::git(host, dir, &["config", "--file", file, "--null", "--list"])?;
    if out.ok() { parse(&out.stdout, false).map(|s| s.programs) } else { Err(super::failure_text(&out)) }
}

/// `git config --null --list`: `name\nvalue\0`, or `name\0` without a value; with `scoped`, `scope\0` before each.
fn parse(list: &[u8], scoped: bool) -> Result<Settings, String> {
    let unreadable = || crate::i18n::t("its Git settings could not be read").to_string();
    if list.len() > MAX_BYTES {
        return Err(unreadable());
    }
    let mut parts = match list.strip_suffix(b"\0") {
        Some(list) => list.split(|b| *b == 0),
        None if list.is_empty() => return Ok(Settings { programs: Vec::new(), transports: transports(&[]) }),
        None => return Err(unreadable()),
    };
    let (mut programs, mut users) = (Vec::new(), Vec::new());
    while let Some(first) = parts.next() {
        let (own, setting) = if scoped { (!matches!(first, b"system" | b"global" | b"command"), parts.next().ok_or_else(unreadable)?) } else { (true, first) };
        let mut halves = setting.splitn(2, |b| *b == b'\n');
        let (name, value) = (halves.next().unwrap_or_default(), halves.next().unwrap_or_default());
        if !own {
            users.push((String::from_utf8_lossy(name).to_lowercase(), String::from_utf8_lossy(value).into_owned()));
        } else if names_a_program(name) {
            programs.push(String::from_utf8_lossy(name).into_owned());
        }
    }
    Ok(Settings { programs, transports: transports(&users) })
}

/// Everything but the network transports is refused: a path or `file://` address runs the hooks of the repository there, which
/// can be a folder of this one, and any other transport is a program. What the user forbids stays forbidden.
fn transports(users: &[(String, String)]) -> Vec<String> {
    let set = |name: &str| users.iter().rev().find(|(n, _)| n == name).map(|(_, value)| value.as_str());
    let mut values = vec!["protocol.allow=never".to_string(), "protocol.file.allow=never".to_string(), "protocol.ext.allow=never".to_string()];
    for transport in NETWORK {
        let name = format!("protocol.{transport}.allow");
        let policy = set(&name).or_else(|| set("protocol.allow")).unwrap_or("always");
        values.push(format!("{name}={policy}"));
    }
    values
}

/// Whether the setting `name` can make git, or a tool git starts, run a program. The part between the section and the last
/// name is the repository's to choose (`filter.<anything>.clean`, also nothing or bytes that are no text), so it is not
/// looked at. A name without the two parts is taken for a program.
fn names_a_program(name: &[u8]) -> bool {
    let lower = String::from_utf8_lossy(name).to_lowercase();
    let (Some((section, rest)), Some((_, last))) = (lower.split_once('.'), lower.rsplit_once('.')) else { return true };
    match (section, last) {
        // Read here, but overridden for every command (`gate`).
        ("core", "fsmonitor") | ("protocol", "version") => false,
        ("core", "fsmonitorhookversion") => false,
        ("protocol", _) => !["allow", "file.allow", "ext.allow"].contains(&rest) && !NETWORK.iter().any(|t| rest == format!("{t}.allow")),
        // Messages, colours, the names of the user's own shortcuts.
        ("advice" | "color" | "alias", _) => false,
        // More settings, from a file that a command can change while it runs, or that count only later (`onbranch:`).
        ("include" | "includeif", _) => true,
        ("hook" | "pager", _) => true,
        ("submodule", "path") => false,
        (_, "clean" | "smudge" | "process" | "path" | "driver" | "textconv" | "external" | "editor" | "pager" | "askpass" | "vcs") => true,
        (_, "uploadpack" | "receivepack" | "gitproxy" | "worktreeconfig" | "templatedir" | "standalonetransferagent" | "browser" | "httpd") => true,
        _ => last.ends_with("command") || last.ends_with("cmd") || last.ends_with("program") || last.contains("hook") || last.contains("helper"),
    }
}

/// The settings of git and Git LFS that name a program, bring more settings or let another transport in, with `x` for a name
/// of the repository's choice.
#[cfg(test)]
pub(super) const PROGRAM_NAMES: [&str; 49] = [
    "core.alternateRefsCommand",
    "core.askPass",
    "core.editor",
    "core.gitProxy",
    "core.hooksPath",
    "core.pager",
    "core.sshCommand",
    "sequence.editor",
    "credential.helper",
    "credential.https://x.helper",
    "diff.external",
    "diff.x.command",
    "diff.x.textconv",
    "difftool.x.cmd",
    "difftool.x.path",
    "extensions.worktreeConfig",
    "filter.x.clean",
    "filter.x.process",
    "filter.x.smudge",
    "gc.recentObjectsHook",
    "gpg.program",
    "gpg.x509.program",
    "gpg.ssh.defaultKeyCommand",
    "guitool.x.cmd",
    "hook.x.command",
    "hook.x.event",
    "include.path",
    "includeIf.onbranch:x.path",
    "init.templateDir",
    "instaweb.httpd",
    "lfs.customtransfer.x.path",
    "lfs.extension.x.clean",
    "lfs.extension.x.smudge",
    "lfs.standalonetransferagent",
    "man.x.cmd",
    "man.x.path",
    "merge.x.driver",
    "mergetool.x.cmd",
    "mergetool.x.path",
    "pager.log",
    "protocol.other.allow",
    "remote.x.receivepack",
    "remote.x.uploadpack",
    "remote.x.vcs",
    "sendemail.toCmd",
    "trailer.x.cmd",
    "trailer.x.command",
    "uploadpack.packObjectsHook",
    "web.browser",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_of_git_that_names_a_program_is_known() {
        for name in PROGRAM_NAMES {
            assert!(names_a_program(name.as_bytes()), "{name}");
        }
        // The class, not the case: no name, an empty one, one that is not text, one with dots and lines.
        for name in ["filter.clean", "filter..clean", "FILTER..Clean", "merge..driver", "remote.a.b\nc.uploadpack", "nonsense"] {
            assert!(names_a_program(name.as_bytes()), "{name:?}");
        }
        assert!(names_a_program(b"filter.\xff\xfe.clean"));
    }

    #[test]
    fn ordinary_settings_name_none() {
        for name in [
            "core.repositoryformatversion",
            "core.fsmonitor",
            "core.autocrlf",
            "core.worktree",
            "branch.main.merge",
            "remote.origin.url",
            "remote.origin.fetch",
            "submodule.x.url",
            "submodule.x.path",
            "user.email",
            "commit.gpgsign",
            "lfs.repositoryformatversion",
            "lfs.https://x.access",
            "rebase.abbreviateCommands",
            "advice.ignoredHook",
            "alias.co",
            "protocol.file.allow",
            "http.userAgent",
            "protocol.version",
            "credential.useHttpPath",
            "url.x.insteadOf",
        ] {
            assert!(!names_a_program(name.as_bytes()), "{name}");
        }
    }

    #[test]
    fn a_list_that_is_cut_off_or_too_long_is_refused() {
        assert!(parse(b"local\0a.b\nc\0", true).unwrap().programs.is_empty());
        assert!(parse(b"local\0a.b\nc", true).is_err());
        assert!(parse(b"local\0", true).is_err());
        assert!(parse(&b"a.b\0".repeat(MAX_BYTES), false).is_err());
        assert_eq!(parse(b"global\0core.editor\nvi\0worktree\0core.editor\nevil\0", true).unwrap().programs, ["core.editor"]);
        assert_eq!(parse(b"diff.external\0", false).unwrap().programs, ["diff.external"]);
    }

    #[test]
    fn what_the_user_forbids_stays_forbidden_and_the_repository_has_no_say() {
        let of = |list: &[u8]| parse(list, true).unwrap().transports.join(" ");
        let rest = "protocol.allow=never protocol.file.allow=never protocol.ext.allow=never";
        let all =
            |policy: &str| format!("{rest} protocol.https.allow={policy} protocol.http.allow={policy} protocol.ssh.allow={policy} protocol.git.allow={policy}");
        assert_eq!(of(b"local\0protocol.http.allow\nuser\0"), all("always"));
        assert_eq!(of(b"global\0protocol.allow\nnever\0global\0protocol.file.allow\nalways\0"), all("never"));
        assert_eq!(of(b"global\0protocol.http.allow\nnever\0"), all("always").replace("http.allow=always", "http.allow=never"));
    }
}
