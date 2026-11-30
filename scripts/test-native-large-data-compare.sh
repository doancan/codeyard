#!/usr/bin/env bash
# Usage: scripts/test-native-large-data-compare.sh [--unsigned-keys|--uint64-keys|--uuid-keys] [MODE] [postgres|mysql|mariadb] APP_TEST_BINARY
# Modes: --write, --recover-{applied,pending}, --multi-{run,applied,pending,mixed,continue,source-drift,schema-drift}.
# Exercises paged data comparison on two disposable TLS databases.
set -euo pipefail
umask 077

scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
if [[ "${1:-}" != --fixture ]]; then
  key_mode=signed
  case "${1:-}" in
    --unsigned-keys) key_mode=unsigned; shift ;;
    --uint64-keys) key_mode=uint64; shift ;;
    --uuid-keys) key_mode=uuid; shift ;;
  esac
  mode=read
  case "${1:-}" in
    --write|--recover-applied|--recover-pending|--multi-run|--multi-applied|--multi-pending|--multi-mixed|--multi-continue|--multi-source-drift|--multi-schema-drift)
      mode="${1#--}"
      shift
      ;;
  esac
  engine=postgres
  if [[ $# == 2 ]]; then
    engine="$1"
    shift
  fi
  if [[ $# != 1 || ! -f "$1" || ! -x "$1" ]]; then
    echo "usage: $0 [--unsigned-keys|--uint64-keys|--uuid-keys] [MODE] [postgres|mysql|mariadb] APP_TEST_BINARY" >&2
    exit 2
  fi
  case "$engine" in
    postgres) fixture=(bash "$scripts/test-native-postgres-recovery.sh") ;;
    mysql|mariadb) fixture=(bash "$scripts/test-native-mysql-recovery.sh" "$engine") ;;
    *) echo 'Choose postgres, mysql or mariadb.' >&2; exit 2 ;;
  esac
  if [[ "$key_mode" == unsigned && "$engine" == postgres ]]; then
    echo '--unsigned-keys requires mysql or mariadb.' >&2
    exit 2
  fi
  if [[ "$key_mode" == uint64 && "$engine" == postgres ]]; then
    echo '--uint64-keys requires mysql or mariadb.' >&2
    exit 2
  fi
  if [[ "$key_mode" == uuid && "$engine" != postgres ]]; then
    echo '--uuid-keys requires PostgreSQL.' >&2
    exit 2
  fi
  binary="$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")"
  test_name="$("$binary" --list | awk '$1 ~ /::native_workspace_compares_large_table_pages_across_saved_endpoints:$/ && $2 == "test" { sub(/:$/, "", $1); print $1 }')"
  if [[ -z "$test_name" || "$test_name" == *$'\n'* ]]; then
    echo "Expected one native large data comparison test. Rebuild the app tests from this checkout." >&2
    exit 1
  fi
  exec "${fixture[@]}" bash "$scripts/test-native-large-data-compare.sh" --fixture "$engine" "$mode" "$binary" "$test_name" "$key_mode"
fi

engine="$2"
mode="$3"
key_mode=${6:-signed}
tie_type=INT
tie_key=0
uuid_low=00000000-0000-0000-0000-000000000000
uuid_high=ffffffff-ffff-ffff-ffff-ffffffffffff
uint64_first=9223372036854775808
uint64_penultimate=18446744073709551614
uint64_last=18446744073709551615
case "$key_mode" in
  signed) ;;
  unsigned)
    [[ "$engine" == mysql || "$engine" == mariadb ]]
    tie_type='INT UNSIGNED'
    tie_key=4294967295
    ;;
  uint64)
    [[ "$engine" == mysql || "$engine" == mariadb ]]
    tie_type='BIGINT UNSIGNED'
    tie_key="$uint64_last"
    ;;
  uuid)
    [[ "$engine" == postgres ]]
    tie_type=UUID
    tie_key="'fedcba98-7654-3210-89ab-cdef01234567'::uuid"
    ;;
  *) exit 2 ;;
