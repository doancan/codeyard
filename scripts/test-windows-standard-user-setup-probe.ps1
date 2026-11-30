#Requires -Version 7.2
# Runs under the disposable account created by the signed-package verifier.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Manifest)

$ErrorActionPreference = 'Stop'
$payloadNames = @('Codeyard.exe', 'cyx.exe', 'codeyard-exthost.exe', 'codeyard-database-driver.exe')
$uninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6C1F3B0E-5B7D-4E4F-9B52-7D2A8C0E1A41}_is1'
$digestPattern = '\A[0-9a-f]{64}\z'

function Get-OrdinaryPath([string]$Path, [bool]$Directory) {
    if ($Path -cnotmatch '\A[A-Za-z]:\\' -or $Path -match '["\x00-\x1F]' -or
        [IO.Path]::GetFullPath($Path) -ine $Path -or
        [IO.DriveInfo]::new([IO.Path]::GetPathRoot($Path)).DriveType -ne [IO.DriveType]::Fixed) {
        throw 'Expected an absolute local fixture path.'
    }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Expected an ordinary fixture file or directory.'
    }
    $parent = if ($Directory) { $item.Parent } else { $item.Directory }
    while ($null -ne $parent) {
        if ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected reparse point in the fixture path.' }
        $parent = $parent.Parent
    }
    return $item.FullName
}

function Read-ExactObject([Text.Json.JsonElement]$Element, [string[]]$Names) {
    if ($Element.ValueKind -ne [Text.Json.JsonValueKind]::Object) { throw 'Expected a fixture manifest object.' }
    $fields = [Collections.Generic.Dictionary[string,Text.Json.JsonElement]]::new([StringComparer]::Ordinal)
    foreach ($property in $Element.EnumerateObject()) {
        if ($property.Name -cnotin $Names -or -not $fields.TryAdd($property.Name, $property.Value)) { throw 'Unexpected fixture manifest field.' }
    }
    if ($fields.Count -ne $Names.Count) { throw 'An expected fixture manifest field is missing.' }
    return ,$fields
}

function Read-SetupManifest([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        if ($stream.Length -lt 1 -or $stream.Length -gt 4096) { throw 'Invalid fixture manifest size.' }
        $reader = [IO.StreamReader]::new($stream, [Text.UTF8Encoding]::new($false, $true), $false, 4096, $true)
        try { $document = [Text.Json.JsonDocument]::Parse($reader.ReadToEnd()) } finally { $reader.Dispose() }
        try {
            $fields = Read-ExactObject $document.RootElement @('version', 'sid', 'application_version', 'installer_sha256', 'payload_sha256')
            if ($fields['version'].ValueKind -ne [Text.Json.JsonValueKind]::Number -or $fields['version'].GetRawText() -cne '1' -or
                $fields['sid'].GetString() -cnotmatch '\AS-1-5-21-(?:[0-9]{1,10}-){3}[0-9]{1,10}\z' -or
                $fields['application_version'].GetString() -cnotmatch '\A(?:0|[1-9][0-9]{0,9})(?:\.(?:0|[1-9][0-9]{0,9})){2}(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?\z' -or
                $fields['installer_sha256'].GetString() -cnotmatch $digestPattern) { throw 'Invalid fixture manifest values.' }
            $payload = Read-ExactObject $fields['payload_sha256'] $payloadNames
            $digests = @{}
            foreach ($name in $payloadNames) {
                $digest = $payload[$name].GetString()
                if ($digest -cnotmatch $digestPattern) { throw 'Invalid fixture payload digest.' }
                $digests[$name] = $digest
            }
            return @{ Sid = $fields['sid'].GetString(); Version = $fields['application_version'].GetString()
                Installer = $fields['installer_sha256'].GetString(); Payload = $digests }
        } finally { $document.Dispose() }
    } finally { $stream.Dispose() }
}

