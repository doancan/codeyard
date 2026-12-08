param(
    [Parameter(Mandatory)][string]$App,
    [Parameter(Mandatory)][string]$ExpectedAppSha256,
    [Parameter(Mandatory)][string]$Driver,
    [Parameter(Mandatory)][string]$ExpectedPublisher,
    [Parameter(Mandatory)][string]$ExpectedDriverSha256,
    [Parameter(Mandatory)][string]$SeedTest,
    [Parameter(Mandatory)][string]$ExpectedSeedTestSha256,
    [Parameter(Mandatory)][string]$Scratch
)

$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') { exit 2 }
. (Join-Path $PSScriptRoot 'test-windows-machine-database-install.ps1')
. (Join-Path $PSScriptRoot 'test-windows-audit-credential.ps1')
. (Join-Path $PSScriptRoot 'test-windows-machine-database-standard-user.ps1')

function Write-Reply($Reply) {
    [Console]::Out.WriteLine(($Reply | ConvertTo-Json -Compress))
    [Console]::Out.Flush()
}

function Use-PublicDocument($Document, [scriptblock]$Operation, [switch]$RecordDigest) {
    if ($Document -isnot [System.Collections.IDictionary]) { throw 'The fixture needs a public JSON object.' }
    $path = Join-Path $Scratch ('public-document-' + [Guid]::NewGuid().ToString('N') + '.json')
    $stream = [IO.File]::Open($path, [IO.FileMode]::CreateNew)
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes(($Document | ConvertTo-Json -Depth 16 -Compress))
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Dispose()
        $status = & $Operation $path
        $reply = [ordered]@{status = $status}
        if ($RecordDigest -and $status -ceq 'installed') {
            $reply.sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
        }
        return $reply
    } finally {
        $stream.Dispose()
        [IO.File]::Delete($path)
    }
}

