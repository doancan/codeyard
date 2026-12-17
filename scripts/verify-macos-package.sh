#!/usr/bin/env bash
# Check the signed DMG and the portable tar.gz of a macOS release: signatures, notarization and the reported version.
#   scripts/verify-macos-package.sh DMG PORTABLE_TAR_GZ
# NOTARIZE_RELEASE=true also requires the Developer ID team on every executable, the stapled DMG ticket, Gatekeeper,
# the portable notarization witness (CODEYARD_MACOS_PORTABLE_NOTARIZATION_WITNESS, written by notarize-macos.sh) and
# CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION.
set -euo pipefail
if [ "$#" -ne 2 ]; then
  echo "Usage: verify-macos-package.sh DMG PORTABLE_TAR_GZ" >&2
  exit 2
fi
image=$1
portable=$2
portable_witness=${CODEYARD_MACOS_PORTABLE_NOTARIZATION_WITNESS:-}
expected_version=${CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION:-}
if [ "${NOTARIZE_RELEASE:-false}" = true ] && { [ ! -f "$portable_witness" ] || [ -L "$portable_witness" ]; }; then
  echo 'Notarized packages require a portable notarization witness.' >&2
  exit 2
fi
if [ "${NOTARIZE_RELEASE:-false}" = true ] && [ -z "$expected_version" ]; then
  echo 'Set CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION to the verified release version for notarized packages.' >&2
  exit 2
fi
tmp=$(mktemp -d "${TMPDIR:-/tmp}/codeyard-package.XXXXXX")
mount_root=
mount=
attached=0
cleanup() {
  if [ "$attached" = 1 ] && ! hdiutil detach "$mount" -quiet; then
    return 1
  fi
  if [ -n "$mount_root" ]; then
    rm -rf "$mount_root"
  fi
  rm -rf "$tmp"
}
trap cleanup EXIT
verify_version() {
  if [ -n "$expected_version" ]; then
    local version
    if ! version=$(env -i HOME="$tmp" LC_ALL=C CODEYARD_CONFIG_DIR="$tmp/version-config" \
        CODEYARD_STATE_DIR="$tmp/version-state" "$1" --version) || [ "$version" != "codeyard $expected_version" ]; then
      echo "The $2 executable did not report the expected Codeyard version." >&2
      return 1
    fi
  fi
}

developer_id='anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
if [ "${NOTARIZE_RELEASE:-false}" = true ]; then
  codesign --verify --strict "-R=$developer_id" "$image"
  xcrun stapler validate "$image"
  spctl --assess --type open --context context:primary-signature --verbose=2 "$image"
fi

# DiskImages requires an eligible mount point even when scratch is on a RAM volume.
mount_root=$(env -u TMPDIR mktemp -d)
mount=$mount_root/volume
mkdir "$mount" "$tmp/archive"
hdiutil attach "$image" -readonly -nobrowse -mountpoint "$mount" -quiet
attached=1
app="$mount/Codeyard.app"
codesign --verify --deep --strict "$app"
for entry in MacOS/docker MacOS/docker-buildx MacOS/codeyard-compose MacOS/codeyard-runtime \
             MacOS/codeyard-runtime-engine Resources/runtime 'Helpers/Codeyard Runtime.app'; do
  if [ -e "$app/Contents/$entry" ] || [ -L "$app/Contents/$entry" ]; then
    echo "Unexpected bundled container component: $entry" >&2
    exit 1
  fi
done
if [ "${NOTARIZE_RELEASE:-false}" = true ]; then
  team=$(codesign --display --verbose=2 "$app" 2>&1 | sed -n 's/^TeamIdentifier=//p')
  if ! [[ "$team" =~ ^[A-Z0-9]{10}$ ]]; then
    echo 'The mounted app has no valid Apple signing team.' >&2
    exit 1
  fi
  requirement="$developer_id and certificate leaf[subject.OU] = \"$team\""
  codesign --verify --strict "-R=$requirement" "$image" "$app"
  spctl --assess --type execute --verbose=2 "$app"
fi
verify_version "$app/Contents/MacOS/codeyard" DMG

tar -xzf "$portable" -C "$tmp/archive"
set -- "$tmp/archive/"*
[ "$#" = 1 ] && [ -d "$1" ] && [ -x "$1/codeyard" ]
if [ "${NOTARIZE_RELEASE:-false}" = true ]; then
  codesign --verify --strict "-R=$requirement" "$1/codeyard"
  python3 -I -B - "$portable_witness" "$1" <<'PY'
import hashlib
import json
from pathlib import Path
import re
import sys

def unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError('duplicate field')
    return fields

def matches(path, expected):
    if path.is_symlink() or not path.is_file():
        return False
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(chunk)
    return digest.hexdigest() == expected

source, portable = map(Path, sys.argv[1:])
try:
    with source.open('rb') as stream:
        raw = stream.read(4097)
    if len(raw) > 4096:
        raise ValueError('oversized witness')
    witness = json.loads(raw, object_pairs_hook=unique_fields)
    if (not isinstance(witness, dict) or witness.keys() != {'version', 'status', 'submission_id', 'app_sha256'}
            or type(witness['version']) is not int or witness['version'] != 1 or witness['status'] != 'accepted'
            or not isinstance(witness['submission_id'], str)
            or not re.fullmatch(r'[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}', witness['submission_id'])
            or not matches(portable / 'codeyard', witness['app_sha256'])):
        raise ValueError('invalid witness')
except (OSError, ValueError):
    sys.exit('The portable notarization witness does not match the packaged executable.')
PY
fi
verify_version "$1/codeyard" portable
