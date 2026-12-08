#!/usr/bin/env bash
# Run native recovery and transfer tests in a new loopback-only MySQL or MariaDB server.
# Pass a command after the engine to run it inside the same fixture.
set -euo pipefail
umask 077
if [[ $# -lt 1 ]]; then
  echo "usage: $0 {mariadb|mysql} [command ...]" >&2
  exit 2
fi
flavor="$1"
shift
repo_root="$(cd "$(dirname "$0")/.." && pwd -P)"
driver_dir="$repo_root/extensions/database/driver"
case "$flavor" in
  mariadb) server_name=mariadbd; client_name=mariadb ;;
  mysql) server_name=mysqld; client_name=mysql ;;
  *) echo "Expected mariadb or mysql." >&2; exit 2 ;;
esac
bin="${CODEYARD_TEST_MYSQL_BIN:-}"
if [[ -n "$bin" ]]; then
  bin="$(cd "$bin" && pwd -P)"
  server="$bin/$server_name"
  client="$bin/$client_name"
else
  server="$(command -v "$server_name")"
  client="$(command -v "$client_name")"
  bin="$(cd "$(dirname "$client")" && pwd -P)"
fi
if [[ ! -x "$server" || ! -x "$client" ]]; then
  echo "Missing matching $flavor fixture binaries." >&2
  exit 2
fi
base_dir="${CODEYARD_TEST_MYSQL_BASEDIR:-$(cd "$(dirname "$server")/.." && pwd -P)}"
base_args=("--basedir=$base_dir")
openssl="$(command -v openssl)"
command -v python3 >/dev/null
work="$(mktemp -d "${TMPDIR:-/tmp}/cydbrm.XXXXXXXX")"
work="$(cd "$work" && pwd -P)"
server_pid=
cleanup() {
  local result=$?
  trap - EXIT
  if [[ -n "$server_pid" ]]; then
    kill "$server_pid" 2>/dev/null || true
    for ((attempt=0; attempt<100; attempt++)); do
      kill -0 "$server_pid" 2>/dev/null || break
      sleep .1
    done
    kill -KILL "$server_pid" 2>/dev/null || true
    wait "$server_pid" 2>/dev/null || true
  fi
  if [[ "$result" != 0 ]]; then
    for log in init.log server.log; do
      if [[ -f "$work/$log" ]]; then head -25 "$work/$log" >&2; fi
    done
  fi
  python3 - "$work" <<'PYFILES' || result=1
import shutil
import sys
from pathlib import Path

work = Path(sys.argv[1])
assert work.is_absolute() and work.name.startswith("cydbrm.")
shutil.rmtree(work)
PYFILES
  exit "$result"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir "$work/data" "$work/state" "$work/tmp" "$work/artifacts"
python3 - "$work/mysql.sock" <<'PYSOCKET'
import os
import sys

if len(os.fsencode(sys.argv[1])) >= 104:
    raise SystemExit("MySQL recovery fixture needs a shorter TMPDIR for its local socket.")
PYSOCKET
export TMPDIR="$work/tmp"
port=$(python3 - <<'PY'
import socket
with socket.socket() as probe:
    probe.bind(("127.0.0.1", 0))
    print(probe.getsockname()[1])
PY
)
cat > "$work/server.ext" <<'EXT'
subjectAltName=IP:127.0.0.1
extendedKeyUsage=serverAuth
keyUsage=critical,digitalSignature,keyEncipherment
EXT
"$openssl" req -x509 -newkey rsa:2048 -nodes -days 2 -sha256 \
  -subj '/CN=Codeyard disposable MySQL fixture CA' -addext 'basicConstraints=critical,CA:TRUE' \
  -addext 'keyUsage=critical,keyCertSign,cRLSign' -keyout "$work/ca.key" -out "$work/ca.pem" 2>/dev/null
"$openssl" req -new -newkey rsa:2048 -nodes -sha256 -subj '/CN=127.0.0.1' \
  -keyout "$work/server.key" -out "$work/server.csr" 2>/dev/null
"$openssl" x509 -req -days 2 -sha256 -extfile "$work/server.ext" -in "$work/server.csr" \
  -CA "$work/ca.pem" -CAkey "$work/ca.key" -CAcreateserial -out "$work/server.pem" 2>/dev/null
# The client trust file stays available to tests that retire the server's CA.
cp "$work/ca.pem" "$work/server-ca.pem"
# Relocated client/server distributions may need their dynamic libraries.
export CODEYARD_FIXTURE_SERVER="$server"
if [[ -n "${CODEYARD_TEST_MYSQL_DYLIB_PATH:-}" ]]; then
  export DYLD_LIBRARY_PATH="$CODEYARD_TEST_MYSQL_DYLIB_PATH"
fi
server_args=(
  --no-defaults "${base_args[@]}" "--datadir=$work/data" "--socket=$work/mysql.sock"
  "--pid-file=$work/mysql.pid" "--log-error=$work/server.log" "--tmpdir=$work/tmp" --bind-address=127.0.0.1 "--port=$port"
  --skip-name-resolve --skip-log-bin --innodb-buffer-pool-size=32M --require-secure-transport=ON
  "--ssl-ca=$work/server-ca.pem" "--ssl-cert=$work/server.pem" "--ssl-key=$work/server.key"
)
if [[ "$flavor" == mariadb ]]; then
  cat > "$work/mariadbd-bootstrap" <<'SCRIPT'
#!/bin/bash
if [[ -n "${CODEYARD_TEST_MYSQL_DYLIB_PATH:-}" ]]; then
  export DYLD_LIBRARY_PATH="$CODEYARD_TEST_MYSQL_DYLIB_PATH"
fi
exec "$CODEYARD_FIXTURE_SERVER" "$@"
SCRIPT
  chmod 700 "$work/mariadbd-bootstrap"
  install_db="$bin/mariadb-install-db"
  [[ -x "$install_db" ]] || install_db="$(command -v mariadb-install-db)"
  MYSQLD_BOOTSTRAP="$work/mariadbd-bootstrap" "$install_db" --no-defaults "${base_args[@]}" "--datadir=$work/data" \
    --skip-test-db --auth-root-authentication-method=normal "--tmpdir=$work/tmp" >"$work/init.log" 2>&1
else
  "$server" --no-defaults "${base_args[@]}" "--datadir=$work/data" --initialize-insecure >"$work/init.log" 2>&1
  server_args+=(--mysqlx=OFF)
fi
"$server" "${server_args[@]}" &
server_pid=$!
root_sql() (
  unset MYSQL_PWD
  "$client" --no-defaults --protocol=SOCKET "--socket=$work/mysql.sock" -uroot --batch --skip-column-names "$@"
)
ready=
for ((attempt=0; attempt<100; attempt++)); do
  kill -0 "$server_pid" 2>/dev/null || break
  if root_sql -e "SELECT 1" >/dev/null 2>&1; then ready=1; break; fi
  sleep .2
done
[[ -n "$ready" ]] || { echo "$flavor fixture did not become ready." >&2; exit 1; }

reader_password=$("$openssl" rand -hex 24)
root_sql <<SQL
CREATE DATABASE recoverysource CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
CREATE DATABASE recoverymaintenance CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
CREATE DATABASE recoveryoccupied CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
CREATE DATABASE recoveryneighbor CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
CREATE USER 'recovery_reader'@'127.0.0.1' IDENTIFIED BY '$reader_password' REQUIRE SSL;
GRANT SELECT, TRIGGER, EVENT, EXECUTE ON recoverysource.* TO 'recovery_reader'@'127.0.0.1';
CREATE TABLE recoveryoccupied.sentinel(id INT PRIMARY KEY, note VARCHAR(50));
INSERT INTO recoveryoccupied.sentinel VALUES(1,'keep occupied');
CREATE TABLE recoveryneighbor.sentinel(id INT PRIMARY KEY, note VARCHAR(50));
INSERT INTO recoveryneighbor.sentinel VALUES(1,'keep neighbor');
SQL
if [[ "$flavor" == mysql ]]; then
  root_sql -e "GRANT BACKUP_ADMIN ON *.* TO 'recovery_reader'@'127.0.0.1'"
else
  root_sql -e "GRANT RELOAD ON *.* TO 'recovery_reader'@'127.0.0.1'"
fi
root_sql --default-character-set=utf8mb4 < "$driver_dir/testdata/mysql_recovery.sql"
export CODEYARD_STATE_DIR="$work/state"
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_FLAVOR="$flavor"
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_SOURCE="recovery_reader@127.0.0.1:$port recoverysource"
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_SOURCE_PASSWORD="$reader_password"
for variant in UI GO CORRUPT OCCUPIED; do
  case "$variant" in
    UI) schema=recoveryui; env_suffix="" ;;
    GO) schema=recoverygo; env_suffix=_GO ;;
    CORRUPT) schema=recoverycorrupt; env_suffix=_CORRUPT ;;
    OCCUPIED) schema=recoveryoccupied; env_suffix=_OCCUPIED ;;
  esac
  writer="writer_$schema"
  password="$("$openssl" rand -hex 24)"
  root_sql <<SQL
