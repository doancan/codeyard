#Requires -Version 7.2
<#
.SYNOPSIS
Installs Codeyard database audit enrollment or managed database write policy on Windows.
.DESCRIPTION
Run from elevated PowerShell. The input is a v1 enrollment JSON file with a
public CA bundle. Credentials are provisioned separately for the Codeyard user.
Replace permits CA and credential-reference changes for the same installation
and normalized HTTPS origin. ValidateOnly reads the input without installing.
Policy mode validates through the installed signed Codeyard database driver.
Policy replacement requires the current installed file's SHA-256.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$InputPath,
    [switch]$Replace,
    [switch]$ValidateOnly,
    [switch]$Policy,
    [string]$ExpectedPublisher,
    [string]$ExpectedSha256
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Read-DatabaseAuditEnrollment([string]$Path) {
    $maxBytes = 64 * 1024
    $bytes = [byte[]]::new($maxBytes + 1)
    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $count = 0
        do {
            $read = $stream.Read($bytes, $count, $bytes.Length - $count)
            $count += $read
        } while ($read -ne 0 -and $count -lt $bytes.Length)
        if ($count -eq 0 -or $count -gt $maxBytes) {
            throw 'The public enrollment must be between 1 and 65536 bytes.'
        }
    } finally {
        $stream.Dispose()
    }
    try {
        $json = [System.Text.UTF8Encoding]::new($false, $true).GetString($bytes, 0, $count)
        $document = [System.Text.Json.JsonDocument]::Parse($json)
    } catch {
        throw 'Expected a UTF-8 JSON enrollment document.'
    }
    try {
        $root = $document.RootElement
        if ($root.ValueKind -ne [System.Text.Json.JsonValueKind]::Object) {
            throw 'The enrollment document must be a JSON object.'
        }
        $fields = [System.Collections.Generic.Dictionary[string,string]]::new()
        foreach ($property in $root.EnumerateObject()) {
            if ($property.Name -ceq 'version') {
                if ($property.Value.GetRawText() -cne '1') { throw 'Expected enrollment version 1.' }
                $value = '1'
            } elseif ($property.Name -cin @('url', 'installation', 'credential', 'ca_pem') -and
                    $property.Value.ValueKind -eq [System.Text.Json.JsonValueKind]::String) {
                $value = $property.Value.GetString()
            } else {
                throw 'The enrollment contains an unknown or invalid field.'
            }
            if (-not $fields.TryAdd($property.Name, $value)) { throw 'The enrollment contains a duplicate field.' }
        }
    } finally {
        $document.Dispose()
    }
    if ($fields.Count -ne 5) { throw 'All five public enrollment fields are required.' }
    if ($fields['installation'] -cnotmatch '\A[0-9a-f]{32}\z' -or $fields['credential'] -cnotmatch '\A[a-z0-9-]{1,64}\z') {
        throw 'The installation ID or credential reference is invalid.'
    }
    $url = $fields['url']
    if ($url.Length -gt 512 -or $url -cnotmatch '\Ahttps://(?<host>[A-Za-z0-9.-]+)(?::(?<port>[0-9]+))?/?\z') {
        throw 'The collector URL must be an HTTPS DNS origin.'
    }
    $collectorHost = $Matches['host'].ToLowerInvariant()
    $port = 443
    if ($Matches.ContainsKey('port') -and (-not [int]::TryParse($Matches['port'], [ref]$port) -or $port -lt 1 -or $port -gt 65535)) {
        throw 'The collector port is invalid.'
    }
    if ($collectorHost.EndsWith('.')) { $collectorHost = $collectorHost.Substring(0, $collectorHost.Length - 1) }
    $labels = $collectorHost.Split('.')
    $dnsLabel = '\A[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\z'
    $numericLabel = '\A(?:[0-9]+|0x[0-9a-f]+)\z'
    if ($collectorHost.Length -gt 253 -or @($labels -cnotmatch $dnsLabel).Count -ne 0 -or
        $labels[-1] -cmatch '\A[0-9]+\z' -or @($labels -cnotmatch $numericLabel).Count -eq 0) {
        throw 'The collector host must be a DNS name.'
    }
    $ca = $fields['ca_pem'].Trim([char[]]" `t`r`n")
    $certificatePattern = '\G[ \t\r\n]*-----BEGIN CERTIFICATE-----\r?\n(?:[A-Za-z0-9+/=]+\r?\n)+-----END CERTIFICATE-----'
    $certificates = [regex]::Matches($ca, $certificatePattern)
    if ($certificates.Count -lt 1 -or $certificates.Count -gt 16 -or
        ($certificates[-1].Index + $certificates[-1].Length) -ne $ca.Length) {
        throw 'Supply one to sixteen public PEM certificates, with no other PEM data.'
    }
    foreach ($match in $certificates) {
        try {
            $certificate = [System.Security.Cryptography.X509Certificates.X509Certificate2]::CreateFromPem($match.Value)
            $certificate.Dispose()
        } catch {
            throw 'The public enrollment contains an invalid PEM certificate.'
        }
    }
    $sha256 = [System.Security.Cryptography.SHA256]::Create()
    try {
        $digest = [Convert]::ToHexString($sha256.ComputeHash($bytes, 0, $count))
    } finally {
        $sha256.Dispose()
    }
    return [pscustomobject]@{
        Origin = "https://${collectorHost}:${port}"
        Installation = $fields['installation']
        Bytes = $bytes
        Length = $count
        Digest = $digest
    }
}

