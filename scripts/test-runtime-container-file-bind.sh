#!/usr/bin/env bash
set -euo pipefail
launcher=${1:?usage: test-runtime-container-file-bind.sh LAUNCHER [SOURCE_CONTEXT]}
engine="$(dirname "$launcher")/codeyard-runtime-engine"
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/dest" DOCKER_HOST="unix://$stage/dest/docker.sock"
unset DOCKER_CONTEXT
peer=${2:-source}
src=(docker --context "$peer")
id=
cleanup() {
    if (( $? != 0 )); then cat "$stage/dest/engine.log" >&2 || true; fi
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


mkdir "$stage/source files" "$stage/local files"
echo original >"$stage/source files/config"
echo local >"$stage/local files/config"
echo private >"$stage/local files/sibling"
id=$("${src[@]}" run -d --network none --label "io.codeyard.runtime=${CODEYARD_TEST_BACKEND:-shared}" \
    -v "$stage/source files/config:/settings/config" \
    --mount "type=bind,src=$stage/source files/config,dst=/view/config,readonly" alpine:3.22.8 sleep 180)
"${src[@]}" exec "$id" sh -ec 'test "$(cat /view/config)" = original; echo root >/root/marker'
"$engine" start
file="$stage/local files/config"
new=$("$launcher" import-container --bind /settings/config "$file" --bind /view/config "$file" "$peer" "$id" restored)
docker start "$new" >/dev/null
docker exec "$new" sh -ec 'test "$(cat /root/marker)" = root; test -f /settings/config
    test ! -e /settings/sibling; test ! -e /view/sibling
    test "$(cat /view/config)" = local; echo changed >/settings/config
    test "$(cat /view/config)" = changed
    if echo forbidden >/view/config; then exit 1; fi'
test "$(cat "$file")" = changed
# Build the optional Linux probe from runtime/testdata/bind-mmap for the guest architecture.
if [[ -n ${CODEYARD_TEST_MMAP_PROBE:-} ]]; then
    docker cp "$CODEYARD_TEST_MMAP_PROBE" "$new:/bind-mmap"
    docker exec "$new" /bind-mmap
    test "$(cat "$file")" = updated
fi
test "$(cat "$stage/source files/config")" = original
docker exec "$new" sh -ec 'dd if=/dev/zero of=/settings/config bs=32768 count=9 2>/dev/null; chmod 640 /settings/config'
test "$(wc -c <"$file" | tr -d ' ')" = 294912
test "$(python3 -c 'import os,sys; print(oct(os.stat(sys.argv[1]).st_mode & 0o777))' "$file")" = 0o640
host_hash=$(python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$file")
test "$(docker exec "$new" sha256sum /view/config | cut -d' ' -f1)" = "$host_hash"
echo host >"$file"
test "$(docker exec "$new" cat /settings/config)" = host
echo replacement >"$file.new"
mv "$file.new" "$file"
test "$(docker exec "$new" cat /settings/config)" = host
docker stop -t 0 "$new" >/dev/null
docker start "$new" >/dev/null
test "$(docker exec "$new" cat /settings/config)" = replacement
test "$(docker inspect -f '{{range .Mounts}}{{if eq .Destination "/settings/config"}}{{.Source}}{{end}}{{end}}' "$new")" = "$(python3 -c 'import os,sys; print(os.path.realpath(sys.argv[1]))' "$file")"
echo "Verified single-file import, read-only alias, host writes, sibling isolation and replacement on restart"