esac
case "$mode" in
  read)
    absent_rows='id = 3'
    changed_rows='id = 5'
    ;;
  write|recover-applied|recover-pending)
    absent_rows='id = 10001'
    changed_rows='id = 10002'
    ;;
  multi-run|multi-applied|multi-pending|multi-mixed|multi-continue|multi-source-drift|multi-schema-drift)
    absent_rows='id BETWEEN 9952 AND 10003 AND MOD(id,2)=1'
    changed_rows='id BETWEEN 9952 AND 10003 AND MOD(id,2)=0'
    ;;
  *) exit 2 ;;
esac
case "$engine" in
  postgres)
    socket="$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOCKET"
    port="$CODEYARD_TEST_NATIVE_PG_RECOVERY_PORT"
    [[ "$port" =~ ^[0-9]+$ && "$socket" == /*/cydbr.???????? && -S "$socket/.s.PGSQL.$port" && "$CODEYARD_STATE_DIR" == "$socket/state" ]]
    admin() {
      local side="$1"
      shift
      env -i LC_ALL=C "$CODEYARD_TEST_NATIVE_PG_RECOVERY_BIN/psql" -h "$socket" -p "$port" -U recovery_fixture_admin \
        -d "recovery_$side" -XqAt -v ON_ERROR_STOP=1 "$@"
    }
    fixture_id=n
    fixture_tie="$tie_key"
    if [[ "$key_mode" == uuid ]]; then
      # Two rows share a negative first key and differ across the full UUID range.
      fixture_id='CASE WHEN n<=2 THEN -1 ELSE n END'
      fixture_tie="CASE n WHEN 1 THEN '$uuid_low'::uuid WHEN 2 THEN '$uuid_high'::uuid ELSE $tie_key END"
    fi
    for side in source target; do
      admin "$side" <<SQL
CREATE TABLE public.large_rows (id BIGINT NOT NULL, tie $tie_type NOT NULL, label TEXT, PRIMARY KEY(id,tie));
INSERT INTO public.large_rows (id,tie,label)
SELECT $fixture_id, $fixture_tie, 'row ' || ($fixture_id) FROM generate_series(1,10003) n;
SQL
    done
    admin source -c 'GRANT SELECT ON public.large_rows TO recovery_reader'
    admin target <<SQL
ALTER TABLE public.large_rows OWNER TO recovery_writer;
DELETE FROM public.large_rows WHERE $absent_rows AND tie=$tie_key;
UPDATE public.large_rows SET label=CONCAT('changed ',id) WHERE $changed_rows AND tie=$tie_key;
INSERT INTO public.large_rows VALUES (10004,$tie_key,'target only 10004');
SQL
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_SOURCE="$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOURCE"
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_TARGET="$CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET"
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_SOURCE_PASSWORD="$CODEYARD_TEST_NATIVE_PG_RECOVERY_SOURCE_PASSWORD"
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_TARGET_PASSWORD="$CODEYARD_TEST_NATIVE_PG_RECOVERY_TARGET_PASSWORD"
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_CA="$CODEYARD_TEST_NATIVE_PG_RECOVERY_CA"
    ;;
  mysql|mariadb)
    socket="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_SOCKET"
    [[ "$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_FLAVOR" == "$engine" ]]
    [[ "$socket" == /*/cydbrm.????????/mysql.sock && -S "$socket" && "$CODEYARD_STATE_DIR" == "${socket%/mysql.sock}/state" ]]
    client="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_BIN/$engine"
    admin() (
      unset MYSQL_PWD
      if [[ -n "${CODEYARD_TEST_MYSQL_DYLIB_PATH:-}" ]]; then
        export DYLD_LIBRARY_PATH="$CODEYARD_TEST_MYSQL_DYLIB_PATH"
      fi
      "$client" --no-defaults --protocol=SOCKET "--socket=$socket" -uroot --batch --skip-column-names "$@"
    )
    port="$(admin -e 'SELECT @@port')"
    [[ "$port" =~ ^[0-9]+$ ]]
    openssl="$(command -v openssl)"
    source_password="$("$openssl" rand -hex 24)"
    target_password="$("$openssl" rand -hex 24)"
    digits='(SELECT 0 AS n UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL SELECT 8 UNION ALL SELECT 9)'
    fixture_id=n
    fixture_tie="CASE WHEN n=1 THEN 0 ELSE $tie_key END"
    if [[ "$key_mode" == uint64 ]]; then
      # Hold the first key component fixed across unsigned signed-boundary and adjacent maximum values.
      fixture_id='CASE WHEN n IN (1,2,4) THEN -1 ELSE n END'
      fixture_tie="CASE n WHEN 1 THEN $uint64_first WHEN 2 THEN $uint64_penultimate ELSE $tie_key END"
    fi
    admin <<SQL
