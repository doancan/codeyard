#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-offline-mounts.sh ENGINE [shared|dedicated]}
backend=${2:-shared}
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/store" DOCKER_HOST="unix://$stage/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    if (( $? != 0 )); then tail -60 "$stage/store/engine.log" >&2 || true; fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$stage"
}
trap cleanup EXIT
"$engine" start
mkdir "$stage/host"
echo initial >"$stage/host/original"
echo initial >"$stage/file"
echo copied >"$stage/payload"
id=$(docker create --network none --read-only --label "io.codeyard.runtime=$backend" \
    -v "$stage/host:/host" -v "$stage/file:/single" -v "$stage/host:/mirror:ro" \
    -v data:/etc/apk -v data:/alias:ro --mount type=volume,src=data,dst=/keys,volume-subpath=keys alpine:3.22.8 sh -ec '
        test "$(cat /host/record)" = copied
        test "$(cat /single)" = copied
        test "$(cat /alias/record)" = copied
        echo workload >/etc/apk/record')
if [[ $backend == shared ]]; then
    peer=$(docker run -d --network none --label io.codeyard.runtime=shared -v data:/check:ro alpine:3.22.8 sleep 180)
fi
docker cp "$id:/etc/apk/repositories" "$stage/repos"
test -s "$stage/repos"
for target in /host/record /etc/apk/record /single /keys/subrecord; do
    docker cp "$stage/payload" "$id:$target"
done
cmp "$stage/payload" "$stage/host/record"
cmp "$stage/payload" "$stage/file"
for target in /alias/record /mirror/record /single; do
    docker cp "$id:$target" "$stage/result"
    cmp "$stage/payload" "$stage/result"
done
for target in /mirror/forbidden /alias/forbidden /etc/forbidden; do
    if docker cp "$stage/payload" "$id:$target" 2>"$stage/error"; then exit 1; fi
    grep -F "read-only file system" "$stage/error" >/dev/null
done
test ! -e "$stage/host/forbidden"
test "$(docker inspect -f '{{.State.Status}}' "$id")" = created
if [[ $backend == dedicated ]]; then
    # A dedicated guest holds an exclusive lock on each attached volume disk.
    peer=$(docker run -d --network none --label io.codeyard.runtime=shared -v data:/check:ro alpine:3.22.8 sleep 180)
fi
test "$(docker exec "$peer" cat /check/record)" = copied
test "$(docker exec "$peer" cat /check/keys/subrecord)" = copied
docker rm -f "$peer" >/dev/null
docker start -a "$id"
test "$(docker inspect -f '{{.State.ExitCode}}' "$id")" = 0
docker cp "$id:/alias/record" "$stage/after"
test "$(cat "$stage/after")" = workload
test "$(docker inspect -f '{{.State.Status}}' "$id")" = exited
echo "Verified stopped $backend container storage, aliases and read-only root"
