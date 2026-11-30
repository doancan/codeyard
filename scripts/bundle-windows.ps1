# Windows package: target\windows\Codeyard-<version>-windows-x64.zip (MSVC, on a Windows machine).
#   powershell -ExecutionPolicy Bypass -File scripts\bundle-windows.ps1
# Use -StageOnly to build the package directory, then -PackageStaged to package those exact files.
# Needs Rust (msvc), the Windows SDK (fxc.exe), Go, MinGW-w64 GCC, Git Bash and Python.
# With Inno Setup 6 installed it also builds Codeyard-<version>-windows-x64-setup.exe
# (installer\windows\codeyard.iss).
# $env:AGENTS_DIR: optional prebuilt SSH agents. Otherwise built from source. Only their SHA-256 goes into the EXE: servers
# download the agents from the release, so a release must publish these same files (release.yml, publish job).
# Licence texts go into the zip as licenses\ (same list as scripts/licenses.sh; that script checks both agree).
# Local builds are unsigned. Release automation signs the staged executables before packaging.
param(
    [switch]$StageOnly,
    [switch]$PackageStaged,
    [string]$Version
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'windows-package-version.ps1')
if ($StageOnly -and $PackageStaged) { throw 'Choose either -StageOnly or -PackageStaged.' }
if ($PSBoundParameters.ContainsKey('Version') -and (-not $PackageStaged -or -not $Version)) {
    throw 'Use -Version with -PackageStaged for an existing package.'
}
Set-Location (Split-Path $PSScriptRoot -Parent)
# Licence texts every artifact ships: source path -> name inside licenses\ (keep in sync with scripts/licenses.sh).
$licenses = [ordered]@{
  'LICENSE-MIT' = 'LICENSE-MIT'
  'LICENSE-APACHE' = 'LICENSE-APACHE'
  'THIRD_PARTY_NOTICES.md' = 'THIRD_PARTY_NOTICES.md'
  'THIRD_PARTY_CRATES.md' = 'THIRD_PARTY_CRATES.md'
    'crates\app\assets\icons\LICENSE' = 'icons-LICENSE'
    'crates\app\assets\TABLER-LICENSE' = 'tabler-icons-LICENSE'
  'crates\syntax\grammars\dockerfile\LICENSE' = 'dockerfile-grammar-LICENSE'
  'vendor\gpui\LICENSE-APACHE' = 'gpui-LICENSE-APACHE'
  'vendor\xattr\LICENSE-MIT' = 'xattr-LICENSE-MIT'
  'vendor\xattr\LICENSE-APACHE' = 'xattr-LICENSE-APACHE'
  'crates\spell\dicts\en\license' = 'spell-dict-en-license'
  'crates\syntax\LICENSES' = 'syntax-LICENSES'
  'crates\app\assets\file-icons\LICENSES' = 'file-icons-LICENSES'
}
if (-not $Version) {
    $cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
    if (-not $cargo) { $cargo = Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
    $Version = ((& $cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json).packages | Where-Object name -eq 'app').version
    if ($LASTEXITCODE -ne 0 -or -not $Version) { throw 'cargo metadata failed' }
}
if (-not (Test-WindowsPackageVersion $version)) { throw "Invalid package version: $version" }
$name = "Codeyard-$version-windows-x64"
$target = [System.IO.Path]::GetFullPath((Join-Path $PWD 'target'))
$out = [System.IO.Path]::GetFullPath((Join-Path $PWD 'target/windows'))
$packageDir = [System.IO.Path]::GetFullPath((Join-Path $out $name))
if (-not $packageDir.StartsWith($out + [System.IO.Path]::DirectorySeparatorChar, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "Refusing to replace a package outside $out"
}

function Assert-PackagePath([string]$Path, [bool]$Directory) {
    $item = Get-Item -Force -LiteralPath $Path -ErrorAction SilentlyContinue
    if ($item -and (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -or $item.PSIsContainer -ne $Directory)) {
        throw "Refusing to use a linked or unexpected package path: $Path"
    }
}

function Assert-StageTree([string]$Path) {
    Assert-PackagePath $Path $true
    if (-not (Test-Path -LiteralPath $Path)) { return }
    $directories = [System.Collections.Generic.Stack[string]]::new()
    $directories.Push($Path)
    while ($directories.Count -gt 0) {
        $directory = $directories.Pop()
        foreach ($entry in (Get-ChildItem -LiteralPath $directory -Force)) {
            if ($entry.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
                throw "Refusing to use a stage containing linked paths: $($entry.FullName)"
            }
            if ($entry.PSIsContainer) { $directories.Push($entry.FullName) }
        }
    }
}

$executables = @('Codeyard.exe', 'cyx.exe', 'codeyard-exthost.exe', 'codeyard-database-driver.exe')
$stagedNotices = Join-Path $packageDir 'licenses\database-driver-licenses.txt'
Assert-PackagePath $target $true
Assert-PackagePath $out $true
Assert-StageTree $packageDir

if (-not $PackageStaged) {
    foreach ($src in $licenses.Keys) { if (-not (Test-Path -LiteralPath $src)) { throw "missing licence file: $src" } }
    & "$PSScriptRoot/build-windows.ps1" -Profile Release
    $git = (Get-Command git.exe).Source
    $gitBash = Join-Path (Split-Path (Split-Path $git -Parent) -Parent) 'bin/bash.exe'
    & $gitBash scripts/build-database-driver.sh target/release
    if ($LASTEXITCODE -ne 0) { throw 'Database companion build failed' }
    & python scripts/database-driver-licenses.py target/release/database-driver-licenses.txt
    if ($LASTEXITCODE -ne 0) { throw 'Database companion notices could not be collected' }

    if (Test-Path -LiteralPath $packageDir) { Remove-Item -LiteralPath $packageDir -Recurse -Force }
    $stageLicenses = Join-Path $packageDir 'licenses'
    New-Item -ItemType Directory -Force -Path $stageLicenses | Out-Null
    foreach ($executable in $executables) {
        $binary = Join-Path $target "release\$($executable.ToLowerInvariant())"
        Copy-Item -LiteralPath $binary -Destination (Join-Path $packageDir $executable)
    }
    foreach ($src in $licenses.Keys) { Copy-Item -Recurse -LiteralPath $src -Destination (Join-Path $stageLicenses $licenses[$src]) }
    Copy-Item -LiteralPath 'target\release\database-driver-licenses.txt' -Destination $stagedNotices
}

Assert-StageTree $packageDir
$stage = @(Get-ChildItem -LiteralPath $packageDir -Force)
if (Compare-Object ($executables + 'licenses') @($stage.Name) -CaseSensitive) {
    throw "The stage must contain exactly the four package executables and a licenses directory: $packageDir"
}
Assert-PackagePath (Join-Path $packageDir 'licenses') $true
foreach ($executable in $executables) {
    $item = Get-Item -LiteralPath (Join-Path $packageDir $executable)
    if ($item.PSIsContainer -or $item.Length -le 0) { throw "Invalid staged executable: $executable" }
}
foreach ($license in (@($licenses.Values) + 'database-driver-licenses.txt')) {
    $notice = Join-Path $packageDir "licenses\$license"
    if (-not (Test-Path -LiteralPath $notice)) { throw "Missing staged license: $notice" }
}
if ($StageOnly) {
    Write-Output $packageDir
    return
}

$zip = Join-Path $out "$name.zip"
$setup = Join-Path $out "$name-setup.exe"
Assert-PackagePath $zip $false
Assert-PackagePath $setup $false
Compress-Archive -LiteralPath $packageDir -DestinationPath $zip -Force
(Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
Write-Output $zip

# Installer (Setup.exe) when Inno Setup is available (winget install JRSoftware.InnoSetup).
$iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1 }
if ($iscc) {
  if (Test-Path -LiteralPath $setup) { Remove-Item -LiteralPath $setup }
  $isccArgs = @("/DAppVersion=$version", "/DStagedPackageDir=$packageDir", 'installer\windows\codeyard.iss')
  & $iscc @isccArgs
  if ($LASTEXITCODE -ne 0) { throw 'Inno Setup compilation failed' }
  (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
  Write-Output $setup
} else {
  if ($PackageStaged) { throw 'Inno Setup is required to package this staged release.' }
  Write-Warning 'Inno Setup not found: built the zip only. To get the installer: winget install JRSoftware.InnoSetup'
}
