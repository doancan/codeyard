#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-peer-volumes.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    if [[ $? -ne 0 ]]; then
        for id in $(docker ps -aq); do docker logs --tail 8 "$id" >&2 || true; done
        tail -20 "$CODEYARD_RUNTIME_STORE/engine.log" >&2 || true
    fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$engine" start
main=$(docker create --label io.codeyard.runtime=dedicated --network none -v data:/etc alpine sleep 300)
peer=$(docker create --network "container:$main" -v data:/view:ro alpine sleep 300)
docker start "$main" "$peer" >/dev/null
docker exec "$main" sh -ec 'mkdir /etc/work; echo persisted >/etc/work/value'
docker exec "$peer" sh -ec 'test -s /view/alpine-release; test "$(cat /view/work/value)" = persisted; ! touch /view/read-only'
test "$(docker inspect -f '{{(index .Mounts 0).Name}}' "$peer")" = data
docker run --rm --network "container:$main" --mount type=volume,src=data,dst=/selected,volume-subpath=work,readonly alpine grep -Fx persisted /selected/value
spectator=$(docker create --network "container:$main" alpine true)
other=$(docker create --network none --label io.codeyard.runtime=shared -v data:/disk alpine sleep 180)
locked() {
    if docker start "$other" >"$tmp/start" 2>&1; then
        echo "Two guest kernels acquired the same ext4 disk" >&2
        exit 1
    fi
    grep -q 'already attached' "$tmp/start"
}
locked
docker stop -t 1 "$main" >/dev/null
locked
docker stop -t 1 "$peer" >/dev/null
docker cp "$peer:/view/work/value" "$tmp/offline"
grep -Fxq persisted "$tmp/offline"
docker start "$other" >/dev/null
docker exec "$other" grep -Fx persisted /disk/work/value
docker exec "$other" sh -ec 'echo returned >/disk/work/value'
docker stop -t 1 "$other" >/dev/null
docker start "$main" "$peer" >/dev/null
docker exec "$peer" grep -Fx returned /view/work/value
docker stop -t 1 "$main" "$peer" >/dev/null
"$engine" shutdown
"$engine" start
test ! -e "$CODEYARD_RUNTIME_STORE/peer-groups/$main/volumes/data/ext4.disk"
docker cp "$peer:/view/work/value" "$tmp/recovered"
grep -Fxq returned "$tmp/recovered"
docker rm "$main" "$peer" >/dev/null
test -d "$CODEYARD_RUNTIME_STORE/peer-groups/$main"
test ! -e "$CODEYARD_RUNTIME_STORE/peer-groups/$main/volumes/data/ext4.disk"
docker rm "$spectator" >/dev/null
echo 'Dedicated ext4 volume seeding, live read-only and subpath mounts, offline copy, exclusive handoff and engine restart verified'
