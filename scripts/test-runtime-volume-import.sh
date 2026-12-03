#!/usr/bin/env bash
set -euo pipefail
bundle=${1:?usage: test-runtime-volume-import.sh BUNDLE [DOCKER_CONTEXT]}
context=${2:-}
private_source=false
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/destination" DOCKER_HOST="unix://$tmp/destination/docker.sock"
unset DOCKER_CONTEXT
engine="$bundle/codeyard-runtime-engine"
launcher="$bundle/codeyard-runtime"
source_volume="cy-volume-$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
peer() { docker --context "$context" "$@"; }
cleanup() {
    peer volume rm "$source_volume" >/dev/null 2>&1 || true
    "$engine" shutdown >/dev/null 2>&1 || true
    if "$private_source"; then
        CODEYARD_RUNTIME_STORE="$tmp/source" "$engine" shutdown >/dev/null 2>&1 || true
    fi
    rm -rf "$tmp"
}
if [[ -z "$context" ]]; then
    private_source=true
    context=transfer-test
    export DOCKER_CONFIG="$tmp/client"
    CODEYARD_RUNTIME_STORE="$tmp/source" "$engine" start
    docker context create "$context" --docker "host=unix://$tmp/source/docker.sock" >/dev/null
fi
trap cleanup EXIT
peer volume create --label role=migration "$source_volume" >/dev/null
if [[ ${CODEYARD_TEST_LARGE_VOLUME:-0} == 1 ]]; then
    if "$private_source"; then
        "$launcher" prepare-root-template "$tmp/source/volumes/$source_volume" 3221225472
    fi
    peer run --rm --network none -v "$source_volume:/data" alpine:3.22.8 sh -ec '
        truncate -s 2147549184 /data/large
        printf start | dd of=/data/large conv=notrunc 2>/dev/null
        printf tail | dd of=/data/large bs=1 seek=2147549180 conv=notrunc 2>/dev/null'
    digest=$(peer run --rm --network none -v "$source_volume:/data:ro" alpine:3.22.8 sha256sum /data/large)
fi
db=$(python3 - "$tmp/source.db" <<'PYDB'
import base64, pathlib, sqlite3, sys
with sqlite3.connect(sys.argv[1]) as conn:
    conn.execute("create table jobs(id integer primary key, status text)")
    conn.executemany("insert into jobs values(?, ?)", [(1, "ready"), (2, "done")])
print(base64.b64encode(pathlib.Path(sys.argv[1]).read_bytes()).decode())
PYDB
)
peer run --rm --network none -v "$source_volume:/data" alpine:3.22.8 sh -ec '
    cd /data; mkdir -p .nested/empty; printf "\000fixture\377" >.nested/value
    chmod 640 .nested/value; chown 1234:2345 .nested/value
    ln .nested/value hard; ln -s .nested/value soft
    printf %s "$1" | base64 -d >catalog.db' sh "$db"
"$launcher" import-volume "$context" "$source_volume" restored
if [[ ${CODEYARD_TEST_LARGE_VOLUME:-0} == 1 ]]; then
    test "$("$engine" run --network none -v restored:/data:ro alpine sha256sum /data/large)" = "$digest"
    echo "File exceeding 2 GiB verified by SHA-256"
fi
test "$(docker volume inspect --format '{{index .Labels "role"}}' restored)" = migration
"$engine" run --network none -v restored:/data alpine sh -ec '
    cd /data; test -d .nested/empty; test "$(readlink soft)" = .nested/value
    test "$(stat -L -c "%a %u %g" soft)" = "640 1234 2345"
    test "$(stat -c %i hard)" = "$(stat -c %i .nested/value)"
    printf "\000fixture\377" | cmp - soft
    echo existing >guard'
"$engine" run --network none -v restored:/data:ro alpine cat /data/catalog.db > "$tmp/restored.db"
python3 - "$tmp/restored.db" <<'PYDB'
import sqlite3, sys
with sqlite3.connect(sys.argv[1]) as conn:
    assert conn.execute("pragma integrity_check").fetchone() == ("ok",)
    assert conn.execute("select * from jobs order by id").fetchall() == [(1, "ready"), (2, "done")]
PYDB
if "$launcher" import-volume "$context" "$source_volume" restored; then exit 1; fi
test "$("$engine" run --network none -v restored:/data:ro alpine cat /data/guard)" = existing
if "$launcher" import-volume "$context" "${source_volume}-missing" absent; then exit 1; fi
if docker volume inspect absent >/dev/null 2>&1; then exit 1; fi
peer run --rm --network none -v "$source_volume:/data:ro" alpine:3.22.8 sh -ec 'test ! -e /data/guard'
echo "Volume contents, metadata, links, labels and destination conflicts verified"
