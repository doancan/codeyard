//! What the settings of an untrusted repository may say. Only settings known to be harmless are accepted, by name and, where it
//! matters, by value; with any other one git does not run there. A list of the dangerous ones would never be complete: git gets
//! new ones, and a harmless-looking one can name a program in the end (`pull.twohead`, `rebase.instructionFormat`).

use host::Host;

use super::gate::Doubt;
use crate::i18n::{t, tf};

/// A repository has a few kilobytes of settings. More than this is not read to its end (the host cuts long output off).
const MAX_BYTES: usize = 1024 * 1024;

/// The transports that cannot reach a repository on this disk by themselves.
const NETWORK: [&str; 4] = ["https", "http", "ssh", "git"];

/// Settings that are given with every command, so that what the repository says about them does not count: the file system
/// monitor (a program, or `true` for git's own), the hooks, going on into submodules, which have settings of their own, and the
/// cleanup git starts by itself after a command, when the command may have changed the files. The transports come with them.
pub(super) const OVERRIDES: [&str; 9] = [
    "core.fsmonitor=false",
    "core.hooksPath=/dev/null",
    "submodule.recurse=false",
    "fetch.recurseSubmodules=false",
    "push.recurseSubmodules=no",
    "diff.submodule=short",
    "status.submoduleSummary=false",
    "gc.auto=0",
    "maintenance.auto=false",
];

/// A repository's settings, as far as Restricted Mode is concerned.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Settings {
    /// Why git does not run with them; empty when all of them are harmless.
    pub(super) reasons: Vec<String>,
    /// `-c` values the user's own settings decide: the network transports, no other, and whether commits are signed.
    pub(super) of_the_user: Vec<String>,
    /// `core.worktree`, which only a submodule has: whether it is one is for the caller to see.
    pub(super) worktree: Option<String>,
}

/// The settings in force in `dir`. Reading them runs nothing. An error is why they cannot be judged.
pub(super) fn settings(host: &dyn Host, dir: &str) -> Result<Settings, Doubt> {
    let list = |args: &[&str]| super::gate::exec_to_judge(host, dir, args);
    let out = list(&["config", "--includes", "--show-scope", "--null", "--list"])?;
    if out.ok() {
        return Ok(parse(&out.stdout, true)?);
    }
    // Git before 2.26 has no scopes: the repository's settings alone, and the user's are not known.
    const USAGE: i32 = 129;
    if out.code != Some(USAGE) {
        return Err(unreadable(&super::failure_text(&out)).into());
    }
    let out = list(&["config", "--includes", "--local", "--null", "--list"])?;
    if out.ok() { Ok(parse(&out.stdout, false)?) } else { Err(unreadable(&super::failure_text(&out)).into()) }
}

/// Why git does not run because of `.lfsconfig` in `dir`, which Git LFS reads. `Err` when there was no answer.
pub(super) fn reasons_in_lfs_file(host: &dyn Host, dir: &str, file: &str) -> Result<Vec<String>, String> {
    let read = super::gate::exec_to_judge(host, dir, &["config", "--file", file, "--null", "--list"])
        .and_then(|out| if out.ok() { Ok(entries(&out.stdout, false)?) } else { Err(super::failure_text(&out).into()) });
    Ok(match super::gate::answered(read)? {
        Ok(entries) => {
            let harmless = |e: &Entry| e.name.to_ascii_lowercase().starts_with("lfs.") && is_harmless(&e.name, &e.value);
            let unknown: Vec<String> = entries.into_iter().filter(|e| !harmless(e)).map(|e| e.name).collect();
            if unknown.is_empty() { Vec::new() } else { vec![tf("its {0} has settings that are not known to be harmless: {1}", &[&file, &names(&unknown)])] }
        }
        Err(e) => vec![tf("its {0} could not be read: {1}", &[&file, &e])],
    })
}

fn unreadable(why: &str) -> String {
    tf("its Git settings could not be read: {}", &[&why])
}

/// The first of `names`, for a message.
fn names(names: &[String]) -> String {
    const SHOWN: usize = 3;
    let more = if names.len() > SHOWN { ", …" } else { "" };
    format!("{}{more}", names.iter().take(SHOWN).map(String::as_str).collect::<Vec<_>>().join(", "))
}

