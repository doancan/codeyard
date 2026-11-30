#Requires -Version 7.2
# Provision fixed-path MariaDB tools on a disposable hosted runner for the duration of a test.

function Get-WindowsMariaDbRecoveryEntries([IO.Compression.ZipArchive]$Archive) {
    $prefix = 'mariadb-11.8.10-winx64/'
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $total = 0L
    if ($Archive.Entries.Count -gt 1000) { throw 'The MariaDB archive has too many entries.' }
    foreach ($entry in $Archive.Entries) {
        if (-not $entry.FullName.StartsWith($prefix, [StringComparison]::Ordinal)) {
            throw 'The MariaDB archive contains an unexpected root.'
        }
        $directory = $entry.FullName.EndsWith('/')
        $name = $entry.FullName.Substring($prefix.Length).TrimEnd('/')
        if (-not $name -and $directory -and $entry.FullName -ceq $prefix -and $entry.Length -eq 0) { continue }
        $expectedKind = if ($directory) { 0x4000 } else { 0x8000 }
        $actualKind = ($entry.ExternalAttributes -shr 16) -band 0xf000
        if (($actualKind -ne 0 -and $actualKind -ne $expectedKind) -or ($entry.ExternalAttributes -band 0x400) -or
            ($directory -and ($entry.Length -ne 0 -or $entry.FullName.EndsWith('//')))) {
            throw 'The MariaDB archive contains an unsupported file type.'
        }
        foreach ($part in $name.Split('/')) {
            if ($part -cnotmatch '\A[A-Za-z0-9_. ()+\-]+\z' -or $part -match '[ .]\z' -or
                $part -match '\A(?:CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9])(?:\.|\z)') {
                throw 'The MariaDB archive contains an unsafe Windows path.'
            }
        }
        if ($name.Length -gt 180 -or -not $seen.Add($name)) {
            throw 'The MariaDB archive contains an invalid or duplicate path.'
        }
        $total += $entry.Length
        if ($total -gt 500MB) { throw 'The MariaDB archive exceeds its extraction limit.' }
        [pscustomobject]@{ Name = $name; Directory = $directory; Entry = $entry }
    }
}

function Assert-WindowsMysqlRecoveryPath([string]$Path, [bool]$Directory, [bool]$ParentOnly = $false) {
    $handle = [Codeyard.Test.MachineFiles]::Open($Path, $Directory, $false)
    try {
        $acl = Get-Acl -LiteralPath $Path
        $raw = [Security.AccessControl.RawSecurityDescriptor]::new($acl.GetSecurityDescriptorBinaryForm(), 0)
        $trusted = @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')
        if ($raw.Owner.Value -notin $trusted -or $null -eq $raw.DiscretionaryAcl) {
            throw 'The vendor tool path lacks an administrative owner or DACL.'
        }
        $forbidden = if ($ParentOnly) { 0x500d0040 } else { 0x500d0156 }
        foreach ($ace in $raw.DiscretionaryAcl) {
            if ($ace.AceFlags -band [Security.AccessControl.AceFlags]::InheritOnly) { continue }
            if ($ace.AceType -eq [Security.AccessControl.AceType]::AccessDenied) { continue }
            if ($ace.AceType -ne [Security.AccessControl.AceType]::AccessAllowed -or
                (($ace.AccessMask -band $forbidden) -and $ace.SecurityIdentifier.Value -notin $trusted)) {
                throw 'The vendor tool path has an untrusted write ACE.'
            }
        }
        return $handle
    } catch {
        $handle.Dispose()
        throw
    }
}

function Assert-WindowsMysqlRecoveryExecutables([string]$Bin, [string[]]$Names) {
    foreach ($name in $Names) {
        $path = Join-Path $Bin $name
        $handle = Assert-WindowsMysqlRecoveryPath $path $false
        try {
            $reader = [IO.BinaryReader]::new([IO.File]::Open($path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read))
            try {
                $dos = $reader.ReadBytes(64)
                if ($dos.Length -ne 64 -or [BitConverter]::ToUInt16($dos, 0) -ne 0x5a4d) {
                    throw 'Expected a portable executable in the fixed vendor directory.'
                }
                $offset = [BitConverter]::ToInt32($dos, 60)
                if ($offset -lt 64 -or $offset -gt $reader.BaseStream.Length - 6) {
                    throw 'The vendor executable has an invalid portable executable header.'
                }
                $reader.BaseStream.Position = $offset
                if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
                    throw 'Expected a native Windows x64 vendor executable.'
                }
            } finally { $reader.Dispose() }
        } finally { $handle.Dispose() }
    }
}

