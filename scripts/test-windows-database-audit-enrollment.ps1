#Requires -Version 7.2
param([switch]$WindowsAcl)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ('codeyard-audit-enrollment-' + [guid]::NewGuid().ToString('N'))
[void][System.IO.Directory]::CreateDirectory($scratch)
$managedScratch = $null
$installer = Join-Path $PSScriptRoot 'install-windows-database-audit-enrollment.ps1'
$ca = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '../crates/ext-net/testdata/ca.pem'))
$form = @{
    version = 1
    url = 'https://AUDIT.example.test.:443/'
    installation = 'ab' * 16
    credential = 'pilot-reference'
    ca_pem = $ca
}

function Write-EnrollmentFixture([string]$Path, $Fields) {
    [System.IO.File]::WriteAllText($Path, ($Fields | ConvertTo-Json -Compress))
}

function Assert-Throws([scriptblock]$Action, [string]$Expected) {
    try {
        & $Action | Out-Null
    } catch {
        if ($_.Exception.Message -notlike "*$Expected*") { throw }
        return
    }
    throw "Expected failure matching '$Expected'."
}

try {
    $file = Join-Path $scratch 'enrollment.json'
    Write-EnrollmentFixture $file $form
    $validation = . $installer -InputPath $file -ValidateOnly
    if ($validation -cne '{"version":1,"status":"valid"}') { throw 'Validation did not return the v1 public status.' }
    $valid = Read-DatabaseAuditEnrollment $file
    if ($valid.Origin -cne 'https://audit.example.test:443') { throw 'Origin normalization failed.' }
    $invalid = Join-Path $scratch 'invalid.json'
    foreach ($url in @(
        'http://audit.example.test',
        'https://user:pass@audit.example.test',
        'https://audit.example.test:0',
        'https://audit.example.test/a',
        'https://audit.example.test?secret=local',
        'https://192.0.2.1',
        'https://0xc0.0.0x2.0x1',
        'https://[2001:db8::1]',
        'https://audit..example.test',
        'https://audit.example.2',
        'https://-audit.example.test',
        'https://audit-.example.test',
        ('https://' + ('a' * 64) + '.test')
    )) {
        $bad = $form.Clone()
        $bad['url'] = $url
        Write-EnrollmentFixture $invalid $bad
        Assert-Throws { Read-DatabaseAuditEnrollment $invalid } 'collector'
    }
    $bad = $form.Clone()
    $bad['token'] = 'synthetic-secret'
    Write-EnrollmentFixture $invalid $bad
    Assert-Throws { Read-DatabaseAuditEnrollment $invalid } 'unknown or invalid field'
    [System.IO.File]::WriteAllText($invalid, ('{"version":1,' + [System.IO.File]::ReadAllText($file).Substring(1)))
    Assert-Throws { Read-DatabaseAuditEnrollment $invalid } 'duplicate field'
    $bad = $form.Clone()
    $bad['ca_pem'] = $ca + "`n-----BEGIN PRIVATE KEY-----`nZmFrZQ==`n-----END PRIVATE KEY-----"
    Write-EnrollmentFixture $invalid $bad
    Assert-Throws { Read-DatabaseAuditEnrollment $invalid } 'public PEM'
    [System.IO.File]::WriteAllBytes($invalid, [byte[]]::new(65537))
    Assert-Throws { Read-DatabaseAuditEnrollment $invalid } '65536 bytes'
    [System.IO.File]::WriteAllBytes($invalid, [byte[]]@(0xff, 0xfe))
    Assert-Throws { Read-DatabaseAuditEnrollment $invalid } 'UTF-8 JSON'

    $other = $form.Clone()
    $other['url'] = 'https://audit.example.test'
    $other['credential'] = 'rotated-reference'
    $other['ca_pem'] = $ca + "`n" + [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot '../crates/ext-net/testdata/leaf.pem'))
    $replacement = Join-Path $scratch 'replacement.json'
    Write-EnrollmentFixture $replacement $other
    $same = Read-DatabaseAuditEnrollment $replacement
    Assert-SameDatabaseAuditBinding $valid $same
    $other['installation'] = 'ba' * 16
    Write-EnrollmentFixture $invalid $other
    $invalidBinding = Read-DatabaseAuditEnrollment $invalid
    Assert-Throws { Assert-SameDatabaseAuditBinding $valid $invalidBinding } 'preserve the collector origin and installation'
    $other['installation'] = $form['installation']
    $other['url'] = 'https://audit.example.test:8443'
    Write-EnrollmentFixture $invalid $other
    $invalidBinding = Read-DatabaseAuditEnrollment $invalid
    Assert-Throws { Assert-SameDatabaseAuditBinding $valid $invalidBinding } 'preserve the collector origin and installation'
    Write-Output 'Public enrollment validation and replacement binding checks passed.'

    if ($WindowsAcl) {
        if (-not $IsWindows) { throw '-WindowsAcl requires elevated Windows PowerShell.' }
        $principal = [System.Security.Principal.WindowsPrincipal]::new([System.Security.Principal.WindowsIdentity]::GetCurrent())
        if (-not $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)) {
            throw '-WindowsAcl requires an elevated Windows shell.'
        }
        $programData = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)
        Assert-DatabaseAuditWindowsAcl $programData $true $true
        $fakeParent = Join-Path $programData ('codeyard-audit-enrollment-test-' + [guid]::NewGuid().ToString('N'))
        $parentSecurity = [System.Security.AccessControl.DirectorySecurity]::new()
        $parentSecurity.SetSecurityDescriptorSddlForm('O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200ab;;;BU)')
        [void][System.IO.FileSystemAclExtensions]::CreateDirectory($parentSecurity, $fakeParent)
        $managedScratch = $fakeParent
        if ((Publish-DatabaseAuditEnrollment $fakeParent $valid $true) -cne 'installed') { throw 'Initial publication failed.' }
        $directory = Join-Path $fakeParent 'Codeyard'
        $installed = Join-Path $directory 'database-audit-delivery.json'
        $initial = (Get-FileHash -LiteralPath $installed).Hash
        if ($initial -cne (Get-FileHash -LiteralPath $file).Hash) { throw 'Installation changed the public metadata bytes.' }
        if ((Publish-DatabaseAuditEnrollment $fakeParent $valid $false) -cne 'unchanged') { throw 'Identical enrollment must be idempotent.' }
        $held = Open-DatabaseAuditEnrollmentLock $directory
        try {
            Assert-Throws { Publish-DatabaseAuditEnrollment $fakeParent $same $true } 'installation is in progress'
        } finally {
            $held.Dispose()
        }
        Assert-Throws { Publish-DatabaseAuditEnrollment $fakeParent $same $false } 'already exists'
        Assert-Throws { Publish-DatabaseAuditEnrollment $fakeParent $invalidBinding $true } 'preserve the collector origin and installation'
        if ((Get-FileHash -LiteralPath $installed).Hash -cne $initial) { throw 'A rejected replacement changed the installed file.' }
        if ((Publish-DatabaseAuditEnrollment $fakeParent $same $true) -cne 'installed') { throw 'Replacement failed.' }
        Assert-DatabaseAuditWindowsAcl $directory $true
        Assert-DatabaseAuditWindowsAcl $installed $false
        if ((Get-FileHash -LiteralPath $installed).Hash -cne (Get-FileHash -LiteralPath $replacement).Hash) {
            throw 'Explicit replacement did not publish the new bytes.'
        }
        $publishedNames = @(Get-ChildItem -LiteralPath $directory -Force | Select-Object -ExpandProperty Name)
        if ($publishedNames.Count -ne 2 -or '.database-audit-delivery.lock' -notin $publishedNames) {
            throw 'The protected lock is missing or staging files leaked.'
        }
        $unsafeAcl = [System.Security.AccessControl.FileSecurity]::new()
        $unsafeAcl.SetSecurityDescriptorSddlForm('O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FW;;;BU)')
        [System.IO.FileSystemAclExtensions]::SetAccessControl([System.IO.FileInfo]::new($installed), $unsafeAcl)
        Assert-Throws { Publish-DatabaseAuditEnrollment $fakeParent $valid $true } 'untrusted write ACE'
        Write-Output 'Windows scratch ACL install, rotation, no-clobber and untrusted write checks passed.'
    }
} finally {
    try {
        if ($null -ne $managedScratch) { [System.IO.Directory]::Delete($managedScratch, $true) }
    } finally {
        [System.IO.Directory]::Delete($scratch, $true)
    }
}
