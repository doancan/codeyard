//! Command-line tools Codeyard starts for the user's project but does not ship (cargo-llvm-cov, Miri, samply): what to ask
//! a machine to find out whether one is installed, and how to install it. Codeyard shows the install command and never runs it:
//! each one downloads.

/// A tool whose presence on the machine that runs the project is looked up before it is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    LlvmCov,
    /// Miri on `+nightly` (the folder pins no toolchain).
    Miri,
    /// Miri on the nightly the folder pins.
    MiriPinned,
    Samply,
}

impl Tool {
    /// The program and arguments that succeed when the tool is installed.
    pub fn probe(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Tool::LlvmCov => ("cargo", &["llvm-cov", "--version"]),
            Tool::Miri => ("cargo", &["+nightly", "miri", "--version"]),
            Tool::MiriPinned => ("cargo", &["miri", "--version"]),
            Tool::Samply => ("samply", &["--version"]),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::LlvmCov => "cargo-llvm-cov",
            Tool::Miri | Tool::MiriPinned => "Miri",
            Tool::Samply => "samply",
        }
    }

    /// The command that installs it (shown, never run).
    pub fn install(self) -> &'static str {
        match self {
            Tool::LlvmCov => "cargo install cargo-llvm-cov",
            Tool::Miri => "rustup +nightly component add miri",
            Tool::MiriPinned => "rustup component add miri",
            Tool::Samply => "cargo install --locked samply",
        }
    }
}

/// What was found out about each tool in each folder (a yes stays, a no is believed for a few minutes).
#[derive(Debug, Default)]
pub struct Probes(std::collections::HashMap<Tool, super::nextest::ProbeMemory>);

impl Probes {
    pub fn known(&self, tool: Tool, root: &str, now: std::time::Instant) -> Option<bool> {
        self.0.get(&tool)?.known(root, now)
    }

    pub fn remember(&mut self, tool: Tool, root: &str, found: bool, now: std::time::Instant) {
        self.0.entry(tool).or_default().remember(root, found, now);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}