function New-WindowsMariaDbRecoveryDirectory([string]$Path, $Owned) {
    if ($Owned.ContainsKey($Path)) { return }
    [Codeyard.Test.MachineFiles]::ReserveDirectory($Path)
    $handle = [Codeyard.Test.MachineFiles]::Open($Path, $true, $false)
    try { $Owned.Add($Path, [Codeyard.Test.MachineFiles]::Identity($handle)) }
    finally { $handle.Dispose() }
}

function Install-WindowsMariaDbRecoveryEntries($Entries, [string]$Destination, $Directories, $Files) {
    $acl = [Security.AccessControl.FileSecurity]::new()
    $acl.SetSecurityDescriptorSddlForm('O:BAD:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;0x1200a9;;;BU)')
    foreach ($entry in $Entries) {
        $parts = $entry.Name.Split('/')
        $path = $Destination
        $directoryCount = if ($entry.Directory) { $parts.Length } else { $parts.Length - 1 }
        for ($index = 0; $index -lt $directoryCount; $index++) {
            $path = Join-Path $path $parts[$index]
            New-WindowsMariaDbRecoveryDirectory $path $Directories
        }
        if ($entry.Directory) { continue }
        $path = Join-Path $path $parts[-1]
        $output = [IO.FileSystemAclExtensions]::Create([IO.FileInfo]::new($path), [IO.FileMode]::CreateNew,
            [Security.AccessControl.FileSystemRights]::WriteData, [IO.FileShare]::None, 4096, [IO.FileOptions]::None, $acl)
        try {
            $Files.Add($path, [Codeyard.Test.MachineFiles]::Identity($output.SafeFileHandle))
            $inputStream = $entry.Entry.Open()
            try { $inputStream.CopyTo($output) }
            finally { $inputStream.Dispose() }
            if ($output.Position -ne $entry.Entry.Length) { throw 'The MariaDB archive entry length did not match.' }
        } finally { $output.Dispose() }
    }
}

function Copy-WindowsMariaDbRecoveryDownload([uri]$Url, [IO.Stream]$Destination, [long]$ExpectedLength, [timespan]$Timeout) {
    $handler = [Net.Http.SocketsHttpHandler]::new()
    $handler.AllowAutoRedirect = $false
    $handler.AutomaticDecompression = [Net.DecompressionMethods]::None
    $handler.UseCookies = $false
    $handler.MaxResponseDrainSize = 0
    $client = [Net.Http.HttpClient]::new($handler)
    $client.Timeout = [Threading.Timeout]::InfiniteTimeSpan
    $deadline = [Threading.CancellationTokenSource]::new($Timeout)
    try {
        $response = $client.GetAsync($Url, [Net.Http.HttpCompletionOption]::ResponseHeadersRead, $deadline.Token).GetAwaiter().GetResult()
        try {
            if ($response.StatusCode -ne [Net.HttpStatusCode]::OK) {
                throw 'The MariaDB archive download did not return HTTP 200.'
            }
            $length = $response.Content.Headers.ContentLength
            if ($null -ne $length -and $length -ne $ExpectedLength) {
                throw 'The MariaDB archive response did not match the pinned length.'
            }
            $inputStream = $response.Content.ReadAsStreamAsync($deadline.Token).GetAwaiter().GetResult()
            try {
                $buffer = [byte[]]::new(64KB)
                $remaining = $ExpectedLength
                while ($remaining -gt 0) {
                    $count = [int][Math]::Min($buffer.Length, $remaining)
                    $received = $inputStream.ReadAsync($buffer, 0, $count, $deadline.Token).GetAwaiter().GetResult()
                    if ($received -eq 0) { throw 'The MariaDB archive response ended before the pinned length.' }
                    $Destination.Write($buffer, 0, $received)
                    $remaining -= $received
                }
                if ($inputStream.ReadAsync($buffer, 0, 1, $deadline.Token).GetAwaiter().GetResult() -ne 0) {
                    throw 'The MariaDB archive response exceeded the pinned length.'
                }
            } finally { $inputStream.Dispose() }
        } finally { $response.Dispose() }
    } finally {
        $deadline.Dispose()
        $client.Dispose()
    }
}

