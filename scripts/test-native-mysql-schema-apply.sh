#!/usr/bin/env bash
# Usage: scripts/test-native-mysql-schema-apply.sh [--multi | --multi-table] {mysql|mariadb} [fixture command ...]
# Without a command, runs the Go live reviewed schema apply regression under race detection.
# Set CODEYARD_TEST_MYSQL_BIN and, for relocated tools, CODEYARD_TEST_MYSQL_DYLIB_PATH.
set -euo pipefail
umask 077

scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
scenario=single
case "${1:-}" in
  --multi) scenario=columns; shift ;;
  --multi-table) scenario=tables; shift ;;
esac
mode="${1:-}"
case "$mode" in
  mysql|mariadb)
    shift
    unset CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_MULTI CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_MULTI_TABLE
    [[ "$scenario" != columns ]] || export CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_MULTI=1
    if [[ "$scenario" == tables ]]; then
      if [[ $# == 0 ]]; then
        echo '--multi-table requires the Codeyard GPUI test command.' >&2
        exit 2
      fi
      export CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_MULTI_TABLE=1
    fi
    exec bash "$scripts/test-native-mysql-recovery.sh" "$mode" bash "$scripts/test-native-mysql-schema-apply.sh" --fixture "$@"
    ;;
  --fixture|--verify-pending|--verify-partial|--verify-applied|--stale-target|--repair-target)
    socket="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_SOCKET"
    flavor="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_FLAVOR"
    root="${socket%/mysql.sock}"
    [[ "$socket" == /*/cydbrm.????????/mysql.sock && -S "$socket" && "$CODEYARD_STATE_DIR" == "$root/state" ]]
    case "$flavor" in mysql|mariadb) ;; *) exit 2 ;; esac
    client="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_BIN/$flavor"
    if [[ -n "${CODEYARD_TEST_MYSQL_DYLIB_PATH:-}" ]]; then
      export DYLD_LIBRARY_PATH="$CODEYARD_TEST_MYSQL_DYLIB_PATH"
    fi
    admin() (
      unset MYSQL_PWD
      "$client" --no-defaults --protocol=SOCKET "--socket=$socket" -uroot --default-character-set=utf8mb4 --batch --skip-column-names "$@"
    )
    ;;
  *) echo "usage: $0 [--multi | --multi-table] {mysql|mariadb} [fixture command ...]" >&2; exit 2 ;;
esac

fixture_tables=(items)
stale_table=items
if [[ "${CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_MULTI_TABLE:-}" == 1 ]]; then
  fixture_tables=(a_items b_items c_items)
  stale_table=b_items
fi

rank_definition=
rank_null=
rank_column=
rank_value=
if [[ "${CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_MULTI:-}" == 1 ]]; then
  rank_definition=', rank_hint INT NULL'
  rank_null=',rank_hint IS NULL'
  rank_column=$'\nitems\trank_hint\t4\tint\tYES\t1'
  rank_value=$'\t1'
fi

case "$mode" in
  --verify-pending)
    columns="$(admin -e "SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='cmp_target' AND COLUMN_NAME IN ('tag','rank_hint','memo')")"
    [[ "$columns" == 0 ]]
    ;;
  --stale-target)
    admin -e "ALTER TABLE cmp_target.$stale_table ALTER COLUMN id SET DEFAULT -987"
    ;;
  --repair-target)
    admin -e "ALTER TABLE cmp_target.$stale_table ALTER COLUMN id DROP DEFAULT"
    ;;
  --verify-partial)
    [[ "${CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_MULTI_TABLE:-}" == 1 ]]
    columns="$(admin -e "SELECT TABLE_NAME,COLUMN_NAME,ORDINAL_POSITION,DATA_TYPE,IS_NULLABLE,COLUMN_DEFAULT IS NULL OR COLUMN_DEFAULT='NULL'
      FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='cmp_target' AND COLUMN_NAME IN ('tag','rank_hint','memo') ORDER BY TABLE_NAME,ORDINAL_POSITION")"
    [[ "$columns" == $'a_items\ttag\t3\tint\tYES\t1' ]]
    stale="$(admin -e "SELECT COLUMN_DEFAULT FROM information_schema.COLUMNS
      WHERE TABLE_SCHEMA='cmp_target' AND TABLE_NAME='b_items' AND COLUMN_NAME='id'")"
    [[ "$stale" == -987 ]]
    for table in "${fixture_tables[@]}"; do
      rows="$(admin -e "SELECT id,HEX(label) FROM cmp_target.$table ORDER BY id")"
      [[ "$rows" == $'1\t6B656570206D65\n2\t7072657365727665206D65' ]]
    done
    echo "Verified $flavor partial application, both untouched tables and preserved rows."
    ;;
  --verify-applied)
    columns="$(admin -e "SELECT TABLE_NAME,COLUMN_NAME,ORDINAL_POSITION,DATA_TYPE,IS_NULLABLE,COLUMN_DEFAULT IS NULL OR COLUMN_DEFAULT='NULL'
      FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='cmp_target' AND COLUMN_NAME IN ('tag','rank_hint','memo') ORDER BY TABLE_NAME,ORDINAL_POSITION")"
    expected_columns="$(printf '%s\ttag\t3\tint\tYES\t1\n' "${fixture_tables[@]}")$rank_column"
    if [[ "${CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_MULTI_TABLE:-}" == 1 ]]; then
      expected_columns=$'a_items\ttag\t3\tint\tYES\t1\nb_items\ttag\t3\tint\tYES\t1\nb_items\trank_hint\t4\tint\tYES\t1\nc_items\ttag\t3\tint\tYES\t1'
    fi
    [[ "$columns" == "$expected_columns" ]]
    for table in "${fixture_tables[@]}"; do
      table_rank_null="$rank_null"
      table_rank_value="$rank_value"
      if [[ "$table" == b_items ]]; then
        table_rank_null=',rank_hint IS NULL'
        table_rank_value=$'\t1'
      fi
      rows="$(admin -e "SELECT id,HEX(label),tag IS NULL$table_rank_null FROM cmp_target.$table ORDER BY id")"
      [[ "$rows" == $'1\t6B656570206D65\t1'"$table_rank_value"$'\n2\t7072657365727665206D65\t1'"$table_rank_value" ]]
      source="$(admin -e "SELECT id,HEX(label),tag IS NULL$table_rank_null FROM cmp_source.$table ORDER BY id")"
      [[ "$source" == $'1\t736F7572636520626173656C696E65\t1'"$table_rank_value" ]]
    done
    echo "Verified $flavor applied schema, prior rows, NULL values, unchanged source and excluded manual change."
    ;;
  --fixture)
    shift
    openssl="$(command -v openssl)"
    reader_password="$("$openssl" rand -hex 24)"
    writer_password="$("$openssl" rand -hex 24)"
    limited_password="$("$openssl" rand -hex 24)"
    admin <<SQL
CREATE DATABASE cmp_source CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
CREATE DATABASE cmp_target CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
CREATE TABLE cmp_source.manual_change (id INT PRIMARY KEY, memo INT DEFAULT (2+5)) ENGINE=InnoDB;
CREATE TABLE cmp_target.manual_change (id INT PRIMARY KEY) ENGINE=InnoDB;
CREATE USER 'migration_reader'@'127.0.0.1' IDENTIFIED BY '$reader_password' REQUIRE SSL;
CREATE USER 'migration_writer'@'127.0.0.1' IDENTIFIED BY '$writer_password' REQUIRE SSL;
CREATE USER 'migration_limited'@'127.0.0.1' IDENTIFIED BY '$limited_password' REQUIRE SSL;
GRANT SELECT ON cmp_source.* TO 'migration_reader'@'127.0.0.1';
GRANT TRIGGER ON cmp_source.manual_change TO 'migration_reader'@'127.0.0.1';
GRANT TRIGGER ON cmp_target.manual_change TO 'migration_writer'@'127.0.0.1';
GRANT SELECT, LOCK TABLES ON cmp_target.* TO 'migration_writer'@'127.0.0.1';
GRANT PROCESS ON *.* TO 'migration_writer'@'127.0.0.1';
GRANT TRIGGER ON cmp_target.manual_change TO 'migration_limited'@'127.0.0.1';
GRANT SELECT, LOCK TABLES ON cmp_target.* TO 'migration_limited'@'127.0.0.1';
SQL
    for table in "${fixture_tables[@]}"; do
      table_rank_definition="$rank_definition"
      [[ "$table" != b_items ]] || table_rank_definition=', rank_hint INT NULL'
      admin <<SQL
CREATE TABLE cmp_source.$table (id INT PRIMARY KEY, label TEXT NOT NULL, tag INT NULL$table_rank_definition) ENGINE=InnoDB;
CREATE TABLE cmp_target.$table (id INT PRIMARY KEY, label TEXT NOT NULL) ENGINE=InnoDB;
INSERT INTO cmp_source.$table (id,label) VALUES (1,'source baseline');
INSERT INTO cmp_target.$table (id,label) VALUES (1,'keep me'),(2,'preserve me');
GRANT TRIGGER ON cmp_source.$table TO 'migration_reader'@'127.0.0.1';
GRANT TRIGGER, ALTER, CREATE, INSERT ON cmp_target.$table TO 'migration_writer'@'127.0.0.1';
GRANT TRIGGER, ALTER, CREATE, INSERT ON cmp_target.$table TO 'migration_limited'@'127.0.0.1';
SQL
    done
    port="$(admin -e 'SELECT @@port')"
    [[ "$port" =~ ^[0-9]+$ ]]
    export CODEYARD_CONFIG_DIR="$CODEYARD_STATE_DIR/config"
    mkdir "$CODEYARD_CONFIG_DIR"
    export CODEYARD_DATABASE_POLICY="$CODEYARD_STATE_DIR/schema-apply-policy.json"
    printf '%s\n' '{"version":1,"allowed_write_environments":["staging"]}' > "$CODEYARD_DATABASE_POLICY"
    export CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_SOURCE="migration_reader@127.0.0.1:$port cmp_source"
    export CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_TARGET="migration_writer@127.0.0.1:$port cmp_target"
    export CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_SOURCE_PASSWORD="$reader_password"
    export CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_TARGET_PASSWORD="$writer_password"
    export CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_LIMITED_PASSWORD="$limited_password"
    export CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_CA="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_CA"
    export CODEYARD_TEST_NATIVE_MYSQL_SCHEMA_APPLY_SCRIPT="$scripts/test-native-mysql-schema-apply.sh"
    if [[ $# -gt 0 ]]; then
      "$@"
    else
      cd "$scripts/../extensions/database/driver"
      go test -mod=readonly -race -tags sqlite_dbstat -count=1 -json -run '^TestLiveNativeMySQLMigrationApply$' . | tee "$root/schema-apply.jsonl"
      python3 - "$root/schema-apply.jsonl" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as report:
    events = [json.loads(line) for line in report]
test_events = [event for event in events if event.get("Test", "").startswith("TestLiveNativeMySQLMigrationApply")]
if any(event["Action"] == "skip" for event in test_events) or not any(
        event["Action"] == "pass" and event["Test"] == "TestLiveNativeMySQLMigrationApply" for event in test_events):
    raise SystemExit("The required live native MySQL migration apply test did not pass.")
PY
    fi
    ;;
esac
