/// Quitting closes every shared connection: one whose ssh does not answer must not hold the others up, nor the quit.
#[cfg(unix)]
#[test]
fn closing_shared_connections_at_quit_does_not_wait_for_each_in_turn() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("codeyard-slow-ssh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ssh = dir.join("ssh");
    std::fs::write(&ssh, "#!/bin/sh\nsleep 2\n").unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var_os("PATH").unwrap_or_default();
    // SAFETY: no other test of this crate runs `ssh`; the directory holds nothing else, so other programs are found as before.
    unsafe { std::env::set_var("PATH", std::env::join_paths(std::iter::once(dir.clone()).chain(std::env::split_paths(&path))).unwrap()) };
    super::MASTERS.lock().unwrap().extend((0..5).map(|i| format!("slow-{i}")));
    let started = std::time::Instant::now();
    super::close_all_masters();
    let took = started.elapsed();
    // SAFETY: as above.
    unsafe { std::env::set_var("PATH", path) };
    assert!(took < std::time::Duration::from_secs(6), "five closes of 2 s each took {took:?}");
}

/// A shared connection whose ssh does not answer is given up on after the limit.
#[cfg(unix)]
#[test]
fn closing_a_shared_connection_is_bounded() {
    let started = std::time::Instant::now();
    let mut command = std::process::Command::new("sleep");
    command.arg("30");
    super::close_with(command, std::time::Duration::from_millis(200));
    assert!(started.elapsed() < std::time::Duration::from_secs(5), "took {:?}", started.elapsed());
}

#[test]
fn output_between_marks_ignores_what_a_remote_shell_prints_around_it() {
    use super::{OUT_MARK, mark_output, unmark_output};
    let noisy = format!("Welcome back!\nnvm: using node 20\n{OUT_MARK}\nLinux x86_64\n/home/me\n\n{OUT_MARK}\ntrailing banner\n");
    assert_eq!(unmark_output(&noisy), "Linux x86_64\n/home/me\n", "only the script's own lines, its trailing blank line kept");
    assert_eq!(unmark_output(&format!("{OUT_MARK}\nadded\n{OUT_MARK}\n")), "added");
    assert_eq!(unmark_output(&format!("{OUT_MARK}\n\n{OUT_MARK}\n")), "", "a script with no output");
    // Without both marks (an old server shell that never ran the wrapper) everything is returned as before.
    assert_eq!(unmark_output("Linux x86_64\n"), "Linux x86_64\n");
    assert_eq!(unmark_output(&format!("{OUT_MARK}\nhalf")), format!("{OUT_MARK}\nhalf"));
    assert!(mark_output("true").contains(OUT_MARK));
}

