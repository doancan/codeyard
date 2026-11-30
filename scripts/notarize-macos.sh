#!/usr/bin/env bash
# Notarize an already signed DMG and portable binary folder. Does not rebuild or re-sign.
# NOTARY_PROFILE=... [NOTARY_KEYCHAIN=...] scripts/notarize-macos.sh <dmg> <portable-dir> [app]
# Set CODEYARD_MACOS_PORTABLE_NOTARIZATION_WITNESS to a new file for release verification.
set +x
set -euo pipefail
: "${NOTARY_PROFILE:?set NOTARY_PROFILE (notarytool keychain profile)}"
[ "$#" -ge 2 ] && [ "$#" -le 3 ] || { echo 'usage: notarize-macos.sh <signed.dmg> <portable-dir> [app]' >&2; exit 2; }
dmg=$1
portable=$2
app=${3:-target/release/Codeyard.app}
portable_witness=${CODEYARD_MACOS_PORTABLE_NOTARIZATION_WITNESS:-}
[ -f "$dmg" ] && [ -d "$portable" ] && [ -d "$app" ] || { echo 'Missing DMG, portable folder or app' >&2; exit 1; }
if [ -n "$portable_witness" ] && { [ -e "$portable_witness" ] || [ -L "$portable_witness" ]; }; then
  echo 'The portable notarization witness must be a new file.' >&2
  exit 1
fi
auth=(--keychain-profile "$NOTARY_PROFILE")
if [ -n "${NOTARY_KEYCHAIN:-}" ]; then auth+=(--keychain "$NOTARY_KEYCHAIN"); fi
logs=target/notary-logs
mkdir -p "$logs"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
submit() {
  local file=$1 name=$2 result=0 id status
  xcrun notarytool submit "$file" "${auth[@]}" --wait --timeout 20m --output-format json > "$logs/$name.json" || result=$?
  id=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("id", ""))' "$logs/$name.json")
  status=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("status", ""))' "$logs/$name.json")
  if [ -n "$id" ]; then
    xcrun notarytool log "$id" "${auth[@]}" "$logs/$name-log.json" || echo "::warning::Unable to fetch notarization log for $name ($id)"
  fi
  if [ "$result" -ne 0 ] || [ "$status" != Accepted ]; then
    echo "::error::Notarization failed for $name: status=$status, submission=$id (see target/notary-logs)"
    return 1
  fi
  echo "Notarization accepted: $name ($id)"
}
codesign --verify --deep --strict "$app"
codesign --verify --strict "$dmg"
# DMG submission covers the app and its nested executables. The portable binary has
# a separate signature, so submit that exact code too; Apple does not accept tar.gz.
submit "$dmg" dmg
ditto -c -k --keepParent "$portable" "$tmp/portable.zip"
if [ -n "$portable_witness" ]; then
  portable_zip_digest=$(shasum -a 256 "$tmp/portable.zip")
fi
submit "$tmp/portable.zip" portable
# Tickets for raw CLI binaries cannot be stapled. Their notarization is checked online.
for attempt in 1 2 3; do
  if xcrun stapler staple "$dmg"; then break; fi
  [ "$attempt" -lt 3 ] || exit 1
  sleep 10
done
xcrun stapler validate "$dmg"
codesign --verify --strict "$dmg"
spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
spctl --assess --type execute --verbose=2 "$app"
if [ -n "$portable_witness" ]; then
  if [ "$(shasum -a 256 "$tmp/portable.zip")" != "$portable_zip_digest" ]; then
    echo 'The portable notarization submission changed.' >&2
    exit 1
  fi
  python3 -I -B - "$tmp/portable.zip" "$portable" "$logs/portable.json" "$portable_witness" <<'PY'
import hashlib
import json
from pathlib import Path
import re
import stat
import sys
from zipfile import ZipFile

archive, portable, receipt, output = map(Path, sys.argv[1:])
notarization = json.loads(receipt.read_bytes())
identifier = notarization.get('id')
if (notarization.get('status') != 'Accepted' or not isinstance(identifier, str)
        or not re.fullmatch(r'[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}', identifier)):
    sys.exit('The portable submission has no valid accepted notarization receipt.')

witness = {'version': 1, 'status': 'accepted', 'submission_id': identifier.lower()}
with ZipFile(archive) as submitted:
    for name, role in (('codeyard', 'app'), ('codeyard-database-driver', 'driver')):
        members = [entry for entry in submitted.infolist() if entry.filename == f'{portable.name}/{name}']
        if len(members) != 1 or not stat.S_ISREG(members[0].external_attr >> 16):
            sys.exit('The portable notarization submission did not contain a unique executable pair.')
        digest = hashlib.sha256()
        with submitted.open(members[0]) as stream:
            for chunk in iter(lambda: stream.read(1024 * 1024), b''):
                digest.update(chunk)
        witness[f'{role}_sha256'] = digest.hexdigest()
with output.open('x', encoding='utf-8') as stream:
    stream.write(json.dumps(witness) + '\n')
PY
fi
echo "Notarized: $dmg and $portable; DMG ticket stapled and Gatekeeper checks passed"