function Invoke-StandardUserProbe($Machine, $Request) {
    if (-not $Machine.Policy -or -not $Machine.Enrollment -or
        $ExpectedAppSha256 -cnotmatch '\A[0-9a-f]{64}\z' -or
        $ExpectedDriverSha256 -cnotmatch '\A[0-9a-f]{64}\z' -or
        $ExpectedSeedTestSha256 -cnotmatch '\A[0-9a-f]{64}\z' -or
        $Request.reference -cnotmatch '\A[0-9a-f]{32}\z' -or
        $Request.account -cnotmatch '\A[0-9a-f]{32}\z' -or
        $Request.token -cnotmatch '\A[0-9a-f]{64}\z' -or
        ($Request.backup_port -isnot [long] -and $Request.backup_port -isnot [int]) -or
        $Request.backup_port -lt 1024 -or $Request.backup_port -gt 65535 -or
        $Request.backup_ca_pem -isnot [string] -or $Request.backup_ca_pem.Length -gt 16384 -or
        $Request.backup_ca_pem -cnotmatch '\A-----BEGIN CERTIFICATE-----\r?\n(?:[A-Za-z0-9+/=]{1,76}\r?\n)+-----END CERTIFICATE-----\r?\n?\z' -or
        $Request.backup_password -cnotmatch '\A[0-9a-f]{48}\z') {
        throw 'Expected a published machine fixture and a disposable credential.'
    }
    $null = Get-CodeyardStandardUserFixturePath $Scratch $true
    $published = Join-Path $Scratch 'standard-user-postgres.dump'
    if (Test-Path -LiteralPath $published) { throw 'The standard-user backup output already exists.' }
    $user = New-CodeyardStandardUserFixture
    $stage = Join-Path $Machine.Path ('ReleaseProbe-' + [Guid]::NewGuid().ToString('N'))
    $stageHandle = $null
    $stageId = $null
    $files = [Collections.Generic.List[string]]::new()
    $handoff = Join-Path $stage 'backup-result.dump'
    $handoffId = $null
    try {
        [Codeyard.Test.MachineFiles]::ReserveDirectory($stage)
        $stageHandle = [Codeyard.Test.MachineFiles]::Open($stage, $true, $false)
        $stageId = [Codeyard.Test.MachineFiles]::Identity($stageHandle)
        Assert-WindowsMachineDatabaseAcl $stage

        $publicAcl = [System.Security.AccessControl.FileSecurity]::new()
        $publicAcl.SetSecurityDescriptorSddlForm('O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200a9;;;BU)')
        $probeName = 'test-windows-machine-database-user-probe.ps1'
        $credentialName = 'test-windows-audit-credential.ps1'
        $copies = @(
            @{Source = $App; Name = 'Codeyard.exe'; Limit = 512MB; Digest = $ExpectedAppSha256}
            @{Source = $Driver; Name = 'codeyard-database-driver.exe'; Limit = 128MB; Digest = $ExpectedDriverSha256}
            @{Source = $SeedTest; Name = 'seed-test.exe'; Limit = 512MB; Digest = $ExpectedSeedTestSha256}
            @{Source = (Join-Path $PSScriptRoot $probeName); Name = $probeName; Limit = 64KB}
            @{Source = (Join-Path $PSScriptRoot $credentialName); Name = $credentialName; Limit = 64KB}
        )
        foreach ($copy in $copies) {
            $path = Join-Path $stage $copy.Name
            $source = Open-WindowsMachineDatabaseInput $copy.Source
            try {
                $output = [IO.FileSystemAclExtensions]::Create([IO.FileInfo]::new($path), [IO.FileMode]::CreateNew,
                    [System.Security.AccessControl.FileSystemRights]::WriteData, [IO.FileShare]::None, 4096, [IO.FileOptions]::None, $publicAcl)
                $files.Add($path)
                try {
                    $digest = [Codeyard.Test.MachineFiles]::Digest($source, $copy.Limit, $output)
                    if ($copy.Digest -and $copy.Digest -cne $digest) { throw 'The staged payload differs from the signed installation.' }
                    $output.Flush($true)
                } finally { $output.Dispose() }
                $null = Get-WindowsMachineDatabaseFile $path $copy.Limit $digest
            } finally { $source.Dispose() }
        }

        $manifest = Join-Path $stage 'fixture.json'
        $privateAcl = [System.Security.AccessControl.FileSecurity]::new()
        $privateAcl.SetSecurityDescriptorSddlForm("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x120089;;;$($user.Sid))")
        $document = [ordered]@{
            sid = [string]$user.Sid; app_sha256 = $ExpectedAppSha256; driver_sha256 = $ExpectedDriverSha256
            reference = $Request.reference; account = $Request.account; token = $Request.token
            seed_sha256 = $ExpectedSeedTestSha256; backup_port = [string]$Request.backup_port
            backup_ca_pem = $Request.backup_ca_pem; backup_password = $Request.backup_password
        }
        $output = [IO.FileSystemAclExtensions]::Create([IO.FileInfo]::new($manifest), [IO.FileMode]::CreateNew,
            [System.Security.AccessControl.FileSystemRights]::WriteData, [IO.FileShare]::None, 4096, [IO.FileOptions]::None, $privateAcl)
        $files.Add($manifest)
        try {
            $bytes = [Text.Encoding]::UTF8.GetBytes(($document | ConvertTo-Json -Compress))
            $output.Write($bytes, 0, $bytes.Length)
            $output.Flush($true)
        } finally { $output.Dispose() }
        Assert-WindowsMachineDatabaseAcl $manifest
        # The user can write this pre-created data file without being able to
        # replace it, change its ACL, or write anything else in the stage.
        $handoffAcl = [System.Security.AccessControl.FileSecurity]::new()
        $handoffAcl.SetSecurityDescriptorSddlForm("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x120196;;;$($user.Sid))")
        $output = [IO.FileSystemAclExtensions]::Create([IO.FileInfo]::new($handoff), [IO.FileMode]::CreateNew,
            [System.Security.AccessControl.FileSystemRights]::WriteData, [IO.FileShare]::None, 4096, [IO.FileOptions]::None, $handoffAcl)
        try { $handoffId = [Codeyard.Test.MachineFiles]::Identity($output.SafeFileHandle) }
        finally { $output.Dispose() }

        $launch = @{
            Fixture = $user; Executable = (Get-Process -Id $PID).Path
            Script = (Join-Path $stage $probeName); Manifest = $manifest; WorkingDirectory = $stage
        }
        $process = Start-CodeyardStandardUserFixtureProcess @launch
        if (-not $process.WaitForExit(105000)) {
            $process.Kill($true)
            $null = $process.WaitForExit(10000)
            throw 'The standard-user fixture timed out.'
        }
        if ($process.ExitCode -ne 0) { throw 'The standard-user fixture failed.' }

        $input = Open-WindowsMachineDatabaseInput $handoff
        $buffer = [IO.MemoryStream]::new()
        try {
            if ([Codeyard.Test.MachineFiles]::Identity($input) -cne $handoffId) { throw 'The backup handoff file changed.' }
            $archiveDigest = [Codeyard.Test.MachineFiles]::Digest($input, 8MB, $buffer)
            $archive = $buffer.ToArray()
            if ($archive.Length -le 5 -or [Text.Encoding]::ASCII.GetString($archive, 0, 5) -cne 'PGDMP') {
                throw 'The standard-user backup did not publish a PostgreSQL archive.'
            }
        } finally {
            $buffer.Dispose()
            $input.Dispose()
        }

        foreach ($owned in @($Machine.Policy, $Machine.Enrollment)) {
            $unchanged = Get-WindowsMachineDatabaseFile $owned.Path $owned.Limit $owned.Digest
            if ($unchanged.Id -cne $owned.Id) { throw 'The standard-user probe changed a machine document.' }
        }
    } finally {
        try {
            if ($handoffId) {
                $handle = [Codeyard.Test.MachineFiles]::Open($handoff, $false, $true)
                try {
                    if ([Codeyard.Test.MachineFiles]::Identity($handle) -cne $handoffId) { throw 'Refusing to remove a changed backup handoff.' }
                    [Codeyard.Test.MachineFiles]::Delete($handle)
                } finally { $handle.Dispose() }
            }
            foreach ($path in $files) {
                Assert-WindowsMachineDatabaseAcl $path
                $handle = [Codeyard.Test.MachineFiles]::Open($path, $false, $true)
                try { [Codeyard.Test.MachineFiles]::Delete($handle) } finally { $handle.Dispose() }
            }
        } finally {
            try {
                if ($stageHandle) { $stageHandle.Dispose() }
                if ($stageId) { Remove-WindowsMachineDatabaseDirectory $stage $stageId }
            } finally { Remove-CodeyardStandardUserFixture -Fixture $user }
        }
    }
    $output = [IO.FileStream]::new($published, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try {
        $output.Write($archive, 0, $archive.Length)
        $output.Flush($true)
    } finally { $output.Dispose() }
    return [ordered]@{status = 'verified'; sha256 = $archiveDigest}
}

$fixture = $null
$result = 0
try {
    $fixture = New-WindowsMachineDatabaseFixture
    Write-Reply ([ordered]@{status = 'ready'})
    while ($null -ne ($line = [Console]::ReadLine())) {
        if ($line.Length -gt 131072) { throw 'The fixture request is too large.' }
        $request = ConvertFrom-Json -InputObject $line -AsHashtable
        $reply = switch -CaseSensitive ($request.action) {
            'install_enrollment' {
                Use-PublicDocument $request.document {
                    param($path)
                    Install-WindowsMachineAuditEnrollment -Fixture $fixture -InputPath $path
                }
            }
            'install_policy' {
                Use-PublicDocument $request.document {
                    param($path)
                    Install-WindowsMachineDatabasePolicy -Fixture $fixture -InputPath $path -DriverPath $Driver `
                        -ExpectedPublisher $ExpectedPublisher -ExpectedDriverSha256 $ExpectedDriverSha256
                } -RecordDigest
            }
            'replace_policy' {
                Use-PublicDocument $request.document {
                    param($path)
                    Set-WindowsMachineDatabasePolicy -Fixture $fixture -InputPath $path -ExpectedSha256 $request.expected_sha256
                } -RecordDigest
            }
            'add_credential' {
                [ordered]@{status = (Invoke-CodeyardAuditCredentialFixture -Action Add -Reference $request.reference -Account $request.account -Token $request.token)}
            }
            'remove_credential' {
                [ordered]@{status = (Invoke-CodeyardAuditCredentialFixture -Action Remove -Reference $request.reference -Account $request.account)}
            }
            'probe_standard_user' {
                Invoke-StandardUserProbe $fixture $request
            }
            default { throw 'Unexpected fixture action.' }
        }
        if ($reply.status -cnotin 'installed', 'rejected', 'added', 'removed', 'verified') { throw 'Unexpected fixture result.' }
        Write-Reply $reply
    }
} catch {
    [Console]::Error.WriteLine('The Windows machine fixture could not complete the requested action.')
    $result = 1
} finally {
    try { $null = Clear-CodeyardAuditCredentialFixture } catch {
        [Console]::Error.WriteLine('The Windows machine fixture could not remove its credential.')
        $result = 1
    }
    if ($null -ne $fixture) {
        try { Remove-WindowsMachineDatabaseFixture -Fixture $fixture } catch {
            [Console]::Error.WriteLine('The Windows machine fixture could not remove its owned ProgramData files.')
            $result = 1
        }
    }
}
exit $result
