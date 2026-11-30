#!/usr/bin/env bash
# Check the signed release predecessor before any of its code runs.
set -euo pipefail

if [ "$#" -ne 3 ]; then
  echo 'Usage: verify-macos-upgrade-predecessor.sh <predecessor.dmg> <sha256> <candidate.dmg>' >&2
  exit 2
fi
previous=$1
expected=$2
candidate=$3
[[ "$expected" =~ ^[0-9a-f]{64}$ ]] && [ -f "$previous" ] && [ -f "$candidate" ]
actual=$(shasum -a 256 "$previous")
if [ "${actual%% *}" != "$expected" ]; then
  echo 'The macOS predecessor digest does not match the release pin.' >&2
  exit 1
fi

team=$(codesign --display --verbose=2 "$candidate" 2>&1 | sed -n 's/^TeamIdentifier=//p')
if ! [[ "$team" =~ ^[0-9A-Z]{10}$ ]]; then
  echo 'The macOS upgrade candidate has no valid signing team.' >&2
  exit 1
fi
developer_id='anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
requirement="$developer_id and certificate leaf[subject.OU] = \"$team\""
codesign --verify --strict "-R=$requirement" "$candidate" "$previous"
xcrun stapler validate "$previous"

mount_dir=$(mktemp -d)
attached=false
cleanup() {
  if [ "$attached" = true ]; then
    hdiutil detach "$mount_dir" -quiet || return 1
  fi
  rmdir "$mount_dir"
}
trap cleanup EXIT
hdiutil attach "$previous" -readonly -nobrowse -noautoopen -mountpoint "$mount_dir" -quiet
attached=true
app="$mount_dir/Codeyard.app"
codesign --verify --deep --strict "$app"
codesign --verify --strict "-R=$requirement and identifier \"com.codeyard.app\"" "$app"
