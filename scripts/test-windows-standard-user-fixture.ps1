#Requires -Version 7.2
# Disposable standard Windows user and protected stage files for the standard-user Setup test
# (test-windows-standard-user-setup.ps1). Dot-source only on a disposable GitHub-hosted Windows runner.

$script:CodeyardStandardUserFixtures = @{}

function Assert-CodeyardStandardUserFixtureHost {
    if (-not $IsWindows -or -not [Environment]::Is64BitProcess -or $env:GITHUB_ACTIONS -cne 'true' -or
        $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
        throw 'The standard-user fixture requires a disposable GitHub-hosted Windows runner.'
    }
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        $principal = [Security.Principal.WindowsPrincipal]::new($identity)
        if ($identity.User.Value -eq 'S-1-5-18' -or
            -not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
            throw 'The standard-user fixture needs an elevated interactive account.'
        }
        return $identity.User.Value
    } finally {
        $identity.Dispose()
    }
}

function New-CodeyardStandardUserFixture {
    $null = Assert-CodeyardStandardUserFixtureHost
    $name = 'cysu' + [guid]::NewGuid().ToString('N').Substring(0, 16)
    if (@(Get-LocalUser -ErrorAction Stop | Where-Object Name -CEQ $name).Count -ne 0) {
        throw 'The selected disposable Windows account already exists.'
    }
    $secret = [Security.SecureString]::new()
    $random = [Security.Cryptography.RandomNumberGenerator]::GetBytes(24)
    try {
        foreach ($character in ('Cy!4' + [Convert]::ToHexString($random)).ToCharArray()) { $secret.AppendChar($character) }
        $secret.MakeReadOnly()
    } finally {
        [Array]::Clear($random, 0, $random.Length)
    }
    $fixture = $null
    try {
        $user = New-LocalUser -Name $name -Password $secret -Description 'Codeyard disposable Setup test user' -ErrorAction Stop
        $sid = $user.SID.Value
        $fixture = [pscustomobject]@{
            Account = $name
            Sid = $sid
            Credential = [pscredential]::new("$([Environment]::MachineName)\$name", $secret)
            Process = $null
        }
        $script:CodeyardStandardUserFixtures[$sid] = $fixture
        $users = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')
        $administrators = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')
        if (-not (Get-LocalGroupMember -SID $users -ErrorAction Stop | Where-Object { $_.SID.Value -ceq $sid })) {
            Add-LocalGroupMember -SID $users -Member $user -ErrorAction Stop
        }
        if (-not (Get-LocalGroupMember -SID $users -ErrorAction Stop | Where-Object { $_.SID.Value -ceq $sid }) -or
            (Get-LocalGroupMember -SID $administrators -ErrorAction Stop | Where-Object { $_.SID.Value -ceq $sid })) {
            throw 'The disposable account is outside the expected standard Windows user group.'
        }
        return $fixture
    } catch {
        if ($null -ne $fixture) {
            Remove-CodeyardStandardUserFixture -Fixture $fixture
        } else {
            $secret.Dispose()
        }
        throw
    }
}

function Assert-CodeyardStandardUserFixture($Fixture) {
    if ($null -eq $Fixture -or $Fixture.Account -cnotmatch '^cysu[0-9a-f]{16}$' -or
        $Fixture.Sid -cnotmatch '^S-1-5-21-(?:[0-9]+-){3}[0-9]+$' -or
        -not [object]::ReferenceEquals($script:CodeyardStandardUserFixtures[$Fixture.Sid], $Fixture)) {
        throw 'The worker does not own this disposable Windows account.'
    }
}

function Get-CodeyardStandardUserFixturePath([string]$Path, [bool]$Directory) {
    if ($Path -notmatch '^[A-Za-z]:\\' -or $Path.Contains('"') -or $Path.Contains("'") -or
        $Path -match '[\r\n]' -or -not [IO.Path]::IsPathFullyQualified($Path) -or
        -not [string]::Equals([IO.Path]::GetFullPath($Path), $Path, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'A standard-user fixture path must be a canonical absolute local path.'
    }
    $root = [IO.Path]::GetPathRoot($Path)
    if ([IO.DriveInfo]::new($root).DriveType -ne [IO.DriveType]::Fixed) {
        throw 'The standard-user fixture needs a fixed drive.'
    }
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction Stop
    if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'The standard-user fixture requires ordinary directories and files.'
    }
    $parent = if ($Directory) { $item.Parent } else { $item.Directory }
    while ($null -ne $parent) {
        if ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'The standard-user fixture path includes a reparse point.'
        }
        $parent = $parent.Parent
    }
    return $item.FullName
}

