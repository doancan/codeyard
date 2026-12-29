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
        dirs.push(PathBuf::from(crate::programs::LINUX_RUNTIME_DIR).join("agents"));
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
            let args = ["exec", "-i", c, "sh", "-c"].map(str::to_string);
            crate::process_command("docker", &args, None).unwrap_or_else(|_| Command::new("docker"))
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
    let args = ["ps", "--format", "{{.Names}}\t{{.Image}}"].map(str::to_string);
    let out = crate::process_command("docker", &args, None)
        .map_err(|e| format!("docker is not available: {e}"))?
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
        #[cfg(target_os = "linux")]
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

/// `s` as one word for the user's shell, which may be a POSIX one or fish. Inside single quotes fish still reads `\\` and
/// `\'` as escapes, so the usual `'\''` lets a name such as `\'; touch p; #` run commands there. A single quote or a backslash
/// is a double-quoted piece of its own instead (`"'"`, `"\\"`), which all of them read as that one character.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", in_single_quotes(s))
}

/// `s` for the inside of a single-quoted string that is already open (and stays open after it), as `sh_quote` writes it.
pub fn in_single_quotes(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '\'' => out.push_str(r#"'"'"'"#),
            '\\' => out.push_str(r#"'"\\"'"#),
            c => out.push(c),
        }
    }
    out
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

/// The hash is in the name as it is on a server: a daemon left by another build may speak an older version 19.
fn dev_socket_name(agent: &[u8]) -> String {
    format!("dev-agent-v{}-{}.sock", proto::VERSION, &sha256_hex(agent)[..12])
}

/// Dev only: exercise the remote code path without ssh, with the real daemon and socket.
/// Killing the bridge process (`--attach`) behaves like an ssh drop.
pub fn spawn_local_agent(bundle: &AgentBundle) -> Result<RemoteHost> {
    let bin = bundle.find(local_triple()).ok_or_else(|| HostError::Disconnected("local codeyard-agent not found (cargo build -p agent)".into()))?;
    let bytes = std::fs::read(&bin).map_err(|e| HostError::Disconnected(format!("could not read {}: {e}", bin.display())))?;
    let socket = control_dir().unwrap_or_else(std::env::temp_dir).join(dev_socket_name(&bytes));
    let connector: Connector = Arc::new(move || {
        let mut cmd = Command::new(&bin);
        cmd.arg("--attach").arg(&socket);
        Ok(spawn_transport(cmd)?.bridged())
    });
    RemoteHost::connect(connector, new_session_id("dev"), "agent (stdio)")
}

#[cfg(test)]
#[path = "ssh_tests.rs"]
mod tests;
