#!/usr/bin/env bash
# Run the Database Manager table-transfer flow with a fresh TLS PostgreSQL target.
set -euo pipefail

if [[ $# != 1 || ! -x "$1" ]]; then
  echo "usage: $0 APP_TEST_BINARY" >&2
  exit 2
fi
binary="$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")"
test_name='workbench::database_glue::postgres::remote_import::tests::native_workspace_transfers_sqlite_table_to_postgres_and_detects_existing_copy'
draft_test='workbench::database_glue::schema_view::tests::sqlite_structure_view_copies_definition_and_preserves_table_results'
for name in "$test_name" "$draft_test"; do
  if ! "$binary" --exact "$name" --list | grep -Fx "$name: test" >/dev/null; then
    echo "The app test executable is missing $name." >&2
    exit 1
  fi
done
fixture="$(cd "$(dirname "$0")" && pwd -P)/test-native-postgres-recovery.sh"
exec bash "$fixture" bash -eu -o pipefail -c '
  "$CODEYARD_TEST_NATIVE_PG_RECOVERY_BIN/psql" -Xqw -v ON_ERROR_STOP=1 \
    -h "$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOCKET" -p "$CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT" \
    -U recovery_fixture_admin -d recovery_target \
    -c "SET ROLE recovery_writer; CREATE TABLE public.sqlite_transfer_target (id bigint PRIMARY KEY, name text, cost double precision, payload bytea)"
  export CODEYARD_CONFIG_DIR="$CODEYARD_TEST_NATIVE_PG_RECOVERY_ROOT/config"
  mkdir -p "$CODEYARD_CONFIG_DIR"
  export CODEYARD_TEST_SQLITE_TRANSFER_TARGET="$CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET"
  export CODEYARD_TEST_SQLITE_TRANSFER_PASSWORD="$CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET_PASSWORD"
  export CODEYARD_TEST_SQLITE_TRANSFER_CA="$CODEYARD_TEST_NATIVE_PG_RECOVERY_CA"
  export CODEYARD_REQUIRE_TOOLS=native-sqlite-postgres-transfer-fixture,codeyard-database-driver
  "$1" --exact "$3" --nocapture
  exec "$1" --exact "$2" --nocapture
' _ "$binary" "$test_name" "$draft_test"
