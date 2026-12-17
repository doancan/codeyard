# Historical Windows Setup executables (0.13.1, 0.13.2) that are pinned by digest and run without a publisher check.
function Get-WindowsLegacySetupSha256([string]$Version) {
    switch -CaseSensitive ($Version) {
        '0.13.1' { 'af7320a886cb185301863850e8a45e815b1a38b1754765b5a9ce243cd723911e' }
        '0.13.2' { 'fc1fd1a99c7b205685bae4dd78b73ce9e332b82d06e6741d031733ef8aed5eb7' }
    }
}

function Test-WindowsNativeSetupPin([string]$Version, [string]$Sha256, [bool]$VerifySignatures) {
    if ([semver]$Version -gt [semver]'0.13.2') {
        if (-not $VerifySignatures) { throw 'Verify the publisher before running a native predecessor installer.' }
        return $true
    }
    $legacyHash = Get-WindowsLegacySetupSha256 $Version
    if (-not $legacyHash -or $Sha256 -ine $legacyHash) {
        throw 'Only exact published legacy installer pins may skip predecessor signature verification.'
    }
    return $false
}