function Assert-SameDatabaseAuditBinding($Existing, $Replacement) {
    if ($Existing.Origin -cne $Replacement.Origin -or $Existing.Installation -cne $Replacement.Installation) {
        throw 'Replacement must preserve the collector origin and installation ID.'
    }
}

function Assert-DatabaseAuditWindowsAcl([string]$Path, [bool]$Directory, [bool]$ParentOnly = $false) {
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
        throw 'Expected an ordinary local directory or file without a reparse point.'
    }
    $acl = Get-Acl -LiteralPath $Path
    $descriptor = [System.Security.AccessControl.RawSecurityDescriptor]::new($acl.GetSecurityDescriptorBinaryForm(), 0)
    $admins = @('S-1-5-18', 'S-1-5-32-544')
    if ($null -eq $descriptor.Owner -or $descriptor.Owner.Value -notin $admins -or $null -eq $descriptor.DiscretionaryAcl) {
        throw 'Enrollment paths must be owned by SYSTEM or built-in Administrators and have a DACL.'
    }
    # Match the application's replacement and write masks. ProgramData may
    # allow unrelated child creation, but may not let a user delete Codeyard.
    $forbidden = if ($ParentOnly) { 0x500d0040 } else { 0x500d0156 }
    foreach ($ace in $descriptor.DiscretionaryAcl) {
        if ($ace.AceFlags -band [System.Security.AccessControl.AceFlags]::InheritOnly) { continue }
        if ($ace.AceType -eq [System.Security.AccessControl.AceType]::AccessDenied) { continue }
        if ($ace.AceType -ne [System.Security.AccessControl.AceType]::AccessAllowed -or
            (($ace.AccessMask -band $forbidden) -and $ace.SecurityIdentifier.Value -notin $admins)) {
            throw 'An enrollment path has an unsupported or untrusted write ACE.'
        }
    }
}

function Open-DatabaseAuditEnrollmentLock([string]$Directory) {
    $path = Join-Path $Directory '.database-audit-delivery.lock'
    if (Test-Path -LiteralPath $path) { Assert-DatabaseAuditWindowsAcl $path $false }
    $lockAcl = [System.Security.AccessControl.FileSecurity]::new()
    $lockAcl.SetSecurityDescriptorSddlForm('O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)')
    try {
        return [System.IO.FileSystemAclExtensions]::Create(
            [System.IO.FileInfo]::new($path),
            [System.IO.FileMode]::OpenOrCreate,
            [System.Security.AccessControl.FileSystemRights]::WriteData,
            [System.IO.FileShare]::None,
            4096,
            [System.IO.FileOptions]::None,
            $lockAcl
        )
    } catch [System.IO.IOException] {
        throw 'Another enrollment installation is in progress or the protected lock could not be opened.'
    }
}

function Get-DatabaseAuditEnrollmentStamp([string]$Path) {
    $item = Get-Item -LiteralPath $Path -Force
    return "$($item.CreationTimeUtc.Ticks):$($item.LastWriteTimeUtc.Ticks):$($item.Length)"
}

function Read-InstalledDatabaseAuditEnrollment([string]$Path) {
    Assert-DatabaseAuditWindowsAcl $Path $false
    $stamp = Get-DatabaseAuditEnrollmentStamp $Path
    $installed = Read-DatabaseAuditEnrollment $Path
    if ((Get-DatabaseAuditEnrollmentStamp $Path) -cne $stamp) {
        throw 'The installed enrollment changed during inspection.'
    }
    return [pscustomobject]@{ Stamp = $stamp; Content = $installed }
}