CREATE DATABASE largesource CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
CREATE DATABASE largetarget CHARACTER SET utf8mb4 COLLATE utf8mb4_bin;
CREATE TABLE largesource.large_rows (id BIGINT NOT NULL, tie $tie_type NOT NULL, label TEXT, PRIMARY KEY(id,tie)) ENGINE=InnoDB;
CREATE TABLE largetarget.large_rows LIKE largesource.large_rows;
INSERT INTO largesource.large_rows (id,tie,label)
SELECT $fixture_id, $fixture_tie, CONCAT('row ', $fixture_id) FROM (
  SELECT a.n*1000 + b.n*100 + c.n*10 + d.n + 1 AS n
  FROM $digits a CROSS JOIN $digits b CROSS JOIN $digits c CROSS JOIN $digits d
) numbers;
INSERT INTO largesource.large_rows VALUES (10001,$tie_key,'row 10001'), (10002,$tie_key,'row 10002'), (10003,$tie_key,'row 10003');
INSERT INTO largetarget.large_rows SELECT * FROM largesource.large_rows;
DELETE FROM largetarget.large_rows WHERE $absent_rows AND tie=$tie_key;
UPDATE largetarget.large_rows SET label=CONCAT('changed ',id) WHERE $changed_rows AND tie=$tie_key;
INSERT INTO largetarget.large_rows VALUES (10004,$tie_key,'target only 10004');
CREATE USER 'large_source_reader'@'127.0.0.1' IDENTIFIED BY '$source_password' REQUIRE SSL;
CREATE USER 'large_target_reader'@'127.0.0.1' IDENTIFIED BY '$target_password' REQUIRE SSL;
GRANT SELECT ON largesource.large_rows TO 'large_source_reader'@'127.0.0.1';
GRANT SELECT ON largetarget.large_rows TO 'large_target_reader'@'127.0.0.1';
SQL
    if [[ "$mode" != read ]]; then
      admin -e "GRANT INSERT, UPDATE, TRIGGER ON largetarget.large_rows TO 'large_target_reader'@'127.0.0.1'"
    fi
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_SOURCE="large_source_reader@127.0.0.1:$port largesource"
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_TARGET="large_target_reader@127.0.0.1:$port largetarget"
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_SOURCE_PASSWORD="$source_password"
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_TARGET_PASSWORD="$target_password"
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_CA="$CODEYARD_TEST_NATIVE_MYSQL_RECOVERY_CA"
    ;;
  *) exit 2 ;;
esac

