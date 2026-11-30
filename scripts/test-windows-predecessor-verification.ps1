#Requires -Version 7.2
# Invoke the production install function with local files and mocked Windows operations.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'windows-release-predecessor.ps1')
. (Join-Path $PSScriptRoot 'windows-package-version.ps1')

foreach ($version in @('0.0.0', '0.13.4', '0.13.4-preview.1', '0.13.4+build.01', '0.13.4-preview.1+build.01', '2147483647.0.0-0+0001')) {
    $name = "Codeyard-$version-windows-x64"
    if (-not (Test-WindowsPackageVersion $version) -or (Get-WindowsPackageVersionFromName $name) -cne $version -or
        (Get-WindowsPackageVersionFromName "$name-setup.exe" -Setup) -cne $version) {
        throw "A valid version did not round-trip through Windows package naming: $version"
    }
}
foreach ($version in @('', '0.13', '00.13.4', '2147483648.0.0', '0.13.4-preview.01', '0.13.4-', '0.13.4+build..01', '0.13.4+build+extra', '0.13.4/other', "0.13.4`n")) {
    $name = "Codeyard-$version-windows-x64"
    if ((Test-WindowsPackageVersion $version) -or (Get-WindowsPackageVersionFromName $name) -or
        (Get-WindowsPackageVersionFromName "$name-setup.exe" -Setup)) {
        throw 'Windows package naming accepted an invalid version.'
    }
}
if ((Get-WindowsPackageVersionFromName 'codeyard-0.13.4-windows-x64') -or
    (Get-WindowsPackageVersionFromName 'Codeyard-0.13.4-windows-x64-setup.EXE' -Setup)) {
    throw 'Windows package naming accepted a different package title.'
}

$tokens = $null
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile(
    (Join-Path $PSScriptRoot 'verify-windows-database-package.ps1'), [ref]$tokens, [ref]$errors)
if ($errors.Count) { throw ($errors | Out-String) }
foreach ($name in @('Install-Codeyard', 'Uninstall-Codeyard')) {
    $definition = $ast.Find({
        param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq $name
    }, $true)
    if (-not $definition) { throw "Missing production function $name." }
    . ([scriptblock]::Create($definition.Extent.Text))
}

function Assert-Refused([scriptblock]$Action, [string]$Message) {
    try { $null = & $Action } catch {
        if ($_.Exception.Message -notlike "*$Message*") { throw }
        return
    }
    throw "Expected refusal matching $Message."
}

$legacy = 'fc1fd1a99c7b205685bae4dd78b73ce9e332b82d06e6741d031733ef8aed5eb7'
if (Test-WindowsNativeSetupPin '0.13.2' $legacy $true) { throw 'The pinned historical Setup should be classified as legacy.' }
Assert-Refused { Test-WindowsNativeSetupPin '0.13.1' $legacy $true } 'exact published legacy'
Assert-Refused { Test-WindowsNativeSetupPin '0.13.2' ('a' * 64) $true } 'exact published legacy'
Assert-Refused { Test-WindowsNativeSetupPin '0.13.3' ('a' * 64) $false } 'Verify the publisher'
if (-not (Test-WindowsNativeSetupPin '0.13.3' ('a' * 64) $true)) { throw 'The native pin should require a signature.' }

$verifySignatures = $true
$ExpectedPublisher = 'CN=Codeyard test publisher'
$events = [Collections.Generic.List[string]]::new()
function Assert-WindowsAuthenticode([string]$Path, [string]$ExpectedPublisher) {
    $events.Add("signature:$([IO.Path]::GetFileName($Path))")
    if ($badPublisher) { throw 'Unexpected publisher.' }
}
function Start-Process([string]$FilePath, [string[]]$ArgumentList, [switch]$Wait, [switch]$PassThru) {
    $events.Add('launch')
    return @{ExitCode=0}
}
function Get-AppVersion([string]$Path) { $events.Add('app'); return $previousVersion }
function Test-Registration([string]$Path, [string]$Version) {}
function Get-SignedPayloadHashes([string]$Directory, [switch]$Installed) {
    return @{ 'Codeyard.exe' = 'different installed digest' }
}

