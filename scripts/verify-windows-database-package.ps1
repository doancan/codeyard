# Check both Windows packages and optionally upgrade a genuine older per-user installation.
param(
    [Parameter(Mandatory = $true)][string]$Archive,
    [Parameter(Mandatory = $true)][string]$Installer,
    [string]$PreviousInstaller,
    [string]$PreviousVersion,
    [string]$PreviousSha256,
    [string]$ExpectedPublisher,
    [string]$SchedulerTestExecutable,
    [string]$AuditReceiverExecutable,
    [string]$VerificationReport
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'Run the installer smoke check on a disposable GitHub Actions runner.' }
. (Join-Path $PSScriptRoot 'windows-release-predecessor.ps1')
. (Join-Path $PSScriptRoot 'windows-package-version.ps1')
$Archive = (Resolve-Path -LiteralPath $Archive).Path
$Installer = (Resolve-Path -LiteralPath $Installer).Path
$installerSha256 = (Get-FileHash -LiteralPath $Installer -Algorithm SHA256).Hash.ToLowerInvariant()
$verifySignatures = $PSBoundParameters.ContainsKey('ExpectedPublisher')
if ($verifySignatures) {
    . (Join-Path $PSScriptRoot 'verify-windows-authenticode.ps1')
    Assert-WindowsAuthenticode -Path $Installer -ExpectedPublisher $ExpectedPublisher
}
$testExecutableSha256 = $null
if ($SchedulerTestExecutable) {
    $SchedulerTestExecutable = (Resolve-Path -LiteralPath $SchedulerTestExecutable).Path
    if (-not (Test-Path -LiteralPath $SchedulerTestExecutable -PathType Leaf)) {
        throw 'The Windows Task Scheduler test executable is unavailable.'
    }
    $testExecutableSha256 = (Get-FileHash -LiteralPath $SchedulerTestExecutable -Algorithm SHA256).Hash.ToLowerInvariant()
}
if ($AuditReceiverExecutable) {
    if (-not $verifySignatures -or -not $SchedulerTestExecutable -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
        throw 'Windows machine verification requires signed packages and the same-source test executable on a disposable GitHub-hosted runner.'
    }
    $receiver = Get-Item -LiteralPath $AuditReceiverExecutable -Force
    if ($receiver -isnot [IO.FileInfo] -or ($receiver.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'The Windows audit receiver executable is unavailable.'
    }
    $AuditReceiverExecutable = $receiver.FullName
}
$uninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6C1F3B0E-5B7D-4E4F-9B52-7D2A8C0E1A41}_is1'
$userRegistration = "HKCU:\$uninstallKey"
foreach ($scope in @($userRegistration, "HKLM:\$uninstallKey", ('HKLM:\Software\WOW6432Node\' + $uninstallKey.Substring('Software\'.Length)))) {
    if (Test-Path -LiteralPath $scope) { throw 'The package probe requires a runner without an existing Codeyard installation.' }
}
$previousIsNative = $false
if ($PreviousInstaller -or $PreviousVersion -or $PreviousSha256) {
    if (-not $PreviousInstaller -or $PreviousVersion -cnotmatch '^\d+\.\d+\.\d+$' -or $PreviousSha256 -notmatch '^[a-f0-9]{64}$') {
        throw 'Supply the previous installer, numeric published version and pinned SHA-256 together.'
    }
    $PreviousInstaller = (Resolve-Path -LiteralPath $PreviousInstaller).Path
    if ((Get-FileHash -LiteralPath $PreviousInstaller -Algorithm SHA256).Hash -ine $PreviousSha256) {
        throw 'Previous Windows installer digest did not match its pinned SHA-256.'
    }
    $previousIsNative = Test-WindowsNativeSetupPin $PreviousVersion $PreviousSha256 $verifySignatures
}
if ($VerificationReport) {
    if (-not $verifySignatures -or -not $SchedulerTestExecutable -or -not $AuditReceiverExecutable -or -not $PreviousInstaller -or
        $env:GITHUB_SHA -cnotmatch '^[0-9a-f]{40}$') {
        throw 'The release verification report requires signed packages, the same-source test executable and audit receiver, a pinned previous installer and the source revision.'
    }
    $VerificationReport = [IO.Path]::GetFullPath($VerificationReport)
    if (Test-Path -LiteralPath $VerificationReport) { throw 'The release verification report must use a new path.' }
}
$verifier = Join-Path (Split-Path $PSScriptRoot -Parent) 'extensions/database/scripts/verify-package.py'
$backupVerifier = Join-Path $PSScriptRoot 'verify-database-background.py'
$nativeUpgradeVerifier = Join-Path $PSScriptRoot 'test-database-native-upgrade.py'
$nativeProfileUpgradeVerifier = Join-Path $PSScriptRoot 'test-windows-database-profile-upgrade.py'
$nativeSavedSqlUpgradeVerifier = Join-Path $PSScriptRoot 'test-database-saved-sql-upgrade.py'
$scratch = Join-Path $env:RUNNER_TEMP ('Codeyard package test ' + [Guid]::NewGuid().ToString('N'))
$installed = Join-Path $scratch 'installed'
$verifiedUninstaller = $null
$upgradeWorkers = @()
$payloadNames = @('Codeyard.exe', 'cyx.exe', 'codeyard-exthost.exe', 'codeyard-database-driver.exe')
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
        if ($Installed -and $item.FullName -ieq $uninstaller) {
            # Inno creates this file from the authenticated installer, outside the four shipped payloads.
            continue
        }
        $file = [System.IO.File]::OpenRead($item.FullName)
        try {
            $hasDosHeader = $file.ReadByte() -eq 0x4d -and $file.ReadByte() -eq 0x5a
        } finally {
            $file.Dispose()
        }
        if ($hasDosHeader -or $item.Extension -match '^\.(exe|dll|sys|scr|com|cpl|ocx|msi|msp|ps1|cmd|bat|vbs|js|wsf|lnk)$') {
            throw "Unexpected executable in the Windows package: $($item.Name)."
        }
    }
    if ($hashes.Count -ne $payloadNames.Count) { throw 'The Windows package must contain all four signed payloads.' }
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
    $previousPayload = $null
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
    } elseif (-not $Candidate) {
        $driver = Get-Item -LiteralPath (Join-Path $Directory 'codeyard-database-driver.exe') -Force -ErrorAction SilentlyContinue
        if (($null -ne $driver) -ne $ExpectNativePredecessor.IsPresent) {
            throw 'The installed predecessor did not match the expected native companion inventory.'
        }
        if ($ExpectNativePredecessor) {
            $previousPayload = @{}
            foreach ($name in @('Codeyard.exe', 'codeyard-database-driver.exe')) {
                $path = Join-Path $Directory $name
                Assert-WindowsAuthenticode -Path $path -ExpectedPublisher $ExpectedPublisher
                $previousPayload[$name] = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
            }
        }
    }
    if ((Get-AppVersion $Directory) -cne $Version) { throw 'Installed executable version differed from the requested version.' }
    Test-Registration $Directory $Version
    return $previousPayload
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
        $remaining = @(Get-ChildItem -LiteralPath $Directory -Force | Where-Object { $_.Name -in $payloadNames })
        if ($remaining.Count -ne 0) {
            throw "Codeyard uninstall left product payloads: $($remaining.Name -join ', ')."
        }
    }
}

