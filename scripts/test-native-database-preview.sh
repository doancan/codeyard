#!/usr/bin/env bash
# Exercise the same Database Manager workflow on a local SQLite file or a fresh TLS server.
set -euo pipefail
umask 077

# The document test visits a second browse page and follows a relationship
# back into the original tab. Its two relations belong to this disposable DB.
if [[ $# == 2 && "$1" == --postgres-document-tabs ]]; then
  socket="$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOCKET"
  port="$CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"
  [[ "$port" =~ ^[0-9]+$ && "$socket" == /*/cydbr.???????? && -S "$socket/.s.PGSQL.$port" && "$CODEYARD_STATE_DIR" == "$socket/state" ]]
  "$CODEYARD_TEST_NATIVE_PG_RECOVERY_BIN/psql" -Xq -v ON_ERROR_STOP=1 -h "$socket" -p "$port" -U recovery_fixture_admin -d recovery_target <<'SQL'
SET ROLE recovery_writer;
CREATE TABLE public.orders (id bigint PRIMARY KEY, group_name text, priority integer, weight integer, note text);
INSERT INTO public.orders SELECT i, 'bLuE', i % 5, i, '%_' FROM generate_series(1, 61) AS s(i);
CREATE TABLE public.invoices (id bigint PRIMARY KEY, order_id bigint REFERENCES public.orders);
SQL
  export CODEYARD_TEST_NATIVE_POSTGRES="$CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET"
  export CODEYARD_TEST_NATIVE_POSTGRES_PASSWORD="$CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET_PASSWORD"
  export CODEYARD_TEST_NATIVE_POSTGRES_CA="$CODEYARD_TEST_NATIVE_PG_RECOVERY_CA"
  export CODEYARD_TEST_NATIVE_POSTGRES_BROWSE_RELATION=public.orders
  export CODEYARD_REQUIRE_TOOLS=native-server-browse-fixture,codeyard-database-driver
  exec "$2" --exact workbench::database_glue::postgres::tests::native_server_document_tabs_preserve_live_browse_and_sql --nocapture
fi

if [[ $# == 1 && ( "$1" == --add-finder-fixture-object || "$1" == --wait-preview-query ) ]]; then
  case "$CODEYARD_TEST_DATABASE_PREVIEW" in
    postgres)
      socket="$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOCKET"
      port="$CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"
      [[ "$port" =~ ^[0-9]+$ && "$socket" == /*/cydbr.???????? && -S "$socket/.s.PGSQL.$port" && "$CODEYARD_STATE_DIR" == "$socket/state" ]]
      fixture_admin() {
        env -i LC_ALL=C "$CODEYARD_TEST_NATIVE_PG_RECOVERY_BIN/psql" -h "$socket" -p "$port" -U recovery_fixture_admin \
          -d recovery_source -XqAt -v ON_ERROR_STOP=1
      }
      if [[ "$1" == --add-finder-fixture-object ]]; then
        fixture_admin <<'SQL'
CREATE TABLE recovery_lab.finder_refreshed (value INTEGER NOT NULL);
INSERT INTO recovery_lab.finder_refreshed VALUES (47);
GRANT SELECT ON recovery_lab.finder_refreshed TO recovery_reader;
SQL
      else
        active_sql="SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE pid <> pg_backend_pid() AND datname = 'recovery_source' AND usename = 'recovery_reader' AND wait_event = 'PgSleep' AND query LIKE '%codeyard_preview_slow%')::integer;"
      fi
      ;;
    mysql|mariadb)
      socket="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_SOCKET"
      flavor="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_FLAVOR"
      [[ "$flavor" == "$CODEYARD_TEST_DATABASE_PREVIEW" && "$socket" == /*/cydbrm.????????/mysql.sock && -S "$socket" && "$CODEYARD_STATE_DIR" == "${socket%/mysql.sock}/state" ]]
      client="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_BIN/$flavor"
      unset MYSQL_PWD
      if [[ -n "${CODEYARD_TEST_MYSQL_DYLIB_PATH:-}" ]]; then
        export DYLD_LIBRARY_PATH="$CODEYARD_TEST_MYSQL_DYLIB_PATH"
      fi
      fixture_admin() {
        "$client" --no-defaults --protocol=SOCKET "--socket=$socket" -uroot --batch --skip-column-names
      }
      if [[ "$1" == --add-finder-fixture-object ]]; then
        fixture_admin <<'SQL'
CREATE TABLE recoverysource.finder_refreshed (value INTEGER NOT NULL);
INSERT INTO recoverysource.finder_refreshed VALUES (47);
SQL
      else
        active_sql="SELECT EXISTS (SELECT 1 FROM information_schema.processlist WHERE ID <> CONNECTION_ID() AND DB = 'recoverysource' AND USER = 'recovery_reader' AND COMMAND IN ('Query', 'Execute') AND INFO LIKE '%codeyard_preview_slow%');"
      fi
      ;;
    *) exit 2 ;;
  esac
  if [[ "$1" == --wait-preview-query ]]; then
    for ((attempt=0; attempt<60; attempt++)); do
      [[ "$(fixture_admin <<<"$active_sql")" != 1 ]] || exit 0
      sleep .05
    done
    echo 'The disposable server did not observe the preview SQL in flight.' >&2
    exit 1
  fi
  exit 0
fi

if [[ $# -ne 2 ]]; then
  echo "usage: $0 {sqlite|postgres|mysql|mariadb} APP_TEST_BINARY" >&2
  echo 'Build the app tests with cargo test --locked -p app --bin codeyard --features gpui/runtime_shaders --no-run.' >&2
  exit 2
fi
engine="$1"
binary="$(python3 - "$2" <<'PY'
from pathlib import Path
import sys

print(Path(sys.argv[1]).resolve(strict=True))
PY
)"
[[ -f "$binary" && -x "$binary" ]] || { echo 'The app test executable is missing.' >&2; exit 2; }
repo_root="$(cd "$(dirname "$0")/.." && pwd -P)"
case "$engine" in
  sqlite) test='workbench::database_glue::tests::preview::native_database_preview_sqlite_keyboard_smoke' ;;
  postgres|mysql|mariadb) test='workbench::database_glue::postgres::tests::native_database_preview_server_keyboard_smoke' ;;
  *) echo 'Choose sqlite, postgres, mysql or mariadb.' >&2; exit 2 ;;
esac
require_test() {
  local name="$1" listed
  listed="$("$binary" --list --exact "$name")"
  if ! grep -Fqx "$name: test" <<< "$listed"; then
    echo "The app test executable is missing $name. Rebuild it from this checkout." >&2
    exit 1
  fi
}
require_test "$test"
command=("$binary" --exact "$test" --nocapture)
export CODEYARD_TEST_DATABASE_PREVIEW="$engine"
export CODEYARD_REQUIRE_TOOLS=native-database-preview-fixture,codeyard-database-driver
case "$engine" in
  sqlite)
    check_test='workbench::database_glue::sql_check::tests::native_sqlite_checks_selected_sql_without_running_it'
    require_test "$check_test"
    scope_test='workbench::database_glue::tests::native_database_object_finder_follows_sqlite_schema_refresh_and_connection'
    cancel_test='workbench::database_glue::tests::native_sqlite_cancellation_retains_result_and_drafts_belong_to_their_file'
    script_test='workbench::database_glue::tests::native_sqlite_runs_read_only_scripts_and_keeps_independent_results'
    script_parameters_test='workbench::database_glue::tests::native_sqlite_script_binds_one_form_and_reprompts_for_the_exported_statement'
    empty_test='workbench::database_glue::tests::native_sqlite_empty_sql_result_keeps_columns_export_and_grid'
    parameters_test='workbench::database_glue::tests::native_sqlite_binds_parameters_to_the_selected_document_and_file'
    typed_test='workbench::database_glue::tests::native_sqlite_binds_typed_parameters_for_run_and_export'
    require_test "$typed_test"
    require_test "$parameters_test"
    require_test "$scope_test"
    require_test "$cancel_test"
    require_test "$script_test"
    require_test "$script_parameters_test"
    require_test "$empty_test"
    scratch="$(mktemp -d "${TMPDIR:-/tmp}/codeyard-preview.XXXXXXXX")"
    trap 'rm -rf -- "$scratch"' EXIT
    export CODEYARD_STATE_DIR="$scratch/state"
    export CODEYARD_CONFIG_DIR="$scratch/config"
    mkdir "$CODEYARD_STATE_DIR" "$CODEYARD_CONFIG_DIR"
    "${command[@]}"
    "$binary" --exact "$scope_test" --nocapture
    "$binary" --exact "$cancel_test" --nocapture
    "$binary" --exact "$script_test" --nocapture
    "$binary" --exact "$script_parameters_test" --nocapture
    "$binary" --exact "$empty_test" --nocapture
    "$binary" --exact "$parameters_test" --nocapture
    "$binary" --exact "$typed_test" --nocapture
    "$binary" --exact "$check_test" --nocapture
    ;;
  postgres|mysql|mariadb)
    cancel_test='workbench::database_glue::postgres::tests::native_server_sql_cancellation_retains_result_and_drafts_belong_to_saved_profiles'
    require_test "$cancel_test"
    export CODEYARD_TEST_DATABASE_PREVIEW_MUTATE="$repo_root/scripts/test-native-database-preview.sh"
    if [[ "$engine" == postgres ]]; then
      check_test='workbench::database_glue::postgres::tests::native_postgres_checks_selected_sql_without_running_it'
      require_test "$check_test"
      require_test 'workbench::database_glue::postgres::tests::native_server_document_tabs_preserve_live_browse_and_sql'
      exec bash "$repo_root/scripts/test-native-postgres-recovery.sh" bash -eu -c '
        "$1" --exact "$2" --nocapture
        "$1" --exact "$3" --nocapture
        "$1" --exact "$4" --nocapture
        exec bash "$5" --postgres-document-tabs "$1"
      ' _ "$binary" "$test" "$cancel_test" "$check_test" "$repo_root/scripts/test-native-database-preview.sh"
    else
      fixture=(bash "$repo_root/scripts/test-native-mysql-recovery.sh" "$engine")
    fi
    exec "${fixture[@]}" bash -c '"$1" --exact "$2" --nocapture && "$1" --exact "$3" --nocapture' _ "$binary" "$test" "$cancel_test"
    ;;
esac
