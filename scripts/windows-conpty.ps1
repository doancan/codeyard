# The console host Codeyard ships on Windows (docs/decisions/0005-bundled-console-host.md): Microsoft's conpty.dll and the
# OpenConsole.exe it starts, from the Microsoft.Windows.Console.ConPTY package on nuget.org. portable-pty loads a conpty.dll
# beside the executable instead of the system's; without one, terminals use the system's console host.
# Dot-source it. The package and both files are pinned by SHA-256. To update: change the version and the three digests, and take
# installer\windows\conpty\LICENSE and NOTICE.md from the matching microsoft/terminal release.
$ConPtyVersion = '1.25.261218001'
$ConPtyPackageSha256 = '86e2d70f26646b6d717471d31d3c66651de9c2d96fd3e893a798e1682c9054ed'
$ConPtyFiles = [ordered]@{
    'conpty.dll' = @{ Entry = 'runtimes/win-x64/native/conpty.dll'; Sha256 = '0942fb3251d93a0da10fdb14a67addd841ed884fa2e3198edebcf11a226d6a12' }
    'OpenConsole.exe' = @{ Entry = 'build/native/runtimes/x64/OpenConsole.exe'; Sha256 = 'df8593637a0609b291633c5652bdf887b3d7375c2e68194f56a6593525744980' }
}

# Every console host file is in $Directory, an ordinary file with its pinned content.
function Assert-WindowsConPty([Parameter(Mandatory)][string]$Directory) {
    foreach ($name in $ConPtyFiles.Keys) {
        $item = Get-Item -LiteralPath (Join-Path $Directory $name) -Force -ErrorAction SilentlyContinue
        if ($item -isnot [IO.FileInfo] -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "The bundled console host is incomplete: $name is missing from $Directory"
        }
        if ((Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash -ine $ConPtyFiles[$name].Sha256) {
            throw "The bundled console host's $name does not have its pinned SHA-256: $($item.FullName)"
        }
    }
}

# Puts the console host beside the executables in $Directory. The package is downloaded once into target\conpty.
function Install-WindowsConPty([Parameter(Mandatory)][string]$Directory) {
    $cache = Join-Path (Split-Path $PSScriptRoot -Parent) "target/conpty/$ConPtyVersion"
    $package = Join-Path $cache 'package.zip'
    if (-not (Test-Path -LiteralPath $package) -or (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash -ine $ConPtyPackageSha256) {
        New-Item -ItemType Directory -Force -Path $cache | Out-Null
        $id = 'microsoft.windows.console.conpty'
        $uri = "https://api.nuget.org/v3-flatcontainer/$id/$ConPtyVersion/$id.$ConPtyVersion.nupkg"
        for ($attempt = 1; ; $attempt++) {
            try {
                Invoke-WebRequest -Uri $uri -OutFile $package -TimeoutSec 60 -UseBasicParsing
                break
            } catch {
                if ($attempt -ge 4) { throw }
                Start-Sleep -Seconds (5 * $attempt)
            }
        }
        if ((Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash -ine $ConPtyPackageSha256) {
            Remove-Item -LiteralPath $package
            throw "The console host package does not have its pinned SHA-256: $uri"
        }
    }
    New-Item -ItemType Directory -Force -Path $Directory | Out-Null
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($package)
    try {
        foreach ($name in $ConPtyFiles.Keys) {
            $target = Join-Path $Directory $name
            # A terminal left running from this folder keeps the files open: one that is right already stays.
            if ((Test-Path -LiteralPath $target) -and (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash -ieq $ConPtyFiles[$name].Sha256) { continue }
            $entry = $zip.GetEntry($ConPtyFiles[$name].Entry)
            if (-not $entry) { throw "The console host package has no $($ConPtyFiles[$name].Entry)" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
        }
    } finally { $zip.Dispose() }
    Assert-WindowsConPty $Directory
}