CREATE USER '$writer'@'127.0.0.1' IDENTIFIED BY '$password' REQUIRE SSL;
GRANT SELECT ON recoverymaintenance.* TO '$writer'@'127.0.0.1';
GRANT CREATE, INSERT, SELECT, ALTER, REFERENCES ON $schema.* TO '$writer'@'127.0.0.1';
SQL
  export "CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_MAINTENANCE$env_suffix=$writer@127.0.0.1:$port recoverymaintenance"
  export "CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_MAINTENANCE${env_suffix}_PASSWORD=$password"
done
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_NEW_UI_DATABASE=recoveryui
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_NEW_GO_DATABASE=recoverygo
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_NEW_CORRUPT_DATABASE=recoverycorrupt
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_OCCUPIED=recoveryoccupied
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_NEIGHBOR=recoveryneighbor
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_CA="$work/ca.pem"
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_ROOT="$work/artifacts"
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_SOCKET="$work/mysql.sock"
export CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_BIN="$bin"
if [[ $# -gt 0 ]]; then
  "$@"
else
  cd "$driver_dir"
  go test -mod=readonly -race -tags sqlite_dbstat -count=1 -json \
    -run '^(TestLiveMySQLRecovery|TestLiveNativeDataTransferMySQLDeletes$)' . | tee "$work/go-test.jsonl"
  python3 - "$work/go-test.jsonl" <<'PYTEST'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as log:
    events = [json.loads(line) for line in log]
tests = [event for event in events if event.get("Test", "").startswith((
    "TestLiveMySQLRecovery", "TestLiveNativeDataTransferMySQLDeletes",
))]
required = {
    "TestLiveMySQLRecoveryRestoresOnlyFreshDatabase",
    "TestLiveMySQLRecoveryFencesDDLandReleasesOnCancel",
    "TestLiveMySQLRecoveryLosesAcknowledgementAfterDataCommit",
    "TestLiveNativeDataTransferMySQLDeletes",
}
passed = {event["Test"] for event in tests if event["Action"] == "pass"}
if not required <= passed or any(event["Action"] == "skip" for event in tests):
    raise SystemExit("Required MySQL recovery and transfer tests did not all execute successfully.")
PYTEST
fi
