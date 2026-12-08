#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-read-only.sh ENGINE}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$store"
}
trap cleanup EXIT
"$engine" start
printf 'copied\n' >"$store/payload"
for backend in shared dedicated; do
    id=$(docker create --name "probe-$backend" --label "io.codeyard.runtime=$backend" \
        --network none --read-only --workdir /created/work -v "data-$backend:/data" \
        alpine sh -ec 'test "$PWD" = /created/work
        if touch /root/probe; then exit 12; fi
        echo started >>/data/history
        echo ready >/dev/shm/ready
        exec sleep 240')
    test "$(docker inspect -f '{{.HostConfig.ReadonlyRootfs}}' "$id")" = true
    for pass in 1 2; do
        docker start "$id" >/dev/null
        for ((i=0; i<80; i++)); do
            if docker exec "$id" test -f /dev/shm/ready 2>/dev/null; then break; fi
            sleep 0.25
        done
        docker exec "$id" test -f /dev/shm/ready
        if docker exec "$id" touch /exec-probe; then exit 1; fi
        if docker cp "$store/payload" "$id":/root/payload; then exit 1; fi
        docker cp "$store/payload" "$id":/data/payload
        docker cp "$id":/data/payload "$store/result"
        cmp "$store/payload" "$store/result"
        test "$(docker exec "$id" sh -c 'wc -l </data/history' | tr -d ' ')" = "$pass"
        docker stop -t 0 "$id" >/dev/null
    done
    if [[ $backend == dedicated ]]; then
        status=$(curl --unix-socket "$store/docker.sock" -sS -o "$store/error" -w '%{http_code}' \
            -X PUT --data-binary @/dev/null "http://localhost/containers/$id/archive?path=/root")
        test "$status" = 409
        grep -q 'read-only' "$store/error"
    fi
    docker rm "$id" >/dev/null
    echo "$backend read-only root, working directory, volume, live copy and restart verified"
done
launcher="$(dirname "$engine")/codeyard-runtime"
"$launcher" run --shared --read-only --network none alpine sh -ec '! touch /probe 2>/dev/null'
cat >"$store/compose.yaml" <<'YAML'
services:
  probe:
    image: alpine
    read_only: true
    command: ["sh", "-ec", "! touch /probe 2>/dev/null && echo ok"]
YAML
compose=("$launcher" compose -p rotest -f "$store/compose.yaml")
"${compose[@]}" up -d
service=$("${compose[@]}" ps -a -q probe)
test "$(docker wait "$service")" = 0
test "$(docker logs "$service")" = ok
"${compose[@]}" down
