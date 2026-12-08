#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-image-prune.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
source=$(docker run -d --network none --label io.codeyard.runtime=shared --label cleanup.fixture=yes alpine sleep 180)
snapshot() {
    docker exec "$source" sh -ec 'echo "$0" >/version' "$1"
    docker commit "$source" prune-test:current
}
held=$(snapshot held)
holder=$(docker create "$held" true)
docker start "$holder" >/dev/null
docker wait "$holder" >/dev/null
unused=$(snapshot unused)
tagged=$(snapshot tagged)
docker tag "$tagged" prune-test:alias
docker save -o "$tmp/time.tar" "$unused"
cutoff=$(python3 - "$tmp/time.tar" <<'PYCUTOFF'
import json, sys, tarfile
with tarfile.open(sys.argv[1]) as src:
    entry, = json.load(src.extractfile("manifest.json"))
    created = json.load(src.extractfile(entry["Config"]))["created"]
    print(created.split(".")[0] + "Z" if "." in created else "1970-01-01T00:00:01Z")
PYCUTOFF
)
docker image prune -af --filter "until=$cutoff" >/dev/null
docker image inspect "$unused" >/dev/null
docker image prune -af --filter label=cleanup.fixture=no >/dev/null
docker image inspect "$unused" >/dev/null
docker image prune -f --filter label=cleanup.fixture=yes >"$tmp/pruned"
grep -F "$unused" "$tmp/pruned"
if docker image inspect "$unused" >/dev/null 2>&1; then exit 1; fi
test "$(docker image inspect -f '{{.Id}}' prune-test:alias)" = "$tagged"
test "$(docker image inspect -f '{{.Id}}' "$held")" = "$held"
docker image prune -af --filter label=cleanup.fixture=yes >"$tmp/all"
grep -F "$tagged" "$tmp/all"
if docker image inspect prune-test:current >/dev/null 2>&1; then exit 1; fi
if docker image inspect prune-test:alias >/dev/null 2>&1; then exit 1; fi
test "$(docker run --rm --network none "$held" cat /version)" = held
docker rm "$holder" >/dev/null
docker image prune -f >"$tmp/end"
grep -F "$held" "$tmp/end"
test "$(docker exec "$source" cat /version)" = tagged
test "$(docker run --rm --network none alpine echo builtin)" = builtin
echo 'Dangling and all-image prune, aliases, label/time filters and container references verified'
