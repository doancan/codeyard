#Requires -Version 7.2
[CmdletBinding()]
param(
    [switch]$WindowsAcl,
    [string]$HelperPath,
    [string]$ExpectedPublisher
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

if (($HelperPath -or $ExpectedPublisher) -and -not $WindowsAcl) {
    throw 'Helper verification requires -WindowsAcl.'
}
if ($ExpectedPublisher -and -not $HelperPath) {
    throw 'Signed verification requires -HelperPath and -ExpectedPublisher.'
}
if ($HelperPath -and -not [System.IO.Path]::IsPathFullyQualified($HelperPath)) {
    throw '-HelperPath requires an absolute path to the CI candidate.'
}

# Exercise the actual operator implementation with a disposable substitute for
# ProgramData. Evaluating only its function definitions cannot run its entry point
# or resolve the real ProgramData installation destination.
$installer = Join-Path $PSScriptRoot 'install-windows-database-audit-enrollment.ps1'
$tokens = $null
$errors = $null
$syntax = [System.Management.Automation.Language.Parser]::ParseFile($installer, [ref]$tokens, [ref]$errors)
if ($errors) { throw 'Could not parse the production enrollment script.' }
foreach ($statement in $syntax.EndBlock.Statements) {
    if ($statement -is [System.Management.Automation.Language.FunctionDefinitionAst]) {
        . ([scriptblock]::Create($statement.Extent.Text))
    }
}
. (Join-Path $PSScriptRoot 'verify-windows-authenticode.ps1')
foreach ($function in @('Read-DatabaseWritePolicyBytes', 'Publish-DatabaseWritePolicy', 'Invoke-DatabaseWritePolicyValidation')) {
    [void](Get-Command -Name $function -CommandType Function -ErrorAction Stop)
}

function Assert-PolicyFailure([scriptblock]$Action, [string]$Expected) {
    try {
        & $Action | Out-Null
    } catch {
        if ($Expected -and -not $_.Exception.Message.Contains($Expected)) { throw }
        return
    }
    throw 'The unsafe policy operation unexpectedly succeeded.'
}

function Assert-PolicyDigest([string]$Path, [string]$Digest) {
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() -cne $Digest) {
        throw 'The exact policy bytes did not match the expected SHA-256.'
    }
}

function New-ProtectedDirectory([string]$Path) {
    $security = [System.Security.AccessControl.DirectorySecurity]::new()
    $security.SetSecurityDescriptorSddlForm('O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)')
    [void][System.IO.FileSystemAclExtensions]::CreateDirectory($security, $Path)
}

function Set-PolicyFileAcl([string]$Path, [bool]$WritableByUsers) {
    $access = if ($WritableByUsers) { 'FW' } else { '0x1200a9' }
    $security = [System.Security.AccessControl.FileSecurity]::new()
    $security.SetSecurityDescriptorSddlForm("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;$access;;;BU)")
    [System.IO.FileSystemAclExtensions]::SetAccessControl([System.IO.FileInfo]::new($Path), $security)
}

