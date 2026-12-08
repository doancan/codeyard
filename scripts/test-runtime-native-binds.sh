#!/usr/bin/env bash
set -euo pipefail
runtime=${1:?supply the Linux runtime binary}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT DOCKER_DEFAULT_PLATFORM
mkdir -p "$tmp/host/nested" "$tmp/volume/sub"
mount -t tmpfs tmpfs "$tmp/host/nested"
trap '"$runtime" shutdown >/dev/null 2>&1 || true; umount "$tmp/host/nested"; rm -rf "$tmp"' EXIT
echo nested >"$tmp/host/nested/marker"
echo original >"$tmp/file"
ln -s "$tmp/file" "$tmp/link"
echo seed >"$tmp/volume/sub/seed"
"$runtime" start
docker volume create --driver local --opt type=none --opt device="$tmp/volume" --opt o=bind,ro host-volume >/dev/null
if docker create --network none --label io.codeyard.runtime=native --mount "type=bind,src=$tmp/missing,dst=/x" alpine true; then exit 1; fi
test ! -e "$tmp/missing"
id=$(docker create --label io.codeyard.runtime=native --network none \
    -v "$tmp/host:/host" -v "$tmp/host:/read:ro,rprivate" \
    --mount "type=bind,src=$tmp/link,dst=/file" -v "$tmp/created:/created" \
    --mount type=volume,src=host-volume,dst=/named,volume-subpath=sub \
    alpine:3.22.8 sleep 180)
echo copied >"$tmp/payload"
for state in created running exited; do
    case "$state" in
        running) docker start "$id" >/dev/null ;;
        exited) docker stop -t 0 "$id" >/dev/null ;;
    esac
    docker cp "$id:/read/nested/marker" "$tmp/result"
    grep -qx nested "$tmp/result"
    docker cp "$id:/named/seed" "$tmp/result"
    grep -qx seed "$tmp/result"
    if docker cp "$tmp/payload" "$id:/read/nested/forbidden"; then exit 1; fi
    if docker cp "$tmp/payload" "$id:/named/forbidden"; then exit 1; fi
    docker cp "$tmp/payload" "$id:/host/$state"
    cmp "$tmp/payload" "$tmp/host/$state"
    if [[ $state == running ]]; then
        docker exec "$id" sh -ec 'test "$(cat /file)" = original; echo changed >/file; echo writable >/created/live; test "$(cat /host/nested/marker)" = nested; ! touch /read/nested/forbidden'
        grep -qx changed "$tmp/file"
        grep -qx writable "$tmp/created/live"
    fi
done
docker rm "$id" >/dev/null
docker volume rm host-volume >/dev/null
test ! -e "$tmp/host/nested/forbidden"
echo 'Native file, directory, recursive read-only and named bind mounts verified in created, running and exited containers'
