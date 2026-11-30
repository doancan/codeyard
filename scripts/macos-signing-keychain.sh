#!/usr/bin/env bash
# GitHub Actions macOS runner. Private files stay under RUNNER_TEMP.
set +x
set -euo pipefail
: "${RUNNER_TEMP:?GitHub runner temporary directory is required}"
case "${1:-}" in
  cleanup)
    work=${MACOS_SIGNING_DIRECTORY:-}
    [ -n "$work" ] || exit 0
    if [[ ${work%/*} != "$RUNNER_TEMP" || ! ${work##*/} =~ ^codeyard-apple-signing\.[A-Za-z0-9]{8}$ ]]; then
      echo 'Invalid macOS signing directory for cleanup.' >&2
      exit 1
    fi
    [ -e "$work" ] || [ -L "$work" ] || exit 0
    keychain="$work/signing.keychain-db"
    if [ ! -d "$work" ] || [ -L "$work" ] || [ ! -O "$work" ] || [ -L "$keychain" ]; then
      echo 'Invalid macOS signing directory for cleanup.' >&2
      exit 1
    fi
    # Deletion also removes this keychain from the search list.
    if [ -f "$keychain" ]; then security delete-keychain "$keychain"; fi
    rm -rf -- "$work"
    exit 0
    ;;
  setup) ;;
  *) echo 'usage: macos-signing-keychain.sh setup|cleanup' >&2; exit 2 ;;
esac
: "${GITHUB_ENV:?GitHub environment file is required}"
for name in MACOS_CERTIFICATE_P12 MACOS_CERTIFICATE_PASSWORD APPLE_ID APPLE_APP_SPECIFIC_PASSWORD APPLE_TEAM_ID; do
  if [ -z "${!name:-}" ]; then echo "::error::Missing GitHub Actions secret: $name"; exit 1; fi
done
umask 077
work=$(mktemp -d "$RUNNER_TEMP/codeyard-apple-signing.XXXXXXXX")
if ! printf 'MACOS_SIGNING_DIRECTORY=%s\n' "$work" >> "$GITHUB_ENV"; then
  rmdir "$work"
  exit 1
fi
trap 'rm -f "$work/certificate.p12"' EXIT
python3 - "$work/certificate.p12" <<'PY'
import base64, os, pathlib, sys
pathlib.Path(sys.argv[1]).write_bytes(base64.b64decode(''.join(os.environ['MACOS_CERTIFICATE_P12'].split()), validate=True))
PY
password="$(openssl rand -hex 32)"
keychain="$work/signing.keychain-db"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 7200 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$work/certificate.p12" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign > /dev/null
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" > /dev/null
python3 - "$keychain" <<'PY'
import shlex, subprocess, sys
command = ['security', 'list-keychains', '-d', 'user']
current = shlex.split(subprocess.check_output(command, text=True))
subprocess.run([*command, '-s', sys.argv[1], *current], check=True)
PY
identity="$(security find-identity -v -p codesigning "$keychain" | python3 -c '
import os,re,sys
matches=re.findall(r"([A-F0-9]{40}) \"Developer ID Application: .*? \(([A-Z0-9]+)\)\"",sys.stdin.read())
valid=[fingerprint for fingerprint,team in matches if team==os.environ["APPLE_TEAM_ID"]]
if len(valid)!=1: sys.exit("Expected exactly one valid Developer ID Application identity matching APPLE_TEAM_ID")
print(valid[0])
')"
xcrun notarytool store-credentials codeyard-notary --keychain "$keychain" \
  --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_SPECIFIC_PASSWORD" > /dev/null
printf 'SIGN_IDENTITY=%s\nNOTARY_PROFILE=codeyard-notary\nNOTARY_KEYCHAIN=%s\n' "$identity" "$keychain" >> "$GITHUB_ENV"
