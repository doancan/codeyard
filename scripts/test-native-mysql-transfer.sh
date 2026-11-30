#!/usr/bin/env bash
# Usage: scripts/test-native-mysql-transfer.sh {mysql|mariadb} APP_TEST_BINARY
# Uses the disposable TLS recovery fixture and its optional CODEYARD_TEST_MYSQL_BIN,
# CODEYARD_TEST_MYSQL_BASEDIR, and CODEYARD_TEST_MYSQL_DYLIB_PATH settings.
set -euo pipefail
umask 077

scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
test_name=workbench::database_glue::postgres::schema_compare::data::transfer_tests::native_workspace_reviews_and_transfers_selected_table_rows
case "${1:-}" in
  mysql|mariadb)
    if [[ $# != 2 || ! -x "$2" || ! -f "$2" ]]; then
      echo "usage: $0 {mysql|mariadb} APP_TEST_BINARY" >&2
      exit 2
    fi
    binary="$(cd "$(dirname "$2")" && pwd -P)/$(basename "$2")"
    tests="$("$binary" --list --exact "$test_name")"
    if ! grep -Fqx "$test_name: test" <<< "$tests"; then
      echo "The app test executable is missing $test_name. Rebuild it from this checkout." >&2
      exit 1
    fi
    exec bash "$scripts/test-native-mysql-recovery.sh" "$1" bash "$scripts/test-native-mysql-transfer.sh" --fixture "$binary"
    ;;
  --fixture|reappear-source|drift-target-delete|update-target|add-delete-cascade) ;;
  *) echo "usage: $0 {mysql|mariadb} APP_TEST_BINARY" >&2; exit 2 ;;
esac