function Publish-DatabaseAuditEnrollment([string]$Parent, $Enrollment, [bool]$AllowReplacement) {
    $ancestors = Open-DatabaseManagedDirectoryChain $Parent -CheckAncestorAcl
    $directoryHandle = $null
    $lock = $null
    try {
        $directory = Initialize-DatabaseManagedDirectory $Parent
        $directoryHandle = [Codeyard.Policy.ProtectedPath]::Open($directory, $true)
        Assert-DatabaseAuditWindowsAcl $directory $true
        $destination = Join-Path $directory 'database-audit-delivery.json'
        $lock = Open-DatabaseAuditEnrollmentLock $directory
        return Publish-LockedDatabaseAuditEnrollment $directory $destination $Enrollment $AllowReplacement
    } finally {
        if ($null -ne $lock) { $lock.Dispose() }
        if ($null -ne $directoryHandle) { $directoryHandle.Dispose() }
        foreach ($handle in $ancestors) { $handle.Dispose() }
    }
}

function Initialize-DatabaseManagedDirectory([string]$Parent) {
    Assert-DatabaseAuditWindowsAcl $Parent $true $true
    $directory = Join-Path $Parent 'Codeyard'
    $directoryAcl = [System.Security.AccessControl.DirectorySecurity]::new()
    $directoryAcl.SetSecurityDescriptorSddlForm('O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)')
    # Apply the ACL when creating the directory under this shared parent.
    # An existing directory keeps its ACL and must pass the same check.
    [void][System.IO.FileSystemAclExtensions]::CreateDirectory($directoryAcl, $directory)
    Assert-DatabaseAuditWindowsAcl $directory $true
    return $directory
}

