#!/usr/bin/env bash
# Check the installed database companion and background runner in both archives.
set -euo pipefail
if [ "$#" -lt 2 ] || [ "$#" -gt 3 ]; then
  echo "Usage: verify-macos-database-package.sh DMG PORTABLE_TAR_GZ [PREVIOUS_NATIVE_CODEYARD]" >&2
  exit 2
fi
db_image=$1
db_portable=$2
db_previous=${3:-}
db_verifier="$(cd "$(dirname "$0")/../extensions/database/scripts" && pwd)/verify-package.py"
db_scripts="$(cd "$(dirname "$0")" && pwd)"
db_backup_verifier="$db_scripts/verify-database-background.py"
db_postgres_bin=${CODEYARD_MACOS_PACKAGE_POSTGRES_BIN:-}
db_mysql_bin=${CODEYARD_MACOS_PACKAGE_MYSQL_BIN:-}
db_mariadb_bin=${CODEYARD_MACOS_PACKAGE_MARIADB_BIN:-}
db_report=${CODEYARD_MACOS_PACKAGE_VERIFICATION_REPORT:-}
db_portable_witness=${CODEYARD_MACOS_PORTABLE_NOTARIZATION_WITNESS:-}
db_expected_version=${CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION:-}
if [ "${NOTARIZE_RELEASE:-false}" = true ] &&
    { [ -z "$db_report" ] || [ -z "$db_postgres_bin" ] || [ -z "$db_mysql_bin" ] || [ -z "$db_mariadb_bin" ]; }; then
  echo 'Notarized packages require a live verification report and PostgreSQL, MySQL, and MariaDB fixture binaries.' >&2
  exit 2
fi
if { [ -n "$db_postgres_bin" ] && [ -z "$db_report" ]; } || { [ -z "$db_postgres_bin" ] && [ -n "$db_report" ]; }; then
  echo 'Set both CODEYARD_MACOS_PACKAGE_POSTGRES_BIN and CODEYARD_MACOS_PACKAGE_VERIFICATION_REPORT for live PostgreSQL verification.' >&2
  exit 2
fi
if [ -z "$db_report" ] && { [ -n "$db_mysql_bin" ] || [ -n "$db_mariadb_bin" ]; }; then
  echo 'MySQL and MariaDB verification require the live package report settings.' >&2
  exit 2
fi
if [ -n "$db_report" ]; then
  if [ -e "$db_report" ] || [ -L "$db_report" ]; then
    echo 'The database verification report must be a new file.' >&2
    exit 2
  fi
  if [ ! -x "$db_postgres_bin/initdb" ] || [ ! -x "$db_postgres_bin/pg_ctl" ]; then
    echo 'The live PostgreSQL fixture requires a PostgreSQL server installation.' >&2
    exit 2
  fi
fi
if [ -n "$db_mysql_bin" ] && { [ ! -x "$db_mysql_bin/mysqld" ] || [ ! -x "$db_mysql_bin/mysqldump" ] || [ ! -x "$db_mysql_bin/mysql" ]; }; then
  echo 'The live MySQL fixture requires the server and matching recovery clients.' >&2
  exit 2
fi
if [ -n "$db_mariadb_bin" ] && { [ ! -x "$db_mariadb_bin/mariadbd" ] || [ ! -x "$db_mariadb_bin/mariadb-dump" ] || [ ! -x "$db_mariadb_bin/mariadb" ] || [ ! -x "$db_mariadb_bin/mariadb-install-db" ]; }; then
  echo 'The live MariaDB fixture requires the server, installer and matching recovery clients.' >&2
  exit 2
fi
if [ "${NOTARIZE_RELEASE:-false}" = true ] && { [ ! -f "$db_portable_witness" ] || [ -L "$db_portable_witness" ]; }; then
  echo 'Notarized packages require a portable notarization witness.' >&2
  exit 2