verify_write_fixture() {
  local status="$1" count=10004 forbidden='FALSE' changed_label='row 10002'
  local source_label="CONCAT('row ',id)" source_summary target_summary
  if [[ "$status" == pending || "$status" == mixed || "$status" == source-drift || "$status" == schema-drift ]]; then
    count=10003
    if [[ "$status" != mixed ]]; then
      changed_label='changed 10002'
    fi
    if [[ "$mode" == multi-* ]]; then
      forbidden='id = 10003'
    else
      forbidden='id = 10001'
    fi
  fi
  if [[ "$status" == source-drift ]]; then
    source_label="CASE WHEN id=10003 THEN 'external source drift' ELSE CONCAT('row ',id) END"
  fi
  if [[ "$status" == schema-drift ]]; then
    forbidden="$forbidden OR reconciliation_drift IS NOT NULL"
  fi
  local target_label="CASE WHEN id=10004 THEN 'target only 10004' WHEN id=10002 THEN '$changed_label' ELSE CONCAT('row ',id) END"
  if [[ "$engine" == postgres ]]; then
    local source_keys="id BETWEEN 1 AND 10003 AND tie=$tie_key"
    local target_keys="id BETWEEN 1 AND 10004 AND tie=$tie_key"
    if [[ "$key_mode" == uuid ]]; then
      local sentinels="(id=-1 AND tie IN ('$uuid_low'::uuid,'$uuid_high'::uuid))"
      source_keys="$sentinels OR (id BETWEEN 3 AND 10003 AND tie=$tie_key)"
      target_keys="$sentinels OR (id BETWEEN 3 AND 10004 AND tie=$tie_key)"
    fi
    source_summary="$(admin source -c "SELECT COUNT(*), COUNT(*) FILTER (WHERE NOT ($source_keys) OR label IS DISTINCT FROM $source_label) FROM public.large_rows")"
    target_summary="$(admin target -c "SELECT COUNT(*), COUNT(*) FILTER (WHERE NOT ($target_keys) OR $forbidden OR label IS DISTINCT FROM $target_label) FROM public.large_rows")"
    [[ "$source_summary" == '10003|0' && "$target_summary" == "$count|0" ]]
  else
    local source_keys="id BETWEEN 1 AND 10003 AND tie=CASE WHEN id=1 THEN 0 ELSE $tie_key END"
    local target_keys="id BETWEEN 1 AND 10004 AND tie=CASE WHEN id=1 THEN 0 ELSE $tie_key END"
    if [[ "$key_mode" == uint64 ]]; then
      local sentinels="(id=-1 AND tie IN ($uint64_first,$uint64_penultimate,$uint64_last))"
      source_keys="$sentinels OR (id BETWEEN 3 AND 10003 AND id<>4 AND tie=$tie_key)"
      target_keys="$sentinels OR (id BETWEEN 3 AND 10004 AND id<>4 AND tie=$tie_key)"
    fi
    source_summary="$(admin -e "SELECT COUNT(*), SUM(NOT ($source_keys) OR NOT (label <=> $source_label)) FROM largesource.large_rows")"
    target_summary="$(admin -e "SELECT COUNT(*), SUM(NOT ($target_keys) OR $forbidden OR NOT (label <=> $target_label)) FROM largetarget.large_rows")"
    [[ "$source_summary" == $'10003\t0' && "$target_summary" == "$count"$'\t0' ]]
  fi
}

apply_fixture_rows() {
  local insert_id="$1"
  if [[ "$engine" == postgres ]]; then
    admin target <<SQL
BEGIN;
INSERT INTO public.large_rows VALUES ($insert_id,$tie_key,'row $insert_id');
UPDATE public.large_rows SET label='row 10002' WHERE id=10002 AND tie=$tie_key;
COMMIT;
SQL
  else
    admin <<SQL
START TRANSACTION;
INSERT INTO largetarget.large_rows VALUES ($insert_id,$tie_key,'row $insert_id');
UPDATE largetarget.large_rows SET label='row 10002' WHERE id=10002 AND tie=$tie_key;
COMMIT;
SQL
  fi
}

export CODEYARD_CONFIG_DIR="$CODEYARD_STATE_DIR/config"
mkdir "$CODEYARD_CONFIG_DIR"
export CODEYARD_TEST_NATIVE_LARGE_COMPARE="$engine"
export CODEYARD_REQUIRE_TOOLS=native-large-data-compare-fixture,codeyard-database-driver
unset CODEYARD_TEST_NATIVE_LARGE_COMPARE_WRITE CODEYARD_TEST_NATIVE_LARGE_COMPARE_RECOVERY
unset CODEYARD_TEST_NATIVE_LARGE_COMPARE_MULTI CODEYARD_TEST_NATIVE_LARGE_COMPARE_MULTI_MODE
unset CODEYARD_TEST_NATIVE_LARGE_COMPARE_UNSIGNED_KEYS
unset CODEYARD_TEST_NATIVE_LARGE_COMPARE_UUID_KEYS
unset CODEYARD_TEST_NATIVE_LARGE_COMPARE_UINT64_KEYS
if [[ "$key_mode" == unsigned ]]; then
  export CODEYARD_TEST_NATIVE_LARGE_COMPARE_UNSIGNED_KEYS=1
