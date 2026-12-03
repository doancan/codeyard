#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-volumes.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
for mode in shared dedicated; do
    run=(docker run -d --network none --label "io.codeyard.runtime=$mode")
    id=$("${run[@]}" --rm -v /scratch -v "$mode-keep:/named" alpine sleep 120)
    vol=$(docker inspect -f '{{range .Mounts}}{{if eq .Destination "/scratch"}}{{.Name}}{{end}}{{end}}' "$id")
    test "${#vol}" = 64
    docker exec "$id" sh -ec 'echo scratch >/scratch/test && echo keep >/named/test'
    docker stop -t 0 "$id" >/dev/null
    if docker volume inspect "$vol" >/dev/null 2>&1; then exit 1; fi
    test "$(docker run --rm --label "io.codeyard.runtime=$mode" -v "$mode-keep:/data" alpine cat /data/test)" = keep
    id=$("${run[@]}" --mount type=volume,destination=/data alpine sleep 120)
    vol=$(docker inspect -f '{{(index .Mounts 0).Name}}' "$id")
    docker exec "$id" sh -c 'echo retain >/data/test'
    docker stop -t 0 "$id" >/dev/null
    docker volume prune -af >/dev/null
    docker volume inspect "$vol" >/dev/null
    docker start "$id" >/dev/null
    test "$(docker exec "$id" cat /data/test)" = retain
    docker rm -fv "$id" >/dev/null
    if docker volume inspect "$vol" >/dev/null 2>&1; then exit 1; fi
    echo "$mode anonymous mounts, retention through stop and restart, and automatic removal verified"
done
anon=$(docker volume create --label suite=yes)
keep=$(docker volume create --label suite=no)
docker volume create --label suite=yes named >/dev/null
"$engine" shutdown
"$engine" start
docker volume prune -f --filter label=suite=yes >/dev/null
if docker volume inspect "$anon" >/dev/null 2>&1; then exit 1; fi
docker volume inspect "$keep" named >/dev/null
docker volume ls -q --filter dangling=true | grep -Fx named
docker volume prune -af --filter label=suite=yes >/dev/null
if docker volume inspect named >/dev/null 2>&1; then exit 1; fi
docker volume inspect "$keep" >/dev/null
echo 'Default anonymous-only prune, named-volume opt-in and persistent labels verified'

# Removing the owner must preserve a volume still referenced by a second container.
owner=$(docker run -d --label io.codeyard.runtime=shared -v /data alpine sleep 120)
vol=$(docker inspect -f '{{(index .Mounts 0).Name}}' "$owner")
docker exec "$owner" sh -ec 'dd if=/dev/urandom of=/data/payload bs=4096 count=32 2>/dev/null'
peer=$(docker create -v "$vol:/data" alpine wc -c /data/payload)
docker rm -fv "$owner" >/dev/null
docker start "$peer" >/dev/null
test "$(docker wait "$peer")" = 0
docker logs "$peer" | grep -q '131072'
docker rm "$peer" >/dev/null
# A malformed query must not turn a filtered prune into an unrestricted one.
status=$(curl -s --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" -o /dev/null -w '%{http_code}' -X POST 'http://localhost/volumes/prune?filters=%ZZ')
test "$status" = 400
docker volume inspect "$vol" >/dev/null
curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" -X POST http://localhost/volumes/prune >"$tmp/report"
python3 - "$tmp/report" "$vol" <<'PY'
import json, sys
with open(sys.argv[1]) as f:
    report = json.load(f)
assert sys.argv[2] in report["VolumesDeleted"], report
assert report["SpaceReclaimed"] >= 131072, report
PY
echo 'Shared references, retained contents, malformed filters and reclaimed disk space verified'

docker volume create --label project=listing --label tier=data list-data >/dev/null
docker volume create --label project=listing list-data-copy >/dev/null
docker volume create --label tier=data list-other >/dev/null
listed() { docker volume ls -q "$@" | sort; }
test "$(listed -f driver=local -f label=project=listing -f label=tier=data)" = list-data
test "$(listed -f 'name=^list-data(-copy)?$' -f driver=local)" = "$(printf '%s\n' list-data list-data-copy)"
test "$(listed -f 'name=^list-data$')" = list-data
test -z "$(listed -f driver=absent)"
holder=$(docker create --network none --label io.codeyard.runtime=shared -v list-data:/data alpine sh -c 'echo volume-list >/data/payload')
test "$(listed -f dangling=false -f label=project=listing)" = list-data
docker start "$holder" >/dev/null
test "$(docker wait "$holder")" = 0
test "$(listed -f dangling=true -f label=project=listing)" = list-data-copy
test "$(docker run --rm --network none --label io.codeyard.runtime=shared -v list-data:/data alpine cat /data/payload)" = volume-list
docker rm "$holder" >/dev/null
test "$(listed -f dangling=true -f label=project=listing)" = "$(printf '%s\n' list-data list-data-copy)"
if listed -f unsupported=foo; then exit 1; fi
echo 'Volume driver, name patterns, labels and container reference transitions verified'
