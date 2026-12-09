#!/usr/bin/env bash
# Run the native recovery tests against a new loopback-only PostgreSQL cluster.
# Pass a command to run it in the fixture instead, such as a compiled GPUI test.
set -euo pipefail
umask 077

repo_root="$(cd "$(dirname "$0")/.." && pwd -P)"
driver_dir="$repo_root/extensions/database/driver"
pg_bin="${CODEYARD_TEST_PG_BIN:-}"
if [[ -z "$pg_bin" ]]; then
  pg_bin="$(pg_config --bindir)"
fi
pg_bin="$(cd "$pg_bin" && pwd -P)"
for tool in initdb pg_ctl psql pg_dump pg_restore; do
  if [[ ! -x "$pg_bin/$tool" ]]; then
    echo "PostgreSQL fixture requires $pg_bin/$tool." >&2
    exit 2
  fi
done
command -v python3 >/dev/null
openssl="$(command -v openssl)"
if [[ $# -eq 0 ]]; then
  cd "$driver_dir"
  set -- go test -mod=readonly -race -tags sqlite_dbstat -run '^TestLivePostgres(Recovery|ServerBackup|BackupWire)' -v .
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/cydbr.XXXXXXXX")"
work="$(cd "$work" && pwd -P)"
cleanup() {
  local status=$?
  trap - EXIT
  if "$pg_bin/pg_ctl" -D "$work/data" status >/dev/null 2>&1; then
    if ! "$pg_bin/pg_ctl" -D "$work/data" -m fast -w stop >/dev/null; then status=1; fi
  fi
  if [[ "$status" != 0 && -f "$work/server.log" ]]; then tail -20 "$work/server.log" >&2; fi
  python3 -c '
import shutil
import sys
from pathlib import Path

work = Path(sys.argv[1])
assert work.is_absolute() and work.name.startswith("cydbr.")
shutil.rmtree(work)
' "$work" || status=1
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir "$work/state" "$work/artifacts"
port="$(python3 - <<'PY'
import socket

with socket.socket() as listener:
    listener.bind(("127.0.0.1", 0))
    print(listener.getsockname()[1])
PY
)"
cat > "$work/ca.cnf" <<'CONF'
[req]
distinguished_name = dn
x509_extensions = ca
prompt = no
[dn]
CN = Codeyard disposable recovery CA
[ca]
basicConstraints = critical,CA:TRUE
keyUsage = critical,keyCertSign,cRLSign
CONF
cat > "$work/server.ext" <<'CONF'
subjectAltName = IP:127.0.0.1
extendedKeyUsage = serverAuth
keyUsage = critical,digitalSignature,keyEncipherment
CONF
"$openssl" req -x509 -newkey rsa:2048 -nodes -days 2 -sha256 -config "$work/ca.cnf" \
  -keyout "$work/ca.key" -out "$work/ca.pem" 2>"$work/openssl.log"
"$openssl" req -new -newkey rsa:2048 -nodes -sha256 -subj '/CN=127.0.0.1' \
  -keyout "$work/server.key" -out "$work/server.csr" 2>>"$work/openssl.log"
"$openssl" x509 -req -days 2 -sha256 -extfile "$work/server.ext" -in "$work/server.csr" \
  -CA "$work/ca.pem" -CAkey "$work/ca.key" -CAcreateserial -out "$work/server.pem" 2>>"$work/openssl.log"
"$pg_bin/initdb" -D "$work/data" -U recovery_fixture_admin --locale=C --encoding=UTF8 \
  --auth-local=trust --auth-host=scram-sha-256 >"$work/init.log" 2>&1 || {
  cat "$work/init.log" >&2
  exit 1
}
cp "$work/server.key" "$work/server.pem" "$work/data/"
cat > "$work/data/pg_hba.conf" <<'CONF'
local all recovery_fixture_admin trust
hostssl all recovery_reader,recovery_writer,recovery_creator 127.0.0.1/32 scram-sha-256
CONF
cat >> "$work/data/postgresql.conf" <<CONF
listen_addresses = '127.0.0.1'
port = $port
ssl = on
ssl_cert_file = 'server.pem'
ssl_key_file = 'server.key'
CONF
python3 - "$work" "$port" <<'PY'
import os
import sys
from pathlib import Path

work = Path(sys.argv[1])
if len(os.fsencode(work / (".s.PGSQL." + sys.argv[2]))) >= 104:
    raise SystemExit("PostgreSQL fixture needs a shorter TMPDIR for its local socket.")
socket = str(work).replace("\\", "\\\\").replace("'", "''")
with (work / "data/postgresql.conf").open("a") as config:
    config.write(f"unix_socket_directories = '{socket}'\n")
PY
"$pg_bin/pg_ctl" -D "$work/data" -l "$work/server.log" -w start >/dev/null

psql_admin() {
  env -i LC_ALL=C "$pg_bin/psql" -h "$work" -p "$port" -U recovery_fixture_admin -Xq -v ON_ERROR_STOP=1 "$@"
}
source_password="$("$openssl" rand -hex 24)"
target_password="$("$openssl" rand -hex 24)"
creator_password="$("$openssl" rand -hex 24)"
psql_admin -d postgres <<SQL
CREATE ROLE recovery_source_owner NOLOGIN;
CREATE ROLE recovery_reader LOGIN PASSWORD '$source_password' NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT;
CREATE ROLE recovery_writer LOGIN PASSWORD '$target_password' NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT;
CREATE ROLE recovery_creator LOGIN PASSWORD '$creator_password' NOSUPERUSER CREATEDB NOCREATEROLE NOINHERIT;
CREATE DATABASE recovery_source OWNER recovery_source_owner;
CREATE DATABASE recovery_target OWNER recovery_writer;
CREATE DATABASE recovery_occupied OWNER recovery_writer;
CREATE DATABASE recovery_corrupt OWNER recovery_writer;
CREATE DATABASE recovery_failure;
CREATE DATABASE recovery_maintenance;
CREATE DATABASE recovery_other_maintenance;
REVOKE CONNECT ON DATABASE recovery_source,recovery_target,recovery_occupied,recovery_corrupt,recovery_failure,recovery_maintenance,recovery_other_maintenance FROM PUBLIC;
GRANT CONNECT ON DATABASE recovery_source TO recovery_reader;
GRANT CONNECT ON DATABASE recovery_maintenance,recovery_other_maintenance TO recovery_creator;
GRANT CONNECT ON DATABASE recovery_target,recovery_occupied,recovery_corrupt,recovery_failure TO recovery_writer;
SQL
psql_admin -d recovery_source -f "$driver_dir/testdata/postgres_recovery.sql"
psql_admin -d recovery_occupied <<'SQL'
SET ROLE recovery_writer;
CREATE TABLE public.occupied(id INTEGER PRIMARY KEY, note TEXT NOT NULL);
INSERT INTO public.occupied VALUES (1,'keep me');
SQL

export CODEYARD_STATE_DIR="$work/state"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_SOURCE="recovery_reader@127.0.0.1:$port recovery_source"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_SOURCE_PASSWORD="$source_password"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET="recovery_writer@127.0.0.1:$port recovery_target"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET_PASSWORD="$target_password"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_OCCUPIED="recovery_writer@127.0.0.1:$port recovery_occupied"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_CORRUPT="recovery_writer@127.0.0.1:$port recovery_corrupt"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_FAILURE="recovery_writer@127.0.0.1:$port recovery_failure"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_MAINTENANCE="recovery_creator@127.0.0.1:$port recovery_maintenance"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_MAINTENANCE_PASSWORD="$creator_password"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_OTHER_MAINTENANCE=recovery_other_maintenance
export CODEYARD_TEST_NATIVE_PG_RECOVERY_NEW_WIRE_DATABASE=recovery_wire
export CODEYARD_TEST_NATIVE_PG_RECOVERY_NEW_DATABASE=recovery_created
export CODEYARD_TEST_NATIVE_PG_RECOVERY_NEW_CORRUPT_DATABASE=recovery_bad_archive
export CODEYARD_TEST_NATIVE_PG_RECOVERY_CA="$work/ca.pem"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_ROOT="$work/artifacts"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_SOCKET="$work"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT="$port"
export CODEYARD_TEST_NATIVE_PG_RECOVERY_BIN="$pg_bin"
"$@"
