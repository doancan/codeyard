#!/usr/bin/env bash
set -euo pipefail
runtime=$(cd "${1:?supply the Linux runtime bundle directory}" && pwd)/codeyard-runtime
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT DOCKER_DEFAULT_PLATFORM
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$runtime" start
image=alpine:3.22.8
native=(--network none --label io.codeyard.runtime=native)
docker volume create transfer >/dev/null
docker run --rm --network none --label io.codeyard.runtime=shared -v transfer:/data "$image" sh -ec 'mkdir /data/nested; echo guest >/data/nested/value'
id=$(docker create "${native[@]}" -v transfer:/data --mount type=volume,src=transfer,dst=/mirror,volume-subpath=nested,readonly "$image" sh -ec '
    test "$(cat /mirror/value)" = guest
    echo native >>/data/nested/runs
    test -f /mirror/runs
    if touch /mirror/forbidden; then exit 1; fi')
echo offline >"$tmp/input"
docker cp "$tmp/input" "$id:/data/nested/offline"
docker cp "$id:/mirror/offline" "$tmp/result"
cmp "$tmp/input" "$tmp/result"
if docker cp "$tmp/input" "$id:/mirror/denied"; then exit 1; fi
test "$(docker inspect -f '{{.State.Status}}' "$id")" = created
for run in 1 2; do
    docker start "$id" >/dev/null
    test "$(docker wait "$id")" = 0
done
docker cp "$id:/mirror/runs" "$tmp/runs"
test "$(wc -l <"$tmp/runs")" = 2
test "$(docker inspect -f '{{.State.Status}}' "$id")" = exited
ro=$(docker create "${native[@]}" --read-only -v transfer:/storage "$image" true)
docker cp "$tmp/input" "$ro:/storage/allowed"
if docker cp "$tmp/input" "$ro:/forbidden"; then exit 1; fi
if docker cp "$ro:/storage/missing" "$tmp/missing"; then exit 1; fi
docker export -o "$tmp/export.tar" "$ro"
if tar -tf "$tmp/export.tar" storage/allowed >/dev/null 2>&1; then exit 1; fi
test -z "$(find "$tmp/store/containers/$ro" -name '.native-volumes-*' -print -quit)"
# Separate offline requests race to acquire the same free backing device.
docker cp "$tmp/input" "$ro:/storage/parallel-ro-root" &
first=$!
docker cp "$tmp/input" "$id:/data/parallel" &
second=$!
wait "$first"
wait "$second"
docker cp "$id:/data/parallel-ro-root" "$tmp/from-ro-root"
cmp "$tmp/input" "$tmp/from-ro-root"
docker cp "$ro:/storage/parallel" "$tmp/from-writer"
cmp "$tmp/input" "$tmp/from-writer"
docker rm "$ro" >/dev/null
anonymous=$(docker create "${native[@]}" -v /scratch "$image" sh -ec 'echo retained >>/scratch/history; cat /scratch/history')
for run in 1 2; do
    docker start "$anonymous" >/dev/null
    test "$(docker wait "$anonymous")" = 0
done
test "$(docker logs "$anonymous" | wc -l)" = 3
volume=$(docker inspect -f '{{(index .Mounts 0).Name}}' "$anonymous")
docker rm -v "$anonymous" >/dev/null
if docker volume inspect "$volume" >/dev/null 2>&1; then exit 1; fi
# A read-only first attachment must allow a later writer in another namespace.
reader=$(docker run -d "${native[@]}" -v transfer:/data:ro "$image" sleep 90)
writer=$(docker run -d "${native[@]}" -v transfer:/data "$image" sleep 90)
docker exec "$writer" sh -ec 'echo shared >/data/concurrent'
test "$(docker exec "$reader" cat /data/concurrent)" = shared
if docker exec "$reader" touch /data/denied; then exit 1; fi
disk="$tmp/store/volumes/transfer/ext4.disk"
test "$(losetup -j "$disk" | wc -l)" = 1
docker cp "$tmp/input" "$id:/data/from-offline"
test "$(docker exec "$reader" cat /data/from-offline)" = offline
if flock -n "$tmp/store/volumes/transfer/.lock" true; then exit 1; fi
if docker run --rm --network none --label io.codeyard.runtime=dedicated -v transfer:/data "$image" true 2>"$tmp/vm-error"; then exit 1; fi
grep -q 'already attached' "$tmp/vm-error"
docker rm -f "$writer" >/dev/null
test "$(docker exec "$reader" cat /data/concurrent)" = shared
if flock -n "$tmp/store/volumes/transfer/.lock" true; then exit 1; fi
docker rm -f "$reader" >/dev/null
flock -w 5 "$tmp/store/volumes/transfer/.lock" true
test "$(docker run --rm --network none --label io.codeyard.runtime=dedicated -v transfer:/data:ro "$image" wc -l /data/nested/runs | awk '{print $1}')" = 2

vm=$(docker run -d --network none --label io.codeyard.runtime=shared -v transfer:/data "$image" sleep 90)
if docker start "$id" >/dev/null 2>&1; then exit 1; fi
test "$(docker exec "$vm" cat /data/concurrent)" = shared
docker rm -f "$vm" >/dev/null
docker start "$id" >/dev/null
test "$(docker wait "$id")" = 0
