#!/usr/bin/env bash
# Usage: scripts/test-native-signed-defaults.sh {postgres|mysql|mariadb} APP_TEST_BINARY
# Starts a fresh TLS recovery fixture, applies only the exact expected clipboard
# SQL to its disposable target, and repeats the app's schema comparison.
set -euo pipefail
umask 077

scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
test_name=workbench::database_glue::postgres::schema_compare::tests::native_workspace_compares_two_saved_schema_endpoints
if [[ "${1:-}" != --fixture ]]; then
  if [[ $# != 2 || ! -f "$2" || ! -x "$2" ]]; then
    echo "usage: $0 {postgres|mysql|mariadb} APP_TEST_BINARY" >&2
    exit 2
  fi
  engine="$1"
  binary="$(cd "$(dirname "$2")" && pwd -P)/$(basename "$2")"
  tests="$("$binary" --list --exact "$test_name")"
  if ! grep -Fqx "$test_name: test" <<< "$tests"; then
    echo "The app test executable is missing $test_name. Rebuild it from this checkout." >&2
    exit 1
  fi
  case "$engine" in
    postgres) exec bash "$scripts/test-native-postgres-recovery.sh" bash "$scripts/test-native-signed-defaults.sh" --fixture "$engine" "$binary" ;;
    mysql|mariadb) exec bash "$scripts/test-native-mysql-recovery.sh" "$engine" bash "$scripts/test-native-signed-defaults.sh" --fixture "$engine" "$binary" ;;
    *) echo 'Choose postgres, mysql or mariadb.' >&2; exit 2 ;;
  esac
fi
engine="$2"
binary="$3"

if [[ "$engine" == postgres ]]; then
  socket="$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOCKET"
  port="$CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"
  [[ "$socket" == /*/cydbr.???????? && -S "$socket/.s.PGSQL.$port" && "$CODEYARD_STATE_DIR" == "$socket/state" ]]
  admin() {
    local side="$1"
    shift
    env -i LC_ALL=C "$CODEYARD_TEST_NATIVE_PG_RECOVERY_BIN/psql" -h "$socket" -p "$port" -U recovery_fixture_admin \
      -d "recovery_$side" -XqAt -v ON_ERROR_STOP=1 "$@"
  }
  ca="$CODEYARD_TEST_NATIVE_PG_RECOVERY_CA"
  source_role=recovery_reader
  target_role=recovery_writer
  source_address="$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOURCE"
  target_address="$CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET"
  source_password="$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOURCE_PASSWORD"
  target_password="$CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET_PASSWORD"
  select_grant=SELECT
  suffix=''
else
  socket="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_SOCKET"
  [[ "$socket" == /*/cydbrm.????????/mysql.sock && -S "$socket" && "$CODEYARD_STATE_DIR" == "${socket%/mysql.sock}/state" ]]
  if [[ "$engine" == mysql ]]; then
    client="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_BIN/mysql"
  else
    [[ "$engine" == mariadb && "$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_FLAVOR" == mariadb ]]
    client="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_BIN/mariadb"
  fi
  admin() (
    shift
    unset MYSQL_PWD
    if [[ -n "${CODEYARD_TEST_MYSQL_DYLIB_PATH:-}" ]]; then
      export DYLD_LIBRARY_PATH="$CODEYARD_TEST_MYSQL_DYLIB_PATH"
    fi
    "$client" --no-defaults --protocol=SOCKET "--socket=$socket" -uroot --batch --skip-column-names "$@"
  )
  ca="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_CA"
  source_role="'migration_source'@'127.0.0.1'"
  target_role="'migration_target'@'127.0.0.1'"
  openssl="$(command -v openssl)"
  source_password="$("$openssl" rand -hex 24)"
  target_password="$("$openssl" rand -hex 24)"
  admin target <<SQL
CREATE USER $source_role IDENTIFIED BY '$source_password' REQUIRE SSL;
CREATE USER $target_role IDENTIFIED BY '$target_password' REQUIRE SSL;
SQL
  port="$(admin target -e 'SELECT @@port')"
  [[ "$port" =~ ^[0-9]+$ ]]
  source_address="migration_source@127.0.0.1:$port cmp_source"
  target_address="migration_target@127.0.0.1:$port cmp_target"
  select_grant='SELECT, TRIGGER'
  suffix='ENGINE=InnoDB'