fi
if [ "${NOTARIZE_RELEASE:-false}" = true ] && [ -z "$db_expected_version" ]; then
  echo 'Set CODEYARD_MACOS_EXPECTED_APPLICATION_VERSION to the verified release version for notarized packages.' >&2
  exit 2
fi
db_tmp=$(mktemp -d "${TMPDIR:-/tmp}/codeyard-database-package.XXXXXX")
db_mount_root=
db_mount=
db_attached=0
cleanup() {
  if [ "$db_attached" = 1 ] && ! hdiutil detach "$db_mount" -quiet; then
    return 1
  fi
  if [ -n "$db_mount_root" ]; then
    rm -rf "$db_mount_root"
  fi
  rm -rf "$db_tmp"
}
trap cleanup EXIT
verify_version() {
  if [ -n "$db_expected_version" ]; then
    local version
    if ! version=$(env -i HOME="$db_tmp" LC_ALL=C CODEYARD_CONFIG_DIR="$db_tmp/version-config" \
        CODEYARD_STATE_DIR="$db_tmp/version-state" "$1" --version) || [ "$version" != "codeyard $db_expected_version" ]; then
      echo "The $2 executable did not report the expected Codeyard version." >&2
      return 1
    fi
  fi
}

verify_background() {
  if [ -n "$db_previous" ]; then
    python3 "$db_backup_verifier" "$1" --scratch "$db_tmp" --previous-app "$db_previous"
  else
    python3 "$db_backup_verifier" "$1" --scratch "$db_tmp"
  fi
}

verify_postgres() {
  python3 -I -B "$db_scripts/test-packaged-postgres-recovery.py" --driver "$2" --app "$1" \
    --postgres-bin "$db_postgres_bin" --exercise-cancellation > "$3"
}

verify_mysql_family() {
  local flavor=$1 bin=$2 executables=$3 prefix=$4
  env -u CODEYARD_TEST_MYSQL_BASEDIR -u CODEYARD_TEST_MYSQL_DYLIB_PATH -u DYLD_LIBRARY_PATH \
    CODEYARD_TEST_MYSQL_BIN="$bin" "$db_scripts/test-native-mysql-recovery.sh" "$flavor" \
    /bin/bash -eu -c '
      scripts=$1 flavor=$2 executables=$3 prefix=$4
      python3 -I -B "$scripts/test-packaged-mysql-recovery.py" --driver "$executables/codeyard-database-driver" --output "$prefix.json"
      python3 -I -B "$scripts/test-native-database-client-connection.py" --fixture "$flavor" --output "$prefix-tls.json" "$executables/codeyard"
    ' codeyard-package-fixture "$db_scripts" "$flavor" "$executables" "$prefix"
}

db_developer_id='anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
if [ "${NOTARIZE_RELEASE:-false}" = true ]; then
  codesign --verify --strict "-R=$db_developer_id" "$db_image"
  xcrun stapler validate "$db_image"
  spctl --assess --type open --context context:primary-signature --verbose=2 "$db_image"
fi

# DiskImages requires an eligible mount point even when scratch is on a RAM volume.
db_mount_root=$(env -u TMPDIR mktemp -d)
db_mount=$db_mount_root/volume
mkdir "$db_mount" "$db_tmp/archive"
hdiutil attach "$db_image" -readonly -nobrowse -mountpoint "$db_mount" -quiet
db_attached=1
db_app="$db_mount/Codeyard.app"
codesign --verify --deep --strict "$db_app"
if [ "${NOTARIZE_RELEASE:-false}" = true ]; then
  db_team=$(codesign --display --verbose=2 "$db_app" 2>&1 | sed -n 's/^TeamIdentifier=//p')
  if ! [[ "$db_team" =~ ^[A-Z0-9]{10}$ ]]; then
    echo 'The mounted app has no valid Apple signing team.' >&2
    exit 1
  fi
  db_requirement="$db_developer_id and certificate leaf[subject.OU] = \"$db_team\""
  codesign --verify --strict "-R=$db_requirement" "$db_image" "$db_app" "$db_app/Contents/MacOS/codeyard-database-driver"
  spctl --assess --type execute --verbose=2 "$db_app"
