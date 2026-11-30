#Requires -Version 7.2
# Runs inside the disposable standard user's own loaded Windows profile.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Manifest)

$ErrorActionPreference = 'Stop'

function Get-OrdinaryProbePath([string]$Path, [bool]$Directory) {
    if ($Path -cnotmatch '\A[A-Za-z]:\\' -or [IO.Path]::GetFullPath($Path) -cne $Path) {
        throw 'Expected an absolute local fixture path.'
    }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Expected an ordinary fixture file or directory.'
    }
    return $item.FullName
}

function Read-ProbeManifest([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        if ($stream.Length -lt 1 -or $stream.Length -gt 32768) { throw 'Invalid fixture manifest size.' }
        $utf8 = [Text.UTF8Encoding]::new($false, $true)
        $reader = [IO.StreamReader]::new($stream, $utf8, $false, 4096, $true)
        try { $document = [Text.Json.JsonDocument]::Parse($reader.ReadToEnd()) } finally { $reader.Dispose() }
        try {
            if ($document.RootElement.ValueKind -ne [Text.Json.JsonValueKind]::Object) { throw 'Invalid fixture manifest object.' }
            $fields = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
            foreach ($property in $document.RootElement.EnumerateObject()) {
                if ($property.Value.ValueKind -ne [Text.Json.JsonValueKind]::String -or
                    -not $fields.TryAdd($property.Name, $property.Value.GetString())) { throw 'Invalid fixture manifest field.' }
            }
            if ($fields.Count -ne 10 -or $fields['sid'] -cnotmatch '\AS-1-5-21-(?:[0-9]{1,10}-){3}[0-9]{1,10}\z' -or
                $fields['app_sha256'] -cnotmatch '\A[0-9a-f]{64}\z' -or $fields['driver_sha256'] -cnotmatch '\A[0-9a-f]{64}\z' -or
                $fields['reference'] -cnotmatch '\A[0-9a-f]{32}\z' -or $fields['account'] -cnotmatch '\A[0-9a-f]{32}\z' -or
                $fields['token'] -cnotmatch '\A[0-9a-f]{64}\z' -or $fields['seed_sha256'] -cnotmatch '\A[0-9a-f]{64}\z' -or
                $fields['backup_port'] -cnotmatch '\A[1-9][0-9]{3,4}\z' -or [int]$fields['backup_port'] -lt 1024 -or [int]$fields['backup_port'] -gt 65535 -or
                $fields['backup_ca_pem'].Length -gt 16384 -or $fields['backup_ca_pem'] -cnotmatch '\A-----BEGIN CERTIFICATE-----\r?\n(?:[A-Za-z0-9+/=]{1,76}\r?\n)+-----END CERTIFICATE-----\r?\n?\z' -or
                $fields['backup_password'] -cnotmatch '\A[0-9a-f]{48}\z') { throw 'Invalid fixture manifest shape.' }
            return ,$fields
        } finally { $document.Dispose() }
    } finally { $stream.Dispose() }
}

function Assert-ProbeStandardUser([string]$Sid) {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        $principal = [Security.Principal.WindowsPrincipal]::new($identity)
        $groups = @($identity.Groups | ForEach-Object Value)
        if ($identity.User.Value -cne $Sid -or $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
            'S-1-5-32-544' -in $groups -or 'S-1-5-32-545' -notin $groups) { throw 'The current token is not the expected standard user.' }
    } finally { $identity.Dispose() }
    $profile = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey("SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$Sid")
    $hive = [Microsoft.Win32.Registry]::Users.OpenSubKey($Sid)
    try {
        if (-not $profile -or -not $hive) { throw 'The standard user profile is not loaded.' }
        $expected = Get-OrdinaryProbePath ([string]$profile.GetValue('ProfileImagePath')) $true
        if ([Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile) -ine $expected -or $env:USERPROFILE -ine $expected) {
            throw 'The standard user profile does not match the effective process profile.'
        }
    } finally {
        if ($hive) { $hive.Dispose() }
        if ($profile) { $profile.Dispose() }
    }
}

