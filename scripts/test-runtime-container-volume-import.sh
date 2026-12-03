#!/usr/bin/env bash
set -euo pipefail
launcher=${1:?usage: test-runtime-container-volume-import.sh LAUNCHER [SOURCE_CONTEXT]}
engine="$(dirname "$launcher")/codeyard-runtime-engine"
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/dest" DOCKER_HOST="unix://$stage/dest/docker.sock"
unset DOCKER_CONTEXT
peer=${2:-source}
src=(docker --context "$peer")
vol="cy-import-$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
id=
source_mounts=
cleanup() {
    if [[ -n $id ]]; then "${src[@]}" rm -f "$id" >/dev/null 2>&1 || true; fi
    if [[ -n $source_mounts ]]; then "${src[@]}" rm -f "$source_mounts" >/dev/null 2>&1 || true; fi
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
source_mounts=$("${src[@]}" create --network none -v "$vol:/inherited" alpine:3.22.8 true)
id=$("${src[@]}" run -d --network none --label io.codeyard.runtime=shared \
    --volumes-from "$source_mounts:ro" -v "$vol:/mirror:ro" -v "$vol:/data" alpine:3.22.8 sleep 300)
"${src[@]}" rm "$source_mounts" >/dev/null
source_mounts=
"${src[@]}" exec "$id" sh -ec 'echo payload >/data/entry; chmod 640 /data/entry; ln /data/entry /data/hard; echo root >/root/file'
if [[ $# == 2 ]]; then "${src[@]}" stop -t 0 "$id" >/dev/null; fi
"$engine" start
docker volume create "$vol" >/dev/null
if "$launcher" import-container "$peer" "$id" restored; then exit 1; fi
test -z "$(docker ps -aq)"
docker run --rm --network none -v "$vol:/data" alpine sh -ec 'test ! -e /data/entry'
docker volume rm "$vol" >/dev/null
new=$("$launcher" import-container "$peer" "$id" restored)
test "$(docker volume inspect -f '{{index .Labels "purpose"}}' "$vol")" = transfer
docker start "$new" >/dev/null
probe='set -eu
test "$(cat /mirror/entry)" = payload
test "$(stat -c %a /data/entry)" = 640
test "$(stat -c %i /data/entry)" = "$(stat -c %i /mirror/hard)"
echo changed >/data/extra
test "$(cat /mirror/extra)" = changed
if touch /mirror/forbidden; then exit 1; fi'
docker exec "$new" sh -ec 'grep -Fx payload /inherited/entry; ! touch /inherited/forbidden'
docker exec "$new" sh -ec "$probe; test \"\$(cat /root/file)\" = root"
docker stop -t 0 "$new" >/dev/null
docker run --rm --network none --label io.codeyard.runtime=dedicated -v "$vol:/mirror:ro" -v "$vol:/data" alpine sh -ec "$probe"
test "$(docker volume ls -q)" = "$vol"
echo "One imported volume, two mount modes, data, metadata and collision protection verified"
