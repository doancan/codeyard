#!/usr/bin/env bash
set -euo pipefail
launcher=${1:?usage: test-runtime-container-import.sh LAUNCHER [SOURCE_CONTEXT]}
engine="$(dirname "$launcher")/codeyard-runtime-engine"
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/dest" DOCKER_HOST="unix://$stage/dest/docker.sock"
unset DOCKER_CONTEXT
peer=${2:-cy-import-test-$$}
src=(docker --context "$peer")
id=
cleanup() {
    if [[ -n $id ]]; then "${src[@]}" rm -f "$id" >/dev/null 2>&1 || true; fi
    if [[ -d $stage/source ]]; then
        docker context rm -f "$peer" >/dev/null 2>&1 || true
        CODEYARD_RUNTIME_STORE="$stage/source" "$engine" shutdown >/dev/null 2>&1 || true
    fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$stage"
}
trap cleanup EXIT
if [[ $# == 1 ]]; then
    CODEYARD_RUNTIME_STORE="$stage/source" "$engine" start
    docker context create "$peer" --docker "host=unix://$stage/source/docker.sock" >/dev/null
fi
id=$("${src[@]}" run -d --network none --memory 64m -w /data -e MSG=transferred --label migration=example \
    alpine:3.22.8 sh -ec 'cat saved 2>/dev/null || true; echo "$MSG"; exec sleep 240')
"${src[@]}" exec "$id" sh -ec 'echo content >saved; chmod 640 saved; ln -s saved link'
if [[ $# == 2 ]]; then "${src[@]}" stop -t 0 "$id" >/dev/null; fi
cid=$("$launcher" import-container "$peer" "$id" restored)
test "$(docker inspect -f '{{.State.Status}} {{.HostConfig.Memory}} {{.Config.WorkingDir}} {{index .Config.Labels "migration"}}' "$cid")" = 'created 67108864 /data example'
docker start "$cid" >/dev/null
docker exec "$cid" sh -ec 'test "$(cat link)" = content; test "$(stat -c %a saved)" = 640; test "$MSG" = transferred'
test "$(docker logs "$cid")" = "$(printf 'content\ntransferred')"
images=$(docker image ls -aq --no-trunc | sort)
if "$launcher" import-container "$peer" "$id" restored; then exit 1; fi
test "$(docker image ls -aq --no-trunc | sort)" = "$images"
docker exec "$cid" cat /data/saved | grep -qx content
echo "Container filesystem, symlink, mode, labels, configuration, command and duplicate-name handling verified"