fi
if [[ "$key_mode" == uuid ]]; then
  export CODEYARD_TEST_NATIVE_LARGE_COMPARE_UUID_KEYS=1
fi
if [[ "$key_mode" == uint64 ]]; then
  export CODEYARD_TEST_NATIVE_LARGE_COMPARE_UINT64_KEYS=1
fi
if [[ "$mode" != read ]]; then
  export CODEYARD_TEST_NATIVE_LARGE_COMPARE_WRITE=1
fi

case "$mode" in
  read) "$4" --exact "$5" --nocapture ;;
  write)
    "$4" --exact "$5" --nocapture
    verify_write_fixture applied
    echo "Verified $engine indexed insert and update, all original source data, and retained target-only row."
    ;;
  recover-applied|recover-pending)
    CODEYARD_TEST_NATIVE_LARGE_COMPARE_RECOVERY=prepare "$4" --exact "$5" --nocapture
    verify_write_fixture pending
    if [[ "$mode" == recover-applied ]]; then
      apply_fixture_rows 10001
      phase=verified
      expected=applied
    else
      phase=unverified
      expected=pending
    fi
    CODEYARD_TEST_NATIVE_LARGE_COMPARE_RECOVERY="$phase" "$4" --exact "$5" --nocapture
    verify_write_fixture "$expected"
    echo "Verified $engine $phase recovery phase and independent source and target row contents."
    ;;
  multi-run)
    CODEYARD_TEST_NATIVE_LARGE_COMPARE_MULTI=run "$4" --exact "$5" --nocapture
    verify_write_fixture applied
    echo "Verified $engine review and explicit start applied both groups and preserved independent source and target row contents."
    ;;
  multi-applied|multi-pending|multi-mixed|multi-continue|multi-source-drift|multi-schema-drift)
    strategy="${mode#multi-}"
    export CODEYARD_TEST_NATIVE_LARGE_COMPARE_MULTI_MODE="$strategy"
    CODEYARD_TEST_NATIVE_LARGE_COMPARE_MULTI=prepare "$4" --exact "$5" --nocapture
    verify_write_fixture pending
    case "$strategy" in
      applied)
        apply_fixture_rows 10003
        expected=applied
        ;;
      continue) expected=applied ;;
      pending) expected=pending ;;
      mixed)
        if [[ "$engine" == postgres ]]; then
          admin target -c "UPDATE public.large_rows SET label='row 10002' WHERE id=10002 AND tie=$tie_key"
        else
          admin -e "UPDATE largetarget.large_rows SET label='row 10002' WHERE id=10002 AND tie=$tie_key"
        fi
        expected=mixed
        ;;
      source-drift)
        if [[ "$engine" == postgres ]]; then
          admin source -c "UPDATE public.large_rows SET label='external source drift' WHERE id=10003 AND tie=$tie_key"
        else
          admin -e "UPDATE largesource.large_rows SET label='external source drift' WHERE id=10003 AND tie=$tie_key"
        fi
        expected=source-drift
        ;;
      schema-drift)
        if [[ "$engine" == postgres ]]; then
          admin target -c "ALTER TABLE public.large_rows ADD COLUMN reconciliation_drift INT NULL"
        else
          admin -e "ALTER TABLE largetarget.large_rows ADD COLUMN reconciliation_drift INT NULL"
        fi
        expected=schema-drift
        ;;
    esac
    CODEYARD_TEST_NATIVE_LARGE_COMPARE_MULTI="resume-$strategy" "$4" --exact "$5" --nocapture
    verify_write_fixture "$expected"
    echo "Verified $engine multi-group $strategy recovery, checkpoint, and independent source and target row contents."
    ;;
esac
