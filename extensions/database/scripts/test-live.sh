#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo 'Usage: test-live.sh mysql|mariadb' >&2
  exit 2
fi

# Official multi-platform image digests. Both variants run on the Linux CI runner.
db_postgres_image=postgres:17.12-bookworm@sha256:1eff563f6c868b9b433566e9f3cf6e5c79fbd3b95bf70ec7277d376cdbfc50d7
case "$1" in
  mysql)
    db_server_image=mysql:8.4@sha256:8c233bad33d520a7aae1c1e619c3a9775f4a1ba2d463d692fada04ec7f40be00
    db_admin=mysql
    db_daemon=mysqld
    ;;
  mariadb)
    db_server_image=mariadb:11.8@sha256:e1d5495f445654134f226f55a41ce0da227116f6f27f283101f405c794d841fc
    db_admin=mariadb
    # MariaDB 11 images no longer ship the mysql-named binaries.
    db_daemon=mariadbd
    ;;
  *)
    echo 'Choose mysql or mariadb for the live driver fixtures.' >&2
    exit 2
    ;;
esac

db_driver=$(cd "$(dirname "$0")/../driver" && pwd -P)
db_work=$(mktemp -d "${TMPDIR:-/tmp}/codeyard-db-live.XXXXXXXX")
db_postgres_id=''
db_server_id=''
db_admin_token='codeyard-fixture-admin'
db_user_token='codeyard-fixture-app'
db_relationship_reader='relationship_reader'