struct Entry {
    /// Set by the repository, not by the user.
    own: bool,
    name: String,
    value: String,
}

/// `git config --null --list`: `name\nvalue\0`, or `name\0` without a value; with `scoped`, `scope\0` before each.
fn entries(list: &[u8], scoped: bool) -> Result<Vec<Entry>, String> {
    if list.len() > MAX_BYTES {
        return Err(t("the list is too long").into());
    }
    let cut_off = || t("the list is not complete").to_string();
    if list.is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = list.strip_suffix(b"\0").ok_or_else(cut_off)?.split(|b| *b == 0);
    let mut entries = Vec::new();
    while let Some(first) = parts.next() {
        let (own, setting) = if scoped { (!matches!(first, b"system" | b"global" | b"command"), parts.next().ok_or_else(cut_off)?) } else { (true, first) };
        let mut halves = setting.splitn(2, |b| *b == b'\n');
        // Without a value a setting is true.
        let mut text = || String::from_utf8_lossy(halves.next().unwrap_or(b"true")).into_owned();
        entries.push(Entry { own, name: text(), value: text() });
    }
    Ok(entries)
}

fn parse(list: &[u8], scoped: bool) -> Result<Settings, String> {
    let (own, users): (Vec<Entry>, Vec<Entry>) = entries(list, scoped).map_err(|e| unreadable(&e))?.into_iter().partition(|e| e.own);
    let mut settings = Settings { of_the_user: of_the_user(&users), ..Default::default() };
    let (mut files, mut unknown) = (Vec::new(), Vec::new());
    for Entry { name, value, .. } in own {
        let lower = name.to_ascii_lowercase();
        if lower == "core.worktree" {
            settings.worktree = Some(value);
        } else if lower.starts_with("include.") || lower.starts_with("includeif.") {
            files.push(name);
        // The settings of one worktree are listed with a scope only.
        } else if !(is_overridden(&lower) || is_harmless(&name, &value) || scoped && lower == "extensions.worktreeconfig") {
            unknown.push(name);
        }
    }
    if !files.is_empty() {
        settings.reasons.push(tf("its Git settings include another file, which can change while Git runs: {}", &[&names(&files)]));
    }
    if !unknown.is_empty() {
        settings.reasons.push(tf("its Git settings are not all known to be harmless: {}", &[&names(&unknown)]));
    }
    Ok(settings)
}

/// Everything but the network transports is refused, and a repository does not switch on signing (the key it names would be
/// used): a path or `file://` address runs the hooks of the repository there, which
/// can be a folder of this one, and any other transport is a program. What the user forbids stays forbidden.
fn of_the_user(users: &[Entry]) -> Vec<String> {
    let set = |name: &str| users.iter().rev().find(|e| e.name.eq_ignore_ascii_case(name)).map(|e| e.value.as_str());
    let mut values = vec!["protocol.allow=never".to_string(), "protocol.file.allow=never".to_string(), "protocol.ext.allow=never".to_string()];
    for transport in NETWORK {
        let name = format!("protocol.{transport}.allow");
        let policy = set(&name).or_else(|| set("protocol.allow")).unwrap_or("always");
        values.push(format!("{name}={policy}"));
    }
    for name in ["commit.gpgSign", "tag.gpgSign"] {
        values.push(format!("{name}={}", set(name).unwrap_or("false")));
    }
    values
}

/// Whether every command gets a value of its own for the setting `name` (in lower case).
fn is_overridden(name: &str) -> bool {
    let given = |value: &str| value.split_once('=').is_some_and(|(given, _)| given.eq_ignore_ascii_case(name));
    OVERRIDES.iter().any(|value| given(value)) || of_the_user(&[]).iter().any(|value| given(value))
}

