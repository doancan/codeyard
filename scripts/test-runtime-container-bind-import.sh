#!/usr/bin/env bash
set -euo pipefail
launcher=${1:?usage: test-runtime-container-bind-import.sh LAUNCHER [SOURCE_CONTEXT]}
engine="$(dirname "$launcher")/codeyard-runtime-engine"
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/dest" DOCKER_HOST="unix://$stage/dest/docker.sock"
unset DOCKER_CONTEXT
peer=${2:-source}
src=(docker --context "$peer")
id=
cleanup() {
    if [[ -n $id ]]; then "${src[@]}" rm -f "$id" >/dev/null 2>&1 || true; fi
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

mkdir "$stage/source data" "$stage/local data"
echo original >"$stage/source data/value"
echo local >"$stage/local data/value"
id=$("${src[@]}" run -d --network none --label "io.codeyard.runtime=${CODEYARD_TEST_BACKEND:-shared}" -v "$stage/source data:/work" \
    --mount "type=bind,src=$stage/source data,dst=/view,readonly" alpine:3.22.8 sleep 180)
"${src[@]}" exec "$id" sh -ec 'test "$(cat /view/value)" = original; echo root >/root/marker'
"$engine" start
mapwork=(--bind /work "$stage/local data")
mapview=(--bind /view "$stage/local data")
import=("$launcher" import-container)
if "${import[@]}" "${mapwork[@]}" "$peer" "$id" restored; then exit 1; fi
if "${import[@]}" "${mapwork[@]}" "${mapview[@]}" --bind /unknown "$stage/local data" "$peer" "$id" restored; then exit 1; fi
test -z "$(docker ps -aq)"
new=$("${import[@]}" "${mapwork[@]}" "${mapview[@]}" "$peer" "$id" restored)
docker start "$new" >/dev/null
docker exec "$new" sh -exc 'test "$(cat /root/marker)" = root; test "$(cat /view/value)" = local; echo changed >/work/value; test "$(cat /view/value)" = changed; if touch /view/forbidden; then exit 1; fi'
test "$(cat "$stage/local data/value")" = changed
test "$(cat "$stage/source data/value")" = original
echo "Verified explicit directory remapping, missing and unknown mappings, read-only access and live host writes"
