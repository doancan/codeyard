#!/usr/bin/env bash
# Usage: scripts/test-native-postgres-schema-apply.sh APP_TEST_BINARY
# Runs in a temporary TLS PostgreSQL cluster. Only the app may apply the migration.
set -euo pipefail
umask 077

scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
test_name=workbench::database_glue::postgres::schema_compare::schema_apply_tests::native_workspace_reviews_and_applies_supported_postgres_schema_changes
mode="${1:-}"
case "$mode" in
  --fixture|--verify-pending|--stale-target|--repair-target|--verify-applied)
    socket="$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOCKET"
    port="$CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"
    [[ "$port" =~ ^[0-9]+$ && "$socket" == /*/cydbr.???????? && -S "$socket/.s.PGSQL.$port" && "$CODEYARD_STATE_DIR" == "$socket/state" ]]
    admin() {
      local side="$1"
      shift
      env -i LC_ALL=C "$CODEYARD_TEST_NATIVE_PG_RECOVERY_BIN/psql" -h "$socket" -p "$port" -U recovery_fixture_admin \
        -d "recovery_$side" -XqAt -v ON_ERROR_STOP=1 "$@"
    }
    ;;
  *)
    if [[ $# != 1 || ! -f "$1" || ! -x "$1" ]]; then
      echo "usage: $0 APP_TEST_BINARY" >&2
      exit 2
    fi
    binary="$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")"
    tests="$("$binary" --list --exact "$test_name")"
    if ! grep -Fqx "$test_name: test" <<< "$tests"; then
      echo "The app test executable is missing $test_name. Rebuild it from this checkout." >&2
      exit 1
    fi
    exec bash "$scripts/test-native-postgres-recovery.sh" bash "$scripts/test-native-postgres-schema-apply.sh" --fixture "$binary"
    ;;
esac

case "$mode" in
  --fixture)
    admin source <<'SQL'
CREATE SCHEMA cmp_source;
CREATE TABLE cmp_source.items (id INTEGER PRIMARY KEY, label TEXT NOT NULL, tag INTEGER);
CREATE TABLE cmp_source.quota (id INTEGER PRIMARY KEY, stride SMALLINT NOT NULL DEFAULT -7);
CREATE TABLE cmp_source.manual_change (id INTEGER PRIMARY KEY, memo INTEGER DEFAULT (2+5));
INSERT INTO cmp_source.items (id,label) VALUES (1,'source baseline');
GRANT USAGE ON SCHEMA cmp_source TO recovery_reader;
GRANT SELECT ON ALL TABLES IN SCHEMA cmp_source TO recovery_reader;
SQL
    admin target <<'SQL'
CREATE SCHEMA cmp_target AUTHORIZATION recovery_writer;
SET ROLE recovery_writer;
CREATE TABLE cmp_target.items (id INTEGER PRIMARY KEY, label TEXT NOT NULL);
CREATE TABLE cmp_target.quota (id INTEGER PRIMARY KEY);
CREATE TABLE cmp_target.manual_change (id INTEGER PRIMARY KEY);
INSERT INTO cmp_target.items (id,label) VALUES (1,'keep me'), (2,'preserve me');
INSERT INTO cmp_target.quota (id) VALUES (1), (2);
SQL
    export CODEYARD_CONFIG_DIR="$CODEYARD_STATE_DIR/config"
    mkdir "$CODEYARD_CONFIG_DIR"
    export CODEYARD_DATABASE_POLICY="$CODEYARD_STATE_DIR/schema-apply-policy.json"
    printf '%s\n' '{"version":1,"allowed_write_environments":["staging"]}' > "$CODEYARD_DATABASE_POLICY"
    export CODEYARD_TEST_PG_SCHEMA_APPLY_FIXTURE="$scripts/test-native-postgres-schema-apply.sh"
    export CODEYARD_REQUIRE_TOOLS=native-postgres-schema-apply-fixture,codeyard-database-driver
    "$2" --exact "$test_name" --nocapture
    bash "$CODEYARD_TEST_PG_SCHEMA_APPLY_FIXTURE" --verify-applied
    ;;
  --verify-pending)
    pending="$(admin target -c "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema='cmp_target' AND column_name IN ('tag','stride','memo')")"
    [[ "$pending" == 0 ]]
    ;;
  --stale-target)
    admin target -c 'ALTER TABLE cmp_target.quota ALTER COLUMN id SET DEFAULT -987'
    ;;
  --repair-target)
    admin target -c 'ALTER TABLE cmp_target.quota ALTER COLUMN id DROP DEFAULT'
    ;;
  --verify-applied)
    columns="$(admin target -c "SELECT table_name,column_name,data_type,is_nullable FROM information_schema.columns WHERE table_schema='cmp_target' AND column_name IN ('tag','stride','memo') ORDER BY table_name,column_name")"
    [[ "$columns" == $'items|tag|integer|YES\nquota|stride|smallint|NO' ]]
    items="$(admin target -c "SELECT id,label,tag IS NULL FROM cmp_target.items ORDER BY id")"
    [[ "$items" == $'1|keep me|t\n2|preserve me|t' ]]
    quota="$(admin target -c 'SELECT id,stride FROM cmp_target.quota ORDER BY id')"
    [[ "$quota" == $'1|-7\n2|-7' ]]
    source="$(admin source -c 'SELECT id,label,tag IS NULL FROM cmp_source.items ORDER BY id')"
    [[ "$source" == '1|source baseline|t' ]]
    new_default="$(admin target -c 'BEGIN; INSERT INTO cmp_target.quota (id) VALUES (3) RETURNING stride; ROLLBACK;')"
    [[ "$new_default" == -7 ]]
    echo 'Verified applied PostgreSQL schema, prior rows, new-row default, and excluded manual change.'
    ;;
esac