fi
test -s "$db_app/Contents/Resources/licenses/database-driver-licenses.txt"
test -s "$db_mount/Licenses/database-driver-licenses.txt"
python3 "$db_verifier" aarch64-apple-darwin --installed "$db_app/Contents/MacOS/codeyard-database-driver" --app "$db_app/Contents/MacOS/codeyard"
verify_version "$db_app/Contents/MacOS/codeyard" DMG
verify_background "$db_app/Contents/MacOS/codeyard"

tar -xzf "$db_portable" -C "$db_tmp/archive"
set -- "$db_tmp/archive/"*
[ "$#" = 1 ] && [ -d "$1" ] && [ -x "$1/codeyard" ]
test -s "$1/licenses/database-driver-licenses.txt"
if [ "${NOTARIZE_RELEASE:-false}" = true ]; then
  codesign --verify --strict "-R=$db_requirement" "$1/codeyard" "$1/codeyard-database-driver"
  python3 -I -B - "$db_portable_witness" "$1" "$db_tmp/portable-notarization.json" <<'PY'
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

source, portable, validated = map(Path, sys.argv[1:])
try:
    with source.open('rb') as stream:
        raw = stream.read(4097)
    if len(raw) > 4096:
        raise ValueError('oversized witness')
    witness = json.loads(raw, object_pairs_hook=unique_fields)
    if (not isinstance(witness, dict) or witness.keys() != {'version', 'status', 'submission_id', 'app_sha256', 'driver_sha256'}
            or type(witness['version']) is not int or witness['version'] != 1 or witness['status'] != 'accepted'
            or not isinstance(witness['submission_id'], str)
            or not re.fullmatch(r'[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}', witness['submission_id'])
            or not matches(portable / 'codeyard', witness['app_sha256'])
            or not matches(portable / 'codeyard-database-driver', witness['driver_sha256'])):
        raise ValueError('invalid witness')
    with validated.open('x', encoding='utf-8') as stream:
        stream.write(json.dumps(witness) + '\n')
except (OSError, ValueError):
    sys.exit('The portable notarization witness does not match the packaged executable pair.')
PY
fi
python3 "$db_verifier" aarch64-apple-darwin --installed "$1/codeyard-database-driver" --app "$1/codeyard"
verify_version "$1/codeyard" portable
verify_background "$1/codeyard"

if [ -n "$db_report" ]; then
  db_desktop="$db_app/Contents/MacOS"
  db_portable_bin=$1
  verify_postgres "$db_desktop/codeyard" "$db_desktop/codeyard-database-driver" "$db_tmp/dmg.json"
  verify_postgres "$db_portable_bin/codeyard" "$db_portable_bin/codeyard-database-driver" "$db_tmp/portable.json"
  python3 -I -B "$db_scripts/test-macos-sqlserver-connection-cancellation.py" --app "$db_desktop/codeyard" > "$db_tmp/dmg-sqlserver-connect.json"
  python3 -I -B "$db_scripts/test-macos-sqlserver-connection-cancellation.py" --app "$db_portable_bin/codeyard" > "$db_tmp/portable-sqlserver-connect.json"
  if [ -n "$db_mysql_bin" ]; then
    verify_mysql_family mysql "$db_mysql_bin" "$db_desktop" "$db_tmp/dmg-mysql"
    verify_mysql_family mysql "$db_mysql_bin" "$db_portable_bin" "$db_tmp/portable-mysql"
  fi
  if [ -n "$db_mariadb_bin" ]; then
    verify_mysql_family mariadb "$db_mariadb_bin" "$db_desktop" "$db_tmp/dmg-mariadb"
    verify_mysql_family mariadb "$db_mariadb_bin" "$db_portable_bin" "$db_tmp/portable-mariadb"
  fi
  python3 -I -B - "$db_report" "$db_tmp" "${NOTARIZE_RELEASE:-false}" "$db_image" "$db_desktop" "$db_portable" "$db_portable_bin" "$db_scripts" <<'PY'
