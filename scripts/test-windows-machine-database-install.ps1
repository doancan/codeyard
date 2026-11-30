#Requires -Version 7.2
# Disposable GitHub-hosted fixture for the actual ProgramData installers.
$script:CodeyardMachineInstaller = Join-Path $PSScriptRoot 'install-windows-database-audit-enrollment.ps1'
$script:CodeyardMachineAuthenticode = Join-Path $PSScriptRoot 'verify-windows-authenticode.ps1'
$script:CodeyardMachineLockName = '.database-audit-delivery.lock'

function Initialize-WindowsMachineDatabaseNative {
    if ('Codeyard.Test.MachineFiles' -as [type]) { return }
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using Microsoft.Win32.SafeHandles;

namespace Codeyard.Test {
    public static class MachineFiles {
        [StructLayout(LayoutKind.Sequential)]
        private struct SecurityAttributes {
            public int Length;
            public IntPtr Descriptor;
            public int Inherit;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct FileInformation {
            public uint Attributes, CreationLow, CreationHigh, AccessLow, AccessHigh, WriteLow, WriteHigh;
            public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
        }

        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool ConvertStringSecurityDescriptorToSecurityDescriptorW(string sddl, uint revision,
            out IntPtr descriptor, IntPtr size);

        [DllImport("kernel32.dll", ExactSpelling = true)]
        private static extern IntPtr LocalFree(IntPtr allocation);

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool CreateDirectoryW(string path, ref SecurityAttributes attributes);

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
        private static extern SafeFileHandle CreateFileW(string path, uint access, uint share,
            IntPtr attributes, uint disposition, uint flags, IntPtr template);

        [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool GetFileInformationByHandle(SafeFileHandle handle, out FileInformation info);

        [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
        [return: MarshalAs(UnmanagedType.Bool)]
        private static extern bool SetFileInformationByHandle(SafeFileHandle handle, int infoClass, ref byte value, uint size);

        public static void ReserveDirectory(string path) {
            const string directoryAcl = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
            if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(directoryAcl, 1, out var descriptor, IntPtr.Zero))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            try {
                var attributes = new SecurityAttributes { Length = Marshal.SizeOf<SecurityAttributes>(), Descriptor = descriptor };
                // Unlike Directory.CreateDirectory, this fails on every existing path entry.
                if (!CreateDirectoryW(path, ref attributes))
                    throw new IOException("Could not exclusively reserve the machine fixture directory.");
            } finally {
                LocalFree(descriptor);
            }
        }

        public static SafeFileHandle Open(string path, bool directory, bool delete) {
            const uint listDirectory = 0x1, readAttributes = 0x80, genericRead = 0x80000000, deleteAccess = 0x10000;
            const uint shareRead = 1, shareWrite = 2, openExisting = 3;
            const uint openReparsePoint = 0x00200000, backupSemantics = 0x02000000;
            const uint directoryAttribute = 0x10, reparsePoint = 0x400;
            var handle = CreateFileW(path, (directory ? listDirectory | readAttributes : genericRead) | (delete ? deleteAccess : 0),
                directory && !delete ? shareRead | shareWrite : shareRead, IntPtr.Zero, openExisting,
                openReparsePoint | (directory ? backupSemantics : 0), IntPtr.Zero);
            if (!handle.IsInvalid && GetFileInformationByHandle(handle, out var info) &&
                (info.Attributes & reparsePoint) == 0 && ((info.Attributes & directoryAttribute) != 0) == directory &&
                (directory || info.Links == 1))
                return handle;
            handle.Dispose();
            throw new IOException("Expected an ordinary single-linked machine fixture file or directory.");
        }

        public static string Identity(SafeFileHandle handle) {
            if (!GetFileInformationByHandle(handle, out var info))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            return $"{info.Volume:x8}:{info.IndexHigh:x8}{info.IndexLow:x8}";
        }

        public static string Digest(SafeFileHandle handle, long limit, Stream output) {
            long length = RandomAccess.GetLength(handle);
            if (length > limit)
                throw new IOException("Machine fixture file exceeded its size limit.");
            using var sha = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            var bytes = new byte[64 * 1024];
            for (long offset = 0; offset < length;) {
                int count = RandomAccess.Read(handle, bytes.AsSpan(0, (int)Math.Min(bytes.Length, length - offset)), offset);
                if (count <= 0)
                    throw new IOException("Machine fixture file changed during inspection.");
                sha.AppendData(bytes, 0, count);
                output?.Write(bytes, 0, count);
                offset += count;
            }
            if (RandomAccess.GetLength(handle) != length)
                throw new IOException("Machine fixture file changed during inspection.");
            return Convert.ToHexString(sha.GetHashAndReset()).ToLowerInvariant();
        }

        public static void Delete(SafeFileHandle handle) {
            byte deleteFile = 1; // FILE_DISPOSITION_INFO.DeleteFile is a Win32 BOOLEAN.
            if (!SetFileInformationByHandle(handle, 4, ref deleteFile, 1))
                throw new Win32Exception(Marshal.GetLastWin32Error());
        }
    }
}
'@
}

function Assert-WindowsMachineDatabaseAcl([string]$Path, [bool]$ParentOnly = $false) {
    $acl = Get-Acl -LiteralPath $Path -ErrorAction Stop
    $raw = [System.Security.AccessControl.RawSecurityDescriptor]::new($acl.GetSecurityDescriptorBinaryForm(), 0)
    $admins = @('S-1-5-18', 'S-1-5-32-544')
    if ($null -eq $raw.Owner -or $raw.Owner.Value -notin $admins -or $null -eq $raw.DiscretionaryAcl) {
        throw 'The machine fixture needs an administrator-owned path with a DACL.'
    }
    $forbidden = if ($ParentOnly) { 0x500d0040 } else { 0x500d0156 }
    foreach ($ace in $raw.DiscretionaryAcl) {
        if ($ace.AceFlags -band [System.Security.AccessControl.AceFlags]::InheritOnly) { continue }
        if ($ace.AceType -eq [System.Security.AccessControl.AceType]::AccessDenied) { continue }
        if ($ace.AceType -ne [System.Security.AccessControl.AceType]::AccessAllowed -or
            (($ace.AccessMask -band $forbidden) -and $ace.SecurityIdentifier.Value -notin $admins)) {
            throw 'The machine fixture path has an untrusted write ACE.'
        }
    }
}

function New-WindowsMachineDatabaseFixture {
    if (-not $IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
        throw 'The fixed-path machine fixture requires a disposable GitHub-hosted Windows runner.'
    }
    $principal = [System.Security.Principal.WindowsPrincipal]::new([System.Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'The fixed-path machine fixture requires an elevated Windows runner.'
    }
    Initialize-WindowsMachineDatabaseNative
    $parent = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonApplicationData)
    if ($parent -cnotmatch '\A[A-Za-z]:\\' -or [IO.Path]::GetFullPath($parent) -cne $parent -or
        [IO.DriveInfo]::new([IO.Path]::GetPathRoot($parent)).DriveType -ne [IO.DriveType]::Fixed) {
        throw 'The machine fixture requires fixed local ProgramData.'
    }
    $path = Join-Path $parent 'Codeyard'
    $ancestorPaths = [Collections.Generic.Stack[string]]::new()
    for ($entry = [IO.DirectoryInfo]::new($parent); $null -ne $entry; $entry = $entry.Parent) { $ancestorPaths.Push($entry.FullName) }
    $ancestors = [Collections.Generic.List[Microsoft.Win32.SafeHandles.SafeFileHandle]]::new()
    $product = $null
    try {
        foreach ($ancestor in $ancestorPaths) { $ancestors.Add([Codeyard.Test.MachineFiles]::Open($ancestor, $true, $false)) }
        Assert-WindowsMachineDatabaseAcl $parent $true
        [Codeyard.Test.MachineFiles]::ReserveDirectory($path)
        $product = [Codeyard.Test.MachineFiles]::Open($path, $true, $false)
        Assert-WindowsMachineDatabaseAcl $path
        return [pscustomobject]@{
            Path = $path; Product = $product; ProductId = [Codeyard.Test.MachineFiles]::Identity($product); Ancestors = $ancestors
            Tools = $null; ToolsId = $null; Enrollment = $null; Policy = $null; Driver = $null; Lock = $null; Publisher = $null
        }
    } catch {
        if ($product) { $product.Dispose() }
        foreach ($handle in $ancestors) { $handle.Dispose() }
        throw
    }
}

function Open-WindowsMachineDatabaseInput([string]$Path) {
    if ($Path -cnotmatch '\A[A-Za-z]:\\' -or [IO.Path]::GetFullPath($Path) -cne $Path) { throw 'Expected an absolute fixture input path.' }
    return [Codeyard.Test.MachineFiles]::Open($Path, $false, $false)
}

function Get-WindowsMachineDatabaseFile([string]$Path, [long]$Limit, [string]$Digest) {
    $handle = [Codeyard.Test.MachineFiles]::Open($Path, $false, $false)
    try {
        Assert-WindowsMachineDatabaseAcl $Path
        if ([Codeyard.Test.MachineFiles]::Digest($handle, $Limit, $null) -cne $Digest) { throw 'The installed fixture digest did not match.' }
        return [pscustomobject]@{ Path = $Path; Limit = $Limit; Digest = $Digest; Id = [Codeyard.Test.MachineFiles]::Identity($handle) }
    } finally { $handle.Dispose() }
}

function Register-WindowsMachineDatabaseLock($Fixture) {
    $empty = 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'
    $lock = Get-WindowsMachineDatabaseFile (Join-Path $Fixture.Path $script:CodeyardMachineLockName) 0 $empty
    if ($Fixture.Lock -and $Fixture.Lock.Id -cne $lock.Id) { throw 'The fixture installer lock changed identity.' }
    $Fixture.Lock = $lock
}

function Assert-WindowsMachineInstallerReceipt($Output) {
    if (($Output -join "`n") -cne '{"version":1,"status":"installed"}') { throw 'The production installer did not confirm a new publication.' }
}

function Install-WindowsMachineAuditEnrollment($Fixture, [string]$InputPath) {
    if ($Fixture.Enrollment) { throw 'The fixture already installed audit enrollment.' }
    $inputHandle = Open-WindowsMachineDatabaseInput $InputPath
    try {
        $limit = 64 * 1024
        $digest = [Codeyard.Test.MachineFiles]::Digest($inputHandle, $limit, $null)
        Assert-WindowsMachineInstallerReceipt (& $script:CodeyardMachineInstaller -InputPath $InputPath)
        Register-WindowsMachineDatabaseLock $Fixture
        $Fixture.Enrollment = Get-WindowsMachineDatabaseFile (Join-Path $Fixture.Path 'database-audit-delivery.json') $limit $digest
        return 'installed'
    } finally { $inputHandle.Dispose() }
}

function Install-WindowsMachineDatabasePolicy($Fixture, [string]$InputPath, [string]$DriverPath, [string]$ExpectedPublisher, [string]$ExpectedDriverSha256) {
    if ($Fixture.Tools -or $ExpectedDriverSha256 -cnotmatch '\A[0-9a-f]{64}\z' -or
        [IO.Path]::GetFileName($DriverPath) -ine 'codeyard-database-driver.exe') { throw 'Expected the exact signed installed database driver.' }
    . $script:CodeyardMachineAuthenticode
    $source = Open-WindowsMachineDatabaseInput $DriverPath
    try {
        $limit = 128 * 1024 * 1024
        if ([Codeyard.Test.MachineFiles]::Digest($source, $limit, $null) -cne $ExpectedDriverSha256) {
            throw 'The signed driver does not match the verified package digest.'
        }
        Assert-WindowsAuthenticode $DriverPath $ExpectedPublisher
        $tools = Join-Path $Fixture.Path 'AdminTools'
        [Codeyard.Test.MachineFiles]::ReserveDirectory($tools)
        $Fixture.Tools = [Codeyard.Test.MachineFiles]::Open($tools, $true, $false)
        $Fixture.ToolsId = [Codeyard.Test.MachineFiles]::Identity($Fixture.Tools)
        Assert-WindowsMachineDatabaseAcl $tools
        $driver = Join-Path $tools 'codeyard-database-driver.exe'
        $acl = [System.Security.AccessControl.FileSecurity]::new()
        $acl.SetSecurityDescriptorSddlForm('O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200a9;;;BU)')
        $output = [IO.FileSystemAclExtensions]::Create([IO.FileInfo]::new($driver), [IO.FileMode]::CreateNew,
            [System.Security.AccessControl.FileSystemRights]::WriteData, [IO.FileShare]::None, 4096, [IO.FileOptions]::None, $acl)
        try {
            if ([Codeyard.Test.MachineFiles]::Digest($source, $limit, $output) -cne $ExpectedDriverSha256) {
                throw 'The signed driver changed during staging.'
            }
            $output.Flush($true)
        } finally { $output.Dispose() }
        $Fixture.Driver = Get-WindowsMachineDatabaseFile $driver $limit $ExpectedDriverSha256
        $Fixture.Publisher = $ExpectedPublisher
    } finally { $source.Dispose() }
    return Invoke-WindowsMachineDatabasePolicy $Fixture $InputPath $null
}

function Set-WindowsMachineDatabasePolicy($Fixture, [string]$InputPath, [string]$ExpectedSha256) {
    if (-not $Fixture.Policy -or $ExpectedSha256 -cnotmatch '\A[0-9a-f]{64}\z') { throw 'Expected the previous machine policy digest.' }
    return Invoke-WindowsMachineDatabasePolicy $Fixture $InputPath $ExpectedSha256
}

function Invoke-WindowsMachineDatabasePolicy($Fixture, [string]$InputPath, [string]$Expected) {
    $inputHandle = Open-WindowsMachineDatabaseInput $InputPath
    $driverHandle = $null
    try {
        $driverHandle = [Codeyard.Test.MachineFiles]::Open($Fixture.Driver.Path, $false, $false)
        if ([Codeyard.Test.MachineFiles]::Identity($driverHandle) -cne $Fixture.Driver.Id -or
            [Codeyard.Test.MachineFiles]::Digest($driverHandle, $Fixture.Driver.Limit, $null) -cne $Fixture.Driver.Digest) {
            throw 'The exact staged driver changed before policy validation.'
        }
        $limit = 16 * 1024
        $digest = [Codeyard.Test.MachineFiles]::Digest($inputHandle, $limit, $null)
        $destination = Join-Path $Fixture.Path 'database-policy.json'
        if ($Fixture.Policy) {
            $old = Get-WindowsMachineDatabaseFile $destination $limit $Fixture.Policy.Digest
            if ($old.Id -cne $Fixture.Policy.Id -or $digest -ceq $old.Digest) { throw 'Expected a distinct replacement for the original fixture policy.' }
        }
        $options = @{ InputPath = $InputPath; Policy = $true; ExpectedPublisher = $Fixture.Publisher }
        if ($Expected) { $options.Replace = $true; $options.ExpectedSha256 = $Expected }
        try {
            $result = & $script:CodeyardMachineInstaller @options
        } catch {
            if (-not $Fixture.Policy -or $Expected -ceq $old.Digest -or
                $_.Exception.Message -cne 'The installed policy does not match the expected SHA-256.') { throw }
            $unchanged = Get-WindowsMachineDatabaseFile $destination $limit $old.Digest
            if ($unchanged.Id -cne $old.Id) { throw 'The stale change altered the machine policy.' }
            Register-WindowsMachineDatabaseLock $Fixture
            return 'rejected'
        }
        Assert-WindowsMachineInstallerReceipt $result
        Register-WindowsMachineDatabaseLock $Fixture
        $installed = Get-WindowsMachineDatabaseFile $destination $limit $digest
        if ($Fixture.Policy -and ($Expected -cne $old.Digest -or $installed.Id -ceq $old.Id)) { throw 'The machine policy replacement was not atomic.' }
        $Fixture.Policy = $installed
        return 'installed'
    } finally {
        if ($driverHandle) { $driverHandle.Dispose() }
        $inputHandle.Dispose()
    }
}

function Remove-WindowsMachineDatabaseFile($Owned) {
    if (-not $Owned) { return }
    Assert-WindowsMachineDatabaseAcl $Owned.Path
    $handle = [Codeyard.Test.MachineFiles]::Open($Owned.Path, $false, $true)
    try {
        if ([Codeyard.Test.MachineFiles]::Identity($handle) -cne $Owned.Id -or
            [Codeyard.Test.MachineFiles]::Digest($handle, $Owned.Limit, $null) -cne $Owned.Digest) {
            throw 'Refusing to delete a changed machine fixture file.'
        }
        [Codeyard.Test.MachineFiles]::Delete($handle)
    } finally { $handle.Dispose() }
}

function Remove-WindowsMachineDatabaseDirectory([string]$Path, [string]$Id) {
    Assert-WindowsMachineDatabaseAcl $Path
    $handle = [Codeyard.Test.MachineFiles]::Open($Path, $true, $true)
    try {
        if ([Codeyard.Test.MachineFiles]::Identity($handle) -cne $Id) {
            throw 'Refusing to delete a changed machine fixture directory.'
        }
        # Win32 refuses to delete a nonempty directory through this handle.
        [Codeyard.Test.MachineFiles]::Delete($handle)
    } finally { $handle.Dispose() }
}

function Remove-WindowsMachineDatabaseFixture($Fixture) {
    if (-not $Fixture) { return }
    try {
        Remove-WindowsMachineDatabaseFile $Fixture.Enrollment
        Remove-WindowsMachineDatabaseFile $Fixture.Policy
        Remove-WindowsMachineDatabaseFile $Fixture.Driver
        if ($Fixture.Tools) {
            $Fixture.Tools.Dispose()
            Remove-WindowsMachineDatabaseDirectory (Join-Path $Fixture.Path 'AdminTools') $Fixture.ToolsId
        }
        Remove-WindowsMachineDatabaseFile $Fixture.Lock
        $Fixture.Product.Dispose()
        Remove-WindowsMachineDatabaseDirectory $Fixture.Path $Fixture.ProductId
    } finally {
        if ($Fixture.Tools) { $Fixture.Tools.Dispose() }
        $Fixture.Product.Dispose()
        foreach ($handle in $Fixture.Ancestors) { $handle.Dispose() }
    }
}