function Get-StandardUserLocalAppData([string]$Sid) {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        $principal = [Security.Principal.WindowsPrincipal]::new($identity)
        $groups = @($identity.Groups | ForEach-Object Value)
        $accountPattern = '\A' + [regex]::Escape([Environment]::MachineName) + '\\cydb[0-9a-f]{16}\z'
        if ($identity.User.Value -cne $Sid -or $identity.Name -notmatch $accountPattern -or
            $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator) -or
            'S-1-5-32-544' -in $groups -or 'S-1-5-32-545' -notin $groups) { throw 'Expected the disposable standard user.' }
    } finally { $identity.Dispose() }
    $profile = [Microsoft.Win32.Registry]::LocalMachine.OpenSubKey("SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$Sid")
    $hive = [Microsoft.Win32.Registry]::Users.OpenSubKey($Sid)
    try {
        if ($null -eq $profile -or $null -eq $hive) { throw 'The disposable profile is not loaded.' }
        $expected = Get-OrdinaryPath ([string]$profile.GetValue('ProfileImagePath')) $true
        if ([Environment]::GetFolderPath([Environment+SpecialFolder]::UserProfile) -ine $expected -or $env:USERPROFILE -ine $expected) {
            throw 'The disposable profile does not match the effective process profile.'
        }
        $local = Get-OrdinaryPath ([Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)) $true
        if ($local -ine $env:LOCALAPPDATA -or -not $local.StartsWith("$expected\", [StringComparison]::OrdinalIgnoreCase)) {
            throw 'Expected LocalAppData inside the loaded disposable profile.'
        }
        return $local
    } finally {
        if ($null -ne $hive) { $hive.Dispose() }
        if ($null -ne $profile) { $profile.Dispose() }
    }
}

function Get-SetupRegistration([Microsoft.Win32.RegistryHive]$Hive, [Microsoft.Win32.RegistryView]$View) {
    $root = [Microsoft.Win32.RegistryKey]::OpenBaseKey($Hive, $View)
    try {
        $entry = $root.OpenSubKey($uninstallKey)
        if ($null -ne $entry) {
            try { return @{ Version = $entry.GetValue('DisplayVersion'); Path = $entry.GetValue('InstallLocation'); Uninstall = $entry.GetValue('UninstallString') } }
            finally { $entry.Dispose() }
        }
    } finally { $root.Dispose() }
}

function Assert-MachineRegistrationAbsent {
    foreach ($view in @('Registry32', 'Registry64')) {
        if ($null -ne (Get-SetupRegistration 'LocalMachine' $view)) { throw 'Unexpected machine-wide Codeyard registration.' }
    }
}

function Assert-UserRegistrationAbsent {
    foreach ($view in @('Registry32', 'Registry64')) {
        if ($null -ne (Get-SetupRegistration 'CurrentUser' $view)) { throw 'Unexpected per-user Codeyard registration.' }
    }
}

function Get-StreamDigest([IO.FileStream]$Stream) {
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Stream)).ToLowerInvariant()
}

function Invoke-SetupProbeProcess([string]$Executable, [string[]]$Arguments, [string]$Scratch, [int]$Timeout,
                                  [IO.FileStream]$ReleaseAfterStart = $null) {
    $start = [Diagnostics.ProcessStartInfo]::new($Executable)
    foreach ($argument in $Arguments) { $start.ArgumentList.Add($argument) }
    $start.WorkingDirectory = $Scratch
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment.Clear()
    foreach ($name in @('SystemRoot', 'WINDIR', 'SystemDrive', 'USERPROFILE', 'LOCALAPPDATA', 'APPDATA', 'HOMEDRIVE', 'HOMEPATH', 'USERNAME', 'USERDOMAIN', 'ProgramData')) {
        $value = [Environment]::GetEnvironmentVariable($name)
        if ($null -ne $value) { $start.Environment[$name] = $value }
    }
    $start.Environment['PATH'] = [Environment]::SystemDirectory
    $start.Environment['TEMP'] = $Scratch
    $start.Environment['TMP'] = $Scratch
    $start.Environment['CODEYARD_STATE_DIR'] = Join-Path $Scratch 'state'
    $start.Environment['CODEYARD_CONFIG_DIR'] = Join-Path $Scratch 'config'
    $process = [Diagnostics.Process]::Start($start)
    try {
        # Keep the uninstaller image pinned through process creation, then let it delete itself.
        if ($null -ne $ReleaseAfterStart) { $ReleaseAfterStart.Dispose() }
        $process.StandardInput.Close()
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($Timeout)) {
            $process.Kill($true)
            [void]$process.WaitForExit(5000)
            throw 'The fixture executable timed out.'
        }
        if (-not [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($stdout, $stderr), 5000)) { throw 'The fixture process output did not close.' }
        if ($process.ExitCode -ne 0) { throw 'The fixture executable failed.' }
        return @{ Stdout = $stdout.Result; Stderr = $stderr.Result }
    } finally { $process.Dispose() }
}

function Test-UninstallComplete([string]$Directory) {
    foreach ($view in @('Registry32', 'Registry64')) {
        if ($null -ne (Get-SetupRegistration 'CurrentUser' $view)) { return $false }
    }
    if (Test-Path -LiteralPath $Directory) {
        $null = Get-OrdinaryPath $Directory $true
        foreach ($name in ($payloadNames + @('unins000.exe', 'unins000.dat'))) {
            if (Test-Path -LiteralPath (Join-Path $Directory $name)) { return $false }
        }
    }
    return $true
}