$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ('codeyard-write-policy-' + [guid]::NewGuid().ToString('N'))
[void][System.IO.Directory]::CreateDirectory($scratch)
try {
    $first = Join-Path $scratch 'policy.json'
    $second = Join-Path $scratch 'replacement.json'
    $invalid = Join-Path $scratch 'invalid.json'
    $firstJson = '{"version":2,"allowed_write_environments":["staging"],"endpoints":[{"engine":"postgres","host":"staging.example.test","port":5432,"database":"fixture","ssh_bastion":"CI.Bastion_1","environment":"staging"}]}'
    [System.IO.File]::WriteAllText($first, $firstJson + "`r`n")
    [System.IO.File]::WriteAllText($second, '{"version":1,"allowed_write_environments":[]}')
    $original = Read-DatabaseWritePolicyBytes $first
    $replacement = Read-DatabaseWritePolicyBytes $second
    Assert-PolicyDigest $first $original.Digest
    Assert-PolicyDigest $second $replacement.Digest
    $fixturePublisher = 'CN=Codeyard Disposable Fixture, O=Codeyard'
    Push-Location -LiteralPath $scratch
    try {
        Assert-PolicyFailure { Read-DatabaseWritePolicyBytes 'policy.json' } 'absolute policy JSON file path'
        Assert-PolicyFailure { & $installer -Policy -ValidateOnly -InputPath 'policy.json' -ExpectedPublisher $fixturePublisher } 'absolute policy JSON file path'
        Assert-PolicyFailure { Invoke-DatabaseWritePolicyValidation 'scratch-ProgramData' $original $fixturePublisher } 'absolute local Windows directory'
    } finally {
        Pop-Location
    }
    Assert-PolicyFailure { & $installer -Policy -ValidateOnly -InputPath $first } '-Policy requires -ExpectedPublisher'
    Assert-PolicyFailure { Read-DatabaseWritePolicyBytes $scratch }
    [System.IO.File]::WriteAllBytes($invalid, [byte[]]::new(16385))
    Assert-PolicyFailure { Read-DatabaseWritePolicyBytes $invalid } 'between 1 byte and 16 KiB'
    Remove-Item -LiteralPath $invalid
    Write-Output 'Policy input size, exact bytes and argument checks passed.'

    if ($WindowsAcl) {
        if (-not $IsWindows) { throw '-WindowsAcl requires Windows PowerShell 7.2 or later.' }
        $principal = [System.Security.Principal.WindowsPrincipal]::new([System.Security.Principal.WindowsIdentity]::GetCurrent())
        if (-not $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)) {
            throw '-WindowsAcl requires an elevated Windows runner.'
        }

        $fakeParent = Join-Path $scratch 'scratch-ProgramData'
        New-ProtectedDirectory $fakeParent
        $directory = Join-Path $fakeParent 'Codeyard'
        $installed = Join-Path $directory 'database-policy.json'
        $tools = Join-Path $directory 'AdminTools'
        $helper = Join-Path $tools 'codeyard-database-driver.exe'
        $wrongDigest = '0' * 64
        $testPublisher = if ($ExpectedPublisher) { $ExpectedPublisher } else { $fixturePublisher }
        Assert-PolicyFailure { Invoke-DatabaseWritePolicyValidation $fakeParent $original $testPublisher }
        Assert-PolicyFailure { Publish-DatabaseWritePolicy $fakeParent $original $wrongDigest } 'does not match the expected SHA-256'
        if (Test-Path -LiteralPath $installed) { throw 'A replacement digest must never create a missing policy.' }

        if ((Publish-DatabaseWritePolicy $fakeParent $original $null) -cne 'installed') { throw 'Initial policy publication failed.' }
        Assert-PolicyDigest $installed $original.Digest
        if ((Publish-DatabaseWritePolicy $fakeParent $original $null) -cne 'unchanged') { throw 'Identical input must be idempotent.' }
        $heldLock = Open-DatabaseAuditEnrollmentLock $directory
        try {
            Assert-PolicyFailure { Publish-DatabaseWritePolicy $fakeParent $replacement $original.Digest } 'protected lock could not be opened'
        } finally {
            $heldLock.Dispose()
        }
        Assert-PolicyFailure { Publish-DatabaseWritePolicy $fakeParent $replacement $null } 'A policy already exists'
        Assert-PolicyFailure { Publish-DatabaseWritePolicy $fakeParent $replacement $wrongDigest } 'does not match the expected SHA-256'
        Assert-PolicyDigest $installed $original.Digest

        New-ProtectedDirectory $tools
        if ($HelperPath) {
            [System.IO.File]::Copy($HelperPath, $helper, $false)
            $candidateDigest = (Get-FileHash -LiteralPath $HelperPath -Algorithm SHA256).Hash.ToLowerInvariant()
            Assert-PolicyDigest $helper $candidateDigest
        } else {
            [System.IO.File]::WriteAllText($helper, 'not a signed helper')
        }
        Set-PolicyFileAcl $helper $true
        Assert-PolicyFailure { Invoke-DatabaseWritePolicyValidation $fakeParent $original $testPublisher } 'untrusted write ACE'
        Set-PolicyFileAcl $helper $false
        if ($ExpectedPublisher) {
            Assert-PolicyFailure { Invoke-DatabaseWritePolicyValidation $fakeParent $original 'CN=Unrelated Publisher, O=Codeyard Fixture' } 'unexpected publisher'
            Invoke-DatabaseWritePolicyValidation $fakeParent $original $ExpectedPublisher
            foreach ($badJson in @(
                '["staging"]',
                '[2,["staging"],[]]',
                '{"version":1,"version":1,"allowed_write_environments":[]}',
                '{"version":1,"allowed_write_environments":[{"staging":null}]}'
            )) {
                [System.IO.File]::WriteAllText($invalid, $badJson)
                $badPolicy = Read-DatabaseWritePolicyBytes $invalid
                Assert-PolicyFailure { Invoke-DatabaseWritePolicyValidation $fakeParent $badPolicy $ExpectedPublisher } 'rejected the policy JSON'
            }
            Invoke-DatabaseWritePolicyValidation $fakeParent $replacement $ExpectedPublisher
            Write-Output 'Authenticode, fixed helper and exact policy validation checks passed.'
        } else {
            Assert-PolicyFailure { Invoke-DatabaseWritePolicyValidation $fakeParent $original $testPublisher }
        }
        Assert-PolicyDigest $installed $original.Digest

        # A trusted file behind a substituted AdminTools directory still
        # cannot become the fixed validator. Junctions require no symlink grant.
        $toolTarget = Join-Path $directory 'OtherTools'
        [System.IO.Directory]::Move($tools, $toolTarget)
        [void](New-Item -ItemType Junction -Path $tools -Target $toolTarget)
        try {
            Assert-PolicyFailure { Invoke-DatabaseWritePolicyValidation $fakeParent $original $testPublisher } 'without a reparse point'
        } finally {
            [System.IO.Directory]::Delete($tools)
            [System.IO.Directory]::Move($toolTarget, $tools)
        }
        if ((Publish-DatabaseWritePolicy $fakeParent $replacement $original.Digest) -cne 'installed') {
            throw 'The approved SHA-256 replacement failed.'
        }
        Assert-PolicyDigest $installed $replacement.Digest
        Assert-PolicyFailure { Publish-DatabaseWritePolicy $fakeParent $original $original.Digest } 'does not match the expected SHA-256'
        Assert-PolicyDigest $installed $replacement.Digest
        $publishedNames = @(Get-ChildItem -LiteralPath $directory -Force | Select-Object -ExpandProperty Name)
        if ($publishedNames.Count -ne 3 -or '.database-audit-delivery.lock' -notin $publishedNames) {
            throw 'The protected installation lock is missing or staging files leaked.'
        }
        Set-PolicyFileAcl $installed $true
        Assert-PolicyFailure { Publish-DatabaseWritePolicy $fakeParent $original $replacement.Digest } 'untrusted write ACE'
        Assert-PolicyDigest $installed $replacement.Digest
        Write-Output 'Disposable Windows policy ACL, fixed path, no-clobber and SHA-256 compare-and-swap checks passed.'
    }
} finally {
    [System.IO.Directory]::Delete($scratch, $true)
}