/// Whether the setting is known to run nothing, whatever git command reads it. As in git, the section and the last part of the
/// name are compared without their case. The part between them is the repository's to choose; it can end up as an argument
/// (the name of a remote), so it is no option.
fn is_harmless(name: &str, value: &str) -> bool {
    let (Some((section, _)), Some((before, key))) = (name.split_once('.'), name.rsplit_once('.')) else { return false };
    let named = before.get(section.len() + 1..);
    let (section, key) = (section.to_ascii_lowercase(), key.to_ascii_lowercase());
    let no_option = |text: &str| !text.starts_with('-');
    let one_of = |known: &[&str]| known.iter().any(|k| value.eq_ignore_ascii_case(k));
    let yes_or_no = || one_of(&["", "true", "false", "yes", "no", "on", "off", "1", "0"]);
    let how_to_rebase = || yes_or_no() || one_of(&["merges", "m"]);
    if !named.is_none_or(no_option) {
        return false;
    }
    match (section.as_str(), named.is_some(), key.as_str()) {
        // What the files and the index are like. Not here: files to read (`excludesFile`, `attributesFile`) and the guards
        // against files that pass for `.git` (`protectHFS`, `protectNTFS`).
        ("core", false, "repositoryformatversion" | "filemode" | "bare" | "logallrefupdates" | "sharedrepository") => true,
        ("core", false, "ignorecase" | "precomposeunicode" | "symlinks" | "longpaths" | "hidedotfiles" | "fscache") => true,
        ("core", false, "autocrlf" | "eol" | "safecrlf" | "whitespace" | "quotepath" | "abbrev" | "compression" | "loosecompression") => true,
        ("core", false, "sparsecheckout" | "sparsecheckoutcone" | "untrackedcache" | "preloadindex" | "splitindex") => true,
        ("core", false, "commitgraph" | "multipackindex" | "trustctime" | "checkstat" | "bigfilethreshold") => true,
        ("extensions", false, "objectformat" | "compatobjectformat" | "noop" | "preciousobjects" | "relativeworktrees") => true,
        ("extensions", false, "refstorage") => one_of(&["files", "reftable"]),
        ("extensions", false, "partialclone") => no_option(value),
        ("index", false, "version" | "threads" | "sparse" | "skiphash") | ("feature", false, "manyfiles") => true,
        ("user" | "author" | "committer", false, "name" | "email") | ("user", false, "useconfigonly") => true,
        // Signing is the user's to switch on (`of_the_user`); then this only chooses among the user's keys.
        ("user", false, "signingkey") => no_option(value),
        // Where to fetch and push. An address is limited by its transport; a refspec only moves refs.
        ("remote", true, "url" | "pushurl" | "fetch" | "push" | "partialclonefilter") => no_option(value),
        ("remote", true, "tagopt") => one_of(&["--tags", "--no-tags"]),
        ("remote", true, "prune" | "prunetags" | "mirror" | "promisor" | "skipdefaultupdate" | "skipfetchall") => yes_or_no(),
        ("remote", true, "followremotehead") => no_option(value),
        ("remote", false, "pushdefault") => no_option(value),
        ("branch", true, "remote" | "pushremote") => no_option(value),
        ("branch", true, "merge") => value.starts_with("refs/"),
        ("branch", true, "rebase") | ("pull", false, "rebase") => how_to_rebase(),
        ("branch", true, "description") => true,
        ("branch", false, "autosetupmerge" | "autosetuprebase") => true,
        ("pull" | "merge", false, "ff") => yes_or_no() || one_of(&["only"]),
        ("pull" | "merge" | "rebase", false, "autostash") => yes_or_no(),
        ("rebase", false, "autosquash" | "updaterefs") => yes_or_no(),
        ("push", false, "default") => one_of(&["nothing", "current", "upstream", "tracking", "simple", "matching"]),
        ("push", false, "autosetupremote" | "useforceifincludes" | "followtags") => yes_or_no(),
        ("fetch", false, "prune" | "prunetags" | "writecommitgraph" | "showforcedupdates") => yes_or_no(),
        ("fetch", false, "parallel") | ("submodule", false, "fetchjobs") => value.bytes().all(|b| b.is_ascii_digit()),
        ("protocol", false, "version") => value.bytes().all(|b| b.is_ascii_digit()),
        ("submodule", true, "url" | "branch") | ("submodule", _, "active") => no_option(value),
        ("submodule", true, "update") => one_of(&["checkout", "rebase", "merge", "none"]),
        ("worktree", false, "guessremote" | "userelativepaths") => yes_or_no(),
        // How changes look and are compared.
        ("diff", false, "algorithm" | "renames" | "mnemonicprefix" | "noprefix" | "colormoved" | "indentheuristic") => true,
        ("merge", false, "conflictstyle" | "renames") | ("rerere", false, "enabled" | "autoupdate") => true,
        ("status", false, "showuntrackedfiles") | ("init", false, "defaultbranch") | ("advice", false, _) => true,
        ("http", false, "postbuffer" | "version") | ("credential", _, "usehttppath") => true,
        ("maintenance", false, "strategy") => true,
        // Git LFS. An address on this disk makes it copy files with a program of its own.
        ("lfs", false, "repositoryformatversion" | "locksverify" | "fetchinclude" | "fetchexclude" | "allowincompletepush" | "skipdownloaderrors") => true,
        ("lfs", false, "url" | "pushurl") => ["https://", "http://", "ssh://"].iter().any(|start| value.to_ascii_lowercase().starts_with(start)),
        ("lfs", true, "access" | "locksverify") => true,
        ("color", ..) => true,
        // Notes of other tools, which git does not read: VS Code, GitHub CLI and its editor extension, GitKraken, GitLab CLI,
        // git-flow, git-gui.
        ("branch", true, "vscode-merge-base" | "gh-merge-base" | "github-pr-owner-number") => true,
        ("branch", true, key) if key.starts_with("gk-") => true,
        ("remote", true, "gh-resolved" | "glab-resolved") | ("gitflow", ..) => true,
        ("gui", false, "wmstate" | "geometry") => true,
        _ => false,
    }
}