function Assert-ProtectedProbeInput([string]$Path, [string]$Reader) {
    $security = Get-Acl -LiteralPath $Path
    $raw = [Security.AccessControl.RawSecurityDescriptor]::new($security.GetSecurityDescriptorBinaryForm(), 0)
    $administrators = @('S-1-5-18', 'S-1-5-32-544')
    if ($raw.Owner.Value -notin $administrators -or -not $security.AreAccessRulesProtected -or
        $null -eq $raw.DiscretionaryAcl) { throw 'Expected a protected administrator-owned fixture path.' }
    foreach ($ace in $raw.DiscretionaryAcl) {
        if ($ace.AceType -ne [Security.AccessControl.AceType]::AccessAllowed -or
            ($ace.SecurityIdentifier.Value -notin $administrators -and
             ($ace.SecurityIdentifier.Value -cne $Reader -or ($ace.AccessMask -band 0x500d0156)))) {
            throw 'The fixture input grants unexpected access.'
        }
    }
}

function Open-ProbeExecutable([string]$Path, [string]$Digest) {
    $stream = [IO.File]::OpenRead((Get-OrdinaryProbePath $Path $false))
    try {
        $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant()
        if ($hash -cne $Digest) { throw 'The staged executable differs from the verified installed payload.' }
        return $stream
    } catch {
        $stream.Dispose()
        throw
    }
}

function Invoke-ProbeExecutable([string]$Executable, [string[]]$Arguments, [string]$Directory, [string]$State,
                                [string]$Config, [int]$Timeout, [string]$SeedRoot = '') {
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    foreach ($argument in $Arguments) { $start.ArgumentList.Add($argument) }
    $start.WorkingDirectory = $Directory
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment.Clear()
    foreach ($name in @('SystemRoot', 'WINDIR', 'SystemDrive', 'USERPROFILE', 'LOCALAPPDATA', 'APPDATA', 'HOMEDRIVE', 'HOMEPATH', 'TEMP', 'TMP', 'PATH')) {
        $value = [Environment]::GetEnvironmentVariable($name)
        if ($null -ne $value) { $start.Environment[$name] = $value }
    }
    $start.Environment['LC_ALL'] = 'C'
    $start.Environment['CODEYARD_STATE_DIR'] = $State
    $start.Environment['CODEYARD_CONFIG_DIR'] = $Config
    if ($SeedRoot) { $start.Environment['CODEYARD_TEST_WINDOWS_PROFILE_UPGRADE_ROOT'] = $SeedRoot }
    $process = [Diagnostics.Process]::Start($start)
    try {
        $process.StandardInput.Close()
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($Timeout)) {
            $process.Kill($true)
            [void]$process.WaitForExit(5000)
            throw 'The fixture executable timed out.'
        }
        return @{
            ExitCode = $process.ExitCode
            Stdout = $stdout.GetAwaiter().GetResult()
            Stderr = $stderr.GetAwaiter().GetResult()
        }
    } finally { $process.Dispose() }
}

function Assert-ProbeStatus([string]$Executable, [string]$Option, [string]$Status, [int]$ExitCode,
                            [string]$Directory, [string]$State, [string]$Config) {
    $result = Invoke-ProbeExecutable $Executable @($Option) $Directory $State $Config 15000
    $expected = '{"version":1,"status":"' + $Status + '"}'
    if ($result.ExitCode -ne $ExitCode -or $result.Stdout -cnotin @("$expected`n", "$expected`r`n") -or $result.Stderr -cne '' -or
        (Test-Path -LiteralPath $State) -or (Test-Path -LiteralPath $Config)) {
        throw 'The packaged diagnostic did not return the expected redacted status with untouched local state.'
    }
}

function Read-ProbeBackupJson([string]$Path, [int]$Limit) {
    $path = Get-OrdinaryProbePath $Path $false
    if ([IO.FileInfo]::new($path).Length -gt $Limit) { throw 'Invalid backup fixture document size.' }
    return ConvertFrom-Json -InputObject ([IO.File]::ReadAllText($path, [Text.UTF8Encoding]::new($false, $true))) -AsHashtable
}