fi

for side in source target; do
  schema="cmp_$side"
  role="$target_role"
  baseline_label='VARCHAR(36)'
  nullable_columns=''
  required_columns=''
  expression=''
  unsigned=''
  if [[ "$side" == source ]]; then
    role="$source_role"
    baseline_label='VARCHAR(24)'
    nullable_columns=', tag INTEGER NULL, score INTEGER NULL'
    required_columns=', stride SMALLINT NOT NULL DEFAULT -7, units INTEGER NOT NULL DEFAULT 0, credit BIGINT NOT NULL DEFAULT -9223372036854775808'
    expression=', appended INTEGER NOT NULL DEFAULT (2 + 5)'
    unsigned=', appended BIGINT UNSIGNED NOT NULL DEFAULT 7'
  fi
  if [[ "$engine" == postgres ]]; then
    admin "$side" <<SQL
CREATE SCHEMA $schema;
GRANT USAGE ON SCHEMA $schema TO $role;
SQL
  else
    admin "$side" -e "CREATE DATABASE $schema CHARACTER SET utf8mb4"
  fi
  admin "$side" <<SQL
CREATE TABLE $schema.items (id INTEGER PRIMARY KEY, label $baseline_label) $suffix;
CREATE TABLE $schema.hidden_items (id INTEGER PRIMARY KEY) $suffix;
CREATE TABLE $schema.migration_safe (id INTEGER PRIMARY KEY$nullable_columns) $suffix;
CREATE TABLE $schema.migration_signed_defaults (id INTEGER PRIMARY KEY, label VARCHAR(24) NOT NULL$required_columns) $suffix;
CREATE TABLE $schema.migration_default_expr (id INTEGER PRIMARY KEY$expression) $suffix;
GRANT $select_grant ON $schema.items TO $role;
GRANT $select_grant ON $schema.migration_safe TO $role;
GRANT $select_grant ON $schema.migration_signed_defaults TO $role;
GRANT $select_grant ON $schema.migration_default_expr TO $role;
INSERT INTO $schema.migration_signed_defaults(id,label) VALUES (1,'original'),(2,'preserve');
SQL
  if [[ "$engine" != postgres ]]; then
    admin "$side" <<SQL
CREATE TABLE $schema.migration_unsigned (id INTEGER PRIMARY KEY$unsigned) $suffix;
GRANT $select_grant ON $schema.migration_unsigned TO $role;
SQL
  fi
done

export CODEYARD_CONFIG_DIR="$CODEYARD_STATE_DIR/config"
mkdir "$CODEYARD_CONFIG_DIR"
export CODEYARD_TEST_COMPARISON_ENGINE="$engine"
export CODEYARD_TEST_COMPARISON_SOURCE="$source_address"
export CODEYARD_TEST_COMPARISON_SOURCE_PASSWORD="$source_password"
export CODEYARD_TEST_COMPARISON_SOURCE_CA="$ca"
export CODEYARD_TEST_COMPARISON_SOURCE_SCHEMA=cmp_source
export CODEYARD_TEST_COMPARISON_TARGET="$target_address"
export CODEYARD_TEST_COMPARISON_TARGET_PASSWORD="$target_password"
export CODEYARD_TEST_COMPARISON_TARGET_CA="$ca"
export CODEYARD_TEST_COMPARISON_TARGET_SCHEMA=cmp_target
export CODEYARD_TEST_COMPARISON_MIGRATION_SAFE=migration_safe
export CODEYARD_TEST_COMPARISON_MIGRATION_SIGNED_DEFAULTS=1
unset CODEYARD_TEST_COMPARISON_MIGRATION_APPLIED CODEYARD_TEST_COMPARISON_MIGRATION_TYPED CODEYARD_TEST_COMPARISON_MIGRATION_INDEX
export CODEYARD_TEST_COMPARISON_MIGRATION_PREVIEW_PATH="$CODEYARD_STATE_DIR/migration-preview.sql"
export CODEYARD_REQUIRE_TOOLS=native-schema-comparison-fixture,codeyard-database-driver