/// Through a real shell: noise printed before the wrapper (a startup file), the script's output and its exit status.
#[cfg(unix)]
#[test]
fn a_marked_script_keeps_its_output_and_its_exit_status_under_shell_noise() {
    use super::{mark_output, unmark_output};
    let run = |script: &str| {
        let out = std::process::Command::new("sh")
            .args(["-c", &format!("echo 'Last login: yesterday'; echo 'conda: base'; {}", mark_output(script))])
            .output()
            .unwrap();
        (unmark_output(&String::from_utf8_lossy(&out.stdout)).to_string(), out.status.code())
    };
    let uname = String::from_utf8(std::process::Command::new("uname").arg("-s").output().unwrap().stdout).unwrap();
    assert_eq!(run(r#"uname -s; printf '%s\n' "$HOME""#), (format!("{uname}{}\n", std::env::var("HOME").unwrap()), Some(0)));
    let (out, code) = run("echo partial; exit 3");
    assert_eq!((out.as_str(), code), ("partial\n", Some(3)), "a failing script still fails");
    // `set -e` and a `cat` of stdin, as the agent upload does, work inside the wrapper.
    let (out, code) = run("set -e; t=$(printf abc | cat); echo $t; false; echo not-reached");
    assert_eq!((out.as_str(), code), ("abc\n", Some(1)));
}
#[test]
fn agent_protocol_is_checked_before_attach() {
    assert!(super::check_agent_version(&format!("{}\n", proto::VERSION)).is_ok());
    let stale = super::check_agent_version("11\n").unwrap_err().to_string();
    assert!(stale.contains("protocol 11"));
    assert!(stale.contains(&format!("protocol {}", proto::VERSION)));
    assert!(stale.contains("CODEYARD_AGENT_DIR"));
    assert!(super::check_agent_version("not a version").is_err());
}

const SHA: &str = "0000000000000000000000000000000000000000000000000000000000000001";
static PUBLISHED: &[PublishedAgent] = &[PublishedAgent { triple: "x86_64-unknown-linux-musl", sha256: SHA }];

fn local_bytes(source: Option<AgentSource>) -> Vec<u8> {
    match source {
        Some(AgentSource::Local(bytes)) => bytes,
        _ => panic!("expected a local agent"),
    }
}

#[test]
fn published_agents_are_downloaded_from_the_release_and_take_precedence_over_old_sidecars() {
    let triple = "x86_64-unknown-linux-musl";
    let dir = std::env::temp_dir().join(format!("codeyard-published-agents-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sidecar = dir.join(format!("codeyard-agent-{triple}"));
    let mut bundle = AgentBundle {
        dirs: vec![dir.clone()],
        override_dir: None,
        published: PUBLISHED,
        release_url: "https://github.com/o/r/releases/download/v1.2.3/".into(),
    };
    assert!(bundle.supports(triple));
    let Some(AgentSource::Published { sha256, url }) = bundle.source(triple).unwrap() else { panic!("expected a published agent") };
    assert_eq!((sha256, url.as_str()), (SHA, "https://github.com/o/r/releases/download/v1.2.3/codeyard-agent-x86_64-unknown-linux-musl"));
    assert!(!bundle.supports("unsupported"));
    assert!(bundle.source("unsupported").unwrap().is_none());
    std::fs::write(&sidecar, b"old sidecar").unwrap();
    assert!(matches!(bundle.source(triple).unwrap(), Some(AgentSource::Published { .. })));
    assert!(bundle.local_copy(triple, SHA).is_none(), "a sidecar with another hash is never sent in place of the release");
    let sidecar_sha = sha256_hex(b"old sidecar");
    assert_eq!(bundle.local_copy(triple, &sidecar_sha).as_deref(), Some(&b"old sidecar"[..]), "a source build's own agent is used without a download");
    bundle.override_dir = Some(dir.clone());
    assert_eq!(local_bytes(bundle.source(triple).unwrap()), b"old sidecar", "explicit developer overrides still work");
    bundle.published = &[];
    bundle.override_dir = None;
    assert_eq!(local_bytes(bundle.source(triple).unwrap()), b"old sidecar", "Unix sidecar bundles still work");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_server_download_script_verifies_the_hash_and_quotes_everything() {
    let script = remote_download_script("/home/a b/.cache/codeyard", "/home/a b/.cache/codeyard/agent-v1-abc", SHA, "https://example.com/x'y");
    assert!(script.contains("command -v curl") && script.contains("command -v wget"), "{script}");
    assert!(script.contains(&format!("[ \"$h\" = '{SHA}' ]")), "{script}");
    assert!(script.contains(r#"u='https://example.com/x'"'"'y'"#), "the URL can never break out of its quotes: {script}");
    assert!(script.contains("'/home/a b/.cache/codeyard/agent-v1-abc' --version"), "{script}");
    assert!(script.matches("rm -f \"$t\"").count() >= 3, "a failed download or a wrong hash leaves nothing behind: {script}");
}

#[test]
fn agent_discovery_prefers_bundled_files_then_development_agents_and_cross_builds() {
    let dir = std::env::temp_dir().join(format!("codeyard-agent-discovery-{}", std::process::id()));
    let triple = "x86_64-unknown-linux-musl";
    let named = format!("codeyard-agent-{triple}");
    let exe = dir.join("target/debug/codeyard.exe");
    let bundled = dir.join("target/debug/agents").join(&named);
    let staged = dir.join("target/agents").join(&named);
    let built = dir.join(format!("target/{triple}/release-agent/codeyard-agent"));
    for file in [&bundled, &staged, &built] {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"fixture").unwrap();
    }
    let bundle = AgentBundle { dirs: bundle_dirs_for(&exe), override_dir: None, published: &[], release_url: String::new() };
    assert_eq!(bundle.find_with_exe(triple, Some(&exe)), Some(bundled.clone()));
    std::fs::remove_file(&bundled).unwrap();
    assert_eq!(bundle.find_with_exe(triple, Some(&exe)), Some(staged.clone()));
    let test_exe = dir.join("target/debug/deps/codeyard-tests.exe");
    assert_eq!(bundle.find_with_exe(triple, Some(&test_exe)), Some(staged.clone()));
    std::fs::remove_file(&staged).unwrap();
    assert_eq!(bundle.find_with_exe(triple, Some(&exe)), Some(built.clone()));
    std::fs::remove_file(&built).unwrap();
    assert!(bundle.find_with_exe(triple, Some(&exe)).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn agents_are_looked_up_next_to_the_binary_and_in_the_macos_bundle() {
    let plain = bundle_dirs_for(Path::new("/opt/codeyard/codeyard"));
    assert_eq!(plain, [PathBuf::from("/opt/codeyard/agents"), PathBuf::from("/opt/codeyard")]);
    let app = bundle_dirs_for(Path::new("/Applications/Codeyard.app/Contents/MacOS/codeyard"));
    assert_eq!(
        app,
        [
            PathBuf::from("/Applications/Codeyard.app/Contents/MacOS/agents"),
            PathBuf::from("/Applications/Codeyard.app/Contents/Resources/agents"),
            PathBuf::from("/Applications/Codeyard.app/Contents/MacOS"),
        ],
        "the bundle's Resources folder is searched too, and the old MacOS/agents location still works"
    );
    assert!(bundle_dirs_for(Path::new("/")).is_empty());
}

use super::*;

#[cfg(windows)]
#[test]
fn windows_ssh_avoids_unix_multiplexing_and_reports_forwarding_limits() {
    let cmd = ssh_command("example");
    let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert!(args.iter().any(|a| a == "ControlMaster=no"));
    assert!(args.iter().any(|a| a == "ControlPath=none"));
    assert!(!args.iter().any(|a| a == "ControlMaster=auto" || a == "ControlPersist=600"));
    assert!(forward_port_reverse("example", 3000, 3000, false).is_err());
}

#[test]
fn a_host_name_can_never_be_an_ssh_option() {
    let args = |a: &str| ssh_command(a).get_args().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>();
    let a = args("devbox");
    assert_eq!(&a[a.len() - 2..], ["--", "devbox"], "`--` comes right before the host");
    for bad in ["-oProxyCommand=touch /tmp/x", "-F/etc/passwd", "", "a\nb", "docker:-v", "wsl:--x", "x\0y"] {
        let err = check_target(bad).unwrap_err().to_string();
        assert!(err.contains("not a valid host name"), "{bad:?}: {err}");
        assert!(run(bad, "true", None).is_err());
    }
    assert!(forward_port("-oProxyCommand=x", 1, 2, false).is_err());
    for ok in ["devbox", "user@10.0.0.5", "docker:web", "wsl:Ubuntu", "my-host.example.com"] {
        assert!(check_target(ok).is_ok(), "{ok}");
    }
}

#[test]
fn parses_ssh_config() {
    let cfg = "\
Host *\n  ServerAliveInterval 30\n\
Host node-dev dev2\n  HostName 10.0.0.5\n  User deploy\n\
# yorum\n\
Host=web\n  HostName=web.example.com\n\
Host prod-*\n  User root\n\
Match host foo\n  User nope\n";
    let hosts = parse_config(cfg);
    assert_eq!(hosts.iter().map(|h| h.alias.as_str()).collect::<Vec<_>>(), ["node-dev", "dev2", "web"]);
    assert_eq!(hosts[0].user.as_deref(), Some("deploy"));
    assert_eq!(hosts[1].hostname.as_deref(), Some("10.0.0.5"));
    assert_eq!(hosts[2].hostname.as_deref(), Some("web.example.com"));
}

/// Scratch directory under the system temp dir, removed on drop.
#[cfg(unix)]
struct Scratch(PathBuf);
#[cfg(unix)]
impl Scratch {
    fn new(tag: &str) -> Self {
        // /tmp, not temp_dir(): macOS's is long enough to trigger the fallback by itself.
        let dir = Path::new("/tmp").join(format!("cy-ssh-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}
#[cfg(unix)]
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What ssh really binds: the path plus `.` and 16 random characters; macOS allows 103 bytes, Linux 107.
#[cfg(unix)]
fn bound_len(path: &Path) -> usize {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().len() + SSH_BIND_SUFFIX
}

#[cfg(unix)]
#[test]
fn the_control_socket_path_fits_for_any_home_length() {
    let scratch = Scratch::new("len");
    let short_base = scratch.0.join("tmp");
    std::fs::create_dir_all(&short_base).unwrap();
    let me = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&short_base).unwrap());
    let aliases = ["web", "prod-eu-west-1.internal.example.com", "çok-uzun-sunucu-adı-🚀-".repeat(12).leak(), "user@host:2222"];
    for len in 1..=200 {
        // A home of exactly `len` bytes below the scratch dir (a single component grows without a limit).
        let home = scratch.0.join("h".repeat(len));
        let dir = control_dir_in(&home, &short_base, me).unwrap_or_else(|| panic!("no dir for home of {len} bytes"));
        for alias in aliases {
            let path = control_path_in(&dir, alias);
            assert!(bound_len(&path) <= MAX_SOCKET, "{len}: {path:?} binds {} bytes", bound_len(&path));
        }
        assert!(dir == home.join(".cache").join(APP_DIR) || dir == short_base.join(format!("cy-{me}")), "{dir:?}");
        let _ = std::fs::remove_dir_all(&home);
    }
}

#[cfg(unix)]
#[test]
fn separate_ssh_configurations_never_share_a_control_connection_for_the_same_alias() {
    use std::os::unix::ffi::OsStrExt;
    let dir = Path::new("/private-control");
    let a = Path::new("/profile-a/ssh_config");
    let b = Path::new("/profile-b/ssh_config");
    let key = |config| control_path_for_config_in(dir, "codeyard-e2e", config);
    assert_eq!(key(None), control_path_in(dir, "codeyard-e2e"));
    assert_ne!(key(Some(a)), key(Some(b)));
    assert_ne!(key(Some(a)), key(None));
    assert_ne!(key(Some(a)), control_path_for_config_in(dir, "other", Some(a)));
    let non_utf8_a = Path::new(std::ffi::OsStr::from_bytes(b"/config-\xfe"));
    let non_utf8_b = Path::new(std::ffi::OsStr::from_bytes(b"/config-\xff"));
    assert_ne!(key(Some(non_utf8_a)), key(Some(non_utf8_b)));
    assert_eq!(key(Some(a)).file_name().unwrap().len(), SOCKET_NAME_LEN);
}

#[cfg(unix)]
#[test]
fn a_short_home_keeps_the_socket_in_its_cache() {
    let scratch = Scratch::new("short");
    let home = scratch.0.join("h");
    let dir = control_dir_in(&home, &scratch.0, 0).unwrap();
    assert_eq!(dir, home.join(".cache").join(APP_DIR));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
}

#[cfg(unix)]
#[test]
fn the_socket_name_is_stable_and_tells_hosts_apart() {
    let dir = Path::new("/d");
    let a = control_path_in(dir, "web");
    assert_eq!(a, control_path_in(dir, "web"));
    let others = ["web2", "Web", "deploy@web", "web:2222", "deploy@web:2222", ""];
    let mut seen = std::collections::BTreeSet::from([a]);
    for o in others {
        assert!(seen.insert(control_path_in(dir, o)), "{o:?} collides");
    }
    assert_eq!(control_path_in(dir, "web").file_name().unwrap().len(), SOCKET_NAME_LEN);
}

#[cfg(unix)]
#[test]
fn the_short_fallback_dir_is_private_and_refuses_impostors() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    let scratch = Scratch::new("fallback");
    let base = scratch.0.join("tmp");
    std::fs::create_dir_all(&base).unwrap();
    let home = scratch.0.join("h".repeat(150));
    let me = std::fs::metadata(&base).unwrap().uid();

    // Created 0700 even when the umask is loose, and reused on the next call.
    let dir = control_dir_in(&home, &base, me).unwrap();
    assert_eq!(dir, base.join(format!("cy-{me}")));
    assert_eq!(std::fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
    assert_eq!(control_dir_in(&home, &base, me), Some(dir.clone()));

    // A directory that is too open is tightened (it is ours).
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(control_dir_in(&home, &base, me), Some(dir.clone()));
    assert_eq!(std::fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);

    // A directory that belongs to someone else (here: we pretend to be another uid) is refused.
    assert!(private_dir(&dir, Some(me.wrapping_add(1))).is_err(), "owned by another uid");

    // A symlink planted at the name is never followed, even when it points at a directory we own.
    std::fs::remove_dir(&dir).unwrap();
    let target = scratch.0.join("elsewhere");
    std::fs::create_dir_all(&target).unwrap();
    symlink(&target, &dir).unwrap();
    assert_eq!(control_dir_in(&home, &base, me), None);
    assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0, "nothing was put behind the link");

    // A plain file in the way is refused as well.
    std::fs::remove_file(&dir).unwrap();
    std::fs::write(&dir, b"").unwrap();
    assert_eq!(control_dir_in(&home, &base, me), None);
}

#[cfg(unix)]
#[test]
fn the_control_path_option_survives_ssh_parsing() {
    assert_eq!(control_path_option(Path::new("/a b/100%/cm-1")), r#"ControlPath="/a b/100%%/cm-1""#);
}

#[test]
fn maps_uname() {
    assert_eq!(triple_for_uname("Linux x86_64\n"), Some("x86_64-unknown-linux-musl"));
    assert_eq!(triple_for_uname("Darwin arm64"), Some("aarch64-apple-darwin"));
    assert_eq!(triple_for_uname("FreeBSD amd64"), None);
}

#[test]
fn quotes_for_shell() {
    assert_eq!(sh_quote("/home/a b/x'y"), r#"'/home/a b/x'"'"'y'"#);
    // The login shell of a host may be fish, which reads `\'` inside single quotes as a quote.
    assert_eq!(sh_quote(r"\'; touch p; #"), r#"''"\\"''"'"'; touch p; #'"#);
}

#[test]
fn ssh_docker_targets_pin_remote_host_and_quote_the_complete_script() {
    let alias = ssh_docker_target("dev@linux-host", "default", "web-1").unwrap();
    assert_eq!(ssh_docker_host(&alias).as_deref(), Some("dev@linux-host"));
    let script = "printf '%s\\n' \"a b; don't expand $HOME\"";
    let command = script_command(&alias, script).unwrap();
    assert!(command.get_program().to_string_lossy().ends_with("ssh"));
    let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    assert_eq!(args[args.len() - 2], "dev@linux-host");
    assert_eq!(args.last().unwrap(), &format!("sh -c {}", sh_quote(&format!("exec docker --context 'default' exec -i 'web-1' sh -c {}", sh_quote(script)))));
    for (host, context, container) in [
        ("-oProxyCommand=bad", "default", "web"),
        ("prod\nother", "default", "web"),
        ("docker:web", "default", "web"),
        ("prod", "--help", "web"),
        ("prod", "default", "x;id"),
    ] {
        assert!(ssh_docker_target(host, context, container).is_err());
    }
    assert!(script_command("ssh-docker:bad", "id").is_err());
}

#[test]
fn targets_containers_and_wsl_lists() {
    assert_eq!(target_of("prod"), Target::Ssh("prod"));
    assert_eq!(target_of("docker:web-1"), Target::Docker("web-1"));
    assert_eq!(target_of("wsl:Ubuntu"), Target::Wsl("Ubuntu"));
    assert_eq!(target_of("docker:"), Target::Ssh("docker:"), "empty name: treated as an ssh alias");
    assert_eq!(
        parse_containers("web\tnginx:1\n\ndb\tpostgres\nbad line\n"),
        vec![("web".to_string(), "nginx:1".to_string()), ("db".to_string(), "postgres".to_string())]
    );
    let utf16: Vec<u8> = "\u{feff}Ubuntu\r\nDebian\r\n".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    assert_eq!(parse_wsl_list(&utf16), vec!["Ubuntu".to_string(), "Debian".to_string()]);
    assert_eq!(parse_wsl_list(b"Alpine\nArch\n"), vec!["Alpine".to_string(), "Arch".to_string()], "UTF-8 de kabul");
    assert!(forward_port("docker:x", 1, 2, false).is_err());
}

#[test]
fn docker_context_targets_keep_engine_and_user_in_every_command() {
    let alias = "docker-context:remote/web/1000:1000";
    check_target(alias).unwrap();
    let cmd = target_command(alias);
    let args: Vec<_> = cmd.get_args().map(|s| s.to_string_lossy().into_owned()).collect();
    assert!(args.ends_with(&["--context", "remote", "exec", "-i", "--user", "1000:1000", "web", "sh", "-c"].map(str::to_string)));
    assert!(check_target("docker-context:--help/web").is_err());
    assert!(check_target("docker-context:default/--privileged").is_err());
    assert!(forward_port(alias, 1, 2, false).is_err());
}

#[test]
fn native_container_targets_do_not_depend_on_docker() {
    for engine in ["apple", "wslc", "podman"] {
        let alias = format!("container-runtime:{engine}/web-1");
        check_target(&alias).unwrap();
        let command = target_command(&alias);
        let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.ends_with(&["exec", "-i", "web-1", "sh", "-c"].map(str::to_string)));
        assert!(!command.get_program().to_string_lossy().contains("docker"));
        assert!(forward_port(&alias, 1234, 1234, false).is_err());
    }
    for invalid in [
        "container-runtime:unknown/web",
        "container-runtime:apple/--help",
        "container-runtime:apple/a;b",
        "container-runtime:apple",
        "container-runtime:wslc/a/b",
    ] {
        assert!(check_target(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn devcontainer_targets_use_reference_exec_for_remote_environment() {
    let root = if cfg!(windows) { "C:/repo ö/test" } else { "/repo ö/test" };
    let config = format!("{root}/.devcontainer/devcontainer.json");
    let encode = |s: &str| s.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>();
    let alias = format!("devcontainer:default/{}/{}", encode(root), encode(&config));
    check_target(&alias).unwrap();
    let cmd = target_command(&alias);
    let args: Vec<_> = cmd.get_args().map(|s| s.to_string_lossy().into_owned()).collect();
    assert!(args.windows(2).any(|p| p == ["--workspace-folder", root]));
    assert!(args.windows(2).any(|p| p == ["--config", &config]));
    assert!(cmd.get_envs().any(|(k, v)| k == "DOCKER_CONTEXT" && v == Some(std::ffi::OsStr::new("default"))));
    assert!(check_target("devcontainer:default/invalid/invalid").is_err());
}

#[test]
fn the_dev_agent_of_another_build_is_not_attached_to() {
    assert_ne!(super::dev_socket_name(b"this build"), super::dev_socket_name(b"another build"));
    assert_eq!(super::dev_socket_name(b"this build"), super::dev_socket_name(b"this build"));
}
