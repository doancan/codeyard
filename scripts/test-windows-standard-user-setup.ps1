#Requires -Version 7.2
# Dot-source from the signed Windows package verifier.
. (Join-Path $PSScriptRoot 'test-windows-machine-database-standard-user.ps1')
. (Join-Path $PSScriptRoot 'test-windows-machine-database-install.ps1')
. (Join-Path $PSScriptRoot 'verify-windows-authenticode.ps1')
. (Join-Path $PSScriptRoot 'windows-package-version.ps1')

$script:CodeyardStandardUserSetupProbe = Join-Path $PSScriptRoot 'test-windows-standard-user-setup-probe.ps1'

function Test-WindowsStandardUserSetup {
    param(
        [Parameter(Mandatory)][string]$Installer,
        [Parameter(Mandatory)][string]$InstallerSha256,
        [Parameter(Mandatory)][string]$ExpectedPublisher,
        [Parameter(Mandatory)][string]$ApplicationVersion,
        [Parameter(Mandatory)][Collections.IDictionary]$PayloadSha256
    )
    $operator = Assert-CodeyardStandardUserFixtureHost
    if ($InstallerSha256 -cnotmatch '\A[0-9a-f]{64}\z' -or -not (Test-WindowsPackageVersion $ApplicationVersion)) {
        throw 'The standard-user Setup fixture requires a verified installer digest and application version.'
    }
    $payload = [ordered]@{}
    $names = @('Codeyard.exe', 'cyx.exe', 'codeyard-exthost.exe', 'codeyard-database-driver.exe')
    if ($PayloadSha256.Count -ne $names.Count) { throw 'The standard-user Setup fixture requires the exact verified portable payload.' }
    foreach ($name in $names) {
        if ($PayloadSha256.Keys -cnotcontains $name -or
            $PayloadSha256[$name] -isnot [string] -or $PayloadSha256[$name] -notmatch '\A[0-9a-f]{64}\z') {
            throw 'The standard-user Setup fixture requires the exact verified portable payload.'
        }
        $payload[$name] = $PayloadSha256[$name].ToLowerInvariant()
    }

    $sourceSetup = Get-CodeyardStandardUserFixturePath $Installer $false
    $sourceProbe = Get-CodeyardStandardUserFixturePath $script:CodeyardStandardUserSetupProbe $false
    $programData = Get-CodeyardStandardUserFixturePath ([Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)) $true
    Initialize-WindowsMachineDatabaseNative
    $stage = Join-Path $programData ('Codeyard-SetupProbe-' + [Guid]::NewGuid().ToString('N'))
    $ancestors = [Collections.Generic.List[Microsoft.Win32.SafeHandles.SafeFileHandle]]::new()
    $parents = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
    for ($parent = [IO.DirectoryInfo]::new($programData); $parent; $parent = $parent.Parent) { $parents.Push($parent) }
    $files = [Collections.Generic.List[object]]::new()
    $stageHandle = $null
    $stageId = $null
    $user = $null
    try {
        foreach ($parent in $parents) {
            $ancestors.Add([Codeyard.Test.MachineFiles]::Open($parent.FullName, $true, $false))
            if ($parent.Parent) { Assert-CodeyardStandardUserFixtureAcl $parent.FullName $operator $true }
        }
        [Codeyard.Test.MachineFiles]::ReserveDirectory($stage)
        $stageHandle = [Codeyard.Test.MachineFiles]::Open($stage, $true, $false)
        $stageId = [Codeyard.Test.MachineFiles]::Identity($stageHandle)
        Assert-WindowsMachineDatabaseAcl $stage
        $user = New-CodeyardStandardUserFixture

        $manifest = [ordered]@{
            version = 1
            sid = [string]$user.Sid
            application_version = $ApplicationVersion
            installer_sha256 = $InstallerSha256
            payload_sha256 = $payload
        }
        $acl = [Security.AccessControl.FileSecurity]::new()
        $acl.SetSecurityDescriptorSddlForm("O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200a9;;;$($user.Sid))")
        $setup = Join-Path $stage 'candidate-setup.exe'
        $probe = Join-Path $stage 'test-windows-standard-user-setup-probe.ps1'
        $manifestPath = Join-Path $stage 'manifest.json'
        foreach ($entry in @(
            @{ Path = $setup; Source = $sourceSetup; Limit = 512MB; Digest = $InstallerSha256 }
            @{ Path = $probe; Source = $sourceProbe; Limit = 64KB }
            @{ Path = $manifestPath }
        )) {
            $inputFile = $null
            try {
                if ($entry.Source) { $inputFile = Open-WindowsMachineDatabaseInput $entry.Source }
                $output = [IO.FileSystemAclExtensions]::Create([IO.FileInfo]::new($entry.Path), [IO.FileMode]::CreateNew,
                    [Security.AccessControl.FileSystemRights]::WriteData, [IO.FileShare]::None, 4096, [IO.FileOptions]::None, $acl)
                try {
                    $files.Add(@{ Path = $entry.Path; Id = [Codeyard.Test.MachineFiles]::Identity($output.SafeFileHandle) })
                    if ($inputFile) {
                        $digest = [Codeyard.Test.MachineFiles]::Digest($inputFile, $entry.Limit, $output)
                        if ($entry.Digest -and $digest -cne $entry.Digest) {
                            throw 'The Setup bytes changed before staging the standard-user fixture.'
                        }
                    } else {
                        $bytes = [Text.Encoding]::UTF8.GetBytes(($manifest | ConvertTo-Json -Depth 3 -Compress))
                        $output.Write($bytes, 0, $bytes.Length)
                    }
                    $output.Flush($true)
                } finally { $output.Dispose() }
            } finally { if ($inputFile) { $inputFile.Dispose() } }
        }
        $null = Get-WindowsMachineDatabaseFile $setup 512MB $InstallerSha256
        Assert-WindowsAuthenticode -Path $setup -ExpectedPublisher $ExpectedPublisher
        $process = Start-CodeyardStandardUserFixtureProcess -Fixture $user -Executable (Join-Path $PSHOME 'pwsh.exe') `
            -Script $probe -Manifest $manifestPath -WorkingDirectory $stage
        # Allow Setup, uninstall, the app checks, and profile startup within one deadline.
        if (-not $process.WaitForExit(330000)) {
            try { $process.Kill($true) } catch [InvalidOperationException] { if (-not $process.HasExited) { throw } }
            if (-not $process.WaitForExit(10000)) { throw 'The standard-user Setup fixture process did not exit after termination.' }
            throw 'The standard-user Setup fixture timed out.'
        }
        if ($process.ExitCode -ne 0) { throw 'The standard-user Setup fixture failed.' }
    } finally {
        try {
            if ($user) { Remove-CodeyardStandardUserFixture -Fixture $user }
        } finally {
            try {
                foreach ($file in $files) {
                    Assert-WindowsMachineDatabaseAcl $file.Path
                    $handle = [Codeyard.Test.MachineFiles]::Open($file.Path, $false, $true)
                    try {
                        if ([Codeyard.Test.MachineFiles]::Identity($handle) -cne $file.Id) {
                            throw 'Refusing to remove a changed standard-user Setup fixture file.'
                        }
                        [Codeyard.Test.MachineFiles]::Delete($handle)
                    } finally { $handle.Dispose() }
                }
            } finally {
                try {
                    if ($stageHandle) { $stageHandle.Dispose() }
                    if ($stageId) { Remove-WindowsMachineDatabaseDirectory $stage $stageId }
                } finally { foreach ($handle in $ancestors) { $handle.Dispose() } }
            }
        }
    }

    return [ordered]@{
        version = 1
        installer_sha256 = $InstallerSha256
        payload_sha256 = $payload
        standard_user = $true
        per_user_registration_verified = $true
        installed_payload_verified = $true
        uninstalled = $true
        account_and_profile_removed = $true
    }
}