cleanup() {
  db_exit=$?
  trap - EXIT
  for db_container in "$db_postgres_id" "$db_server_id"; do
    [ -n "$db_container" ] || continue
    if [ "$db_exit" -ne 0 ]; then
      docker logs --tail 45 "$db_container" >&2 || true
    fi
    docker rm -f -v "$db_container" >/dev/null || true
  done
  rm -rf -- "$db_work"
  exit "$db_exit"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

db_relationship_reader_token=$(openssl rand -hex 24)
db_mtls_token=$(openssl rand -hex 24)
db_typed_write_writer_token=$(openssl rand -hex 24)
db_typed_write_reference_token=$(openssl rand -hex 24)

# The custom CA test verifies IP:127.0.0.1. There is deliberately no DNS SAN.
mkdir "$db_work/tls"
mkdir "$db_work/client"
cat > "$db_work/server.ext" <<'TLS'
subjectAltName=IP:127.0.0.1
extendedKeyUsage=serverAuth
keyUsage=critical,digitalSignature,keyEncipherment
TLS
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -sha256 \
  -subj '/CN=Codeyard fixture CA' -addext 'basicConstraints=critical,CA:TRUE' \
  -addext 'keyUsage=critical,keyCertSign,cRLSign' \
  -keyout "$db_work/ca.key" -out "$db_work/tls/ca.pem" 2>/dev/null
openssl req -new -newkey rsa:2048 -nodes -sha256 -subj '/CN=127.0.0.1' \
  -keyout "$db_work/tls/server.key" -out "$db_work/server.csr" 2>/dev/null
openssl x509 -req -days 2 -sha256 -extfile "$db_work/server.ext" \
  -in "$db_work/server.csr" -CA "$db_work/tls/ca.pem" -CAkey "$db_work/ca.key" -CAcreateserial \
  -CAserial "$db_work/ca.srl" -out "$db_work/tls/server.pem" 2>/dev/null
cat > "$db_work/client.ext" <<'TLS'
extendedKeyUsage=clientAuth
keyUsage=critical,digitalSignature
TLS
openssl req -new -newkey rsa:2048 -nodes -sha256 -subj '/CN=codeyard_mtls' \
  -keyout "$db_work/client/client.key" -out "$db_work/client.csr" 2>/dev/null
openssl x509 -req -days 2 -sha256 -extfile "$db_work/client.ext" \
  -in "$db_work/client.csr" -CA "$db_work/tls/ca.pem" -CAkey "$db_work/ca.key" \
  -CAserial "$db_work/ca.srl" -out "$db_work/client/client.pem" 2>/dev/null

db_postgres_id=$(docker run -d --publish 127.0.0.1::5432 \
  --mount "type=bind,src=$db_work/tls,dst=/certs,readonly" \
  --env "POSTGRES_PASSWORD=$db_admin_token" --env 'POSTGRES_INITDB_ARGS=--auth-host=scram-sha-256' \
  --entrypoint /bin/bash "$db_postgres_image" -ec '
    cp /certs/server.key /certs/server.pem /tmp/
    chown postgres:postgres /tmp/server.key /tmp/server.pem
    chmod 600 /tmp/server.key
    exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/tmp/server.pem -c ssl_key_file=/tmp/server.key -c ssl_ca_file=/certs/ca.pem
  ')
db_server_id=$(docker run -d --publish 127.0.0.1::3306 \
  --mount "type=bind,src=$db_work/tls,dst=/certs,readonly" \
  --env "MYSQL_ROOT_PASSWORD=$db_admin_token" --env "MARIADB_ROOT_PASSWORD=$db_admin_token" \
  --env 'MYSQL_DATABASE=codeyard_db_test' --env 'MARIADB_DATABASE=codeyard_db_test' \
  --env 'MYSQL_USER=db_test' --env 'MARIADB_USER=db_test' \
  --env "MYSQL_PASSWORD=$db_user_token" --env "MARIADB_PASSWORD=$db_user_token" \
  --entrypoint /bin/bash "$db_server_image" -ec '
    cp /certs/server.key /certs/server.pem /certs/ca.pem /tmp/
    chown mysql:mysql /tmp/server.key /tmp/server.pem /tmp/ca.pem
    chmod 600 /tmp/server.key
    # Trigger tests create objects through the database-scoped fixture role.
    exec docker-entrypoint.sh "$1" --skip-log-bin --ssl-ca=/tmp/ca.pem --ssl-cert=/tmp/server.pem --ssl-key=/tmp/server.key
  ' bash "$db_daemon")

wait_ready() {
  for ((db_attempt = 0; db_attempt < 90; db_attempt++)); do
    if "$@" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
  done
  echo 'Timed out waiting for the database fixture.' >&2
  return 1
}

# Wait for the final network listeners. Entrypoint setup first uses socket-only servers.
wait_ready docker exec "$db_postgres_id" pg_isready -h 127.0.0.1 -U postgres
case "$db_admin" in
  mysql) db_ping=mysqladmin ;;
  mariadb) db_ping=mariadb-admin ;;
esac
wait_ready docker exec "$db_server_id" "$db_ping" ping -h 127.0.0.1

docker exec -i --env "PGPASSWORD=$db_admin_token" "$db_postgres_id" \
  psql -h 127.0.0.1 -U postgres -d postgres -v ON_ERROR_STOP=1 <<SQL
CREATE ROLE db_test LOGIN PASSWORD '$db_user_token';
CREATE ROLE codeyard_mtls LOGIN PASSWORD '$db_mtls_token';
CREATE ROLE "$db_relationship_reader" LOGIN PASSWORD '$db_relationship_reader_token';
CREATE ROLE typed_write_writer LOGIN PASSWORD '$db_typed_write_writer_token' NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT;
CREATE ROLE typed_write_reference LOGIN PASSWORD '$db_typed_write_reference_token' NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT;
GRANT CREATE ON DATABASE postgres TO db_test;
GRANT CREATE ON SCHEMA public TO db_test;
CREATE DATABASE codeyard_catalog_test OWNER db_test;
CREATE DATABASE codeyard_typed_write;
REVOKE CONNECT ON DATABASE codeyard_typed_write FROM PUBLIC;
GRANT CONNECT ON DATABASE codeyard_typed_write TO typed_write_writer, typed_write_reference;
\connect codeyard_typed_write
CREATE SCHEMA reviewed;
CREATE TABLE reviewed.sql_write_rows(id integer PRIMARY KEY, label text NOT NULL, amount integer);
INSERT INTO reviewed.sql_write_rows VALUES (1,'first',NULL), (2,'unchanged',42);
GRANT USAGE ON SCHEMA reviewed TO typed_write_writer, typed_write_reference;
GRANT SELECT, UPDATE ON reviewed.sql_write_rows TO typed_write_writer;
GRANT SELECT ON reviewed.sql_write_rows TO typed_write_reference;
SQL
docker exec -i --user postgres "$db_postgres_id" bash -ec '
  hba="$PGDATA/pg_hba.conf"
  { cat; cat "$hba"; } > "$hba.codeyard"
  mv "$hba.codeyard" "$hba"
' <<'HBA'
hostssl all codeyard_mtls 0.0.0.0/0 scram-sha-256 clientcert=verify-full
hostnossl all codeyard_mtls 0.0.0.0/0 reject
hostssl codeyard_typed_write typed_write_writer,typed_write_reference 0.0.0.0/0 scram-sha-256
hostnossl all typed_write_writer,typed_write_reference 0.0.0.0/0 reject
HBA
docker exec --env "PGPASSWORD=$db_admin_token" "$db_postgres_id" \
  psql -h 127.0.0.1 -U postgres -d postgres -v ON_ERROR_STOP=1 -c 'SELECT pg_reload_conf()'
docker exec -i --env "MYSQL_PWD=$db_admin_token" "$db_server_id" "$db_admin" -uroot <<SQL
ALTER USER 'db_test'@'%' REQUIRE SSL;
CREATE USER 'codeyard_mtls'@'%' IDENTIFIED BY '$db_mtls_token' REQUIRE SUBJECT '/CN=codeyard_mtls';
GRANT SELECT ON codeyard_db_test.* TO 'codeyard_mtls'@'%';
CREATE USER '$db_relationship_reader'@'%' IDENTIFIED BY '$db_relationship_reader_token' REQUIRE SSL;
CREATE DATABASE codeyard_catalog_test;
-- Allow the catalog fixture to grant SELECT on its temporary focal table.
GRANT ALL ON codeyard_catalog_test.* TO 'db_test'@'%' WITH GRANT OPTION;
CREATE DATABASE codeyard_typed_write CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
CREATE USER 'typed_write_writer'@'%' IDENTIFIED BY '$db_typed_write_writer_token' REQUIRE SSL;
CREATE USER 'typed_write_reference'@'%' IDENTIFIED BY '$db_typed_write_reference_token' REQUIRE SSL;
CREATE TABLE codeyard_typed_write.sql_write_rows(id INTEGER PRIMARY KEY, label VARCHAR(255) NOT NULL, amount INTEGER) ENGINE=InnoDB;
INSERT INTO codeyard_typed_write.sql_write_rows VALUES (1,'first',NULL), (2,'unchanged',42);
GRANT SELECT, UPDATE, TRIGGER ON codeyard_typed_write.sql_write_rows TO 'typed_write_writer'@'%';
GRANT SELECT ON codeyard_typed_write.sql_write_rows TO 'typed_write_reference'@'%';
SQL

db_postgres_port=$(docker port "$db_postgres_id" 5432/tcp)
db_server_port=$(docker port "$db_server_id" 3306/tcp)
db_postgres_port=${db_postgres_port##*:}
db_server_port=${db_server_port##*:}
if ! [[ "$db_postgres_port" =~ ^[1-9][0-9]*$ && "$db_server_port" =~ ^[1-9][0-9]*$ ]]; then
  echo 'The fixtures must expose local TCP ports.' >&2
  exit 1
fi

cd "$db_driver"
CODEYARD_DB_TEST_CA_PATH="$db_work/tls/ca.pem" \
CODEYARD_DB_TEST_MTLS_DIR="$db_work/client" \
CODEYARD_DB_TEST_MTLS_PASSWORD="$db_mtls_token" \
CODEYARD_DB_TEST_POSTGRES_PORT="$db_postgres_port" \
CODEYARD_DB_TEST_CATALOG_POSTGRES_PORT="$db_postgres_port" \
CODEYARD_DB_TEST_POSTGRES_PASSWORD="$db_user_token" \
CODEYARD_DB_TEST_POSTGRES_RELATIONSHIP_READER_USER="$db_relationship_reader" \
CODEYARD_DB_TEST_POSTGRES_RELATIONSHIP_READER_PASSWORD="$db_relationship_reader_token" \
CODEYARD_DB_TEST_MYSQL_PORT="$db_server_port" \
CODEYARD_DB_TEST_CATALOG_MYSQL_PORT="$db_server_port" \
CODEYARD_DB_TEST_MYSQL_PASSWORD="$db_user_token" \
CODEYARD_DB_TEST_MYSQL_RELATIONSHIP_READER_USER="$db_relationship_reader" \
CODEYARD_DB_TEST_MYSQL_RELATIONSHIP_READER_PASSWORD="$db_relationship_reader_token" \
CODEYARD_DB_TEST_TYPED_WRITE_VENDOR="$1" \
CODEYARD_DB_TEST_TYPED_WRITE_WRITER_PASSWORD="$db_typed_write_writer_token" \
CODEYARD_DB_TEST_TYPED_WRITE_REFERENCE_PASSWORD="$db_typed_write_reference_token" \
  go test -mod=readonly -tags sqlite_dbstat -race -count=1 -json ./... | tee "$db_work/go-test.jsonl"

python3 -I -B - "$db_work/go-test.jsonl" "$1" <<'PYTEST'
import json
import sys
from collections import Counter

base = "TestLiveNativeTypedSQLWrite"
required = {base}
for engine in ("postgres", sys.argv[2]):
    subtest = f"{base}/{engine}"
    required.update((subtest, f"{subtest}/target", f"{subtest}/reference"))
seen = Counter()
with open(sys.argv[1], encoding="utf-8") as log:
    for line in log:
        event = json.loads(line)
        test = event.get("Test")
        action = event.get("Action")
        if event.get("Package") == "codeyard.database/driver" and test in required:
            seen[test, action] += 1
missing = sorted(test for test in required
                 if seen[test, "run"] != 1 or seen[test, "pass"] != 1 or seen[test, "skip"] or seen[test, "fail"])
if missing:
    raise SystemExit("Required live typed-write cases did not execute and pass: " + ", ".join(missing))
PYTEST
