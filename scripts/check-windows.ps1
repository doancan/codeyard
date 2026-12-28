# Native Windows checks. Requires Rust MSVC, C++ Build Tools, Windows SDK (fxc) and Python 3.
# CI runs the standalone release in a parallel job; local invocation keeps every check.
param([switch]$SkipStandalone)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Run this script on Windows.' }
Set-Location (Split-Path $PSScriptRoot -Parent)
$pythonVersion = & python --version 2>&1
if ($LASTEXITCODE -ne 0 -or $pythonVersion -notmatch '^Python 3\.') { throw 'Python 3 is required for the scripted Rust debugger regression.' }
& "$PSScriptRoot/test-agent-bundle.ps1"
. "$PSScriptRoot/windows-conpty.ps1"
if (-not $env:AGENTS_DIR) { & "$PSScriptRoot/build-agents.ps1" }

function Invoke-Cargo {
    param([string[]]$CargoArgs)
    & cargo @CargoArgs
    if ($LASTEXITCODE -ne 0) { throw "cargo $($CargoArgs -join ' ') failed" }
}

Invoke-Cargo -CargoArgs @('fmt', '--all', '--', '--check')
Invoke-Cargo -CargoArgs @('clippy', '--locked', '--workspace', '--lib', '--bins', '--', '-D', 'warnings')
# Every test of the workspace (libraries, binaries, integration tests), with no name filter. What Windows does not
# have is decided inside the test, never by leaving it out here: code that exists only on Unix is `#[cfg(unix)]`, and
# a test whose tool is missing on this machine (sshd, a POSIX shell, the exthost's OS sandbox) prints a SKIPPED line
# with the reason (docs/testing.md, "Windows"). Every test binary runs even after one fails, so one run shows every failure.
# `release-test` is `release` without LTO and with many codegen units: the same optimised code without debug assertions,
# built in a fraction of the time (thin LTO over four codegen units made the test build alone take 47 minutes in CI).
# The terminals of the tests run in the console host a release ships: beside the test binaries and the programs they start.
$targetDir = (& cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).target_directory
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
foreach ($directory in @('release-test', 'release-test/deps')) { Install-WindowsConPty (Join-Path $targetDir $directory) }
Invoke-Cargo -CargoArgs @('test', '--profile', 'release-test', '--locked', '--workspace', '--no-fail-fast', '--', '--test-threads=1', '--nocapture')
if (-not $SkipStandalone) {
    Invoke-Cargo -CargoArgs @('build', '--release', '--locked', '-p', 'app')
    & "$PSScriptRoot/test-standalone-agents.ps1" -Executable 'target/release/codeyard.exe'
}