import hashlib
import json
import os
from pathlib import Path
import runpy
import sys

verifier = runpy.run_path(str(Path(sys.argv[8]) / 'verify-database-release-evidence.py'))

def digest(path):
    result = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b''):
            result.update(chunk)
    return result.hexdigest()

def evidence(archive, executables, name):
    result = json.loads((scratch / f'{name}.json').read_bytes())
    driver = digest(executables / 'codeyard-database-driver')
    app = digest(executables / 'codeyard')
    cancellation = result['cancellation']
    client_tls = result['client_tls']
    if (result['platform'] != 'posix' or result['driver_sha256'] != driver or client_tls['app_sha256'] != app
            or cancellation['signal'] != 'SIGTERM' or cancellation['outcome'] != 'unknown'
            or cancellation['private_empty_destination'] is not True or client_tls['verified'] is not True
            or sorted(client_tls['rejected']) != ['missing_private_key', 'wrong_ca', 'wrong_password', 'wrong_private_key', 'wrong_server_name']):
        raise RuntimeError('The live result did not verify this packaged app and driver.')
    record = {'archive_sha256': digest(archive), 'postgres_recovery': result}
    sqlserver = json.loads((scratch / f'{name}-sqlserver-connect.json').read_bytes(), object_pairs_hook=verifier['unique_fields'])
    verifier['verify_macos_sqlserver_connection_cancellation'](sqlserver, app, driver, result['protocol'], f'{name} SQL Server connection cancellation')
    record['sqlserver_connection_cancellation'] = sqlserver
    if name == 'portable' and sys.argv[3] == 'true':
        notarization = json.loads((scratch / 'portable-notarization.json').read_bytes())
        if notarization['app_sha256'] != app or notarization['driver_sha256'] != driver:
            raise RuntimeError('The portable executables changed after the notarization witness check.')
        record['notarization'] = notarization
    for flavor, variable in (('mysql', 'CODEYARD_MACOS_PACKAGE_MYSQL_BIN'), ('mariadb', 'CODEYARD_MACOS_PACKAGE_MARIADB_BIN')):
        if not os.environ.get(variable):
            continue
        recovery = json.loads((scratch / f'{name}-{flavor}.json').read_bytes())
        if (recovery['version'] != 1 or recovery['platform'] != 'darwin' or recovery['flavor'] != flavor
                or recovery['driver_sha256'] != driver or recovery['protocol'] != result['protocol']
                or recovery['outcome'] != 'restored' or recovery['restored_tables'] != 2
                or sorted(recovery['verified']) != ['adjacent_preserved', 'constraints', 'rows', 'schema', 'source_preserved', 'temporal_values']
                or sorted(recovery['rejected']) != ['occupied', 'policy_denied', 'replay', 'truncated_archive']):
            raise RuntimeError(f'The live {flavor} result did not verify this packaged driver.')
        record[f'{flavor}_recovery'] = recovery
        tls = json.loads((scratch / f'{name}-{flavor}-tls.json').read_bytes(), object_pairs_hook=verifier['unique_fields'])
        verifier['verify_macos_mysql_client_tls'](tls, flavor, app, driver, result['protocol'], f'{name} {flavor} client TLS result')
        record[f'{flavor}_client_tls'] = tls
    return record

output, scratch = map(Path, sys.argv[1:3])
dmg, desktop, portable, portable_bin = map(Path, sys.argv[4:8])
report = {
    'version': 1,
    'source_revision': os.environ.get('GITHUB_SHA'),
    'platform': 'macos-arm64',
    'notarization_verified': sys.argv[3] == 'true',
    'dmg': evidence(dmg, desktop, 'dmg'),
    'portable': evidence(portable, portable_bin, 'portable'),
}
with output.open('x', encoding='utf-8') as stream:
    stream.write(json.dumps(report, indent=2) + '\n')
PY
fi