$stage = 'manifest and user scope'
try {
    if (-not $IsWindows -or -not [Environment]::Is64BitProcess) { throw 'The fixture requires native 64-bit Windows PowerShell.' }
    $manifestPath = Get-OrdinaryPath $Manifest $false
    $protected = Get-OrdinaryPath $PSScriptRoot $true
    if ([IO.Path]::GetDirectoryName($manifestPath) -ine $protected) { throw 'The manifest must be beside the protected worker.' }
    $fixture = Read-SetupManifest $manifestPath
    $local = Get-StandardUserLocalAppData $fixture.Sid
    Assert-MachineRegistrationAbsent
    Assert-UserRegistrationAbsent
    $scratch = Join-Path $local ('Codeyard-Setup-Probe-' + [guid]::NewGuid().ToString('N'))
    $null = New-Item -ItemType Directory -Path $scratch
    $scratch = Get-OrdinaryPath $scratch $true
    $installed = Join-Path $scratch 'installed package'

    $stage = 'signed Setup launch'
    $setup = Get-OrdinaryPath (Join-Path $protected 'candidate-setup.exe') $false
    $handle = [IO.File]::OpenRead($setup)
    try {
        if ((Get-StreamDigest $handle) -cne $fixture.Installer) { throw 'The staged installer differs from the signed candidate.' }
        $null = Invoke-SetupProbeProcess $setup @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-', '/CURRENTUSER', '/NOICONS', '/TASKS=',
            '/NOCLOSEAPPLICATIONS', '/NORESTARTAPPLICATIONS', "/DIR=$installed") $scratch 110000
    } finally { $handle.Dispose() }

    $stage = 'per-user registration and installed payload'
    $installed = Get-OrdinaryPath $installed $true
    $uninstaller = Get-OrdinaryPath (Join-Path $installed 'unins000.exe') $false
    $registration = Get-SetupRegistration 'CurrentUser' 'Registry64'
    if ($null -eq $registration -or $registration.Version -cne $fixture.Version -or
        [IO.Path]::TrimEndingDirectorySeparator([string]$registration.Path) -ine $installed -or
        $registration.Uninstall -notin @($uninstaller, ('"' + $uninstaller + '"'))) { throw 'Unexpected per-user Setup registration.' }
    Assert-MachineRegistrationAbsent
    $uninstallHandle = [IO.File]::OpenRead($uninstaller)
    try {
        if ($uninstallHandle.Length -eq 0) { throw 'Setup did not create an uninstaller.' }
        $payload = @{}
        try {
            foreach ($name in $payloadNames) {
                $file = Get-OrdinaryPath (Join-Path $installed $name) $false
                $payload[$name] = [IO.File]::OpenRead($file)
                if ((Get-StreamDigest $payload[$name]) -cne $fixture.Payload[$name]) { throw 'Installed bytes differ from the signed ZIP payload.' }
            }
            $stage = 'installed executable and companion'
            $app = Join-Path $installed 'Codeyard.exe'
            $version = Invoke-SetupProbeProcess $app @('--version') $scratch 15000
            if ($version.Stderr -cne '' -or $version.Stdout -cnotin @("codeyard $($fixture.Version)`n", "codeyard $($fixture.Version)`r`n")) { throw 'Unexpected installed application version.' }
            $companion = Invoke-SetupProbeProcess $app @('--check-database-driver') $scratch 15000
            if ($companion.Stdout -cne '' -or $companion.Stderr -cne '') { throw 'Unexpected installed companion output.' }
        } finally {
            foreach ($file in $payload.Values) { $file.Dispose() }
        }

        $stage = 'per-user uninstall'
        $null = Invoke-SetupProbeProcess $uninstaller @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') $scratch 110000 $uninstallHandle
    } finally { $uninstallHandle.Dispose() }

    $stage = 'per-user uninstall cleanup'
    $settling = [Diagnostics.Stopwatch]::StartNew()
    while (-not (Test-UninstallComplete $installed)) {
        if ($settling.ElapsedMilliseconds -ge 15000) { throw 'The per-user registration or product payload survived uninstall.' }
        Start-Sleep -Milliseconds 100
    }
    Assert-MachineRegistrationAbsent
    exit 0
} catch {
    [Console]::Error.WriteLine("Standard-user Setup probe failed at $stage.")
    exit 1
}
