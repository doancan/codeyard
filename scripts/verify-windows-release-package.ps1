# Exercise the released Windows ZIP, a clean per-user install and uninstall, and an in-place upgrade over a published Setup.
# Runs on a disposable GitHub Actions runner (it installs and removes Codeyard for the current user).
# With -ExpectedPublisher every shipped executable and both Setups must carry that Authenticode publisher, the installed payload
# must match the ZIP byte for byte, and a disposable standard Windows user installs and removes the candidate too.
param(
  [string]$ExpectedPublisher,
  [string]$PreviousVersion,
  [string]$PreviousSha256
)

$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Run the installer smoke check on a disposable GitHub Actions runner.' }
. (Join-Path $PSScriptRoot 'windows-release-predecessor.ps1')
. (Join-Path $PSScriptRoot 'windows-package-version.ps1')
. (Join-Path $PSScriptRoot 'windows-conpty.ps1')
$verifySignatures = $PSBoundParameters.ContainsKey('ExpectedPublisher')
if ($verifySignatures -and [string]::IsNullOrWhiteSpace($ExpectedPublisher)) {
  throw 'Specify the expected Windows signing publisher.'
}
Set-Location (Split-Path $PSScriptRoot -Parent)
$zip = Get-ChildItem target/windows/*-windows-x64.zip
$setup = Get-ChildItem target/windows/*-setup.exe
if (@($zip).Count -ne 1 -or @($setup).Count -ne 1) { throw 'expected one ZIP and one installer' }
$candidate = Get-WindowsPackageVersionFromName $setup.Name -Setup
if (-not $candidate) {
  throw 'unexpected Windows installer version'
}
$candidateVersion = [semver]$candidate
# Use the canonical repository and pin the actual public release asset digest.
if ($PSBoundParameters.ContainsKey('PreviousVersion') -or $PSBoundParameters.ContainsKey('PreviousSha256')) {
  if (-not $verifySignatures -or $PreviousVersion -cnotmatch '^\d+\.\d+\.\d+$' -or
      $PreviousSha256 -cnotmatch '^[0-9a-f]{64}$' -or [semver]$PreviousVersion -le [semver]'0.13.2' -or
      [semver]$PreviousVersion -ge $candidateVersion) {
    throw 'Supply both the pinned SHA-256 and a strictly older published native version with signed verification.'
  }
} elseif ($candidateVersion -gt [semver]'0.13.2') {
  $PreviousVersion = '0.13.2'
  $PreviousSha256 = Get-WindowsLegacySetupSha256 $PreviousVersion
} elseif ($candidateVersion -gt [semver]'0.13.1') {
  $PreviousVersion = '0.13.1'
  $PreviousSha256 = Get-WindowsLegacySetupSha256 $PreviousVersion
} else {
  throw 'no pinned Windows installer predates the candidate'
}

$Archive = $zip.FullName
$Installer = $setup.FullName
$installerSha256 = (Get-FileHash -LiteralPath $Installer -Algorithm SHA256).Hash.ToLowerInvariant()
if ($verifySignatures) {
  . (Join-Path $PSScriptRoot 'verify-windows-authenticode.ps1')
  Assert-WindowsAuthenticode -Path $Installer -ExpectedPublisher $ExpectedPublisher
}
$uninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6C1F3B0E-5B7D-4E4F-9B52-7D2A8C0E1A41}_is1'
$userRegistration = "HKCU:\$uninstallKey"
foreach ($scope in @($userRegistration, "HKLM:\$uninstallKey", ('HKLM:\Software\WOW6432Node\' + $uninstallKey.Substring('Software\'.Length)))) {
  if (Test-Path -LiteralPath $scope) { throw 'The package probe requires a runner without an existing Codeyard installation.' }
}
$scratch = Join-Path $env:RUNNER_TEMP ('Codeyard package test ' + [Guid]::NewGuid().ToString('N'))
$installed = Join-Path $scratch 'installed'
$verifiedUninstaller = $null
$payloadNames = @('Codeyard.exe', 'cyx.exe', 'codeyard-exthost.exe')
New-Item -ItemType Directory -Path $scratch | Out-Null

function Get-SignedPayloadHashes([string]$Directory, [switch]$Installed) {
  $expected = @{}
  foreach ($name in $payloadNames) {
    $expected[(Join-Path $Directory $name)] = $name
  }
  $uninstaller = Join-Path $Directory 'unins000.exe'
  $hashes = @{}
  $root = Get-Item -LiteralPath $Directory -Force
  if ($root.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
    throw 'Unexpected reparse point at the Windows package root.'
  }
  foreach ($item in (Get-ChildItem -LiteralPath $Directory -Force -Recurse)) {
    if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
      throw "Unexpected reparse point in the Windows package: $($item.Name)."
    }
    if ($item.PSIsContainer) { continue }
    if ($expected.ContainsKey($item.FullName)) {
      Assert-WindowsAuthenticode -Path $item.FullName -ExpectedPublisher $ExpectedPublisher
      $hashes[$expected[$item.FullName]] = (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash
      continue
    }
    if ($ConPtyFiles.Contains($item.Name) -and $item.DirectoryName -ieq $root.FullName) {
      # Microsoft's files, under its own signature: Test-Package checks them against their pinned SHA-256.
      continue
    }
    if ($Installed -and $item.FullName -ieq $uninstaller) {
      # Inno creates this file from the authenticated installer, outside the shipped payloads.
      continue
    }
    $file = [System.IO.File]::OpenRead($item.FullName)
    try {
      $hasDosHeader = $file.ReadByte() -eq 0x4d -and $file.ReadByte() -eq 0x5a
    } finally {
      $file.Dispose()
    }
    # This also catches an executable a predecessor installed that the candidate no longer ships.
    if ($hasDosHeader -or $item.Extension -match '^\.(exe|dll|sys|scr|com|cpl|ocx|msi|msp|ps1|cmd|bat|vbs|js|wsf|lnk)$') {
      throw "Unexpected executable in the Windows package: $($item.Name)."
    }
  }
  if ($hashes.Count -ne $payloadNames.Count) { throw 'The Windows package must contain every signed payload.' }
  return $hashes
}

function Get-AppVersion([string]$Directory) {
  $application = Join-Path $Directory 'Codeyard.exe'
  if (-not (Test-Path -LiteralPath $application -PathType Leaf)) {
    throw "Codeyard.exe is missing from $Directory"
  }
  $stdout = Join-Path $scratch 'version.log'
  $process = Start-Process -FilePath $application -ArgumentList '--version' -WorkingDirectory $scratch -RedirectStandardOutput $stdout -Wait -PassThru
  if ($process.ExitCode -ne 0) { throw 'Codeyard --version failed.' }
  $line = (Get-Content -LiteralPath $stdout -Raw).Trim()
  $prefix = 'codeyard '
  if (-not $line.StartsWith($prefix, [StringComparison]::Ordinal)) {
    throw 'Codeyard did not report its application version.'
  }
  $version = $line.Substring($prefix.Length)
  if (-not (Test-WindowsPackageVersion $version)) { throw 'Codeyard reported an invalid application version.' }
  return $version
}

function Test-Registration([string]$Directory, [string]$Version) {
  $entry = Get-ItemProperty -LiteralPath $userRegistration
  $registeredDirectory = [System.IO.Path]::TrimEndingDirectorySeparator($entry.InstallLocation)
  if ($entry.DisplayVersion -cne $Version -or $registeredDirectory -ine $Directory) {
    throw 'The per-user Codeyard registration has an unexpected version or installation directory.'
  }
}

function Install-Codeyard([string]$SetupPath, [string]$Directory, [string]$Version, [switch]$Candidate, [switch]$ExpectNativePredecessor) {
  $arguments = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-', '/CURRENTUSER', '/NOICONS', '/TASKS=""',
    '/NOCLOSEAPPLICATIONS', '/NORESTARTAPPLICATIONS', ('/DIR="{0}"' -f $Directory))
  # Keep the exact checked bytes in place through the launch.
  $setupFile = [IO.File]::Open($SetupPath, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
  try {
    $setupEntry = Get-Item -LiteralPath $SetupPath -Force
    if ($setupEntry -isnot [IO.FileInfo] -or ($setupEntry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
      throw 'Expected an ordinary Setup executable before launch.'
    }
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($setupFile))
    if ($Candidate) {
      if ($digest -ine $installerSha256) { throw 'Candidate Windows installer digest changed before launch.' }
    } elseif ($digest -ine $PreviousSha256) {
      throw 'Previous Windows installer digest changed before launch.'
    }
    if ($verifySignatures -and ($Candidate -or $ExpectNativePredecessor)) {
      Assert-WindowsAuthenticode -Path $SetupPath -ExpectedPublisher $ExpectedPublisher
    }
    $script:verifiedUninstaller = $null
    $setup = Start-Process -FilePath $SetupPath -ArgumentList $arguments -Wait -PassThru
  } finally {
    $setupFile.Dispose()
  }
  if ($setup.ExitCode -ne 0) { throw "Codeyard installer failed (exit code $($setup.ExitCode))." }
  if ($verifySignatures) {
    $root = Get-Item -LiteralPath $Directory -Force
    if (-not $root.PSIsContainer -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
      throw 'Unexpected Windows installation root.'
    }
    # Pin cleanup even if validation of the installed payload fails.
    $uninstaller = Get-Item -LiteralPath (Join-Path $Directory 'unins000.exe') -Force
    if ($uninstaller -isnot [IO.FileInfo] -or ($uninstaller.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
      throw 'Expected a regular uninstaller generated by the verified Setup.'
    }
    $script:verifiedUninstaller = (Get-FileHash -LiteralPath $uninstaller.FullName -Algorithm SHA256).Hash
  }
  if ($verifySignatures -and $Candidate) {
    $installedHashes = Get-SignedPayloadHashes $Directory -Installed
    foreach ($name in $portableHashes.Keys) {
      if ($portableHashes[$name] -cne $installedHashes[$name]) {
        throw "Installed $name differs from the signed portable payload."
      }
    }
  } elseif ($ExpectNativePredecessor) {
    # A signed predecessor runs only after its own publisher check.
    Assert-WindowsAuthenticode -Path (Join-Path $Directory 'Codeyard.exe') -ExpectedPublisher $ExpectedPublisher
  }
  if ((Get-AppVersion $Directory) -cne $Version) { throw 'Installed executable version differed from the requested version.' }
  Test-Registration $Directory $Version
}

function Uninstall-Codeyard([string]$Directory) {
  $uninstaller = Join-Path $Directory 'unins000.exe'
  if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
    if ($verifySignatures) {
      $item = Get-Item -LiteralPath $uninstaller -Force
      if (-not $verifiedUninstaller -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -or
          (Get-FileHash -LiteralPath $uninstaller -Algorithm SHA256).Hash -cne $verifiedUninstaller) {
        throw 'The generated uninstaller was not verified after installation. Cleanup requires a fresh disposable runner.'
      }
    }
    $remove = Start-Process -FilePath $uninstaller -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait -PassThru
    if ($remove.ExitCode -ne 0) { throw "Codeyard uninstall failed (exit code $($remove.ExitCode))." }
  }
  if (Test-Path -LiteralPath $userRegistration) { throw 'The disposable per-user Codeyard registration survived uninstall.' }
  if (Test-Path -LiteralPath $Directory) {
    $root = Get-Item -LiteralPath $Directory -Force
    if (-not $root.PSIsContainer -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
      throw 'Unexpected Windows installation directory after uninstall.'
    }
    $remaining = @(Get-ChildItem -LiteralPath $Directory -Force | Where-Object { $_.Name -in $payloadNames -or $ConPtyFiles.Contains($_.Name) })
    if ($remaining.Count -ne 0) {
      throw "Codeyard uninstall left product payloads: $($remaining.Name -join ', ')."
    }
  }
}

function Test-Package([string]$Directory) {
  $extensionHost = Get-Item -LiteralPath (Join-Path $Directory 'codeyard-exthost.exe')
  if ($extensionHost.PSIsContainer -or $extensionHost.Length -eq 0) {
    throw "The Codeyard extension host is missing or invalid in $Directory"
  }
  Assert-WindowsConPty $Directory
}

$previous = Join-Path $env:RUNNER_TEMP ("pinned-previous-" + [Guid]::NewGuid().ToString('N') + '.exe')
try {
  $uri = "https://github.com/doancan/codeyard/releases/download/v$PreviousVersion/Codeyard-$PreviousVersion-windows-x64-setup.exe"
  Invoke-WebRequest -Uri $uri -OutFile $previous -TimeoutSec 120 -MaximumRedirection 5
  if ((Get-FileHash -LiteralPath $previous -Algorithm SHA256).Hash -ine $PreviousSha256) {
    throw 'Previous Windows installer digest did not match its pinned SHA-256.'
  }
  $previousIsNative = Test-WindowsNativeSetupPin $PreviousVersion $PreviousSha256 $verifySignatures

  $portable = Join-Path $scratch 'portable'
  Expand-Archive -LiteralPath $Archive -DestinationPath $portable
  $folders = @(Get-ChildItem -LiteralPath $portable -Directory)
  if ($folders.Count -ne 1) { throw 'Expected a single portable Codeyard directory' }
  if ($verifySignatures) {
    $entries = @(Get-ChildItem -LiteralPath $portable -Force)
    if ($entries.Count -ne 1) { throw 'Unexpected entries beside the portable Codeyard directory.' }
    $portableHashes = Get-SignedPayloadHashes $folders[0].FullName
  }
  $candidateVersion = Get-AppVersion $folders[0].FullName
  if ([semver]$PreviousVersion -ge [semver]$candidateVersion) {
    throw 'A Windows upgrade probe requires an older published application version.'
  }
  Test-Package $folders[0].FullName

  if ($verifySignatures -and $env:RUNNER_ENVIRONMENT -ceq 'github-hosted') {
    . (Join-Path $PSScriptRoot 'test-windows-standard-user-setup.ps1')
    $lowerHashes = @{}
    foreach ($name in $portableHashes.Keys) { $lowerHashes[$name] = $portableHashes[$name].ToLowerInvariant() }
    $null = Test-WindowsStandardUserSetup -Installer $Installer -InstallerSha256 $installerSha256 `
      -ExpectedPublisher $ExpectedPublisher -ApplicationVersion $candidateVersion -PayloadSha256 $lowerHashes
  }
  Install-Codeyard $Installer $installed $candidateVersion -Candidate
  Test-Package $installed
  Uninstall-Codeyard $installed

  $installed = Join-Path $scratch 'in-place upgrade'
  Install-Codeyard $previous $installed $PreviousVersion -ExpectNativePredecessor:$previousIsNative
  $sentinel = Join-Path $installed 'upgrade-marker.txt'
  [System.IO.File]::WriteAllText($sentinel, 'Existing installation')
  Install-Codeyard $Installer $installed $candidateVersion -Candidate
  if ((Get-Content -LiteralPath $sentinel -Raw) -cne 'Existing installation') {
    throw 'In-place upgrade changed a file it does not own in the existing installation.'
  }
  Test-Package $installed
  Write-Host "Verified in-place per-user Codeyard upgrade $PreviousVersion -> $candidateVersion."
} finally {
  try {
    if (-not $verifySignatures -or $verifiedUninstaller) { Uninstall-Codeyard $installed }
  } finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force
    if (Test-Path -LiteralPath $previous) { Remove-Item -LiteralPath $previous -Force }
  }
}
