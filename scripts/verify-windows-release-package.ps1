# Exercise the released Windows ZIP, clean installer and in-place upgrade.
param(
  [string]$ExpectedPublisher,
  [string]$SchedulerTestExecutable,
  [string]$AuditReceiverExecutable,
  [string]$VerificationReport,
  [string]$PreviousVersion,
  [string]$PreviousSha256
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'windows-release-predecessor.ps1')
. (Join-Path $PSScriptRoot 'windows-package-version.ps1')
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
# The built-in historical installers predate the native Database Manager.
if ($PSBoundParameters.ContainsKey('PreviousVersion') -or $PSBoundParameters.ContainsKey('PreviousSha256')) {
  if (-not $verifySignatures -or $PreviousVersion -cnotmatch '^\d+\.\d+\.\d+$' -or
      $PreviousSha256 -cnotmatch '^[0-9a-f]{64}$' -or [semver]$PreviousVersion -le [semver]'0.13.2' -or
      [semver]$PreviousVersion -ge $candidateVersion) {
    throw 'Supply both the pinned SHA-256 and a strictly older published native version with signed verification.'
  }
  $previousHash = $PreviousSha256
} elseif ($candidateVersion -gt [semver]'0.13.2') {
  $previousVersion = '0.13.2'
  $previousHash = Get-WindowsLegacySetupSha256 $previousVersion
} elseif ($candidateVersion -gt [semver]'0.13.1') {
  $previousVersion = '0.13.1'
  $previousHash = Get-WindowsLegacySetupSha256 $previousVersion
} else {
  throw 'no pinned Windows installer predates the candidate'
}
$previousName = "Codeyard-$previousVersion-windows-x64-setup.exe"
$previous = Join-Path $env:RUNNER_TEMP ("pinned-previous-" + [Guid]::NewGuid().ToString('N') + '.exe')
try {
  $uri = "https://github.com/doancan/codeyard/releases/download/v$previousVersion/$previousName"
  Invoke-WebRequest -Uri $uri -OutFile $previous -TimeoutSec 120 -MaximumRedirection 5
  $probe = @{
    Archive = $zip.FullName
    Installer = $setup.FullName
    PreviousInstaller = $previous
    PreviousVersion = $previousVersion
    PreviousSha256 = $previousHash
  }
  if ($verifySignatures) { $probe.ExpectedPublisher = $ExpectedPublisher }
  if ($SchedulerTestExecutable) { $probe.SchedulerTestExecutable = $SchedulerTestExecutable }
  if ($AuditReceiverExecutable) { $probe.AuditReceiverExecutable = $AuditReceiverExecutable }
  if ($VerificationReport) { $probe.VerificationReport = $VerificationReport }
  ./scripts/verify-windows-database-package.ps1 @probe
} finally {
  if (Test-Path -LiteralPath $previous) { Remove-Item -LiteralPath $previous -Force }
}