function Test-Package([string]$Directory) {
    $application = Join-Path $Directory 'Codeyard.exe'
    $extensionHost = Get-Item -LiteralPath (Join-Path $Directory 'codeyard-exthost.exe')
    if ($extensionHost.PSIsContainer -or $extensionHost.Length -eq 0) {
        throw "The Codeyard extension host is missing or invalid in $Directory"
    }
    $notices = Get-Item -LiteralPath (Join-Path $Directory 'licenses/database-driver-licenses.txt')
    if ($notices.Length -eq 0) { throw "Database driver license notices are empty in $Directory" }
    & python $verifier x86_64-pc-windows-msvc --installed (Join-Path $Directory 'codeyard-database-driver.exe') `
        --app (Join-Path $Directory 'Codeyard.exe') --expect-unmanaged-policy --expect-recovery-tools postgres
    if ($LASTEXITCODE -ne 0) { throw "Installed database driver verification failed in $Directory" }
    & python $backupVerifier $application --scratch $scratch
    if ($LASTEXITCODE -ne 0) { throw "Scheduled database backup verification failed in $Directory" }
}

function Test-InstalledScheduler([string]$Directory) {
    $optIn = $env:CODEYARD_TEST_WINDOWS_TASK_SCHEDULER
    $packagedApp = $env:CODEYARD_TEST_WINDOWS_CODEYARD
    try {
        $env:CODEYARD_TEST_WINDOWS_TASK_SCHEDULER = '1'
        $env:CODEYARD_TEST_WINDOWS_CODEYARD = Join-Path $Directory 'Codeyard.exe'
        $results = & $SchedulerTestExecutable recovery_task_scheduler_round_trip --ignored --nocapture --test-threads=1
        $code = $LASTEXITCODE
        $results | Out-Host
        if ($code -ne 0 -or -not ($results -match '^test result: ok\. 1 passed;')) {
            throw 'The Windows Task Scheduler lifecycle test must execute and pass.'
        }
    } finally {
        $env:CODEYARD_TEST_WINDOWS_TASK_SCHEDULER = $optIn
        $env:CODEYARD_TEST_WINDOWS_CODEYARD = $packagedApp
    }
}

function New-PrivateFixtureDirectory([string]$Name) {
    $control = Join-Path $scratch $Name
    New-Item -ItemType Directory -Path $control | Out-Null
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetAccessRuleProtection($true, $false)
    $user = [Security.Principal.WindowsIdentity]::GetCurrent().User
    foreach ($sid in @($user.Value, 'S-1-5-18', 'S-1-5-32-544')) {
        $rule = [Security.AccessControl.FileSystemAccessRule]::new(
            [Security.Principal.SecurityIdentifier]::new($sid), 'FullControl', 'ContainerInherit, ObjectInherit', 'None', 'Allow')
        $acl.AddAccessRule($rule)
    }
    Set-Acl -LiteralPath $control -AclObject $acl
    return $control
}

function Start-NativeUpgradeWorker([Diagnostics.ProcessStartInfo]$Start, [string]$Control, [string]$Label, [int]$AbortWaitMilliseconds) {
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.WorkingDirectory = $scratch
    $process = [Diagnostics.Process]::Start($start)
    return [pscustomobject]@{
        Process = $process
        Control = $Control
        Label = $Label
        AbortWaitMilliseconds = $AbortWaitMilliseconds
        Output = $process.StandardOutput.ReadToEndAsync()
        Errors = $process.StandardError.ReadToEndAsync()
    }
}

function Start-SchedulerUpgrade([string]$Application) {
    if (-not $SchedulerTestExecutable) {
        throw 'A native predecessor upgrade requires the Windows Task Scheduler test executable.'
    }
    $control = New-PrivateFixtureDirectory 'native scheduler upgrade'
    $start = [Diagnostics.ProcessStartInfo]::new($SchedulerTestExecutable)
    $selector = 'workbench::database_glue::recovery_service::platform::tests::recovery_task_scheduler_survives_native_upgrade'
    foreach ($argument in @('--exact', $selector, '--ignored', '--nocapture', '--test-threads=1')) {
        $start.ArgumentList.Add($argument)
    }
    $start.Environment['CODEYARD_TEST_WINDOWS_TASK_SCHEDULER'] = '1'
    $start.Environment['CODEYARD_TEST_WINDOWS_CODEYARD'] = $Application
    $start.Environment['CODEYARD_TEST_WINDOWS_SCHEDULER_UPGRADE_DIR'] = $control
    Start-NativeUpgradeWorker $start $control 'scheduler' 20000
}

function Start-SavedProfileUpgrade([string]$Application) {
    if ([string]::IsNullOrWhiteSpace($env:PGBIN)) {
        throw 'A native predecessor upgrade requires the installed PostgreSQL bin directory.'
    }
    $control = New-PrivateFixtureDirectory 'native saved profile upgrade'
    $python = (Get-Command python -CommandType Application).Path
    $start = [Diagnostics.ProcessStartInfo]::new($python)
    foreach ($argument in @('-I', '-B', $nativeProfileUpgradeVerifier, '--app', $Application, '--control', $control,
            '--postgres-bin', $env:PGBIN, '--seed-test', $SchedulerTestExecutable)) {
        $start.ArgumentList.Add($argument)
    }
    Start-NativeUpgradeWorker $start $control 'saved PostgreSQL profile' 60000
}

function Wait-NativeUpgradeReady([object[]]$Workers) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 180) {
        $allReady = $true
        foreach ($worker in $Workers) {
            if ($worker.Process.HasExited) {
                Read-NativeUpgradeOutput $worker | Out-Null
                throw "The $($worker.Label) upgrade fixture exited before Setup."
            }
            $ready = Join-Path $worker.Control 'ready'
            if (-not (Test-Path -LiteralPath $ready)) {
                $allReady = $false
                continue
            }
            $marker = Get-Item -LiteralPath $ready -Force
            if ($marker -isnot [IO.FileInfo] -or ($marker.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $marker.Length -ne 0) {
                throw "The $($worker.Label) upgrade fixture published an invalid readiness marker."
            }
        }
        if ($allReady) { return }
        Start-Sleep -Milliseconds 100
    }
    throw 'The native upgrade fixtures did not finish their predecessor backups before Setup.'
}

function Publish-NativeUpgradeMarker($Worker, [ValidateSet('installed', 'abort')][string]$Name) {
    $path = Join-Path $Worker.Control $Name
    [IO.File]::Open($path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read).Dispose()
}

function Read-NativeUpgradeOutput($Worker) {
    if (-not $Worker.Output.Wait(5000) -or -not $Worker.Errors.Wait(5000)) {
        throw "The $($Worker.Label) upgrade fixture did not close its output."
    }
    $Worker.Errors.Result | Out-Host
    $output = $Worker.Output.Result
    $output | Out-Host
    return $output
}

function Complete-NativeUpgradeWorker($Worker, $NativeUpgrade, [string[]]$Facts, [string]$CountField, [switch]$Libtest) {
    if (-not $Worker.Process.WaitForExit(180000)) {
        throw "The upgraded $($Worker.Label) fixture did not finish its backup."
    }
    $output = Read-NativeUpgradeOutput $Worker
    if ($Worker.Process.ExitCode -ne 0 -or ($Libtest -and [regex]::Matches($output, '(?m)^test result: ok\. 1 passed;').Count -ne 1)) {
        throw "The $($Worker.Label) continuity test must execute and pass."
    }
    $file = Get-Item -LiteralPath (Join-Path $Worker.Control 'receipt.json') -Force
    if ($file -isnot [IO.FileInfo] -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $file.Length -gt 4096) {
        throw "The $($Worker.Label) upgrade fixture did not publish a valid receipt."
    }
    $result = Get-Content -LiteralPath $file.FullName -Raw | ConvertFrom-Json -AsHashtable -NoEnumerate
    $digests = @('previous_app_sha256', 'candidate_app_sha256')
    if ($result -isnot [Collections.IDictionary] -or $result.Count -ne (4 + $Facts.Count) -or
        $result.Keys -cnotcontains 'version' -or ($result.version -isnot [long] -and $result.version -isnot [int]) -or $result.version -ne 1 -or
        $result.Keys -cnotcontains $CountField -or ($result[$CountField] -isnot [long] -and $result[$CountField] -isnot [int]) -or $result[$CountField] -ne 2) {
        throw "Invalid Windows $($Worker.Label) continuity receipt."
    }
    foreach ($field in $digests) {
        if ($result.Keys -cnotcontains $field -or $result[$field] -isnot [string] -or $result[$field] -cne $NativeUpgrade[$field]) {
            throw "The Windows $($Worker.Label) continuity receipt covers a different installed app for $field."
        }
    }
    foreach ($field in $Facts) {
        if ($result.Keys -cnotcontains $field -or $result[$field] -isnot [bool] -or -not $result[$field]) {
            throw "The Windows $($Worker.Label) continuity test did not verify $field."
        }
    }
    return $result
}

function Stop-NativeUpgradeWorkers([object[]]$Workers) {
    $failed = $false
    # Signal every live worker before waiting for any of them.
    foreach ($worker in $Workers) {
        try {
            if (-not $worker.Process.HasExited) { Publish-NativeUpgradeMarker $worker 'abort' }
        } catch {
            $failed = $true
        }
    }
    foreach ($worker in $Workers) {
        try {
            if (-not $worker.Process.WaitForExit($worker.AbortWaitMilliseconds)) {
                try {
                    $worker.Process.Kill($true)
                    $failed = $true
                } catch [InvalidOperationException] {
                    if (-not $worker.Process.HasExited) { throw }
                }
                [void]$worker.Process.WaitForExit(5000)
            }
        } catch {
            $failed = $true
        } finally {
            $worker.Process.Dispose()
        }
    }
    if ($failed) { throw 'A native upgrade worker failed to stop gracefully. Discard this disposable runner.' }
}

function Test-ClientIdentityVault {
    $recovery = & $SchedulerTestExecutable saved_profile_credential_recovery_survives_process_interruption --test-threads=1
    $exit = $LASTEXITCODE
    $recovery | Out-Host
    if ($exit -ne 0 -or -not ($recovery -match '^test result: ok\. 1 passed;')) {
        throw 'The saved profile credential interruption test must execute and pass.'
    }
    $optIn = $env:CODEYARD_TEST_WINDOWS_CLIENT_IDENTITY_VAULT
    try {
        $env:CODEYARD_TEST_WINDOWS_CLIENT_IDENTITY_VAULT = '1'
        $results = & $SchedulerTestExecutable client_identity_vault_round_trips_in_disposable_windows_credential_store --ignored --nocapture --test-threads=1
        $exit = $LASTEXITCODE
        $results | Out-Host
        if ($exit -ne 0 -or -not ($results -match '^test result: ok\. 1 passed;')) {
            throw 'The Windows client identity Credential Manager test must execute and pass.'
        }
        $rotation = & $SchedulerTestExecutable password_vault_replaces_exact_record_in_disposable_windows_credential_store --ignored --nocapture --test-threads=1
        $exit = $LASTEXITCODE
        $rotation | Out-Host
        if ($exit -ne 0 -or -not ($rotation -match '^test result: ok\. 1 passed;')) {
            throw 'The Windows saved password replacement test must execute and pass.'
        }
    } finally {
        $env:CODEYARD_TEST_WINDOWS_CLIENT_IDENTITY_VAULT = $optIn
    }
}

function Read-NativeUpgradeResult([string[]]$Output, [hashtable]$PreviousPayload, [hashtable]$CandidatePayload) {
    $result = ($Output -join [Environment]::NewLine) | ConvertFrom-Json -AsHashtable -NoEnumerate
    $digests = @{
        previous_app_sha256 = $PreviousPayload['Codeyard.exe']
        previous_driver_sha256 = $PreviousPayload['codeyard-database-driver.exe']
        candidate_app_sha256 = $CandidatePayload['Codeyard.exe'].ToLowerInvariant()
        candidate_driver_sha256 = $CandidatePayload['codeyard-database-driver.exe'].ToLowerInvariant()
    }
    $checks = @('prior_history_preserved', 'prior_backup_preserved', 'schedule_resumed_once', 'active_profile_unchanged')
    if ($result -isnot [System.Collections.IDictionary] -or $result.Count -ne 9 -or
        $result.Keys -cnotcontains 'version' -or ($result.version -isnot [long] -and $result.version -isnot [int]) -or $result.version -ne 1) {
        throw 'Invalid native database upgrade receipt.'
    }
    foreach ($field in $digests.Keys) {
        if ($result.Keys -cnotcontains $field -or $result[$field] -isnot [string] -or $result[$field] -cne $digests[$field]) {
            throw "The native database upgrade receipt does not match the installed payload for $field."
        }
    }
    foreach ($field in $checks) {
        if ($result.Keys -cnotcontains $field -or $result[$field] -isnot [bool] -or -not $result[$field]) {
            throw "The native database upgrade did not verify $field."
        }
    }
    $result['status'] = 'verified'
    return $result
}

function Invoke-SavedSqlProbe([ValidateSet('prepare', 'verify', 'smoke')][string]$Phase, [string]$Application, [string]$Fixture, $AppDigests) {
    $expected = if ($Phase -ceq 'prepare') {
        @{ version = 1; status = 'prepared' }
    } else {
        @{
            version = 1
            library_preserved = $true
            query_reopened = $true
            query_executed = $true
            other_database_isolated = $true
            unsaved_draft_excluded = $true
        }
    }
    if ($Phase -ceq 'verify') {
        $expected['previous_app_sha256'] = $AppDigests['previous_app_sha256']
        $expected['candidate_app_sha256'] = $AppDigests['candidate_app_sha256']
    }
    if ($Phase -ceq 'smoke') {
        $expected['app_sha256'] = $AppDigests['Codeyard.exe'].ToLowerInvariant()
        $app = Get-Item -LiteralPath $Application -Force
        if ($app -isnot [IO.FileInfo] -or ($app.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            (Get-FileHash -LiteralPath $Application -Algorithm SHA256).Hash -ine $expected['app_sha256']) {
            throw 'The Saved SQL smoke did not receive the verified installed app.'
        }
    }
    $output = & python -I -B $nativeSavedSqlUpgradeVerifier $Phase --app $Application --fixture $Fixture
    if ($LASTEXITCODE -ne 0) {
        throw "The installed app failed the Saved SQL $Phase fixture."
    }
    if ($Phase -ceq 'smoke') {
        $app = Get-Item -LiteralPath $Application -Force
        if ($app -isnot [IO.FileInfo] -or ($app.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            (Get-FileHash -LiteralPath $Application -Algorithm SHA256).Hash -ine $expected['app_sha256']) {
            throw 'The verified installed app changed during the Saved SQL smoke.'
        }
    }
    $document = [System.Text.Json.JsonDocument]::Parse(($output -join [Environment]::NewLine))
    try {
        if ($document.RootElement.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
            throw "Invalid Saved SQL $Phase receipt."
        }
        $receipt = [ordered]@{}
        foreach ($property in $document.RootElement.EnumerateObject()) {
            $field = $property.Name
            if ($expected.Keys -cnotcontains $field -or $receipt.Contains($field)) {
                throw "Unexpected or duplicate field in Saved SQL $Phase receipt."
            }
            $value = $expected[$field]
            $kind = $property.Value.ValueKind
            if ($value -is [int]) {
                $number = 0
                $matched = $kind -eq 'Number' -and $property.Value.TryGetInt32([ref]$number) -and $number -eq $value
            } elseif ($value -is [bool]) {
                $matched = $kind -eq 'True'
            } else {
                $matched = $kind -eq 'String' -and $property.Value.GetString() -ceq $value
            }
            if (-not $matched) { throw "The Saved SQL $Phase receipt did not verify $field." }
            $receipt[$field] = $value
        }
        if ($receipt.Count -ne $expected.Count) {
            throw "Missing fields in Saved SQL $Phase receipt."
        }
        if ($Phase -cne 'prepare') { return $receipt }
    } finally {
        $document.Dispose()
    }
}

function Read-PostgresRecoveryResult([string[]]$Output, [string]$ExpectedDriverSha256, [string]$ExpectedAppSha256) {
    $result = ($Output -join [Environment]::NewLine) | ConvertFrom-Json -AsHashtable
    if ($result.platform -cne 'nt' -or
        $result.driver_sha256 -ine $ExpectedDriverSha256 -or
        $result.cancellation.signal -cne 'Win32 event' -or
        $result.cancellation.outcome -cne 'unknown' -or
        $result.cancellation.private_empty_destination -isnot [bool] -or
        -not $result.cancellation.private_empty_destination) {
        throw 'The PostgreSQL recovery result did not verify cancellation on the signed Windows driver.'
    }
    $rejectedClientChecks = @($result.client_tls.rejected | Sort-Object)
    if ($result.client_tls.app_sha256 -ine $ExpectedAppSha256 -or
        $result.client_tls.verified -isnot [bool] -or
        -not $result.client_tls.verified -or
        ($rejectedClientChecks -join ',') -cne 'missing_private_key,wrong_ca,wrong_password,wrong_private_key,wrong_server_name') {
        throw 'The PostgreSQL result did not verify client TLS on the installed signed app.'
    }
    return $result
}

function Read-SqliteRecoveryResult([string[]]$Output, [string]$ExpectedAppSha256, [string]$ExpectedTestSha256) {
    $strings = @{
        source_revision = $env:GITHUB_SHA
        app_sha256 = $ExpectedAppSha256
        test_executable_sha256 = $ExpectedTestSha256
        engine = 'sqlite'
    }
    $numbers = @('archive_bytes', 'verified_backup_age_ms', 'restore_complete_ms', 'restore_verified_ms')
    $keys = @($strings.Keys) + $numbers + @('version', 'server_version')
    $document = [System.Text.Json.JsonDocument]::Parse(($Output -join [Environment]::NewLine))
    try {
        if ($document.RootElement.ValueKind -ne 'Object') { throw 'Invalid SQLite recovery receipt.' }
        $receipt = [ordered]@{}
        foreach ($property in $document.RootElement.EnumerateObject()) {
            $key = $property.Name
            $value = $property.Value
            if ($keys -cnotcontains $key -or $receipt.Contains($key)) {
                throw 'Unexpected or duplicate field in SQLite recovery receipt.'
            }
            if ($key -ceq 'version' -or $numbers -ccontains $key) {
                $number = [long]0
                if ($value.ValueKind -ne 'Number' -or -not $value.TryGetInt64([ref]$number) -or $number -lt 0 -or
                    ($key -ceq 'version' -and $number -ne 1) -or ($key -ceq 'archive_bytes' -and $number -eq 0)) {
                    throw "Invalid $key in SQLite recovery receipt."
                }
                $receipt[$key] = $number
            } else {
                if ($value.ValueKind -ne 'String') { throw "Invalid $key in SQLite recovery receipt." }
                $string = $value.GetString()
                if ($key -ceq 'server_version') {
                    if ($string -cnotmatch '\A[0-9]+\.[0-9]+\.[0-9]+\z') { throw 'Invalid SQLite engine version.' }
                } elseif ($string -cne $strings[$key]) {
                    throw "SQLite recovery tested a different $key."
                }
                $receipt[$key] = $string
            }
        }
        if ($receipt.Count -ne $keys.Count) { throw 'Missing fields in SQLite recovery receipt.' }
        return $receipt
    } finally {
        $document.Dispose()
    }
}

function Read-MachineDatabaseResult([string[]]$Output, $Recovery, [string]$ReceiverSha256, [string]$SeedTestSha256) {
    $result = ($Output -join [Environment]::NewLine) | ConvertFrom-Json -AsHashtable
    $write = $result.write_policy.write_probe
    $enrollment = $result.enrollment
    $statuses = $result.write_policy.statuses
    $standard = $result.standard_user
    $standardChecks = @('payload_verified', 'machine_documents_read_only', 'credential_isolation_verified',
        'credential_cleanup_verified', 'profile_cleaned')
    if ($standard -isnot [System.Collections.IDictionary] -or $standard.Count -ne ($standardChecks.Count + 2) -or
        $standard.execution_context -cne 'standard_local_user') {
        throw 'The machine fixture did not report a separate standard Windows user.'
    }
    foreach ($check in $standardChecks) {
        if ($standard[$check] -isnot [bool] -or -not $standard[$check]) {
            throw "The standard Windows user fixture did not verify $check."
        }
    }
    $postgresBackup = $standard.postgres_backup
    $backupChecks = @('archive_verified', 'job_verified', 'credential_cleanup_verified')
    if ($postgresBackup -isnot [System.Collections.IDictionary] -or $postgresBackup.Count -ne ($backupChecks.Count + 2) -or
        $postgresBackup.archive_sha256 -isnot [string] -or $postgresBackup.archive_sha256 -cnotmatch '\A[0-9a-f]{64}\z' -or
        $postgresBackup.seed_test_sha256 -isnot [string] -or $postgresBackup.seed_test_sha256 -cne $SeedTestSha256) {
        throw 'The standard-user PostgreSQL backup report did not identify the archive and the same-source test executable.'
    }
    foreach ($check in $backupChecks) {
        if ($postgresBackup[$check] -isnot [bool] -or -not $postgresBackup[$check]) {
            throw "The standard-user PostgreSQL backup did not verify $check."
        }
    }
    $reviewed = $result.reviewed_write
    $reviewChecks = @('offline_blocked', 'online_applied', 'independent_rows_verified')
    $ledger = $reviewed.collector_ledger
    if ($reviewed -isnot [System.Collections.IDictionary] -or $reviewed.Count -ne ($reviewChecks.Count + 5) -or
        $reviewed.execution_context -cne 'same_source_app_test' -or $reviewed.seed_test_sha256 -cne $SeedTestSha256 -or
        $reviewed.driver_sha256 -cne $Recovery.driver_sha256 -or $reviewed.dispatches -ne 1 -or
        $ledger -isnot [System.Collections.IDictionary] -or $ledger.Count -ne 5 -or
        $ledger.version -ne 1 -or $ledger.installations -ne 1 -or $ledger.events -ne 2 -or
        $ledger.started -ne 1 -or $ledger.terminal -ne 1) {
        throw 'The reviewed PostgreSQL write fixture did not report the same-source app, signed driver and expected audit pair.'
    }
    foreach ($check in $reviewChecks) {
        if ($reviewed[$check] -isnot [bool] -or -not $reviewed[$check]) {
            throw "The reviewed PostgreSQL write fixture did not verify $check."
        }
    }
    if ($result.version -ne 1 -or $result.driver_sha256 -ine $Recovery.driver_sha256 -or
        $result.app_sha256 -ine $Recovery.client_tls.app_sha256 -or $result.collector_sha256 -ine $ReceiverSha256 -or
        $result.machine_cleaned -isnot [bool] -or -not $result.machine_cleaned -or
        $result.local_state_unchanged -isnot [bool] -or -not $result.local_state_unchanged -or $result.collector_audit_events -ne 2 -or
        $enrollment.empty_machine -cne 'not_configured' -or $enrollment.public_document_only -cne 'credential_unavailable' -or
        $enrollment.enrolled -cne 'verified' -or $enrollment.collector_restarted -cne 'verified' -or
        $enrollment.wrong_account -cne 'credential_unavailable' -or $enrollment.wrong_token -cne 'collector_unverified' -or
        $enrollment.collector_offline -cne 'collector_unverified' -or $enrollment.offboarded -cne 'collector_unverified' -or
        $enrollment.credential_removed -cne 'credential_unavailable' -or $enrollment.machine_cleaned -cne 'not_configured' -or
        $statuses.empty_machine_policy -cne 'not_configured' -or $statuses.machine_policy_cleaned -cne 'not_configured' -or
        $statuses.installed_machine_policy -cne 'managed' -or $statuses.narrowed_machine_policy -cne 'managed' -or
        $statuses.after_stale_policy_replacement -cne 'managed' -or $result.write_policy.stale_replacement -cne 'rejected' -or
        $result.write_policy.initial_sha256 -cnotmatch '^[0-9a-f]{64}$' -or $result.write_policy.narrowed_sha256 -cnotmatch '^[0-9a-f]{64}$' -or
        $result.write_policy.initial_sha256 -ceq $result.write_policy.narrowed_sha256 -or
        $write.source -cne 'machine_policy' -or $write.driver_sha256 -ine $result.driver_sha256 -or $write.native_protocol -ne $Recovery.protocol -or
        $write.transport -cne 'postgresql_tls' -or $write.allowed_update -cne 'applied' -or $write.narrowed_pending_update -cne 'policy_denied' -or
        $write.narrowed_read_verified -isnot [bool] -or -not $write.narrowed_read_verified -or
        $write.retained_endpoint_write_verified -isnot [bool] -or -not $write.retained_endpoint_write_verified -or
        $write.independent_rows_verified -isnot [bool] -or -not $write.independent_rows_verified -or
        ($write.dml_dispatches -join ',') -cne 'UPDATE ONLY') {
        throw 'The machine audit and write policy checks did not confirm the installed signed payload.'
    }
    return $result
}

function Test-InstalledMySqlRecovery([string]$Driver, [string]$Flavor, [string]$Tools, $PostgresRecovery) {
    $script = Join-Path $PSScriptRoot 'test-packaged-mysql-recovery.py'
    $output = & python -I -B $script --driver $Driver --windows-flavor $Flavor --windows-tools $Tools
    if ($LASTEXITCODE -ne 0) { throw "The installed signed $Flavor recovery fixture failed." }
    $receipt = ($output -join [Environment]::NewLine) | ConvertFrom-Json -AsHashtable
    $version = if ($Flavor -ceq 'mysql') { '^8\.4\.\d+(?:[-+].+)?$' } else { '^11\.8\.\d+-MariaDB(?:[-+].+)?$' }
    if ($receipt.version -ne 1 -or $receipt.platform -cne 'win32' -or $receipt.flavor -cne $Flavor -or
        $receipt.server_version -cnotmatch $version -or $receipt.driver_sha256 -cne $PostgresRecovery.driver_sha256 -or
        $receipt.protocol -ne $PostgresRecovery.protocol -or $receipt.outcome -cne 'restored' -or $receipt.restored_tables -ne 2 -or
        (@($receipt.verified | Sort-Object) -join ',') -cne 'adjacent_preserved,constraints,rows,schema,source_preserved,temporal_values' -or
        (@($receipt.rejected | Sort-Object) -join ',') -cne 'occupied,policy_denied,replay,truncated_archive') {
        throw "The $Flavor recovery result did not verify this installed signed companion."
    }
    return $receipt
}

try {
    $portable = Join-Path $scratch 'portable'
    $archiveFile = [IO.File]::Open($Archive, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $archiveSha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($archiveFile)).ToLowerInvariant()
        Expand-Archive -LiteralPath $Archive -DestinationPath $portable
    } finally {
        $archiveFile.Dispose()
    }
    $folders = @(Get-ChildItem -LiteralPath $portable -Directory)
    if ($folders.Count -ne 1) { throw 'Expected a single portable Codeyard directory' }
    if ($verifySignatures) {
        $entries = @(Get-ChildItem -LiteralPath $portable -Force)
        if ($entries.Count -ne 1) { throw 'Unexpected entries beside the portable Codeyard directory.' }
        $portableHashes = Get-SignedPayloadHashes $folders[0].FullName
    }
    $candidateVersion = Get-AppVersion $folders[0].FullName
    if ($PreviousInstaller -and [semver]$PreviousVersion -ge [semver]$candidateVersion) {
        throw 'A Windows upgrade probe requires an older published application version.'
    }
    Test-Package $folders[0].FullName

    if ($VerificationReport) {
        . (Join-Path $PSScriptRoot 'test-windows-standard-user-setup.ps1')
        $standardUserSetup = Test-WindowsStandardUserSetup -Installer $Installer -InstallerSha256 $installerSha256 `
            -ExpectedPublisher $ExpectedPublisher -ApplicationVersion $candidateVersion -PayloadSha256 $portableHashes
    }
    Install-Codeyard $Installer $installed $candidateVersion -Candidate
    Test-Package $installed
    if ($verifySignatures) {
        $policyTest = Join-Path $PSScriptRoot 'test-windows-database-write-policy.ps1'
        $validator = Join-Path $installed 'codeyard-database-driver.exe'
        $clientApp = Join-Path $installed 'Codeyard.exe'
        if ($VerificationReport) {
            $savedSqlFixture = Join-Path (New-PrivateFixtureDirectory 'installed saved SQL') 'fixture'
            $installedSavedSql = Invoke-SavedSqlProbe smoke $clientApp $savedSqlFixture $portableHashes
            $sqliteResult = & python -I -B (Join-Path $PSScriptRoot 'test-packaged-sqlite-recovery.py') --app $clientApp --app-tests $SchedulerTestExecutable
            if ($LASTEXITCODE -ne 0) { throw 'The installed signed SQLite recovery fixture failed.' }
            $sqliteRecovery = Read-SqliteRecoveryResult $sqliteResult $portableHashes['Codeyard.exe'] $testExecutableSha256
        }
        & $policyTest -WindowsAcl -HelperPath $validator -ExpectedPublisher $ExpectedPublisher
        if ([string]::IsNullOrWhiteSpace($env:PGBIN)) { throw 'The Windows runner must provide its installed PostgreSQL bin directory.' }
        $postgresResult = & python (Join-Path $PSScriptRoot 'test-packaged-postgres-recovery.py') --driver $validator --app $clientApp --postgres-bin $env:PGBIN --exercise-cancellation
        $postgresExit = $LASTEXITCODE
        $postgresResult | Out-Host
        if ($postgresExit -ne 0) { throw 'The installed signed PostgreSQL recovery fixture failed.' }
        $postgresRecovery = Read-PostgresRecoveryResult $postgresResult $portableHashes['codeyard-database-driver.exe'] $portableHashes['Codeyard.exe']
        if ($AuditReceiverExecutable) {
            $collectorHash = (Get-FileHash -LiteralPath $AuditReceiverExecutable -Algorithm SHA256).Hash
            $machineOutput = & python -I -B (Join-Path $PSScriptRoot 'test-windows-machine-database.py') --app $clientApp `
                --app-sha256 $portableHashes['Codeyard.exe'] --driver-sha256 $portableHashes['codeyard-database-driver.exe'] `
                --publisher $ExpectedPublisher --postgres-bin $env:PGBIN --collector $AuditReceiverExecutable `
                --seed-test $SchedulerTestExecutable
            if ($LASTEXITCODE -ne 0) { throw 'The installed signed Windows machine database fixture failed.' }
            $machineDatabase = Read-MachineDatabaseResult $machineOutput $postgresRecovery $collectorHash $testExecutableSha256
        }
        if ($VerificationReport) {
            . (Join-Path $PSScriptRoot 'test-windows-mysql-recovery-tools.ps1')
            $mysqlFamily = Invoke-WithWindowsMysqlRecoveryTools -Scratch $scratch -Run {
                param($MysqlBin, $MariaDbBin)
                @{
                    mysql = Test-InstalledMySqlRecovery $validator 'mysql' $MysqlBin $postgresRecovery
                    mariadb = Test-InstalledMySqlRecovery $validator 'mariadb' $MariaDbBin $postgresRecovery
                }
            }
        }
    }
    if ($SchedulerTestExecutable) {
        Test-InstalledScheduler $installed
        Test-ClientIdentityVault
        $documentResults = & $SchedulerTestExecutable device_file::stability_tests --nocapture --test-threads=1
        $documentExit = $LASTEXITCODE
        $documentResults | Out-Host
        if ($documentExit -ne 0 -or -not ($documentResults -match '^test result: ok\. 4 passed;')) {
            throw 'The Windows managed document identity and directory pinning tests must execute and pass.'
        }
        $eventResults = & $SchedulerTestExecutable windows_recovery_cancel_event_is_private_and_signals --nocapture --test-threads=1
        $eventExit = $LASTEXITCODE
        $eventResults | Out-Host
        if ($eventExit -ne 0 -or -not ($eventResults -match '^test result: ok\. 1 passed;')) {
            throw 'The Windows recovery cancellation event test must execute and pass.'
        }
        $previousDriver = $env:CODEYARD_TEST_WINDOWS_DATABASE_DRIVER
        try {
            $env:CODEYARD_TEST_WINDOWS_DATABASE_DRIVER = Join-Path $installed 'codeyard-database-driver.exe'
            $cancelResults = & $SchedulerTestExecutable windows_installed_recovery_companion_acknowledges_cancellation_before_request --ignored --nocapture --test-threads=1
            $cancelExit = $LASTEXITCODE
            $cancelResults | Out-Host
            if ($cancelExit -ne 0 -or -not ($cancelResults -match '^test result: ok\. 1 passed;')) {
                throw 'The installed Windows companion must exit cooperatively when signalled by the application.'
            }
            if ($VerificationReport) {
                $exportDriver = $env:CODEYARD_TEST_WINDOWS_DATABASE_DRIVER
                $exportDriverSha256 = (Get-FileHash -LiteralPath $exportDriver -Algorithm SHA256).Hash.ToLowerInvariant()
                if ($exportDriverSha256 -cne $portableHashes['codeyard-database-driver.exe'].ToLowerInvariant() -or
                    (Get-FileHash -LiteralPath $SchedulerTestExecutable -Algorithm SHA256).Hash.ToLowerInvariant() -cne $testExecutableSha256) {
                    throw 'SQL Server export cancellation requires the verified installed companion and same-source test executable.'
                }
                $exportCancelTest = 'workbench::database_glue::postgres::driver::recovery_cancel::tests::windows_installed_sqlserver_export_cancellation_closes_inflight_prelogin'
                $exportCancelResults = & $SchedulerTestExecutable --exact $exportCancelTest --ignored --test-threads=1
                $exportCancelExit = $LASTEXITCODE
                $exportCancelResults | Out-Host
                if ($exportCancelExit -ne 0 -or
                    @($exportCancelResults -ceq "test $exportCancelTest ... ok").Count -ne 1 -or
                    @($exportCancelResults -cmatch '^test result: ok\. 1 passed; 0 failed; 0 ignored; 0 measured;').Count -ne 1) {
                    throw 'The installed Windows companion must cancel in-flight SQL Server CSV and JSON Lines exports cooperatively.'
                }
                if ((Get-FileHash -LiteralPath $exportDriver -Algorithm SHA256).Hash.ToLowerInvariant() -cne $exportDriverSha256 -or
                    (Get-FileHash -LiteralPath $SchedulerTestExecutable -Algorithm SHA256).Hash.ToLowerInvariant() -cne $testExecutableSha256) {
                    throw 'The SQL Server export cancellation executables changed during verification.'
                }
                $sqlServerExportCancellation = [ordered]@{
                    version = 1
                    driver_sha256 = $exportDriverSha256
                    test_executable_sha256 = $testExecutableSha256
                    csv = $true
                    jsonl = $true
                }
            }
        } finally {
            $env:CODEYARD_TEST_WINDOWS_DATABASE_DRIVER = $previousDriver
        }
    }
    Uninstall-Codeyard $installed

    if ($PreviousInstaller) {
        $installed = Join-Path $scratch 'in-place upgrade'
        $previousPayload = Install-Codeyard $PreviousInstaller $installed $PreviousVersion -ExpectNativePredecessor:$previousIsNative
        $nativeUpgrade = @{ status = 'pre_native_predecessor' }
        $application = Join-Path $installed 'Codeyard.exe'
        $nativeUpgradeFixture = Join-Path $scratch 'native upgrade recovery'
        if ($null -ne $previousPayload) {
            & python -I -B $nativeUpgradeVerifier prepare --app $application --fixture $nativeUpgradeFixture
            if ($LASTEXITCODE -ne 0) { throw 'The installed predecessor did not establish native backup history.' }
            $nativeSavedSqlFixture = Join-Path (New-PrivateFixtureDirectory 'native saved SQL upgrade') 'fixture'
            Invoke-SavedSqlProbe prepare $application $nativeSavedSqlFixture
            $upgradeScheduler = Start-SchedulerUpgrade $application
            $upgradeWorkers += $upgradeScheduler
            $upgradeProfile = Start-SavedProfileUpgrade $application
            $upgradeWorkers += $upgradeProfile
        }
        $sentinel = Join-Path $installed 'upgrade-marker.txt'
        [System.IO.File]::WriteAllText($sentinel, 'Existing installation')

        $config = Join-Path $scratch 'user configuration'
        $state = Join-Path $scratch 'user state'
        New-Item -ItemType Directory -Path $config | Out-Null
        $settings = Join-Path $config 'settings.jsonc'
        [System.IO.File]::WriteAllText($settings, '{"editor.fontSize": 19, "modules.database.enabled": false}')
        $settingsHash = (Get-FileHash -LiteralPath $settings -Algorithm SHA256).Hash
        $catalog = Join-Path $state 'database-recovery'
        New-Item -ItemType Directory -Force -Path $catalog | Out-Null
        # A malformed catalog would fail the run if its user module gate were ignored.
        [System.IO.File]::WriteAllText((Join-Path $catalog 'recovery.json'), '{')

        if ($upgradeWorkers.Count) {
            Wait-NativeUpgradeReady $upgradeWorkers
        }
        Install-Codeyard $Installer $installed $candidateVersion -Candidate
        foreach ($worker in $upgradeWorkers) { Publish-NativeUpgradeMarker $worker 'installed' }
        if ((Get-Content -LiteralPath $sentinel -Raw) -cne 'Existing installation' -or
            (Get-FileHash -LiteralPath $settings -Algorithm SHA256).Hash -cne $settingsHash) {
            throw 'In-place upgrade changed existing installation or user configuration fixture data.'
        }
        if ($null -ne $previousPayload) {
            $nativeOutput = & python -I -B $nativeUpgradeVerifier verify --app $application --fixture $nativeUpgradeFixture
            if ($LASTEXITCODE -ne 0) { throw 'The in-place upgrade did not preserve and resume native backup history.' }
            $nativeUpgrade = Read-NativeUpgradeResult $nativeOutput $previousPayload $portableHashes
            $schedulerFacts = @('registration_preserved', 'prior_backup_preserved', 'prior_history_preserved')
            $nativeUpgrade['scheduler'] = Complete-NativeUpgradeWorker $upgradeScheduler $nativeUpgrade $schedulerFacts 'timed_runs' -Libtest
            $profileFacts = @('profile_preserved', 'same_credential_reused', 'credential_removed')
            $nativeUpgrade['saved_profile'] = Complete-NativeUpgradeWorker $upgradeProfile $nativeUpgrade $profileFacts 'verified_backups'
            $nativeUpgrade['saved_sql'] = Invoke-SavedSqlProbe verify $application $nativeSavedSqlFixture $nativeUpgrade
        }
        $arguments = @('--run-database-backups', '--state-dir', ('"{0}"' -f $state), '--config-dir', ('"{0}"' -f $config))
        $process = Start-Process -FilePath $application -ArgumentList $arguments -WorkingDirectory $scratch -Wait -PassThru
        if ($process.ExitCode -ne 0 -or (Get-FileHash -LiteralPath $settings -Algorithm SHA256).Hash -cne $settingsHash) {
            throw 'Upgraded Codeyard did not honor the preserved Database Manager setting.'
        }
        $previousSettings = [System.IO.File]::ReadAllBytes($settings)
        try {
            [System.IO.File]::WriteAllText($settings, '{"editor.fontSize": 19, "modules.database.enabled": true}')
            $process = Start-Process -FilePath $application -ArgumentList $arguments -WorkingDirectory $scratch -Wait -PassThru
            if ($process.ExitCode -ne 1) { throw 'Enabled backup did not detect the deliberately malformed catalog.' }
        } finally {
            [System.IO.File]::WriteAllBytes($settings, $previousSettings)
        }
        Test-Package $installed
        if ($SchedulerTestExecutable) {
            Test-InstalledScheduler $installed
        }
        Write-Host "Verified in-place per-user Codeyard upgrade $PreviousVersion -> $candidateVersion."
    }
} finally {
    try {
        Stop-NativeUpgradeWorkers $upgradeWorkers
    } finally {
        try {
            if (-not $verifySignatures -or $verifiedUninstaller) { Uninstall-Codeyard $installed }
        } finally {
            Remove-Item -LiteralPath $scratch -Recurse -Force
        }
    }
}

if ($VerificationReport) {
    if ((Get-FileHash -LiteralPath $Archive -Algorithm SHA256).Hash -ine $archiveSha256 -or
        (Get-FileHash -LiteralPath $Installer -Algorithm SHA256).Hash -ine $installerSha256) {
        throw 'A verified Windows package changed during verification.'
    }
    if ((Get-FileHash -LiteralPath $SchedulerTestExecutable -Algorithm SHA256).Hash.ToLowerInvariant() -cne $testExecutableSha256) {
        throw 'The same-source test executable changed during Windows package verification.'
    }
    $receipt = [ordered]@{
        version = 1
        source_revision = $env:GITHUB_SHA
        application_version = $candidateVersion
        platform = 'windows-x64'
        publisher = $ExpectedPublisher
        zip_sha256 = $archiveSha256
        installer_sha256 = $installerSha256
        payload_sha256 = $portableHashes
        test_executable_sha256 = $testExecutableSha256
        previous_version = $PreviousVersion
        previous_installer_sha256 = $PreviousSha256.ToLowerInvariant()
        native_upgrade = $nativeUpgrade
        installed_saved_sql = $installedSavedSql
        standard_user_setup = $standardUserSetup
        verified = @(
            'signed_portable_and_installed_payloads_match'
            'clean_per_user_install_and_uninstall'
            'per_user_upgrade_preserves_module_setting'
            'scheduled_sqlite_backup'
            'task_scheduler_install_repair_remove'
            'task_scheduler_after_in_place_upgrade'
            'managed_write_policy'
            'private_recovery_event'
            'installed_driver_cooperative_cancellation'
            'installed_app_postgres_client_tls'
            'windows_client_identity_credential_store'
            'saved_profile_credential_process_recovery'
            'managed_document_stability'
            'windows_machine_audit_and_write_policy'
            'windows_standard_user_machine_database'
            'mysql_family_recovery'
        )
        sqlite_recovery = $sqliteRecovery
        postgres_recovery = $postgresRecovery
        mysql_recovery = $mysqlFamily.mysql
        mariadb_recovery = $mysqlFamily.mariadb
        sqlserver_export_cancellation = $sqlServerExportCancellation
        machine_database = $machineDatabase
    }
    [IO.File]::WriteAllText($VerificationReport, ($receipt | ConvertTo-Json -Depth 8) + [Environment]::NewLine)
}