function Assert-ProbePostgresBackupDeferred([string]$App, [string]$Root, [string]$State, [string]$Config) {
    $catalog = Get-OrdinaryProbePath (Join-Path $State 'database-recovery/recovery.json') $false
    $folder = Get-OrdinaryProbePath (Join-Path $Root 'verified backups') $true
    if (@(Get-ChildItem -LiteralPath $folder -Force).Count -ne 0) { throw 'The due backup fixture is not empty.' }
    $before = (Get-FileHash -LiteralPath $catalog -Algorithm SHA256).Hash
    $path = Get-OrdinaryProbePath (Join-Path $State 'database-postgres/profiles.lock') $false
    # Permit the child to open the lock file. This byte-range lock overlaps
    # the exclusive Windows lock Rust takes on the same profile catalog.
    $lock = [IO.File]::Open($path, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete)
    try {
        $lock.Lock(0L, 1L)
        $deferred = Invoke-ProbeExecutable $App @('--run-database-backups') $Root $State $Config 15000
        if ($deferred.ExitCode -ne 0 -or $deferred.Stdout -cne '' -or $deferred.Stderr -cne '') {
            throw 'The packaged backup command did not defer the busy saved profile.'
        }
        if ((Get-FileHash -LiteralPath $catalog -Algorithm SHA256).Hash -cne $before -or
            @(Get-ChildItem -LiteralPath $folder -Force).Count -ne 0) {
            throw 'A deferred backup changed the recovery schedule, history or backup folder.'
        }
    } finally { $lock.Dispose() }
}

