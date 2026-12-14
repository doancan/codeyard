//! SSH: the system `ssh` binary. ~/.ssh/config, ProxyJump, ssh-agent and
//! hardware keys work unchanged; no crypto of our own.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};

use crate::{Connector, HostError, RemoteHost, Result, spawn_transport};

pub const APP_DIR: &str = "codeyard";

pub use crate::ssh_hosts::{SshHost, list_hosts, list_hosts_from, parse_config};

/// This machine's target triple (picks the right binary from the agent bundle).
pub fn local_triple() -> &'static str {
    match (std::env::consts::ARCH, std::env::consts::OS) {
        ("aarch64", "macos") => "aarch64-apple-darwin",
        ("x86_64", "macos") => "x86_64-apple-darwin",
        ("x86_64", "linux") => "x86_64-unknown-linux-musl",
        ("aarch64", "linux") => "aarch64-unknown-linux-musl",
        _ => "unknown",
    }
}

/// Target triple from `uname -sm` output.
pub fn triple_for_uname(uname: &str) -> Option<&'static str> {
    let mut parts = uname.split_whitespace();
    match (parts.next()?, parts.next()?) {
        ("Linux", "x86_64" | "amd64") => Some("x86_64-unknown-linux-musl"),
        ("Linux", "aarch64" | "arm64") => Some("aarch64-unknown-linux-musl"),
        ("Darwin", "arm64") => Some("aarch64-apple-darwin"),
        ("Darwin", "x86_64") => Some("x86_64-apple-darwin"),
        _ => None,
    }
}

/// Agent dirs next to the executable. In the macOS bundle (`Codeyard.app/Contents/MacOS/codeyard`) agents
/// live in `Contents/Resources/agents`: code signing treats everything in `MacOS/` as executable and Linux
/// binaries can't be signed there, while `Resources/` is sealed as plain data.
fn bundle_dirs_for(exe: &Path) -> Vec<PathBuf> {
    let Some(dir) = exe.parent() else { return Vec::new() };
    let mut dirs = vec![dir.join("agents")];
    if dir.file_name().is_some_and(|n| n == "MacOS")
        && let Some(contents) = dir.parent()
    {
        dirs.push(contents.join("Resources").join("agents"));
    }
    dirs.push(dir.to_path_buf());
    dirs
}

/// An agent published as a release asset next to this build. The app carries only its SHA-256: the server downloads the
/// bytes from the release (or, without internet access there, this computer downloads them and copies them over ssh), and
/// whichever way they come, they run only when the hash matches.
pub struct PublishedAgent {
    pub triple: &'static str,
    pub sha256: &'static str,
}