function Publish-LockedDatabaseAuditEnrollment([string]$Directory, [string]$Destination, $Enrollment, [bool]$AllowReplacement) {
    $existing = $null
    if (Test-Path -LiteralPath $Destination) {
        $existing = Read-InstalledDatabaseAuditEnrollment $Destination
        if ($existing.Content.Digest -ceq $Enrollment.Digest) { return 'unchanged' }
        if (-not $AllowReplacement) { throw 'Enrollment already exists. Use -Replace for the same collector and installation.' }
        Assert-SameDatabaseAuditBinding $existing.Content $Enrollment
    }

    return Publish-LockedDatabaseManagedFile $Directory $Destination $Enrollment $existing `
        { param($path) Read-InstalledDatabaseAuditEnrollment $path }
}

function Publish-LockedDatabaseManagedFile(
    [string]$Directory, [string]$Destination, $Document, $Existing, [scriptblock]$ReadInstalled
) {
    $prefix = '.' + [System.IO.Path]::GetFileNameWithoutExtension($Destination) + '-'
    $stage = Join-Path $Directory ($prefix + [guid]::NewGuid().ToString('N') + '.tmp')
    $fileAcl = [System.Security.AccessControl.FileSecurity]::new()
    $fileAcl.SetSecurityDescriptorSddlForm('O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FR;;;BU)')
    $published = $false
    try {
        $stream = [System.IO.FileSystemAclExtensions]::Create(
            [System.IO.FileInfo]::new($stage),
            [System.IO.FileMode]::CreateNew,
            [System.Security.AccessControl.FileSystemRights]::WriteData,
            [System.IO.FileShare]::None,
            4096,
            [System.IO.FileOptions]::None,
            $fileAcl
        )
        try {
            $stream.Write($Document.Bytes, 0, $Document.Length)
            $stream.Flush($true)
        } finally {
            $stream.Dispose()
        }
        Assert-DatabaseAuditWindowsAcl $stage $false
        if ($null -ne $Existing) {
            if (-not (Test-Path -LiteralPath $Destination)) { throw 'The installed file changed before replacement.' }
            $current = & $ReadInstalled $Destination
            if ($current.Stamp -cne $Existing.Stamp -or $current.Content.Digest -cne $Existing.Content.Digest) {
                throw 'The installed file changed before replacement.'
            }
        }
        # A same-directory rename publishes the fully written file. A first
        # installation fails if another installer publishes first.
        [System.IO.File]::Move($stage, $Destination, $null -ne $Existing)
        $published = $true
        return 'installed'
    } finally {
        if (-not $published -and [System.IO.File]::Exists($stage)) {
            [System.IO.File]::Delete($stage)
        }
    }
}

function Read-DatabaseWritePolicyBytes([string]$Path) {
    if (-not [System.IO.Path]::IsPathFullyQualified($Path)) { throw 'Supply an absolute policy JSON file path.' }
    $bytes = [byte[]]::new(16 * 1024 + 1)
    $stream = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read)
    try {
        $count = 0
        do {
            $read = $stream.Read($bytes, $count, $bytes.Length - $count)
            $count += $read
        } while ($read -ne 0 -and $count -lt $bytes.Length)
    } finally {
        $stream.Dispose()
    }
    if ($count -eq 0 -or $count -eq $bytes.Length) { throw 'Policy JSON must be between 1 byte and 16 KiB.' }
    $sha256 = [System.Security.Cryptography.SHA256]::Create()
    try {
        $digest = [Convert]::ToHexString($sha256.ComputeHash($bytes, 0, $count)).ToLowerInvariant()
    } finally {
        $sha256.Dispose()
    }
    return [pscustomobject]@{ Bytes = $bytes; Length = $count; Digest = $digest }
}

function Read-InstalledDatabaseWritePolicy([string]$Path) {
    Assert-DatabaseAuditWindowsAcl $Path $false
    $stamp = Get-DatabaseAuditEnrollmentStamp $Path
    $installed = Read-DatabaseWritePolicyBytes $Path
    Assert-DatabaseAuditWindowsAcl $Path $false
    if ((Get-DatabaseAuditEnrollmentStamp $Path) -cne $stamp) {
        throw 'The installed policy changed during inspection.'
    }
    return [pscustomobject]@{ Stamp = $stamp; Content = $installed }
}

function Publish-DatabaseWritePolicy([string]$Parent, $Policy, [string]$ExpectedSha256) {
    $ancestors = Open-DatabaseManagedDirectoryChain $Parent
    $directoryHandle = $null
    $lock = $null
    try {
        $directory = Initialize-DatabaseManagedDirectory $Parent
        $directoryHandle = [Codeyard.Policy.ProtectedPath]::Open($directory, $true)
        Assert-DatabaseAuditWindowsAcl $directory $true
        $destination = Join-Path $directory 'database-policy.json'
        $lock = Open-DatabaseAuditEnrollmentLock $directory
        $existing = $null
        if (Test-Path -LiteralPath $destination) {
            $existing = Read-InstalledDatabaseWritePolicy $destination
            if ($existing.Content.Digest -ceq $Policy.Digest) { return 'unchanged' }
        }
        if ([string]::IsNullOrEmpty($ExpectedSha256)) {
            if ($null -ne $existing) { throw 'A policy already exists. Use -Replace with -ExpectedSha256 to replace it.' }
        } elseif ($null -eq $existing -or $existing.Content.Digest -cne $ExpectedSha256) {
            throw 'The installed policy does not match the expected SHA-256.'
        }
        return Publish-LockedDatabaseManagedFile $directory $destination $Policy $existing `
            { param($path) Read-InstalledDatabaseWritePolicy $path }
    } finally {
        if ($null -ne $lock) { $lock.Dispose() }
        if ($null -ne $directoryHandle) { $directoryHandle.Dispose() }
        foreach ($handle in $ancestors) { $handle.Dispose() }
    }
}