$temporary = [IO.Directory]::CreateTempSubdirectory('codeyard-predecessor-test-')
try {
    $setup = Join-Path $temporary.FullName 'setup.exe'
    $destination = [IO.Directory]::CreateDirectory((Join-Path $temporary.FullName 'installed')).FullName
    foreach ($path in @($setup, (Join-Path $destination 'unins000.exe'), (Join-Path $destination 'Codeyard.exe'))) {
        [IO.File]::WriteAllText($path, 'fixture bytes')
    }
    $PreviousSha256 = (Get-FileHash -LiteralPath $setup).Hash
    $previousVersion = '0.13.3'
    $badPublisher = $true
    Assert-Refused { Install-Codeyard $setup $destination $previousVersion -ExpectNativePredecessor } 'Unexpected publisher'
    if (($events -join '|') -cne 'signature:setup.exe') { throw 'Unverified Setup reached launch.' }

    $events.Clear()
    $badPublisher = $false
    Assert-Refused { Install-Codeyard $setup $destination $previousVersion -ExpectNativePredecessor } 'expected native companion inventory'
    if (($events -join '|') -cne 'signature:setup.exe|launch') { throw 'Incomplete native predecessor reached app execution.' }

    $events.Clear()
    [IO.File]::WriteAllText((Join-Path $destination 'codeyard-database-driver.exe'), 'fixture companion')
    $payload = Install-Codeyard $setup $destination $previousVersion -ExpectNativePredecessor
    if ($payload.Count -ne 2 -or ($events -join '|') -cne 'signature:setup.exe|launch|signature:Codeyard.exe|signature:codeyard-database-driver.exe|app') {
        throw 'Native predecessor launch order changed.'
    }

    $events.Clear()
    $previousVersion = '0.13.2'
    Assert-Refused { Install-Codeyard $setup $destination $previousVersion } 'expected native companion inventory'
    if (($events -join '|') -cne 'launch') { throw 'Legacy predecessor unexpectedly contained a companion.' }
    $events.Clear()
    [IO.File]::Delete((Join-Path $destination 'codeyard-database-driver.exe'))
    $null = Install-Codeyard $setup $destination $previousVersion
    if (($events -join '|') -cne 'launch|app') { throw 'Pinned legacy Setup should still launch.' }

    $events.Clear()
    [IO.File]::AppendAllText($setup, 'changed after the initial check')
    Assert-Refused { Install-Codeyard $setup $destination $previousVersion } 'digest changed before launch'
    if ($events.Count) { throw 'Setup with a changed digest reached launch.' }

    $installerSha256 = $PreviousSha256
    $predecessorUninstallerHash = $verifiedUninstaller
    Assert-Refused { Install-Codeyard $setup $destination '0.13.4' -Candidate } 'Candidate Windows installer digest changed before launch'
    if ($events.Count -or -not $predecessorUninstallerHash -or $verifiedUninstaller -cne $predecessorUninstallerHash) {
        throw 'Rejected candidate Setup reached launch or lost the verified predecessor cleanup path.'
    }
    [IO.File]::WriteAllText($setup, 'fixture bytes')
    $portableHashes = @{ 'Codeyard.exe' = 'expected portable digest' }
    $uninstaller = Join-Path $destination 'unins000.exe'
    $expectedUninstallHash = (Get-FileHash -LiteralPath $uninstaller -Algorithm SHA256).Hash
    Assert-Refused { Install-Codeyard $setup $destination '0.13.4' -Candidate } 'differs from the signed portable payload'
    if ($verifiedUninstaller -cne $expectedUninstallHash -or ($events -join '|') -cne 'signature:setup.exe|launch') {
        throw 'Setup payload failure lost the verified cleanup path or executed the installed app.'
    }
    $events.Clear()
    $userRegistration = Join-Path $temporary.FullName 'removed-registration'
    $payloadNames = @()
    Uninstall-Codeyard $destination
    if (($events -join '|') -cne 'launch') { throw 'Verified cleanup did not run after the Setup payload mismatch.' }
    $events.Clear()
    [IO.File]::AppendAllText($uninstaller, 'replacement')
    Assert-Refused { Uninstall-Codeyard $destination } 'generated uninstaller was not verified'
    if ($events.Count) { throw 'A changed uninstaller reached launch.' }
    'Windows predecessor verification passed.'
} finally {
    $temporary.Delete($true)
}