/// Where an agent's bytes come from.
pub enum AgentSource {
    /// A file on this computer (developer override, a Unix package's sidecar, a source build): uploaded over ssh.
    Local(Vec<u8>),
    /// A release asset with a known hash (see [`PublishedAgent`]).
    Published { sha256: &'static str, url: String },
}

impl AgentSource {
    pub fn sha256(&self) -> String {
        match self {
            AgentSource::Local(bytes) => sha256_hex(bytes),
            AgentSource::Published { sha256, .. } => (*sha256).to_string(),
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

pub struct AgentBundle {
    dirs: Vec<PathBuf>,
    override_dir: Option<PathBuf>,
    published: &'static [PublishedAgent],
    /// Release download folder of this build, `<repository>/releases/download/v<version>`.
    release_url: String,
}

impl AgentBundle {
    /// Search order: $CODEYARD_AGENT_DIR, `<exe>/agents/`, `<exe>/../Resources/agents/` (macOS bundle), `<exe>/`, and
    /// `target/agents/` and `target/<triple>/<profile>/` in development (see `find`).
    pub fn discover() -> Self {
        let mut dirs = Vec::new();
        let override_dir = std::env::var_os("CODEYARD_AGENT_DIR").map(PathBuf::from);
        if let Some(d) = &override_dir {
            dirs.push(d.clone());
        }
        if let Ok(exe) = std::env::current_exe() {
            dirs.extend(bundle_dirs_for(&exe));
        }
        #[cfg(target_os = "linux")]
        dirs.push(PathBuf::from(crate::LINUX_RUNTIME_DIR).join("agents"));
        AgentBundle { dirs, override_dir, published: &[], release_url: String::new() }
    }

    /// Agents fetched from a release instead of being shipped with the app. `release_url` is the release's download folder;
    /// `$CODEYARD_AGENT_BASE_URL` replaces it (a mirror for networks that cannot reach GitHub; the hashes still apply).
    pub fn with_published(mut self, release_url: impl Into<String>, published: &'static [PublishedAgent]) -> Self {
        self.release_url = std::env::var("CODEYARD_AGENT_BASE_URL").ok().filter(|u| !u.trim().is_empty()).unwrap_or_else(|| release_url.into());
        self.published = published;
        self
    }

    pub fn supports(&self, triple: &str) -> bool {
        self.published.iter().any(|a| a.triple == triple) || self.find(triple).is_some()
    }

    /// An explicit developer override wins; then the agents published with this build; then sidecar files (Unix bundles,
    /// unbundled source builds).
    pub fn source(&self, triple: &str) -> Result<Option<AgentSource>> {
        let named = format!("codeyard-agent-{triple}");
        let override_file = self.override_dir.as_ref().map(|dir| dir.join(&named)).filter(|p| p.is_file());
        if override_file.is_none()
            && let Some(agent) = self.published.iter().find(|a| a.triple == triple)
        {
            let base = self.release_url.trim_end_matches('/');
            return Ok(Some(AgentSource::Published { sha256: agent.sha256, url: format!("{base}/{named}") }));
        }
        let Some(path) = override_file.or_else(|| self.find(triple)) else { return Ok(None) };
        std::fs::read(&path).map(|bytes| Some(AgentSource::Local(bytes))).map_err(|e| HostError::Disconnected(format!("{}: {e}", path.display())))
    }

    /// A copy of a published agent already on this computer: a sidecar with the same hash (a source build made with
    /// scripts/build-windows.ps1) or an earlier download in the cache.
    fn local_copy(&self, triple: &str, sha256: &str) -> Option<Vec<u8>> {
        let cached = agent_cache_file(triple, sha256);
        [self.find(triple), cached].into_iter().flatten().find_map(|p| std::fs::read(p).ok().filter(|b| sha256_hex(b) == sha256))
    }

    pub fn find(&self, triple: &str) -> Option<PathBuf> {
        self.find_with_exe(triple, std::env::current_exe().ok().as_deref())
    }

    fn find_with_exe(&self, triple: &str, exe: Option<&Path>) -> Option<PathBuf> {
        let named = format!("codeyard-agent-{triple}");
        let mut candidates = Vec::new();
        for d in &self.dirs {
            candidates.push(d.join(&named));
            if triple == local_triple() {
                candidates.push(d.join("codeyard-agent"));
            }
        }
        // target/agents or target/<triple>/{release-agent,release,debug}/codeyard-agent.
        // Test binaries live one level deeper, in <profile>/deps.
        if let Some(profile) = exe.and_then(Path::parent).and_then(|dir| if dir.file_name().is_some_and(|n| n == "deps") { dir.parent() } else { Some(dir) })
            && let Some(target) = profile.parent()
        {
            candidates.push(target.join("agents").join(&named));
            for profile in ["release-agent", "release", "debug"] {
                candidates.push(target.join(triple).join(profile).join("codeyard-agent"));
            }
        }
        candidates.into_iter().find(|p| p.is_file())
    }
}

/// Longest control socket we ask ssh to bind, including the `.` + 16 random characters it appends while binding
/// (it renames the socket into place afterwards). `sun_path` holds 108 bytes on Linux and 104 on macOS, both
/// counting the NUL, so 90 leaves a margin for platforms we have not looked at.
#[cfg(unix)]
const MAX_SOCKET: usize = 90;
#[cfg(unix)]
const SSH_BIND_SUFFIX: usize = 17;

/// Where the control sockets live: `<home>/.cache/codeyard`, or a short private directory when that would push the
/// socket past `MAX_SOCKET`. `None` means no safe directory exists: the caller then runs without connection sharing.
#[cfg(unix)]
fn control_dir() -> Option<PathBuf> {
    // SAFETY: geteuid has no preconditions and cannot fail.
    let uid = unsafe { libc::geteuid() };
    control_dir_in(&std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir), Path::new("/tmp"), uid)
}

/// Windows OpenSSH has no ControlMaster; the directory only holds the dev agent's socket.
#[cfg(not(unix))]
fn control_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join(".cache").join(APP_DIR);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// `short_base` is `/tmp` and not `$TMPDIR`, which on macOS is itself ~50 bytes (`/var/folders/..`).
#[cfg(unix)]
fn control_dir_in(home: &Path, short_base: &Path, uid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let preferred = home.join(".cache").join(APP_DIR);
    if preferred.as_os_str().as_bytes().len() <= MAX_DIR && private_dir(&preferred, None).is_ok() {
        return Some(preferred);
    }
    // The shared base is world-writable, so another user may have squatted the name: `private_dir` refuses
    // anything that is not a real directory owned by us.
    let short = short_base.join(format!("cy-{uid}"));
    private_dir(&short, Some(uid)).ok().map(|()| short)
}

/// Longest directory that still leaves room for `/cm-<16 hex>` and ssh's bind suffix.
#[cfg(unix)]
const MAX_DIR: usize = MAX_SOCKET - SSH_BIND_SUFFIX - SOCKET_NAME_LEN - 1;
#[cfg(unix)]
const SOCKET_NAME_LEN: usize = "cm-".len() + 16;

/// Create `dir` (0700) if needed and make sure it is a real directory only we can enter. With `owner`, an existing
/// entry must also belong to that uid: it may sit in a shared sticky directory like `/tmp`, where a symlink or a
/// directory planted by another user would otherwise receive our sockets. We own what passes the check and
/// the sticky bit stops others from renaming it, so tightening the mode afterwards is not racy.
#[cfg(unix)]
fn private_dir(dir: &Path, owner: Option<u32>) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let check = |want_private: bool| -> std::io::Result<()> {
        // symlink_metadata: a symlink must not be followed to wherever it points.
        let md = std::fs::symlink_metadata(dir)?;
        if !md.is_dir() {
            return Err(Error::new(ErrorKind::PermissionDenied, "not a directory"));
        }
        if owner.is_some_and(|uid| md.uid() != uid) {
            return Err(Error::new(ErrorKind::PermissionDenied, "owned by another user"));
        }
        if want_private && md.mode() & 0o077 != 0 {
            return Err(Error::new(ErrorKind::PermissionDenied, "accessible to others"));
        }
        Ok(())
    };
    check(false)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    check(true)
}

/// The control socket for `alias`: `<dir>/cm-<16 hex>`. ssh's own `%C` is 40 hex characters and cannot be shortened,
/// so we hash the alias and explicit configuration identity ourselves. Separate configurations may
/// assign the same alias to different hosts. Keep the legacy key when the default config is used.
#[cfg(unix)]
fn control_path(alias: &str) -> Option<PathBuf> {
    let config = std::env::var_os("CODEYARD_SSH_CONFIG").map(PathBuf::from);
    let config = match config {
        Some(path) if !path.is_absolute() => Some(std::env::current_dir().ok()?.join(path)),
        path => path,
    };
    Some(control_path_for_config_in(&control_dir()?, alias, config.as_deref()))
}

#[cfg(unix)]
fn control_path_for_config_in(dir: &Path, alias: &str, config: Option<&Path>) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let Some(config) = config else { return control_path_in(dir, alias) };
    let mut hasher = Sha256::new();
    hasher.update(b"codeyard-ssh-config\0");
    hasher.update((alias.len() as u64).to_le_bytes());
    hasher.update(alias.as_bytes());
    hasher.update(config.as_os_str().as_bytes());
    let hash: String = hasher.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect();
    dir.join(format!("cm-{hash}"))
}

#[cfg(unix)]
fn control_path_in(dir: &Path, alias: &str) -> PathBuf {
    let hash: String = Sha256::digest(alias.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    dir.join(format!("cm-{hash}"))
}

/// ssh expands `%` tokens and splits option values at whitespace, so a path goes in escaped and quoted.
#[cfg(unix)]
fn control_path_option(path: &Path) -> String {
    let p = path.to_string_lossy().replace('%', "%%").replace('\\', "\\\\").replace('"', "\\\"");
    format!("ControlPath=\"{p}\"")
}

/// All `ssh` calls share one ControlMaster connection: auth happens once,
/// later calls take milliseconds.
/// Common options: a separate ssh config (`CODEYARD_SSH_CONFIG`, for tests and
/// non-standard setups) and the shared ControlMaster socket.
pub(crate) fn ssh_base(alias: &str) -> Command {
    let mut cmd = Command::new("ssh");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
        // Native Windows OpenSSH does not support Unix ControlMaster sockets.
        cmd.args(["-o", "ControlMaster=no", "-o", "ControlPath=none", "-o", "ControlPersist=no"]);
    }
    if let Some(cfg) = std::env::var_os("CODEYARD_SSH_CONFIG") {
        cmd.arg("-F").arg(cfg);
    }
    #[cfg(unix)]
    {
        match control_path(alias) {
            Some(path) => cmd.arg("-o").arg(control_path_option(&path)),
            // No safe directory: connect without sharing (ssh keeps the first value it sees for an option).
            None => cmd.args(["-o", "ControlMaster=no", "-o", "ControlPath=none"]),
        };
    }
    #[cfg(not(unix))]
    {
        let _ = alias;
    }
    #[cfg(unix)]
    crate::ssh_limits::lift_fd_limit(&mut cmd);
    cmd
}

/// Aliases with a ControlMaster opened by this process; all closed on exit.
static MASTERS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Connection target: an SSH alias, a running Docker container (`docker:name`) or a WSL
/// distro (`wsl:name`). Scripts run on the target via `sh -c`; the agent speaks the same protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    Ssh(&'a str),
    Docker(&'a str),
    DockerContext { context: &'a str, container: &'a str, user: Option<&'a str> },
    SshDocker { host: &'a str, context: &'a str, container: &'a str },
    DevContainer { context: &'a str, workspace: &'a str, config: &'a str },
    NativeContainer { engine: &'a str, container: &'a str },
    DevContainerRuntime { engine: &'a str, workspace: &'a str, config: &'a str },
    Wsl(&'a str),
}

pub fn target_of(alias: &str) -> Target<'_> {
    if let Some(value) = alias.strip_prefix("ssh-docker:") {
        let parts: Vec<_> = value.split('/').collect();
        if let [host, context, container] = parts.as_slice() {
            return Target::SshDocker { host, context, container };
        }
    }
    if let Some(value) = alias.strip_prefix("container-runtime:")
        && let Some((engine, container)) = value.split_once('/')
    {
        return Target::NativeContainer { engine, container };
    }
    if let Some(value) = alias.strip_prefix("devcontainer-runtime:") {
        let parts: Vec<_> = value.split('/').collect();
        if let [engine, workspace, config] = parts.as_slice() {
            return Target::DevContainerRuntime { engine, workspace, config };
        }
    }
    if let Some(value) = alias.strip_prefix("devcontainer:") {
        let parts: Vec<_> = value.split('/').collect();
        if let [context, workspace, config] = parts.as_slice() {
            return Target::DevContainer { context, workspace, config };
        }
    }
    if let Some(value) = alias.strip_prefix("docker-context:") {
        let mut parts = value.split('/');
        if let (Some(context), Some(container)) = (parts.next(), parts.next()) {
            let user = parts.next();
            if !context.is_empty() && !container.is_empty() && user.is_none_or(|u| !u.is_empty()) && parts.next().is_none() {
                return Target::DockerContext { context, container, user };
            }
        }
    }
    match (alias.strip_prefix("docker:"), alias.strip_prefix("wsl:")) {
        (Some(c), _) if !c.is_empty() => Target::Docker(c),
        (_, Some(d)) if !d.is_empty() => Target::Wsl(d),
        _ => Target::Ssh(alias),
    }
}

/// `Command` that runs `<command>` on the target; the caller appends the script as one argument.
pub(crate) fn target_command(alias: &str) -> Command {
    match target_of(alias) {
        Target::Ssh(a) => ssh_command(a),
        Target::SshDocker { host, .. } => ssh_command(&decode_hex(host).unwrap_or_default()),
        Target::Docker(c) => {
            let mut cmd = Command::new("docker");
            cmd.args(["exec", "-i", c, "sh", "-c"]);
            cmd
        }
        Target::DockerContext { context, container, user } => {
            let mut args: Vec<String> = ["--context", context, "exec", "-i"].into_iter().map(str::to_string).collect();
            if let Some(user) = user {
                args.extend(["--user".into(), user.into()]);
            }
            args.extend([container, "sh", "-c"].into_iter().map(str::to_string));
            crate::process_command("docker", &args, None).unwrap_or_else(|_| Command::new("docker"))
        }
        Target::DevContainer { context, workspace, config } => {
            let root = decode_target_path(workspace).unwrap_or_default();
            let config = decode_target_path(config).unwrap_or_default();
            let args = ["exec", "--workspace-folder", &root, "--config", &config, "--", "sh", "-c"].map(str::to_string);
            let mut cmd = crate::process_command("devcontainer", &args, None).unwrap_or_else(|_| Command::new("devcontainer"));
            cmd.env("DOCKER_CONTEXT", context).env_remove("DOCKER_HOST");
            cmd
        }
        Target::NativeContainer { engine, container } => {
            let program = native_program(engine).unwrap_or("invalid-container-engine");
            let args = ["exec", "-i", container, "sh", "-c"].map(str::to_string);
            if engine == "codeyard" {
                let executable = crate::codeyard_runtime_helper(program);
                let mut cmd = Command::new(executable);
                cmd.args(args);
                cmd
            } else {
                crate::process_command(program, &args, None).unwrap_or_else(|_| Command::new(program))
            }
        }
        Target::DevContainerRuntime { engine, workspace, config } => {
            let root = decode_target_path(workspace).unwrap_or_default();
            let config = decode_target_path(config).unwrap_or_default();
            let program = native_program(engine).unwrap_or("invalid-container-engine");
            let resolved = crate::find_program(program);
            let program = resolved.as_ref().and_then(|p| p.to_str()).unwrap_or(program);
            let mut args: Vec<String> =
                ["exec", "--docker-path", program, "--workspace-folder", &root, "--config", &config].into_iter().map(str::to_string).collect();
            if engine == "podman"
                && let Some(compose) = crate::find_program("podman-compose")
            {
                args.extend(["--docker-compose-path".into(), compose.to_string_lossy().into_owned()]);
            }
            args.extend(["--", "sh", "-c"].into_iter().map(str::to_string));
            let mut cmd = crate::process_command("devcontainer", &args, None).unwrap_or_else(|_| Command::new("devcontainer"));
            cmd.env_remove("DOCKER_CONTEXT").env_remove("DOCKER_HOST");
            cmd
        }
        Target::Wsl(d) => {
            let mut cmd = Command::new("wsl.exe");
            cmd.args(["-d", d, "--", "sh", "-c"]);
            cmd
        }
    }
}

/// `docker ps` output (`name\timage` lines) → (name, image).
pub fn parse_containers(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|l| {
            let (name, image) = l.split_once('\t')?;
            (!name.trim().is_empty()).then(|| (name.trim().to_string(), image.trim().to_string()))
        })
        .collect()
}

/// Running Docker containers (error message if docker is missing or not running).
pub fn list_containers() -> std::result::Result<Vec<(String, String)>, String> {
    let out = Command::new("docker")
        .args(["ps", "--format", "{{.Names}}\t{{.Image}}"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("docker is not available: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(parse_containers(&String::from_utf8_lossy(&out.stdout)))
}

/// `wsl.exe -l -q` prints UTF-16LE (BOM and NULs are stripped).
pub fn parse_wsl_list(raw: &[u8]) -> Vec<String> {
    let units: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    let text = if raw.len() >= 2 && raw.len().is_multiple_of(2) && raw.iter().skip(1).step_by(2).filter(|&&b| b == 0).count() * 2 >= raw.len() / 2 {
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(raw).into_owned()
    };
    text.trim_start_matches('\u{feff}').lines().map(|l| l.trim().trim_matches('\0').to_string()).filter(|l| !l.is_empty()).collect()
}

pub fn list_wsl() -> std::result::Result<Vec<String>, String> {
    let out = Command::new("wsl.exe").args(["-l", "-q"]).stdin(Stdio::null()).output().map_err(|e| format!("WSL is not available: {e}"))?;
    if !out.status.success() {
        // wsl.exe writes error text in UTF-16 too.
        return Err(parse_wsl_list(&out.stdout).join(" "));
    }
    Ok(parse_wsl_list(&out.stdout).into_iter().filter(|d| !d.starts_with("docker-desktop")).collect())
}

fn ssh_command(alias: &str) -> Command {
    MASTERS.lock().unwrap_or_else(|e| e.into_inner()).insert(alias.to_string());
    let mut cmd = ssh_base(alias);
    // Password / passphrase / host key are asked via the window prompt;
    // with no bridge (CLI, tests) don't ask, fail at once.
    if !crate::askpass::configure(&mut cmd) {
        cmd.args(["-o", "BatchMode=yes"]);
    }
    // ServerAliveCountMax=2: a dead connection is noticed in ~30 s and reconnecting starts.
    cmd.args(["-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=2"]);
    #[cfg(unix)]
    cmd.args(["-o", "ControlMaster=auto", "-o", "ControlPersist=600"]);
    // `--` first: a host name that starts with `-` is a host name, never an ssh option (`-oProxyCommand=…` runs a program).
    cmd.arg("--").arg(alias);
    cmd
}

/// Refuses names that would be read as an option by ssh/docker, or that cannot be one line of a command.
/// Every path to a target goes through here first; `--` in the command line is the second lock.
pub(crate) fn check_target(alias: &str) -> Result<()> {
    if alias.starts_with("ssh-docker:") {
        let Target::SshDocker { host, context, container } = target_of(alias) else {
            return Err(HostError::Disconnected("invalid SSH container target".into()));
        };
        let host = decode_hex(host).ok_or_else(|| HostError::Disconnected("invalid SSH host encoding".into()))?;
        if !matches!(target_of(&host), Target::Ssh(_)) {
            return Err(HostError::Disconnected("SSH container requires an SSH host".into()));
        }
        check_target(&host)?;
        return check_target(&format!("docker-context:{context}/{container}"));
    }
    if (alias.starts_with("container-runtime:") || alias.starts_with("devcontainer-runtime:")) && matches!(target_of(alias), Target::Ssh(_)) {
        return Err(HostError::Disconnected("invalid container runtime target".into()));
    }
    match target_of(alias) {
        Target::NativeContainer { engine, container } => {
            if native_program(engine).is_none()
                || container.is_empty()
                || container.starts_with('-')
                || !container.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
            {
                return Err(HostError::Disconnected("invalid native container target".into()));
            }
            return Ok(());
        }
        Target::DevContainerRuntime { engine, workspace, config } => {
            if !["wslc", "podman"].contains(&engine) || [workspace, config].into_iter().any(|p| decode_target_path(p).is_none()) {
                return Err(HostError::Disconnected("invalid Dev Container runtime target".into()));
            }
            return Ok(());
        }
        _ => {}
    }
    if let Target::DevContainer { context, workspace, config } = target_of(alias) {
        if context.is_empty()
            || context.starts_with('-')
            || !context.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
            || [workspace, config].into_iter().any(|p| decode_target_path(p).is_none())
        {
            return Err(HostError::Disconnected("invalid Dev Container target".into()));
        }
        return Ok(());
    }
    if let Target::DockerContext { context, container, user } = target_of(alias) {
        if [Some(context), Some(container), user]
            .into_iter()
            .flatten()
            .any(|s| s.is_empty() || s.starts_with('-') || !s.chars().all(|c| c.is_ascii_alphanumeric() || "_.:-".contains(c)))
        {
            return Err(HostError::Disconnected("invalid Docker context, container or user".into()));
        }
        return Ok(());
    }
    let name = match target_of(alias) {
        Target::Ssh(n) | Target::Docker(n) | Target::Wsl(n) => n,
        Target::DockerContext { .. } => unreachable!(),
        Target::SshDocker { .. } => unreachable!(),
        Target::DevContainer { .. } => unreachable!(),
        Target::NativeContainer { .. } | Target::DevContainerRuntime { .. } => unreachable!(),
    };
    if name.is_empty() || name.starts_with('-') || name.contains(['\0', '\n', '\r']) {
        return Err(HostError::Disconnected(format!("“{}” is not a valid host name", alias.escape_debug())));
    }
    Ok(())
}

fn native_program(engine: &str) -> Option<&'static str> {
    match engine {
        "apple" => Some("container"),
        "codeyard" => Some("codeyard-runtime"),
        "wslc" => Some("wslc.exe"),
        "podman" => Some("podman"),
        _ => None,
    }
}

fn decode_hex(value: &str) -> Option<String> {
    if value.is_empty() || value.len() > 65536 || !value.len().is_multiple_of(2) {
        return None;
    }
    let bytes = value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| Some((p[0] as char).to_digit(16)? as u8 * 16 + (p[1] as char).to_digit(16)? as u8))
        .collect::<Option<Vec<_>>>()?;
    let path = String::from_utf8(bytes).ok()?;
    (!path.contains(['\0', '\n', '\r'])).then_some(path)
}

fn decode_target_path(value: &str) -> Option<String> {
    let path = decode_hex(value)?;
    (!path.contains(['\0', '\n', '\r']) && std::path::Path::new(&path).is_absolute()).then_some(path)
}

pub(crate) fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Pin both the SSH host and the remote Docker context in a reconnectable identity.
pub fn ssh_docker_target(host: &str, context: &str, container: &str) -> Result<String> {
    let encoded: String = host.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    let alias = format!("ssh-docker:{encoded}/{context}/{container}");
    check_target(&alias)?;
    Ok(alias)
}

pub fn ssh_docker_host(alias: &str) -> Option<String> {
    match target_of(alias) {
        Target::SshDocker { host, .. } => decode_hex(host),
        _ => None,
    }
}

/// Construct one quoted remote script, also used for container bootstrap and transfers.
pub fn script_command(alias: &str, script: &str) -> Result<Command> {
    check_target(alias)?;
    let mut command = target_command(alias);
    let script = match target_of(alias) {
        Target::Ssh(_) => format!("sh -c {}", sh_quote(script)),
        Target::SshDocker { context, container, .. } => {
            let inner = format!("exec docker --context {} exec -i {} sh -c {}", sh_quote(context), sh_quote(container), sh_quote(script));
            format!("sh -c {}", sh_quote(&inner))
        }
        _ => script.to_string(),
    };
    command.arg(script);
    Ok(command)
}

/// Overall timeout for container/WSL commands (ssh has its own `ConnectTimeout`), agent upload included.
const RUN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Marks the start and end of a script's own output. The remote user's startup files (`~/.bashrc`, `~/.zshenv`) run even for a
/// command and may print a welcome, an `nvm` or `conda` notice or a stray `echo` to stdout, which would otherwise be read as the
/// script's output ("unsupported server: Welcome back"). The script runs in a subshell so its exit status is kept.
const OUT_MARK: &str = "__cy_out__";

fn mark_output(script: &str) -> String {
    format!("printf '%s\\n' {OUT_MARK}; ( {script}\n ); rc=$?; printf '\\n%s\\n' {OUT_MARK}; exit $rc")
}

/// What a marked script printed: the text between the marks, or all of `out` when the marks are not both there.
fn unmark_output(out: &str) -> &str {
    let Some(start) = out.find(OUT_MARK) else { return out };
    let body = &out[start + OUT_MARK.len()..];
    let Some(end) = body.rfind(OUT_MARK) else { return out };
    let inner = body[..end].strip_prefix('\n').unwrap_or(&body[..end]);
    inner.strip_suffix('\n').unwrap_or(inner)
}

/// Runs `script` on the target. A failure that is the shared connection's own (a stale socket after a crash, a master that
/// died between two calls) closes it and tries once more with a fresh one: nothing the user has to do.
fn run(alias: &str, script: &str, stdin: Option<&[u8]>) -> Result<String> {
    match run_once(alias, script, stdin) {
        Err(HostError::Disconnected(why)) if crate::ssh_problem::classify(&why).needs_fresh_master() => {
            reset_master(alias);
            run_once(alias, script, stdin)
        }
        other => other,
    }
}

/// Closes the shared connection and removes its socket, so the next ssh starts a new one.
pub(crate) fn reset_master(alias: &str) {
    close_master(alias);
    #[cfg(unix)]
    if let Some(path) = control_path(alias) {
        // Only a socket: never a file that merely has the name.
        use std::os::unix::fs::FileTypeExt;
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_socket()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn run_once(alias: &str, script: &str, stdin: Option<&[u8]>) -> Result<String> {
    use std::io::{Read, Write};
    check_target(alias)?;
    let mut cmd = script_command(alias, &mark_output(script))?;
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.spawn().map_err(|e| HostError::Disconnected(format!("could not start {program}: {e}")))?;
    // Upload on its own thread: if the target exits early (EPIPE), the real cause is read from stderr.
    let writer = stdin.zip(child.stdin.take()).map(|(data, mut w)| {
        let data = data.to_vec();
        std::thread::spawn(move || {
            let _ = w.write_all(&data);
        })
    });
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out_t = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err_t = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() > RUN_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(HostError::Disconnected(format!("{program} did not answer within {} s", RUN_TIMEOUT.as_secs())));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(15)),
            Err(e) => return Err(HostError::Disconnected(e.to_string())),
        }
    };
    if let Some(w) = writer {
        let _ = w.join();
    }
    let (stdout, stderr) = (out_t.join().unwrap_or_default(), err_t.join().unwrap_or_default());
    if !status.success() {
        let err = String::from_utf8_lossy(&stderr).trim().to_string();
        return Err(HostError::Disconnected(if err.is_empty() { format!("{program} exited with {status}") } else { err }));
    }
    Ok(unmark_output(&String::from_utf8_lossy(&stdout)).to_string())
}

/// Connection steps, used by the UI for progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Probing,
    /// The server downloads the agent from the release.
    Downloading,
    /// The agent goes over the ssh connection (from a local file, or downloaded here because the server could not).
    Uploading,
    Starting,
}

/// Result of "test connection": server responds, its architecture, whether the bundle has a matching agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub uname: String,
    pub triple: Option<&'static str>,
    pub agent_bundled: bool,
    pub millis: u128,
}

/// Connect (without installing the agent), verify identity and read the architecture. Errors are ssh's own message.
pub fn probe(alias: &str, bundle: &AgentBundle) -> Result<Probe> {
    let start = std::time::Instant::now();
    let out = run(alias, "uname -sm", None)?;
    let uname = out.lines().next().unwrap_or_default().trim().to_string();
    let triple = triple_for_uname(&uname);
    let agent_bundled = triple.is_some_and(|t| bundle.supports(t));
    Ok(Probe { uname, triple, agent_bundled, millis: start.elapsed().as_millis() })
}

/// Append the public key to the server's `authorized_keys` (no-op if present); the password prompt goes through the
/// askpass bridge. `authorized_keys`: path on the server; `None`: `~/.ssh/authorized_keys` (dir set to 0700, file to
/// 0600). Returns `true` if added, `false` if already there.
pub fn install_public_key(alias: &str, public_key: &str, authorized_keys: Option<&str>) -> Result<bool> {
    if !crate::ssh_config::valid_public_key(public_key) {
        return Err(HostError::Disconnected("that is not a valid public key".into()));
    }
    let file = match authorized_keys {
        Some(p) => sh_quote(p),
        None => r#""$HOME/.ssh/authorized_keys""#.to_string(),
    };
    // The key goes via stdin, not the script, so the shell can't interpret it. The same key (even with another comment) is
    // not added twice; a file without a trailing newline gets one first so the keys don't run together.
    let script = format!(
        r#"set -e; umask 077; f={file}; d=$(dirname "$f"); mkdir -p "$d"; {chmod_dir}touch "$f"; chmod 600 "$f";
k=$(cat); b=$(printf '%s' "$k" | awk '{{print $2}}');
if grep -qF -- "$b" "$f"; then echo present;
else if [ -s "$f" ] && [ "$(tail -c1 "$f" | wc -l | tr -d ' ')" = 0 ]; then printf '\n' >> "$f"; fi; printf '%s\n' "$k" >> "$f"; echo added; fi"#,
        chmod_dir = if authorized_keys.is_none() { r#"chmod 700 "$d"; "# } else { "" },
    );
    let out = run(alias, &script, Some(public_key.as_bytes()))?;
    Ok(out.trim() == "added")
}

/// An agent is selected by its hash, but its bytes may come from a stale local
/// bundle. Check the actual executable before attaching or starting a daemon.
fn check_agent_version(output: &str) -> Result<()> {
    let version = output.trim().parse::<u32>().map_err(|_| {
        HostError::Disconnected("Could not determine the remote agent's protocol version. Reinstall Codeyard (or rebuild the agents of a source build).".into())
    })?;
    if version != proto::VERSION {
        return Err(HostError::Disconnected(format!(
            "The SSH agent uses protocol {version}, but this Codeyard client requires protocol {}. Reinstall Codeyard or rebuild the agents with scripts/build-windows.ps1; check CODEYARD_AGENT_DIR and CODEYARD_AGENT_BASE_URL if set.",
            proto::VERSION
        )));
    }
    Ok(())
}

/// Copy the agent over the ssh connection: write to a temp file, verify the hash on the server, move into place only on a match.
fn upload_agent(alias: &str, dir: &str, remote: &str, sha: &str, bytes: &[u8]) -> Result<String> {
    let script = format!(
        r#"set -e; mkdir -p {dir}; t={remote}.tmp.$$; cat > "$t"; chmod 755 "$t";
h=$( (sha256sum "$t" 2>/dev/null || shasum -a 256 "$t") | cut -d' ' -f1);
if [ "$h" = {sha} ]; then mv "$t" {remote}; else rm -f "$t"; echo "agent hash mismatch: $h" >&2; exit 3; fi
{remote} --version"#,
        dir = sh_quote(dir),
        remote = sh_quote(remote),
        sha = sh_quote(sha),
    );
    run(alias, &script, Some(bytes))
}

/// The server downloads the agent with curl or wget into a temp file; it is moved into place only when its hash matches.
/// Exit 4: no downloader or the download failed; 3: wrong hash. Either way nothing is left behind.
fn remote_download_script(dir: &str, remote: &str, sha: &str, url: &str) -> String {
    format!(
        r#"set -e; mkdir -p {dir}; t={remote}.dl.$$; u={url};
if command -v curl >/dev/null 2>&1; then curl -fsSL --connect-timeout 10 --max-time 90 -o "$t" "$u" || {{ rm -f "$t"; echo "curl could not download $u" >&2; exit 4; }};
elif command -v wget >/dev/null 2>&1; then wget -q -T 20 -O "$t" "$u" || {{ rm -f "$t"; echo "wget could not download $u" >&2; exit 4; }};
else echo "neither curl nor wget is installed" >&2; exit 4; fi
chmod 755 "$t"; h=$( (sha256sum "$t" 2>/dev/null || shasum -a 256 "$t") | cut -d' ' -f1);
if [ "$h" = {sha} ]; then mv "$t" {remote}; else rm -f "$t"; echo "downloaded agent hash mismatch: $h" >&2; exit 3; fi
{remote} --version"#,
        dir = sh_quote(dir),
        remote = sh_quote(remote),
        sha = sh_quote(sha),
        url = sh_quote(url),
    )
}

/// Downloaded agents on this computer, kept for the next server: `<cache>/codeyard/agents/codeyard-agent-<triple>-<sha>`.
fn agent_cache_file(triple: &str, sha256: &str) -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join(APP_DIR).join("agents").join(format!("codeyard-agent-{triple}-{}", &sha256[..sha256.len().min(16)])))
}

/// The system curl (Windows 10+ ships `System32\curl.exe`); never one found in a project folder through `PATH`.
fn system_curl() -> PathBuf {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        root.join("System32").join("curl.exe")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/usr/bin/curl")
    }
}