/// The settings of git and Git LFS that name a program, bring more settings or let another transport in, with `x` for a name
/// of the repository's choice.
#[cfg(test)]
pub(super) const PROGRAM_NAMES: [&str; 53] = [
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
    "branch.main.mergeOptions",
    "pull.octopus",
    "pull.twohead",
    "rebase.instructionFormat",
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

    fn accepted(name: &str, value: &str) -> bool {
        is_overridden(&name.to_ascii_lowercase()) || is_harmless(name, value)
    }

    #[test]
    fn a_setting_that_names_a_program_is_never_accepted() {
        // Accepted only because every command gets its own value.
        let given = ["core.hooksPath"];
        for name in PROGRAM_NAMES.into_iter().filter(|name| !given.contains(name)) {
            assert!(!accepted(name, "true"), "{name}");
        }
        for name in ["filter.clean", "filter..clean", "remote.a.b.uploadpack", "nonsense", "", ".", "core.x.filemode", "remote.url", "core.futureProgram"] {
            assert!(!accepted(name, "true"), "{name:?}");
        }
    }

    /// The settings of git 2.54, and of Git for Windows, that are accepted with the value `true`, each judged by its documentation.
    /// `core.worktree` is judged in `layout`.
    const HARMLESS_OF_GIT: [&str; 117] = [
        "author.email",
        "author.name",
        "branch.autoSetupMerge",
        "branch.autoSetupRebase",
        "branch.x.description",
        "branch.x.pushRemote",
        "branch.x.rebase",
        "branch.x.remote",
        "commit.gpgSign",
        "committer.email",
        "committer.name",
        "core.abbrev",
        "core.autocrlf",
        "core.bare",
        "core.bigFileThreshold",
        "core.checkStat",
        "core.commitGraph",
        "core.compression",
        "core.eol",
        "core.fileMode",
        "core.fscache",
        "core.fsmonitor",
        "core.hideDotFiles",
        "core.hooksPath",
        "core.ignoreCase",
        "core.logAllRefUpdates",
        "core.longpaths",
        "core.looseCompression",
        "core.multiPackIndex",
        "core.precomposeUnicode",
        "core.preloadIndex",
        "core.quotePath",
        "core.repositoryFormatVersion",
        "core.safecrlf",
        "core.sharedRepository",
        "core.sparseCheckout",
        "core.sparseCheckoutCone",
        "core.splitIndex",
        "core.symlinks",
        "core.trustctime",
        "core.untrackedCache",
        "core.whitespace",
        "core.worktree",
        "credential.useHttpPath",
        "diff.algorithm",
        "diff.colorMoved",
        "diff.indentHeuristic",
        "diff.mnemonicPrefix",
        "diff.noPrefix",
        "diff.renames",
        "diff.submodule",
        "extensions.compatObjectFormat",
        "extensions.noop",
        "extensions.objectFormat",
        "extensions.partialClone",
        "extensions.preciousObjects",
        "extensions.relativeWorktrees",
        "feature.manyFiles",
        "fetch.prune",
        "fetch.pruneTags",
        "fetch.recurseSubmodules",
        "fetch.showForcedUpdates",
        "fetch.writeCommitGraph",
        "gc.auto",
        "http.postBuffer",
        "http.version",
        "index.skipHash",
        "index.sparse",
        "index.threads",
        "index.version",
        "init.defaultBranch",
        "maintenance.auto",
        "maintenance.strategy",
        "merge.autoStash",
        "merge.conflictStyle",
        "merge.ff",
        "merge.renames",
        "protocol.allow",
        "pull.autoStash",
        "pull.ff",
        "pull.rebase",
        "push.autoSetupRemote",
        "push.followTags",
        "push.recurseSubmodules",
        "push.useForceIfIncludes",
        "rebase.autoSquash",
        "rebase.autoStash",
        "rebase.updateRefs",
        "remote.pushDefault",
        "remote.x.fetch",
        "remote.x.followRemoteHEAD",
        "remote.x.mirror",
        "remote.x.partialclonefilter",
        "remote.x.promisor",
        "remote.x.prune",
        "remote.x.pruneTags",
        "remote.x.push",
        "remote.x.pushurl",
        "remote.x.skipDefaultUpdate",
        "remote.x.skipFetchAll",
        "remote.x.url",
        "rerere.autoUpdate",
        "rerere.enabled",
        "status.showUntrackedFiles",
        "status.submoduleSummary",
        "submodule.active",
        "submodule.recurse",
        "submodule.x.active",
        "submodule.x.branch",
        "submodule.x.url",
        "tag.gpgSign",
        "user.email",
        "user.name",
        "user.signingKey",
        "user.useConfigOnly",
        "worktree.guessRemote",
        "worktree.useRelativePaths",
    ];

    /// The settings in `known`, a list as `git help -c` writes it, that are accepted without being in the reviewed list.
    fn accepted_unreviewed(known: &str) -> Vec<String> {
        // `branch.<name>.merge`, `advice.*`, `color.*`; the text after the list has spaces.
        let names = known.lines().filter(|line| line.contains('.') && !line.contains(' '));
        let named = |name: &str| name.split('.').map(|part| if part.contains(['<', '*']) { "x" } else { part }).collect::<Vec<_>>().join(".");
        let reviewed =
            |name: &str| name.starts_with("advice.") || name.starts_with("color.") || HARMLESS_OF_GIT.iter().any(|judged| judged.eq_ignore_ascii_case(name));
        names.map(named).filter(|name| accepted(name, "true") && !reviewed(name)).collect()
    }

    /// Which settings git lists depends on its version and on the system. One that nobody judged may be there, as long as it
    /// pauses git; one that is accepted has to be in the reviewed list.
    #[test]
    fn every_accepted_setting_of_git_is_reviewed() {
        // Of Git for Windows only, of a later git, and no setting.
        let elsewhere = "core.fscache\ncore.longpaths\ncore.virtualFilesystem\ncore.futureProgram\nfuture.<name>.command\nsee git help config\n";
        assert_eq!(accepted_unreviewed(elsewhere), Vec::<String>::new());
        // Accepted for Git LFS: a git that lists it as its own setting has to be looked at.
        assert_eq!(accepted_unreviewed("core.fscache\nlfs.locksVerify\n"), ["lfs.locksVerify"]);
        let outdated: Vec<_> = HARMLESS_OF_GIT.into_iter().filter(|name| *name != "core.worktree" && !accepted(name, "true")).collect();
        assert_eq!(outdated, Vec::<&str>::new());
        let Ok(out) = crate::test_git::git().args(["help", "-c"]).output() else { return };
        assert_eq!(accepted_unreviewed(&String::from_utf8_lossy(&out.stdout)), Vec::<String>::new());
    }

    #[test]
    fn ordinary_settings_are_accepted_in_any_case() {
        for (name, value) in [
            ("core.repositoryformatversion", "1"),
            ("CORE.FileMode", "true"),
            ("core.autocrlf", "input"),
            ("core.fsmonitor", "/evil"),
            ("extensions.objectFormat", "sha256"),
            ("branch.feature/a.b.merge", "refs/heads/x"),
            ("branch.main.rebase", "merges"),
            ("branch.main.vscode-merge-base", "origin/main"),
            ("remote.origin.url", "git@example.com:a/b.git"),
            ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
            ("remote.origin.tagOpt", "--no-tags"),
            ("submodule.lib/x.url", "../x.git"),
            ("submodule.active", "."),
            ("branch.main.gk-merge-target", "origin/main"),
            ("remote.origin.glab-resolved", "base"),
            ("gitflow.branch.master", "main"),
            ("gitflow.prefix.feature", "feature/"),
            ("color.ui", "auto"),
            ("color.status.added", "green"),
            ("user.signingKey", "ABCD"),
            ("commit.gpgSign", "true"),
            ("protocol.file.allow", "always"),
            ("pull.ff", "only"),
            ("lfs.https://x/info/lfs.access", "basic"),
        ] {
            assert!(accepted(name, value), "{name}");
        }
    }

    #[test]
    fn a_value_or_a_name_that_could_be_an_option_or_a_program_is_not_accepted() {
        for (name, value) in [
            ("remote.origin.url", "--upload-pack=evil"),
            ("remote.--receive-pack=evil.url", "https://x"),
            ("remote.origin.tagOpt", "--upload-pack=evil"),
            ("branch.main.remote", "-x"),
            ("branch.main.merge", "--evil"),
            ("branch.main.rebase", "interactive"),
            ("submodule.x.update", "!evil"),
            ("url.ssh://localhost/.insteadOf", "https://example.com/"),
            ("url.ssh://localhost/.pushInsteadOf", "https://example.com/"),
            ("alias.status", "!evil"),
            ("user.signingKey", "--evil"),
            ("extensions.refStorage", "files:///evil"),
            ("lfs.url", "file:///evil"),
            ("fetch.parallel", "x"),
        ] {
            assert!(!accepted(name, value), "{name}={value}");
        }
    }

    #[test]
    fn a_list_that_is_cut_off_or_too_long_is_refused() {
        assert!(parse(b"local\0core.bare\nfalse\0", true).unwrap().reasons.is_empty());
        assert!(parse(b"local\0core.bare\nfalse", true).is_err());
        assert!(parse(b"local\0", true).is_err());
        assert!(parse(&b"a.b\0".repeat(MAX_BYTES), false).is_err());
    }

    #[test]
    fn only_the_repositorys_own_settings_are_judged_and_the_reason_names_them() {
        let own = parse(b"global\0core.editor\nvi\0worktree\0core.editor\nevil\0local\0include.path\nx\0", true).unwrap().reasons;
        assert!(own.len() == 2 && own[0].contains("include.path") && own[1].contains("core.editor"), "{own:?}");
        assert!(parse(b"diff.external\0", false).unwrap().reasons[0].contains("diff.external"));
        assert!(parse(b"local\0extensions.worktreeconfig\ntrue\0", true).unwrap().reasons.is_empty());
        assert!(!parse(b"extensions.worktreeconfig\ntrue\0", false).unwrap().reasons.is_empty(), "its settings would not be in the list");
        assert!(!parse(b"local\0filter.\xff\xfe.clean\nevil\0", true).unwrap().reasons.is_empty());
    }

    #[test]
    fn what_the_user_forbids_stays_forbidden_and_the_repository_has_no_say() {
        let of = |list: &[u8]| parse(list, true).unwrap().of_the_user.join(" ");
        let rest = "protocol.allow=never protocol.file.allow=never protocol.ext.allow=never";
        let all = |policy: &str| {
            format!(
                "{rest} protocol.https.allow={policy} protocol.http.allow={policy} protocol.ssh.allow={policy} protocol.git.allow={policy} commit.gpgSign=false tag.gpgSign=false"
            )
        };
        assert_eq!(of(b"local\0protocol.http.allow\nuser\0"), all("always"));
        assert_eq!(of(b"global\0protocol.allow\nnever\0global\0protocol.file.allow\nalways\0"), all("never"));
        assert_eq!(of(b"global\0protocol.http.allow\nnever\0"), all("always").replace("http.allow=always", "http.allow=never"));
        assert_eq!(of(b"local\0commit.gpgsign\ntrue\0"), all("always"));
        assert_eq!(of(b"global\0commit.gpgsign\0local\0commit.gpgsign\nfalse\0"), all("always").replace("commit.gpgSign=false", "commit.gpgSign=true"));
    }
}