"$binary" --exact "$test_name" --nocapture
preview="$CODEYARD_TEST_COMPARISON_MIGRATION_PREVIEW_PATH"
python3 - "$engine" "$preview" <<'PY'
from pathlib import Path
import sys

engine, path = sys.argv[1:]
postgres = engine == "postgres"
quote = '"' if postgres else "`"
prefix = "ALTER TABLE ONLY" if postgres else "ALTER TABLE"
def add(table, column, definition):
    return f"{prefix} {quote}cmp_target{quote}.{quote}{table}{quote} ADD COLUMN {quote}{column}{quote} {definition};"

nullable = "pg_catalog.int4" if postgres else "INT NULL DEFAULT NULL"
types = ("pg_catalog.int2", "pg_catalog.int4", "pg_catalog.int8") if postgres else ("SMALLINT", "INT", "BIGINT")
statements = [add("migration_safe", column, nullable) for column in ("tag", "score")]
for column, type_name, default in zip(("stride", "units", "credit"), types, (-7, 0, -9223372036854775808)):
    statements.append(add("migration_signed_defaults", column, f"{type_name} NOT NULL DEFAULT {default}"))

script = "\n".join(statements)
if postgres:
    script = f"BEGIN;\n\n{script}\n\nCOMMIT;"
with Path(path).open("rb") as saved:
    if saved.read(8193) != script.encode():
        raise SystemExit("Clipboard SQL differed from the disposable fixture's exact expected statements.")
PY

if [[ "$engine" == postgres ]]; then
  admin target -c 'ALTER TABLE cmp_target.migration_signed_defaults ADD COLUMN units INTEGER'
  if admin target -f "$preview" >"$CODEYARD_STATE_DIR/migration-conflict.log" 2>&1; then
    echo 'Expected the later duplicate-column statement to fail.' >&2
    exit 1
  fi
  grep -F 'column "units" of relation "migration_signed_defaults" already exists' "$CODEYARD_STATE_DIR/migration-conflict.log" >/dev/null
  absent="$(admin target -c "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema='cmp_target' AND column_name IN ('stride','tag')")"
  [[ "$absent" == 0 ]]
  admin target -c 'ALTER TABLE cmp_target.migration_signed_defaults DROP COLUMN units'
  admin target -f "$preview"
  int_name=integer
  separator='|'
else
  admin target <"$preview"
  int_name=int
  separator=$'\t'
fi

if [[ "$engine" == postgres ]]; then
  sql_flag=-c
else
  sql_flag=-e
fi
columns="$(admin target "$sql_flag" "SELECT column_name,data_type,is_nullable FROM information_schema.columns WHERE table_schema='cmp_target' AND table_name='migration_signed_defaults' AND ordinal_position>2 ORDER BY ordinal_position")"
expected_columns="$(printf 'stride%ssmallint%sNO\nunits%s%s%sNO\ncredit%sbigint%sNO\n' "$separator" "$separator" "$separator" "$int_name" "$separator" "$separator" "$separator")"
[[ "$columns" == "$expected_columns" ]]
admin target "$sql_flag" "INSERT INTO cmp_target.migration_signed_defaults(id,label) VALUES (3,'new row')"
rows="$(admin target "$sql_flag" 'SELECT id,label,stride,units,credit FROM cmp_target.migration_signed_defaults ORDER BY id')"
expected_rows="$(for row in '1 original' '2 preserve' '3 new row'; do
  printf '%s%s%s%s-7%s0%s-9223372036854775808\n' "${row%% *}" "$separator" "${row#* }" "$separator" "$separator" "$separator"
done)"
[[ "$rows" == "$expected_rows" ]]
printf '%s verified signed defaults on existing rows and a new insert.\n' "$engine"

unset CODEYARD_TEST_COMPARISON_MIGRATION_PREVIEW_PATH
CODEYARD_TEST_COMPARISON_MIGRATION_APPLIED=1 "$binary" --exact "$test_name" --nocapture