/// Fallback when the server cannot download: fetch the release asset here, check its hash, keep it in the cache.
fn download_agent(url: &str, triple: &str, sha256: &str) -> std::result::Result<Vec<u8>, String> {
    let file = agent_cache_file(triple, sha256).ok_or("no cache folder")?;
    let dir = file.parent().ok_or("no cache folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = file.with_extension(format!("part{}", std::process::id()));
    let out = Command::new(system_curl())
        .args(["-q", "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "15", "--max-time", "120", "-o"])
        .arg(&tmp)
        .arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not start curl: {e}"))?;
    let result = (|| {
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() { format!("curl exited with {}", out.status) } else { err });
        }
        let bytes = std::fs::read(&tmp).map_err(|e| e.to_string())?;
        let got = sha256_hex(&bytes);
        if got != sha256 {
            return Err(format!("downloaded agent hash mismatch: {got}"));
        }
        std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
        Ok(bytes)
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

/// Connect: identify the server, install the agent if missing (SHA-256 verified), start it.
pub fn connect(alias: &str, bundle: &AgentBundle, progress: impl FnMut(Step)) -> Result<RemoteHost> {
    connect_session(alias, bundle, None, progress)
}

/// [`connect`] to the agent daemon's session `session` (a window's saved one, so its terminals can be taken back after a
/// restart), or to a new session with a random secret id.
pub fn connect_session(alias: &str, bundle: &AgentBundle, session: Option<String>, mut progress: impl FnMut(Step)) -> Result<RemoteHost> {
    progress(Step::Probing);
    let probe = run(alias, r#"uname -sm; printf '%s\n' "$HOME""#, None)?;
    let mut lines = probe.lines();
    let uname = lines.next().unwrap_or_default();
    let home = lines.next().unwrap_or_default().trim().to_string();
    let triple = triple_for_uname(uname).ok_or_else(|| HostError::Disconnected(format!("unsupported server: {uname}")))?;
    let source = bundle.source(triple)?.ok_or_else(|| {
        HostError::Disconnected(format!(
            "no agent for {triple} (codeyard-agent-{triple}). Reinstall the complete Codeyard package or set CODEYARD_AGENT_DIR.{}",
            if cfg!(windows) { " For a source build, run scripts/build-windows.ps1." } else { "" },
        ))
    })?;
    let sha = source.sha256();

    // CODEYARD_REMOTE_DIR: agent location on the server (default ~/.cache/codeyard).
    let dir = std::env::var("CODEYARD_REMOTE_DIR").unwrap_or_else(|_| format!("{home}/.cache/{APP_DIR}"));
    let remote = format!("{dir}/agent-v{}-{}", proto::VERSION, &sha[..12]);
    let remote_quoted = sh_quote(&remote);
    let installed = run(alias, &format!("if test -x {remote_quoted}; then {remote_quoted} --version; else printf '%s' missing; fi"), None)?;
    let reported = if installed.trim() != "missing" {
        installed
    } else {
        match source {
            AgentSource::Local(bytes) => {
                progress(Step::Uploading);
                upload_agent(alias, &dir, &remote, &sha, &bytes)?
            }
            AgentSource::Published { sha256, url } => {
                if let Some(bytes) = bundle.local_copy(triple, sha256) {
                    progress(Step::Uploading);
                    upload_agent(alias, &dir, &remote, &sha, &bytes)?
                } else {
                    // Like VS Code's server: the server fetches the release asset itself. Without internet access there
                    // (or without curl and wget), this computer downloads it and copies it over the ssh connection.
                    progress(Step::Downloading);
                    match run(alias, &remote_download_script(&dir, &remote, &sha, &url), None) {
                        Ok(out) => out,
                        Err(remote_err) => {
                            progress(Step::Uploading);
                            let bytes = download_agent(&url, triple, sha256).map_err(|local_err| {
                                HostError::Disconnected(format!(
                                    "Could not get the Codeyard agent for {triple}. The server could not download it ({remote_err}), and neither could this computer ({local_err}). URL: {url}"
                                ))
                            })?;
                            upload_agent(alias, &dir, &remote, &sha, &bytes)?
                        }
                    }
                }
            }
        }
    };
    check_agent_version(&reported)?;

    progress(Step::Starting);
    // Each ssh connection bridges to the daemon, so sessions (terminals) outlive an ssh drop.
    let socket = format!("{remote}.sock");
    let alias_owned = alias.to_string();
    let connector: Connector = Arc::new(move || {
        let cmd = script_command(&alias_owned, &format!("{} --attach {}", sh_quote(&remote), sh_quote(&socket)))?;
        Ok(spawn_transport(cmd)?.bridged())
    });
    let label = match target_of(alias) {
        Target::Ssh(a) => format!("ssh://{a}"),
        Target::Docker(c) => format!("docker://{c}"),
        Target::DockerContext { context, container, .. } => format!("docker://{context}/{container}"),
        Target::SshDocker { host, context, container } => format!("ssh+docker://{}/{context}/{container}", decode_hex(host).unwrap_or_default()),
        Target::DevContainer { context, .. } => format!("devcontainer://{context}"),
        Target::NativeContainer { engine, container } => format!("{engine}://{container}"),
        Target::DevContainerRuntime { engine, .. } => format!("devcontainer://{engine}"),
        Target::Wsl(d) => format!("wsl://{d}"),
    };
    RemoteHost::connect(connector, session.unwrap_or_else(crate::random_token), label)
}

/// Forward a local port to a server port (or remove it with `cancel`). Reuses the open
/// ControlMaster connection: no new authentication. Port panels use [`crate::forward`], which keeps the exact spec.
pub fn forward_port(alias: &str, local: u16, remote: u16, cancel: bool) -> Result<()> {
    let spec = crate::forward::spec(crate::forward::LocalBind::Loopback, local, &crate::forward::RemoteTarget::Localhost, remote);
    Ok(crate::forward::local_spec(alias, &spec, cancel)?)
}

/// Forward a server port to a local port (`ssh -R`): a program on the server connecting to `localhost:remote`
/// reaches `local` here (or remove it with `cancel`).
/// Debug adapters (delve) connect by dialing the client.
pub fn forward_port_reverse(alias: &str, remote: u16, local: u16, cancel: bool) -> Result<()> {
    Ok(crate::forward::remote_spec(alias, &format!("{remote}:localhost:{local}"), cancel)?)
}

/// Close the shared ControlMaster connection (ends its forwards too).
pub fn close_master(alias: &str) {
    if cfg!(windows) {
        #[cfg(windows)]
        crate::forward::close_windows_forwards(alias);
        return;
    }
    if !matches!(target_of(alias), Target::Ssh(_)) {
        return;
    }
    let mut command = ssh_base(alias);
    command.args(["-o", "BatchMode=yes", "-O", "exit", "--"]).arg(alias).stdin(Stdio::null());
    close_with(command, crate::forward::MUX_TIMEOUT);
}

/// Run `command` (an `ssh -O exit`), giving up after `limit`: a master whose process stopped answering must not hold the
/// caller (the quit) for ever.
fn close_with(mut command: Command, limit: std::time::Duration) {
    let _ = crate::forward::output_within(&mut command, limit);
}

/// On exit: close every ControlMaster this process opened. `ControlPersist`
/// would keep them alive after quit, and macOS shows that as "running in the background".
/// All at once, so the quit waits at most one close's limit however many hosts there are.
pub fn close_all_masters() {
    #[cfg(windows)]
    crate::forward::close_all_windows_forwards();
    let aliases = std::mem::take(&mut *MASTERS.lock().unwrap_or_else(|e| e.into_inner()));
    let closing: Vec<_> = aliases
        .into_iter()
        .filter_map(|alias| {
            match std::thread::Builder::new().name("ssh-close".into()).spawn({
                let alias = alias.clone();
                move || close_master(&alias)
            }) {
                Ok(thread) => Some(thread),
                Err(_) => {
                    close_master(&alias);
                    None
                }
            }
        })
        .collect();
    for thread in closing {
        let _ = thread.join();
    }
}

/// Free port on this machine: the requested one if free, else one from the OS.
/// Both loopback addresses are checked: a forward on "localhost" binds the free one and would hide a program on the other.
pub fn free_local_port(wanted: u16) -> u16 {
    use crate::forward::LocalBind;
    if wanted >= 1024 && crate::forward::bindable(LocalBind::Loopback, wanted) {
        return wanted;
    }
    std::iter::from_fn(crate::forward::os_port).take(8).find(|p| crate::forward::bindable(LocalBind::Loopback, *p)).unwrap_or(wanted)
}

/// Per-window session ID (finds the terminals on the server).
pub fn new_session_id(salt: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{:016x}", proto::content_hash(format!("{salt}-{}-{nanos}", std::process::id()).as_bytes()))
}

/// Dev only: exercise the remote code path without ssh, with the real daemon and socket.
/// Killing the bridge process (`--attach`) behaves like an ssh drop.
pub fn spawn_local_agent(bundle: &AgentBundle) -> Result<RemoteHost> {
    let bin = bundle.find(local_triple()).ok_or_else(|| HostError::Disconnected("local codeyard-agent not found (cargo build -p agent)".into()))?;
    let socket = control_dir().unwrap_or_else(std::env::temp_dir).join(format!("dev-agent-v{}.sock", proto::VERSION));
    let connector: Connector = Arc::new(move || {
        let mut cmd = Command::new(&bin);
        cmd.arg("--attach").arg(&socket);
        Ok(spawn_transport(cmd)?.bridged())
    });
    RemoteHost::connect(connector, new_session_id("dev"), "agent (stdio)")
}

#[cfg(test)]
mod tests {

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
        assert!(script.contains(r#"u='https://example.com/x'\''y'"#), "the URL can never break out of its quotes: {script}");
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
        assert_eq!(sh_quote("/home/a b/x'y"), r"'/home/a b/x'\''y'");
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
        assert_eq!(
            args.last().unwrap(),
            &format!("sh -c {}", sh_quote(&format!("exec docker --context 'default' exec -i 'web-1' sh -c {}", sh_quote(script))))
        );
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
}
