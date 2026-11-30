# Package versions match the release-evidence SemVer grammar. The publication
# and predecessor gates independently decide which versions may ship.
function Test-WindowsPackageVersion([string]$Version) {
    $number = '(0|[1-9][0-9]{0,9})'
    $identifiers = '[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*'
    $pattern = '\A{0}\.{0}\.{0}(?:-({1}))?(?:\+{1})?\z' -f $number, $identifiers
    $match = [regex]::Match($Version, $pattern)
    if (-not $match.Success) { return $false }
    for ($index = 1; $index -le 3; $index++) {
        $value = 0
        if (-not [int]::TryParse($match.Groups[$index].Value, [ref]$value)) { return $false }
    }
    foreach ($identifier in $match.Groups[4].Value.Split('.')) {
        if ($identifier -cmatch '\A0[0-9]+\z') { return $false }
    }
    return $true
}

function Get-WindowsPackageVersionFromName([string]$Name, [switch]$Setup) {
    $prefix = 'Codeyard-'
    $suffix = if ($Setup) { '-windows-x64-setup.exe' } else { '-windows-x64' }
    if ($Name.Length -le $prefix.Length + $suffix.Length -or
        -not $Name.StartsWith($prefix, [StringComparison]::Ordinal) -or
        -not $Name.EndsWith($suffix, [StringComparison]::Ordinal)) {
        return
    }
    $version = $Name.Substring($prefix.Length, $Name.Length - $prefix.Length - $suffix.Length)
    if (Test-WindowsPackageVersion $version) { return $version }
}