function Invoke-ProbePostgresBackup([string]$App, [string]$StagePath, $Fields) {
    $seedExecutable = Join-Path $StagePath 'seed-test.exe'
    Assert-ProtectedProbeInput $seedExecutable 'S-1-5-32-545'
    $seedPin = Open-ProbeExecutable $seedExecutable $Fields['seed_sha256']
    $profile = Get-OrdinaryProbePath ([Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)) $true
    $root = Join-Path $profile ('codeyard-profile-upgrade-' + [guid]::NewGuid().ToString('N'))
    if (Test-Path -LiteralPath $root) { throw 'The saved-profile fixture directory already exists.' }
    $null = [IO.Directory]::CreateDirectory($root)
    try {
        $state = Join-Path $root 'state'
        $config = Join-Path $root 'config'
        $connection = @{port = [int]$Fields['backup_port']; ca_pem = $Fields['backup_ca_pem']} | ConvertTo-Json -Compress
        [IO.File]::WriteAllText((Join-Path $root 'connection.json'), $connection)
        $selector = 'workbench::database_glue::postgres::saved::credential_recovery_tests::saved_profile_upgrade_fixture_seed'
        $seeded = Invoke-ProbeExecutable $seedExecutable @('--exact', $selector, '--ignored', '--nocapture', '--test-threads=1') $root $state $config 30000 $root
        if ($seeded.ExitCode -ne 0 -or $seeded.Stdout -cnotmatch '(?m)^test result: ok\. 1 passed; 0 failed; 0 ignored;') {
            throw 'The same-source test executable did not seed the saved profile.'
        }
        $seed = Read-ProbeBackupJson (Join-Path $root 'seed.json') 1024
        if ($seed.Count -ne 3 -or $seed.version -cne 1 -or $seed.credential_key -cnotmatch '\Acodeyard-native-postgres@[0-9a-f]{16}:[0-9a-f]{32}\z' -or
            $seed.job_id -cnotmatch '\A[0-9a-f]{32}\z') { throw 'Invalid saved profile seed receipt.' }
        $catalogPath = Join-Path $state 'database-recovery/recovery.json'
        $before = Read-ProbeBackupJson $catalogPath 16384
        if ($before.version -cne 1 -or @($before.jobs).Count -ne 1 -or @($before.runs).Count -ne 0 -or
            $before.jobs[0].id -cne $seed.job_id -or $before.jobs[0].spec.enabled -isnot [bool] -or -not $before.jobs[0].spec.enabled -or
            $before.jobs[0].spec.cadence -cne 'daily' -or $before.jobs[0].spec.source.server.engine -cne 'postgres' -or
            $before.jobs[0].next_due -le 0 -or $before.jobs[0].next_due -gt [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()) {
            throw 'The seed did not create exactly one due PostgreSQL backup job.'
        }
        $null = [IO.Directory]::CreateDirectory($config)
        [IO.File]::WriteAllText((Join-Path $config 'settings.jsonc'), '{"modules.database.enabled":true}')
        if ([Codeyard.Tests.AuditCredential]::RunPostgresProfile('Add', $seed.credential_key, $Fields['backup_password']) -cne 'added') {
            throw 'The standard user could not provision the saved profile credential.'
        }
        [void]$Fields.Remove('backup_password')
        try {
            Assert-ProbePostgresBackupDeferred $App $root $state $config
            $backup = Invoke-ProbeExecutable $App @('--run-database-backups') $root $state $config 45000
            if ($backup.ExitCode -ne 0) { throw 'The packaged standard-user backup command failed.' }
        } finally {
            if ([Codeyard.Tests.AuditCredential]::RunPostgresProfile('Remove', $seed.credential_key, $null) -cne 'removed') {
                throw 'The standard-user saved profile credential was not removed.'
            }
        }
        $after = Read-ProbeBackupJson $catalogPath 16384
        if ($after.version -cne 1 -or @($after.jobs).Count -ne 1 -or @($after.runs).Count -ne 1 -or
            $after.jobs[0].id -cne $seed.job_id -or $after.jobs[0].revision -ne ($before.jobs[0].revision + 1) -or
            $after.jobs[0].next_due -le [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()) {
            throw 'The packaged standard-user command did not advance exactly one backup job.'
        }
        $run = $after.runs[0]
        if ($run.id -cnotmatch '\A[0-9a-f]{32}\z' -or $run.job_id -cne $seed.job_id -or $run.source.server -cne 'postgres' -or
            $run.operation -cne 'backup' -or $run.outcome -cne 'succeeded' -or $run.started_at -le 0 -or
            $null -eq $run.finished_at -or $run.finished_at -lt $run.started_at) { throw 'The saved-profile run did not record a successful PostgreSQL backup.' }
        $folder = Get-OrdinaryProbePath (Join-Path $root 'verified backups') $true
        $items = @(Get-ChildItem -LiteralPath $folder -Force)
        $name = "codeyard-backup-$($seed.job_id)-$($run.id).dump"
        if ($items.Count -ne 1 -or $items[0].Name -cne $name) { throw 'The user backup did not publish exactly its recorded artifact.' }
        $archive = [IO.File]::OpenRead((Get-OrdinaryProbePath (Join-Path $folder $name) $false))
        try {
            $magic = [byte[]]::new(5)
            if ($archive.Length -le 5 -or $archive.Length -gt 8MB -or $archive.Read($magic, 0, 5) -ne 5 -or
                [Text.Encoding]::ASCII.GetString($magic) -cne 'PGDMP') { throw 'Invalid user backup archive.' }
            $archive.Position = 0
            $handoff = Get-OrdinaryProbePath (Join-Path $StagePath 'backup-result.dump') $false
            $transfer = [IO.File]::Open($handoff, [IO.FileMode]::Open, [IO.FileAccess]::Write, [IO.FileShare]::None)
            try {
                $archive.CopyTo($transfer)
                $transfer.Flush($true)
            } finally { $transfer.Dispose() }
        } finally { $archive.Dispose() }
    } finally {
        $seedPin.Dispose()
        [IO.Directory]::Delete($root, $true)
    }
}

function Assert-ProbeMachineFileReadOnly([string]$Path) {
    $path = Get-OrdinaryProbePath $Path $false
    try {
        $stream = [IO.File]::Open($path, [IO.FileMode]::Open, [IO.FileAccess]::Write,
            [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete)
    } catch [UnauthorizedAccessException] {
        return
    }
    $stream.Dispose()
    throw 'The standard user obtained write access to a managed file.'
}

$stage = 'protected fixture path'
$appPin = $null
$driverPin = $null
$credential = $false
$exitCode = 1
try {
    if (-not $IsWindows) { throw 'The standard user probe requires Windows.' }
    $programData = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)
    $machine = Get-OrdinaryProbePath (Join-Path $programData 'Codeyard') $true
    $manifestPath = Get-OrdinaryProbePath $Manifest $false
    $directory = Get-OrdinaryProbePath ([IO.Path]::GetDirectoryName($manifestPath)) $true
    if ([IO.Path]::GetFileName($manifestPath) -cne 'fixture.json' -or
        [IO.Path]::GetDirectoryName($directory) -ine $machine -or
        [IO.Path]::GetFileName($directory) -cnotmatch '\AReleaseProbe-[0-9a-f]{32}\z') {
        throw 'Expected the administrator-created release probe directory.'
    }
    Assert-ProtectedProbeInput $machine 'S-1-5-32-545'
    Assert-ProtectedProbeInput $directory 'S-1-5-32-545'
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try { Assert-ProtectedProbeInput $manifestPath $identity.User.Value } finally { $identity.Dispose() }

    $stage = 'manifest and standard user profile'
    $fields = Read-ProbeManifest $manifestPath
    Assert-ProbeStandardUser $fields['sid']

    $stage = 'packaged executable hashes'
    $app = Join-Path $directory 'Codeyard.exe'
    $driver = Join-Path $directory 'codeyard-database-driver.exe'
    $appPin = Open-ProbeExecutable $app $fields['app_sha256']
    $driverPin = Open-ProbeExecutable $driver $fields['driver_sha256']
    $scope = [guid]::NewGuid().ToString('N')
    $state = Join-Path $directory "$scope-state"
    $config = Join-Path $directory "$scope-config"
    if ((Test-Path -LiteralPath $state) -or (Test-Path -LiteralPath $config)) { throw 'Fixture state was already present.' }

    $audit = '--check-database-audit-enrollment'
    $policy = '--check-database-write-policy'
    $stage = 'standard user before credential provisioning'
    Assert-ProbeStatus $app $audit 'credential_unavailable' 1 $directory $state $config

    $stage = 'standard user credential provisioning'
    . (Get-OrdinaryProbePath (Join-Path $directory 'test-windows-audit-credential.ps1') $false)
    # The elevated launcher checks the hosted-runner scope before creating the
    # protected stage. Its environment is intentionally absent from this logon.
    Initialize-CodeyardAuditCredentialFixture
    $credential = $true
    if ([Codeyard.Tests.AuditCredential]::Run('Add', $fields['reference'], $fields['account'], $fields['token']) -cne 'added') {
        throw 'The fixture credential was not added.'
    }
    [void]$fields.Remove('token')
    Assert-ProbeStatus $app $audit 'verified' 0 $directory $state $config

    $stage = 'standard user machine policy and file permissions'
    Assert-ProbeStatus $app $policy 'managed' 0 $directory $state $config
    Assert-ProbeStatus $driver $policy 'managed' 0 $directory $state $config
    Assert-ProbeMachineFileReadOnly (Join-Path $machine 'database-audit-delivery.json')
    Assert-ProbeMachineFileReadOnly (Join-Path $machine 'database-policy.json')

    $stage = 'standard user credential removal'
    if ([Codeyard.Tests.AuditCredential]::Run('Remove', $fields['reference'], $fields['account'], $null) -cne 'removed') {
        throw 'The fixture credential was not removed.'
    }
    Assert-ProbeStatus $app $audit 'credential_unavailable' 1 $directory $state $config
    $stage = 'standard user scheduled PostgreSQL backup'
    Invoke-ProbePostgresBackup $app $directory $fields
    $exitCode = 0
} catch {
    [Console]::Error.WriteLine("The Windows standard user probe failed at $stage.")
} finally {
    if ($credential) {
        try { [void][Codeyard.Tests.AuditCredential]::Clear() } catch {
            [Console]::Error.WriteLine('The Windows standard user probe could not remove its owned credential.')
            $exitCode = 1
        }
    }
    if ($driverPin) { $driverPin.Dispose() }
    if ($appPin) { $appPin.Dispose() }
}
exit $exitCode