function Invoke-WithWindowsMysqlRecoveryTools {
    param(
        [Parameter(Mandatory)][string]$Scratch,
        [Parameter(Mandatory)][scriptblock]$Run
    )

    $ErrorActionPreference = 'Stop'
    if (-not $IsWindows -or $env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
        [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64' -or
        [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
        throw 'Vendor recovery provisioning requires a disposable GitHub-hosted native Windows x64 runner.'
    }
    $principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Vendor recovery provisioning requires an elevated runner.'
    }
    if ($Scratch -cnotmatch '\A[A-Za-z]:\\' -or [IO.Path]::GetFullPath($Scratch) -cne $Scratch -or
        [IO.DriveInfo]::new([IO.Path]::GetPathRoot($Scratch)).DriveType -ne [IO.DriveType]::Fixed) {
        throw 'Vendor recovery provisioning requires an absolute local scratch path.'
    }
    . (Join-Path $PSScriptRoot 'test-windows-machine-database-install.ps1')
    Initialize-WindowsMachineDatabaseNative
    $programFiles = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
    $programFilesX86 = [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86)
    if ($programFiles -cnotmatch '\A[A-Za-z]:\\' -or [IO.Path]::GetFullPath($programFiles) -cne $programFiles -or
        [IO.DriveInfo]::new([IO.Path]::GetPathRoot($programFiles)).DriveType -ne [IO.DriveType]::Fixed) {
        throw 'Native Program Files is unavailable.'
    }
    $mysqlRelative = 'MySQL\MySQL Server 8.4\bin'
    $mariaRelative = 'MariaDB 11.8\bin'
    if ($programFilesX86 -and $programFilesX86 -ine $programFiles) {
        foreach ($relative in @($mysqlRelative, $mariaRelative)) {
            if (Test-Path -LiteralPath (Join-Path $programFilesX86 $relative)) {
                throw 'A competing Program Files (x86) vendor recovery tool path already exists.'
            }
        }
    }
    $mysql = Join-Path $programFiles $mysqlRelative
    $mariaRoot = Join-Path $programFiles 'MariaDB 11.8'
    $maria = Join-Path $programFiles $mariaRelative
    $handles = [Collections.Generic.List[Microsoft.Win32.SafeHandles.SafeFileHandle]]::new()
    $directories = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
    $files = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
    $downloadDirectory = Join-Path $Scratch ('mariadb-vendor-' + [Guid]::NewGuid().ToString('N'))
    $download = Join-Path $downloadDirectory 'mariadb.zip'
    try {
        $handles.Add([Codeyard.Test.MachineFiles]::Open($Scratch, $true, $false))
        $handles.Add([Codeyard.Test.MachineFiles]::Open([IO.Path]::GetPathRoot($programFiles), $true, $false))
        $handles.Add((Assert-WindowsMysqlRecoveryPath $programFiles $true $true))
        $handles.Add((Assert-WindowsMysqlRecoveryPath (Join-Path $programFiles 'MySQL') $true $true))
        $handles.Add((Assert-WindowsMysqlRecoveryPath (Split-Path -Parent $mysql) $true $true))
        $handles.Add((Assert-WindowsMysqlRecoveryPath $mysql $true))
        Assert-WindowsMysqlRecoveryExecutables $mysql @('mysqld.exe', 'mysql.exe', 'mysqldump.exe', 'mysqladmin.exe')

        # Exclusive native creation refuses any existing object and supplies a protected DACL at creation.
        New-WindowsMariaDbRecoveryDirectory $mariaRoot $directories
        New-WindowsMariaDbRecoveryDirectory $downloadDirectory $directories
        $url = 'https://archive.mariadb.org/mariadb-11.8.10/winx64-packages/mariadb-11.8.10-winx64.zip'
        $sha = '05d04b46763ea3dc9111bfc82dc061e0a158c682a73d31ba34b13f2653c88d17'
        $stream = [IO.File]::Open($download, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
        try {
            $files.Add($download, [Codeyard.Test.MachineFiles]::Identity($stream.SafeFileHandle))
            Copy-WindowsMariaDbRecoveryDownload $url $stream 99027722 ([timespan]::FromMinutes(4))
            $stream.Position = 0
            if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream)).ToLowerInvariant() -cne $sha) {
                throw 'The pinned MariaDB archive digest did not match.'
            }
            $stream.Position = 0
            $archive = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Read, $true)
            try {
                $entries = @(Get-WindowsMariaDbRecoveryEntries $archive)
                Install-WindowsMariaDbRecoveryEntries $entries $mariaRoot $directories $files
            } finally { $archive.Dispose() }
        } finally { $stream.Dispose() }
        $handles.Add((Assert-WindowsMysqlRecoveryPath $maria $true))
        Assert-WindowsMysqlRecoveryExecutables $maria @('mariadbd.exe', 'mariadb.exe', 'mariadb-dump.exe', 'mariadb-install-db.exe', 'mariadb-admin.exe')
        & $Run $mysql $maria
    } finally {
        foreach ($handle in $handles) { $handle.Dispose() }
        foreach ($path in $files.Keys) {
            $handle = [Codeyard.Test.MachineFiles]::Open($path, $false, $true)
            try {
                if ([Codeyard.Test.MachineFiles]::Identity($handle) -cne $files[$path]) {
                    throw 'Refusing to remove a changed vendor fixture file.'
                }
                [Codeyard.Test.MachineFiles]::Delete($handle)
            } finally { $handle.Dispose() }
        }
        foreach ($path in ($directories.Keys | Sort-Object { $_.Length } -Descending)) {
            Remove-WindowsMachineDatabaseDirectory $path $directories[$path]
        }
    }
}