function Assert-CodeyardStandardUserFixtureAcl([string]$Path, [string]$OperatorSid, [bool]$ParentOnly) {
    $acl = Get-Acl -LiteralPath $Path -ErrorAction Stop
    $trusted = @('S-1-5-18', 'S-1-5-32-544', $OperatorSid)
    if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -notin $trusted) {
        throw 'The launched fixture needs an administrator-owned stage.'
    }
    $replaceMask = 0x500D0040
    $writeMask = if ($ParentOnly) { $replaceMask } else { $replaceMask -bor 0x116 }
    foreach ($rule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        if ($rule.AccessControlType -eq [Security.AccessControl.AccessControlType]::Allow -and
            -not ($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -and
            ([long]$rule.FileSystemRights -band $writeMask) -and $rule.IdentityReference.Value -notin $trusted) {
            throw 'An untrusted account can modify the launched fixture.'
        }
    }
}

function Start-CodeyardStandardUserFixtureProcess {
    param(
        [Parameter(Mandatory)]$Fixture,
        [Parameter(Mandatory)][string]$Executable,
        [Parameter(Mandatory)][string]$Script,
        [Parameter(Mandatory)][string]$Manifest,
        [Parameter(Mandatory)][string]$WorkingDirectory
    )
    $operator = Assert-CodeyardStandardUserFixtureHost
    Assert-CodeyardStandardUserFixture $Fixture
    if ($null -ne $Fixture.Process -and -not $Fixture.Process.HasExited) {
        throw 'The disposable standard-user probe is already running.'
    }
    $exe = Get-CodeyardStandardUserFixturePath $Executable $false
    $stage = Get-CodeyardStandardUserFixturePath $WorkingDirectory $true
    $probe = Get-CodeyardStandardUserFixturePath $Script $false
    $manifestPath = Get-CodeyardStandardUserFixturePath $Manifest $false
    if ($exe -ine (Join-Path $PSHOME 'pwsh.exe') -or [IO.Path]::GetExtension($probe) -ine '.ps1' -or
        [IO.Path]::GetExtension($manifestPath) -ine '.json' -or [IO.Path]::GetDirectoryName($probe) -ine $stage -or
        [IO.Path]::GetDirectoryName($manifestPath) -ine $stage) {
        throw 'The standard-user probe and manifest must be files in the protected stage.'
    }
    foreach ($path in @($stage, $probe, $manifestPath)) { Assert-CodeyardStandardUserFixtureAcl $path $operator $false }
    $ancestor = [IO.Directory]::GetParent($stage)
    while ($null -ne $ancestor -and $null -ne $ancestor.Parent) {
        Assert-CodeyardStandardUserFixtureAcl $ancestor.FullName $operator $true
        $ancestor = $ancestor.Parent
    }
    $arguments = '-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "{0}" -Manifest "{1}"' -f $probe, $manifestPath
    # With alternate credentials, UseNewEnvironment leaves the environment
    # block to Windows so the child receives its own user profile paths.
    $Fixture.Process = Start-Process -FilePath $exe -ArgumentList $arguments -WorkingDirectory $stage -Credential $Fixture.Credential `
        -LoadUserProfile -UseNewEnvironment -WindowStyle Hidden -PassThru -ErrorAction Stop
    return $Fixture.Process
}

function Remove-CodeyardStandardUserFixture {
    param([Parameter(Mandatory)]$Fixture)
    $null = Assert-CodeyardStandardUserFixtureHost
    Assert-CodeyardStandardUserFixture $Fixture
    if ($null -ne $Fixture.Process -and -not $Fixture.Process.HasExited) {
        throw 'The disposable standard-user process must exit before its profile is removed.'
    }
    $sid = [Security.Principal.SecurityIdentifier]::new($Fixture.Sid)
    $query = "SID = '$($Fixture.Sid)'"
    try {
        $deadline = [DateTime]::UtcNow.AddSeconds(25)
        do {
            $profiles = @(Get-CimInstance -ClassName Win32_UserProfile -Filter $query -ErrorAction Stop)
            if ($profiles.Count -le 1 -and ($profiles.Count -eq 0 -or -not $profiles[0].Loaded)) { break }
            Start-Sleep -Milliseconds 250
        } while ([DateTime]::UtcNow -lt $deadline)
        if ($profiles.Count -gt 1 -or ($profiles.Count -eq 1 -and ($profiles[0].Loaded -or $profiles[0].Special))) {
            throw 'The disposable Windows profile did not safely unload.'
        }
        if ($profiles.Count -eq 1) {
            $profilePath = $profiles[0].LocalPath
            if (-not [IO.Path]::IsPathFullyQualified($profilePath)) {
                throw 'The disposable Windows profile has an invalid path.'
            }
            Remove-CimInstance -InputObject $profiles[0] -ErrorAction Stop
            if (Test-Path -LiteralPath $profilePath -ErrorAction Stop) {
                throw 'The disposable Windows profile directory survived cleanup.'
            }
        }
        if (@(Get-CimInstance -ClassName Win32_UserProfile -Filter $query -ErrorAction Stop).Count -ne 0 -or
            (Test-Path -LiteralPath "Registry::HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\$($Fixture.Sid)")) {
            throw 'The disposable Windows profile registration survived cleanup.'
        }
    } finally {
        $user = @(Get-LocalUser -ErrorAction Stop | Where-Object { $_.SID.Value -ceq $Fixture.Sid })
        if ($user.Count -ne 0) {
            if ($user.Count -ne 1 -or $user[0].Name -cne $Fixture.Account) {
                throw 'The disposable Windows account no longer matches its fixture.'
            }
            Remove-LocalUser -SID $sid -ErrorAction Stop
        }
        if (@(Get-LocalUser -ErrorAction Stop | Where-Object { $_.SID.Value -ceq $Fixture.Sid -or $_.Name -ceq $Fixture.Account }).Count -ne 0) {
            throw 'The disposable Windows account survived cleanup.'
        }
    }
    if ($null -ne $Fixture.Process) { $Fixture.Process.Dispose() }
    $Fixture.Credential.Password.Dispose()
    $script:CodeyardStandardUserFixtures.Remove($Fixture.Sid)
}

function Initialize-WindowsFixtureFiles {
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

function Assert-WindowsFixtureAcl([string]$Path, [bool]$ParentOnly = $false) {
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

function Open-WindowsFixtureInput([string]$Path) {
    if ($Path -cnotmatch '\A[A-Za-z]:\\' -or [IO.Path]::GetFullPath($Path) -cne $Path) { throw 'Expected an absolute fixture input path.' }
    return [Codeyard.Test.MachineFiles]::Open($Path, $false, $false)
}

function Get-WindowsFixtureFile([string]$Path, [long]$Limit, [string]$Digest) {
    $handle = [Codeyard.Test.MachineFiles]::Open($Path, $false, $false)
    try {
        Assert-WindowsFixtureAcl $Path
        if ([Codeyard.Test.MachineFiles]::Digest($handle, $Limit, $null) -cne $Digest) { throw 'The installed fixture digest did not match.' }
        return [pscustomobject]@{ Path = $Path; Limit = $Limit; Digest = $Digest; Id = [Codeyard.Test.MachineFiles]::Identity($handle) }
    } finally { $handle.Dispose() }
}

function Remove-WindowsFixtureDirectory([string]$Path, [string]$Id) {
    Assert-WindowsFixtureAcl $Path
    $handle = [Codeyard.Test.MachineFiles]::Open($Path, $true, $true)
    try {
        if ([Codeyard.Test.MachineFiles]::Identity($handle) -cne $Id) {
            throw 'Refusing to delete a changed machine fixture directory.'
        }
        # Win32 refuses to delete a nonempty directory through this handle.
        [Codeyard.Test.MachineFiles]::Delete($handle)
    } finally { $handle.Dispose() }
}