function Open-DatabaseManagedDirectoryChain([string]$Path, [switch]$CheckAncestorAcl) {
    if ($Path -cnotmatch '\A[A-Za-z]:\\' -or [System.IO.Path]::GetFullPath($Path) -cne $Path) {
        throw 'Expected an absolute local Windows directory for managed database configuration.'
    }
    $root = [System.IO.Path]::GetPathRoot($Path)
    if ([System.IO.DriveInfo]::new($root).DriveType -ne [System.IO.DriveType]::Fixed) {
        throw 'Managed database configuration requires a fixed local Windows drive.'
    }
    if (-not ('Codeyard.Policy.ProtectedPath' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Codeyard.Policy {
    public static class ProtectedPath {
        [StructLayout(LayoutKind.Sequential)]
        private struct Attributes {
            public uint FileAttributes, ReparseTag;
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
        private static extern SafeFileHandle CreateFileW(string name, uint access, uint sharing,
            IntPtr security, uint disposition, uint flags, IntPtr template);

        [DllImport("kernel32.dll", ExactSpelling = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool GetFileInformationByHandleEx(SafeFileHandle handle, int infoClass,
            out Attributes information, uint size);

        public static SafeFileHandle Open(string path, bool directory) {
            const uint listDirectory = 0x1, readAttributes = 0x80, genericRead = 0x80000000;
            const uint shareRead = 1, shareWrite = 2, openExisting = 3;
            const uint openReparsePoint = 0x00200000, backupSemantics = 0x02000000;
            const uint directoryAttribute = 0x10, reparsePointAttribute = 0x400;
            const int fileAttributeTagInfo = 9;
            // Directory listing access makes the handle participate in delete-sharing checks.
            var file = CreateFileW(path, directory ? listDirectory | readAttributes : genericRead,
                directory ? shareRead | shareWrite : shareRead, IntPtr.Zero, openExisting,
                openReparsePoint | (directory ? backupSemantics : 0), IntPtr.Zero);
            if (!file.IsInvalid && GetFileInformationByHandleEx(file, fileAttributeTagInfo, out var info, 8) &&
                (info.FileAttributes & reparsePointAttribute) == 0 &&
                ((info.FileAttributes & directoryAttribute) != 0) == directory)
                return file;
            file.Dispose();
            throw new IOException("Expected an ordinary local directory or file without a reparse point.");
        }
    }
}
'@
    }
    $ancestors = [System.Collections.Generic.Stack[string]]::new()
    $directory = [System.IO.DirectoryInfo]::new($Path)
    while ($null -ne $directory) {
        $ancestors.Push($directory.FullName)
        $directory = $directory.Parent
    }
    $handles = [System.Collections.Generic.List[Microsoft.Win32.SafeHandles.SafeFileHandle]]::new()
    try {
        # Hold each ancestor from the drive root without delete sharing before
        # opening the next component. No component is followed through a reparse point.
        foreach ($ancestor in $ancestors) {
            $handles.Add([Codeyard.Policy.ProtectedPath]::Open($ancestor, $true))
            if ($CheckAncestorAcl -and $ancestor -ine $root) {
                Assert-DatabaseAuditWindowsAcl $ancestor $true $true
            }
        }
        return ,$handles
    } catch {
        foreach ($handle in $handles) { $handle.Dispose() }
        throw
    }
}

function Invoke-DatabaseWritePolicyValidation([string]$Parent, $Policy, [string]$ExpectedPublisher) {
    $product = Join-Path $Parent 'Codeyard'
    $tools = Join-Path $product 'AdminTools'
    $ancestors = Open-DatabaseManagedDirectoryChain $tools
    try {
        Assert-DatabaseAuditWindowsAcl $Parent $true $true
        Assert-DatabaseAuditWindowsAcl $product $true
        Assert-DatabaseAuditWindowsAcl $tools $true
        $driver = Join-Path $tools 'codeyard-database-driver.exe'
        # Deny concurrent writes and deletion between signature inspection and process exit.
        $verifiedFile = [Codeyard.Policy.ProtectedPath]::Open($driver, $false)
        try {
            Assert-DatabaseAuditWindowsAcl $driver $false
            Assert-WindowsAuthenticode $driver $ExpectedPublisher
            Invoke-DatabaseWritePolicyDiagnostic $driver $Policy
        } finally {
            $verifiedFile.Dispose()
        }
    } finally {
        foreach ($handle in $ancestors) { $handle.Dispose() }
    }
}

function Invoke-DatabaseWritePolicyDiagnostic([string]$Driver, $Policy) {
    $system = [Environment]::SystemDirectory
    $windows = [System.IO.Directory]::GetParent($system).FullName
    $info = [System.Diagnostics.ProcessStartInfo]::new($Driver)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.WorkingDirectory = $system
    $info.Environment.Clear()
    $info.Environment['SystemRoot'] = $windows
    $info.Environment['windir'] = $windows
    $info.Environment['PATH'] = $system
    $info.ArgumentList.Add('--check-database-write-policy')
    $info.ArgumentList.Add('--validate-stdin')
    $info.RedirectStandardInput = $true
    $info.StandardInputEncoding = [System.Text.UTF8Encoding]::new($false)
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $info
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $timeLimit = [TimeSpan]::FromSeconds(8)
    $started = $false
    try {
        $started = $process.Start()
        if (-not $started) { throw 'The managed policy validator could not start.' }
        [void]$process.StandardError.BaseStream.CopyToAsync([System.IO.Stream]::Null)
        $send = $process.StandardInput.BaseStream.WriteAsync($Policy.Bytes, 0, $Policy.Length)
        $remaining = $timeLimit - $clock.Elapsed
        if ($remaining -le [TimeSpan]::Zero -or -not $send.Wait($remaining)) { throw 'The managed policy validator timed out.' }
        $process.StandardInput.Close()
        $reply = [byte[]]::new(128)
        $count = 0
        while ($count -lt $reply.Length) {
            $read = $process.StandardOutput.BaseStream.ReadAsync($reply, $count, $reply.Length - $count)
            $remaining = $timeLimit - $clock.Elapsed
            if ($remaining -le [TimeSpan]::Zero -or -not $read.Wait($remaining)) { throw 'The managed policy validator timed out.' }
            if ($read.Result -eq 0) { break }
            $count += $read.Result
        }
        $remaining = [int][Math]::Max(0, ($timeLimit - $clock.Elapsed).TotalMilliseconds)
        if (-not $process.WaitForExit($remaining)) { throw 'The managed policy validator timed out.' }
        $status = [System.Text.Encoding]::ASCII.GetString($reply, 0, $count)
        if ($process.ExitCode -ne 0 -or $status -cne ('{"version":1,"status":"policy_valid"}' + "`n")) {
            throw 'The Codeyard database driver rejected the policy JSON.'
        }
    } catch [System.ComponentModel.Win32Exception], [System.IO.IOException], [System.AggregateException] {
        throw 'The managed policy validator could not complete.'
    } finally {
        if ($started -and -not $process.HasExited) {
            try {
                $process.Kill($true)
                [void]$process.WaitForExit(1000)
            } catch [System.InvalidOperationException] {
                # The verifier raced with termination.
            }
        }
        $process.Dispose()
    }
}

if ($Replace -and $ValidateOnly) { throw '-Replace and -ValidateOnly cannot be combined.' }
if ($Policy) {
    if ([string]::IsNullOrWhiteSpace($ExpectedPublisher)) { throw '-Policy requires -ExpectedPublisher.' }
    if ($Replace -and $ExpectedSha256 -cnotmatch '\A[0-9a-f]{64}\z') {
        throw '-Policy -Replace requires -ExpectedSha256 with 64 lowercase hexadecimal digits.'
    }
    if (-not [System.IO.Path]::IsPathFullyQualified($InputPath)) { throw 'Supply an absolute policy JSON file path.' }
}
if ($PSBoundParameters.ContainsKey('ExpectedSha256') -and -not ($Policy -and $Replace)) {
    throw '-ExpectedSha256 requires -Policy -Replace.'
}
if (-not $Policy -and $PSBoundParameters.ContainsKey('ExpectedPublisher')) { throw '-ExpectedPublisher requires -Policy.' }
$inputFile = Get-Item -LiteralPath $InputPath -Force
if ($inputFile -isnot [System.IO.FileInfo] -or ($inputFile.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
    throw 'Supply a regular managed JSON file.'
}
if ($Policy) {
    if (-not $IsWindows) { throw 'Write policy validation requires Windows and the installed signed Codeyard database driver.' }
    if (-not $ValidateOnly) {
        $principal = [System.Security.Principal.WindowsPrincipal]::new([System.Security.Principal.WindowsIdentity]::GetCurrent())
        if (-not $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)) {
            throw 'Run policy installation from elevated PowerShell.'
        }
    }
    $programData = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)
    . (Join-Path $PSScriptRoot 'verify-windows-authenticode.ps1')
    $document = Read-DatabaseWritePolicyBytes $inputFile.FullName
    Invoke-DatabaseWritePolicyValidation $programData $document $ExpectedPublisher
    $status = if ($ValidateOnly) { 'valid' } else { Publish-DatabaseWritePolicy $programData $document $ExpectedSha256 }
    [ordered]@{ version = 1; status = $status } | ConvertTo-Json -Compress
    return
}
$enrollment = Read-DatabaseAuditEnrollment $inputFile.FullName
if ($ValidateOnly) {
    [ordered]@{ version = 1; status = 'valid' } | ConvertTo-Json -Compress
    return
}
if (-not $IsWindows) { throw 'Enrollment installation requires Windows.' }
$principal = [System.Security.Principal.WindowsPrincipal]::new([System.Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run enrollment installation from elevated PowerShell.'
}
$programData = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)
if (-not [System.IO.Path]::IsPathFullyQualified($programData)) { throw 'Windows ProgramData is unavailable.' }
$status = Publish-DatabaseAuditEnrollment $programData $enrollment $Replace.IsPresent
[ordered]@{ version = 1; status = $status } | ConvertTo-Json -Compress