socket="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_SOCKET"
flavor="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_FLAVOR"
fixture_root="${socket%/mysql.sock}"
[[ "$socket" == /*/cydbrm.????????/mysql.sock && -S "$socket" && "$CODEYARD_STATE_DIR" == "$fixture_root/state" ]]
case "$flavor" in
  mysql) client="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_BIN/mysql" ;;
  mariadb) client="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_BIN/mariadb" ;;
  *) exit 2 ;;
esac
if [[ -n "${CODEYARD_TEST_MYSQL_DYLIB_PATH:-}" ]]; then
  export DYLD_LIBRARY_PATH="$CODEYARD_TEST_MYSQL_DYLIB_PATH"
fi
root_sql() (
  unset MYSQL_PWD
  "$client" --no-defaults --protocol=SOCKET "--socket=$socket" -uroot --default-character-set=utf8mb4 --batch --skip-column-names "$@"
)
case "$1" in
  reappear-source)
    root_sql -e "INSERT INTO cmp_source.transfer_source_stale (tenant_id,row_id,label,note,amount) VALUES (2,2,'target only',NULL,6.25)"
    exit
    ;;
  drift-target-delete)
    root_sql -e "UPDATE cmp_target.transfer_target_stale SET label='independent drift' WHERE tenant_id=2 AND row_id=2"
    exit
    ;;
  update-target)
    root_sql -e "UPDATE cmp_target.transfer_target_stale SET label='raced target' WHERE tenant_id=1 AND row_id=3"
    exit
    ;;
  add-delete-cascade)
    [[ "$flavor" == mysql && $# == 1 ]]
    root_sql <<'SQL'
ALTER TABLE cmp_hidden_fk.child ADD CONSTRAINT delete_cascade
  FOREIGN KEY (parent_tenant,parent_row)
  REFERENCES cmp_target.transfer_delete_cascade (tenant_id,row_id) ON DELETE CASCADE;
SQL
    exit
    ;;
esac

openssl="$(command -v openssl)"
reader_password="$("$openssl" rand -hex 24)"
writer_password="$("$openssl" rand -hex 24)"
root_sql <<SQL
CREATE DATABASE cmp_source CHARACTER SET utf8mb4;
CREATE DATABASE cmp_target CHARACTER SET utf8mb4;
CREATE USER 'transfer_reader'@'127.0.0.1' IDENTIFIED BY '$reader_password' REQUIRE SSL;
CREATE USER 'transfer_writer'@'127.0.0.1' IDENTIFIED BY '$writer_password' REQUIRE SSL;
CREATE TABLE cmp_source.transfer_rows (
  tenant_id INT NOT NULL,
  row_id INT NOT NULL,
  label TEXT NOT NULL,
  note TEXT,
  payload BLOB,
  amount DECIMAL(45,20) NOT NULL,
  PRIMARY KEY (tenant_id,row_id)
) ENGINE=InnoDB;
CREATE TABLE cmp_target.transfer_rows (
  tenant_id INT NOT NULL,
  row_id INT NOT NULL,
  amount DECIMAL(45,20) NOT NULL,
  payload BLOB,
  note TEXT,
  label TEXT NOT NULL,
  PRIMARY KEY (tenant_id,row_id)
) ENGINE=InnoDB;
INSERT INTO cmp_source.transfer_rows (tenant_id,row_id,label,note,payload,amount) VALUES
  (1,1,'çağrı 🌊','ordinary',X'FF',1234567890123456789012345.12345678901234567890),
  (1,2,'NULL versus empty',NULL,NULL,2.25),
  (1,3,CONCAT(REPEAT('same naïve prefix ',24),'source tail'),NULL,NULL,3.25),
  (1,4,'exact bytes and numbers',NULL,X'00FF80',1234567890123456789012345.12345678901234567890),
  (2,1,'source only',NULL,NULL,5.25),
  (3,1,'same empty binary','',X'',7.25);
INSERT INTO cmp_target.transfer_rows (tenant_id,row_id,label,note,payload,amount) VALUES
  (1,1,'çağrı 🌊','ordinary',X'FF',1234567890123456789012345.12345678901234567890),
  (1,2,'NULL versus empty','',NULL,2.25),
  (1,3,CONCAT(REPEAT('same naïve prefix ',24),'target tail'),NULL,NULL,3.25),
  (1,4,'exact bytes and numbers',NULL,X'00FF81',1234567890123456789012345.12345678901234567891),
  (2,2,'target only',NULL,NULL,6.25),
  (3,1,'same empty binary','',X'',7.25);
SQL
writer_privileges='SELECT, INSERT, UPDATE, TRIGGER'
tables=(transfer_rows transfer_target_stale)
if [[ "$flavor" == mysql ]]; then
  root_sql -e "GRANT PROCESS ON *.* TO 'transfer_writer'@'127.0.0.1'"
  writer_privileges+=', DELETE'
  tables+=(transfer_source_stale transfer_delete_cascade)
fi
for table in "${tables[@]}"; do
  if [[ "$table" != transfer_rows ]]; then
    root_sql <<SQL
CREATE TABLE cmp_source.$table LIKE cmp_source.transfer_rows;
CREATE TABLE cmp_target.$table LIKE cmp_target.transfer_rows;
INSERT INTO cmp_source.$table SELECT * FROM cmp_source.transfer_rows;
INSERT INTO cmp_target.$table SELECT * FROM cmp_target.transfer_rows;
SQL
  fi
  root_sql <<SQL
GRANT SELECT ON cmp_source.$table TO 'transfer_reader'@'127.0.0.1';
GRANT $writer_privileges ON cmp_target.$table TO 'transfer_writer'@'127.0.0.1';
SQL
done
if [[ "$flavor" == mysql ]]; then
  root_sql <<'SQL'
CREATE DATABASE cmp_hidden_fk CHARACTER SET utf8mb4;
CREATE TABLE cmp_hidden_fk.child (
  parent_tenant INT NOT NULL,
  parent_row INT NOT NULL,
  PRIMARY KEY (parent_tenant,parent_row)
) ENGINE=InnoDB;
INSERT INTO cmp_hidden_fk.child VALUES (2,2);
SQL
fi

port="$(root_sql -e 'SELECT @@port')"
[[ "$port" =~ ^[0-9]+$ ]]
ca="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_CA"
case "$flavor" in
  mysql) tls_args=(--ssl-mode=VERIFY_IDENTITY "--ssl-ca=$ca") ;;
  mariadb) tls_args=(--ssl --ssl-verify-server-cert "--ssl-ca=$ca") ;;
esac
fixture_sql() {
  local user="$1"
  shift
  "$client" --no-defaults --protocol=TCP -h127.0.0.1 "-P$port" "-u$user" "${tls_args[@]}" --batch --skip-column-names "$@"
}
[[ "$(MYSQL_PWD="$writer_password" fixture_sql transfer_writer -e 'SELECT COUNT(*) FROM cmp_target.transfer_rows')" == 6 ]]
[[ "$(MYSQL_PWD="$reader_password" fixture_sql transfer_reader -e 'SELECT COUNT(*) FROM cmp_source.transfer_rows')" == 6 ]]
if [[ "$flavor" == mysql ]] && MYSQL_PWD="$writer_password" fixture_sql transfer_writer -e 'SELECT * FROM cmp_hidden_fk.child' >/dev/null 2>&1; then
  echo 'Fixture writer unexpectedly reads the hidden child table.' >&2
  exit 1
fi
if MYSQL_PWD="$reader_password" fixture_sql transfer_reader -e 'INSERT INTO cmp_source.transfer_rows (tenant_id,row_id,label,amount) VALUES (9,9,"fixture",0)' >/dev/null 2>&1; then
  echo 'Fixture reader unexpectedly has INSERT privilege.' >&2
  exit 1
fi

export CODEYARD_CONFIG_DIR="$fixture_root/config"
mkdir "$CODEYARD_CONFIG_DIR"
export CODEYARD_TEST_COMPARISON_ENGINE=mysql
export CODEYARD_TEST_COMPARISON_FLAVOR="$flavor"
export CODEYARD_TEST_COMPARISON_SOURCE="transfer_reader@127.0.0.1:$port cmp_source"
export CODEYARD_TEST_COMPARISON_SOURCE_CA="$ca"
export CODEYARD_TEST_COMPARISON_SOURCE_PASSWORD="$reader_password"
export CODEYARD_TEST_COMPARISON_TARGET="transfer_writer@127.0.0.1:$port cmp_target"
export CODEYARD_TEST_COMPARISON_TARGET_CA="$ca"
export CODEYARD_TEST_COMPARISON_TARGET_PASSWORD="$writer_password"
export CODEYARD_TEST_COMPARISON_TRANSFER_RELATION=transfer_rows
export CODEYARD_TEST_COMPARISON_TRANSFER_MUTATE="$scripts/test-native-mysql-transfer.sh"
export CODEYARD_TEST_COMPARISON_TRANSFER_TARGET_STALE=transfer_target_stale
unset CODEYARD_TEST_COMPARISON_TRANSFER_DELETE
if [[ "$flavor" == mysql ]]; then
  export CODEYARD_TEST_COMPARISON_TRANSFER_DELETE=1
  export CODEYARD_TEST_COMPARISON_TRANSFER_SOURCE_STALE=transfer_source_stale
  export CODEYARD_TEST_COMPARISON_TRANSFER_DELETE_CASCADE=transfer_delete_cascade
fi
export CODEYARD_REQUIRE_TOOLS=native-data-transfer-fixture,codeyard-database-driver

"$2" --exact "$test_name" --nocapture

# Query the disposable server independently of the app and companion.
actual="$(root_sql <<'SQL'
SELECT CONCAT(
  (SELECT COUNT(*) FROM cmp_target.transfer_rows WHERE tenant_id=2 AND row_id=1 AND label='source only'), ',',
  (SELECT COUNT(*) FROM cmp_target.transfer_rows WHERE tenant_id=1 AND row_id=3 AND RIGHT(label,11)='source tail'), ',',
  (SELECT COUNT(*) FROM cmp_target.transfer_rows WHERE tenant_id=2 AND row_id=2), ',',
  (SELECT COUNT(*) FROM cmp_target.transfer_rows WHERE tenant_id=1 AND row_id=1 AND HEX(payload)='FF' AND amount=1234567890123456789012345.12345678901234567890)
);
SQL
)"
if [[ "$flavor" == mariadb ]]; then
  stale="$(root_sql <<'SQL'
SELECT CONCAT(
  (SELECT COUNT(*) FROM cmp_target.transfer_target_stale WHERE tenant_id=2 AND row_id=1), ',',
  (SELECT COUNT(*) FROM cmp_target.transfer_target_stale WHERE tenant_id=1 AND row_id=3 AND label='raced target'), ',',
  (SELECT COUNT(*) FROM cmp_target.transfer_target_stale WHERE tenant_id=2 AND row_id=2 AND label='target only')
);
SQL
)"
  if [[ "$actual" != 1,1,1,1 || "$stale" != 0,1,1 ]]; then
    printf 'Independent SQL verification failed. Fixture counts:\n%s\n%s\n' "$actual" "$stale" >&2
    exit 1
  fi
  printf '%s: independent SQL confirmed inserts and updates, target-only row retention and stale update rollback.\n' "$flavor"
  exit
fi
rejected="$(root_sql <<'SQL'
SELECT CONCAT(
  (SELECT COUNT(*) FROM cmp_source.transfer_source_stale WHERE tenant_id=2 AND row_id=2), ',',
  (SELECT COUNT(*) FROM cmp_target.transfer_source_stale WHERE tenant_id=2 AND row_id=1), ',',
  (SELECT COUNT(*) FROM cmp_target.transfer_source_stale WHERE tenant_id=2 AND row_id=2)
);
SELECT CONCAT(
  (SELECT COUNT(*) FROM cmp_target.transfer_target_stale WHERE tenant_id=2 AND row_id=1), ',',
  (SELECT COUNT(*) FROM cmp_target.transfer_target_stale WHERE tenant_id=2 AND row_id=2 AND label='independent drift')
);
SELECT CONCAT(
  (SELECT COUNT(*) FROM cmp_target.transfer_delete_cascade WHERE tenant_id=2 AND row_id=1), ',',
  (SELECT COUNT(*) FROM cmp_target.transfer_delete_cascade WHERE tenant_id=2 AND row_id=2), ',',
  (SELECT COUNT(*) FROM cmp_hidden_fk.child WHERE parent_tenant=2 AND parent_row=2), ',',
  (SELECT COUNT(*) FROM information_schema.REFERENTIAL_CONSTRAINTS
    WHERE CONSTRAINT_SCHEMA='cmp_hidden_fk' AND CONSTRAINT_NAME='delete_cascade' AND DELETE_RULE='CASCADE')
);
SQL
)"
if [[ "$actual" != 1,1,0,1 || "$rejected" != $'1,0,1\n0,1\n0,1,1,1' ]]; then
  printf 'Independent SQL verification failed. Fixture counts:\n%s\n%s\n' "$actual" "$rejected" >&2
  exit 1
fi
printf '%s: independent SQL confirmed mixed commit, stale rollbacks and hidden foreign-key preservation.\n' "$flavor"
