#!/usr/bin/env bash
set -euo pipefail
launcher=${1:?usage: test-runtime-volume-subpath.sh LAUNCHER [SOURCE_CONTEXT]}
engine="$(dirname "$launcher")/codeyard-runtime-engine"
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/dest" DOCKER_HOST="unix://$stage/dest/docker.sock"
unset DOCKER_CONTEXT
peer=${2:-source}
src=(docker --context "$peer")
vol="cy-import-$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
id=
cleanup() {
    if [[ -n $id ]]; then "${src[@]}" rm -f "$id" >/dev/null 2>&1 || true; fi
    "${src[@]}" volume rm "$vol" >/dev/null 2>&1 || true
    if [[ -d $stage/source ]]; then CODEYARD_RUNTIME_STORE="$stage/source" "$engine" shutdown >/dev/null 2>&1 || true; fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$stage"
}
trap cleanup EXIT
if [[ $# == 1 ]]; then
    export DOCKER_CONFIG="$stage/docker"
    CODEYARD_RUNTIME_STORE="$stage/source" "$engine" start
    docker context create "$peer" --docker "host=unix://$stage/source/docker.sock" >/dev/null
fi
"${src[@]}" volume create --label purpose=transfer "$vol" >/dev/null

"${src[@]}" run --rm --network none --label io.codeyard.runtime=shared -v "$vol:/data" alpine:3.22.8 sh -ec '
    mkdir -p "/data/work tree/active" /data/other
    echo chosen >"/data/work tree/active/value"
    echo sibling >/data/other/marker'
mounts=(--mount "type=volume,source=$vol,target=/work,volume-subpath=work tree/active" \
    --mount "type=volume,source=$vol,target=/view,volume-subpath=work tree/active,readonly" \
    --mount "type=volume,source=$vol,target=/config/value,volume-subpath=work tree/active/value,readonly")
id=$("${src[@]}" run -d --network none --label io.codeyard.runtime=shared "${mounts[@]}" alpine:3.22.8 sleep 240)
"${src[@]}" exec "$id" sh -ec 'test "$(cat /config/value)" = chosen; test ! -e /work/other'
if [[ $# == 2 ]]; then "${src[@]}" stop -t 0 "$id" >/dev/null; fi
"$engine" start
new=$("$launcher" import-container "$peer" "$id" restored)
docker start "$new" >/dev/null
probe='test ! -e /work/other
test "$(cat /config/value)" = "$1"
echo "$2" >/work/value
test "$(cat /view/value)" = "$2"
test "$(cat /config/value)" = "$2"
if touch /view/forbidden; then exit 1; fi
if echo forbidden >/config/value; then exit 1; fi'
docker exec "$new" sh -ec "$probe" sh chosen shared
docker stop -t 0 "$new" >/dev/null
docker run --rm --network none --label io.codeyard.runtime=dedicated "${mounts[@]}" alpine sh -ec "$probe" sh shared dedicated
docker run --rm --network none -v "$vol:/whole:ro" alpine sh -ec 'test "$(cat /whole/other/marker)" = sibling; test "$(cat "/whole/work tree/active/value")" = dedicated'
for backend in shared dedicated; do
    status=0
    docker run --rm --network none --label "io.codeyard.runtime=$backend" --mount "type=volume,source=$vol,target=/bad,volume-subpath=missing" alpine true || status=$?
    test "$status" = 125
done
echo "Imported directory and file subpaths, read-only aliases, sibling preservation and missing-subpath errors verified"
