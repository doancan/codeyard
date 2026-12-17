//! Finding the programs the editor starts: runtime helpers that ship beside it and tools outside the GUI process's PATH.

#[cfg(target_os = "linux")]
pub(crate) const LINUX_RUNTIME_DIR: &str = "/usr/lib/codeyard-runtime";

/// Linux runtime helpers can be built beside the editor or installed as a separate package.
pub fn codeyard_runtime_helper(name: &str) -> std::path::PathBuf {
    let beside = std::env::current_exe().map(|path| path.with_file_name(name));
    #[cfg(target_os = "linux")]
    if !beside.as_ref().is_ok_and(|path| path.is_file()) {
        return std::path::Path::new(LINUX_RUNTIME_DIR).join(name);
    }
    beside.unwrap_or_else(|_| name.into())
}

/// Resolve tools without requiring a terminal launch of the editor. Container tools
/// commonly install outside the GUI process's PATH.
pub fn find_program(program: &str) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    #[cfg(windows)]
    {
        if let Some(p) = std::env::var_os("ProgramFiles") {
            let root = PathBuf::from(p);
            dirs.extend([root.join("Docker/Docker/resources/bin"), root.join("RedHat/Podman"), root.join("WSL")]);
        }
        if let Some(p) = std::env::var_os("SystemRoot") {
            dirs.push(PathBuf::from(p).join("System32"));
        }
        if let Some(p) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(p).join("npm"));
        }
    }
    #[cfg(unix)]
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/Applications/Docker.app/Contents/Resources/bin"].map(PathBuf::from));
    let extensions: &[&str] = if cfg!(windows) { &["", "exe", "com", "cmd", "bat"] } else { &[""] };
    dirs.into_iter()
        .flat_map(|dir| {
            extensions.iter().map(move |ext| {
                let path = dir.join(program);
                if ext.is_empty() || path.extension().is_some() { path } else { path.with_extension(ext) }
            })
        })
        .find(|p| p.is_file() && is_executable(p))
}

#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(_: &std::path::Path) -> bool {
    true
}

/// Platform-aware construction (login PATH, npm launchers, hidden Windows consoles).
pub fn process_command(program: &str, args: &[String], cwd: Option<&str>) -> std::io::Result<std::process::Command> {
    let path = find_program(program);
    agent::proc::command(path.as_ref().and_then(|p| p.to_str()).unwrap_or(program), args, cwd)
}
