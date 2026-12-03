#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-tmpfs.sh ENGINE}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$store"' EXIT
"$engine" start
probe='set -eu
test "$(stat -f -c %T /scratch)" = tmpfs
test "$(stat -c %a /scratch)" = 750
test ! -e /scratch/fill
test -z "$(ls -A /scratch)"
test "$(df -kP /scratch | tail -1 | awk "{print \$2}")" -eq 2048
if dd if=/dev/zero of=/scratch/fill bs=1M count=3 2>/dev/null; then exit 1; fi
test "$(wc -c </scratch/fill)" -eq 2097152
if touch /locked/test; then exit 1; fi
echo verified'
for backend in shared dedicated; do
    id=$(docker create --network none --label "io.codeyard.runtime=$backend" --read-only \
        --tmpfs /scratch:size=2m,mode=0750 \
        --mount type=tmpfs,dst=/locked,readonly,tmpfs-size=1m alpine sh -ec "$probe")
    for pass in 1 2; do
        docker start "$id" >/dev/null
        code=$(docker wait "$id")
        if [[ $code != 0 ]]; then docker logs "$id" >&2; exit 1; fi
        "$engine" shutdown
        "$engine" start
    done
    docker logs "$id" | grep -qx verified
    docker rm "$id" >/dev/null
    echo "$backend: tmpfs size, mode, read-only mount and empty restart verified"
done
launcher="$(dirname "$engine")/codeyard-runtime"
"$launcher" run --shared --tmpfs=/scratch:size=2m,mode=0750 --tmpfs /locked:ro alpine sh -ec "$probe"
cat >"$store/compose.yaml" <<'YAML'
services:
  probe:
    image: alpine
    network_mode: none
    read_only: true
    tmpfs:
      - /scratch:size=2m,mode=0750
      - /locked:ro
    command: ["sleep", "120"]
YAML
compose=("$launcher" compose -p tmptest -f "$store/compose.yaml")
"${compose[@]}" up -d
docker exec "$("${compose[@]}" ps -q probe)" sh -ec "$probe"
"${compose[@]}" down -t 0
