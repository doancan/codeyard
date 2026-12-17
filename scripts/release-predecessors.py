#!/usr/bin/env python3
"""Release version parsing and the pinned historical Windows Setup digests (loaded by release.yml with runpy)."""

import re

# The only historical Windows Setup executables that may be used as an upgrade predecessor without publisher verification
# (scripts/windows-release-predecessor.ps1 pins the same digests).
LEGACY_WINDOWS_PREDECESSORS = {
    "0.13.1": "af7320a886cb185301863850e8a45e815b1a38b1754765b5a9ce243cd723911e",
    "0.13.2": "fc1fd1a99c7b205685bae4dd78b73ce9e332b82d06e6741d031733ef8aed5eb7",
}


def release_version(value, *, stable=False):
    """The (major, minor, patch) of a SemVer string, or None. With stable=True a pre-release or build suffix is refused."""
    if not isinstance(value, str):
        return None
    number = r"(?:0|[1-9][0-9]{0,9})"
    component = r"[0-9A-Za-z-]+"
    identifiers = rf"{component}(?:\.{component})*"
    match = re.fullmatch(rf"({number})\.({number})\.({number})(?:-({identifiers}))?(?:\+({identifiers}))?", value)
    if match is None or (stable and (match[4] is not None or match[5] is not None)):
        return None
    if match[4] is not None and any(part.isdecimal() and len(part) > 1 and part.startswith("0") for part in match[4].split(".")):
        return None
    version = tuple(int(match[index]) for index in range(1, 4))
    return version if all(part <= 2_147_483_647 for part in version) else None
