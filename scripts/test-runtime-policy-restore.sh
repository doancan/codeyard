#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-policy-restore.sh ENGINE [dedicated|shared]}
mode="io.codeyard.runtime=${2:-dedicated}"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
counter='i=0; if test -f /tmp/starts; then read -r i </tmp/starts; fi; i=$((i+1)); echo "$i" >/tmp/starts; if test "$i" = 1; then exit 0; fi; trap "exit 0" TERM; while :; do sleep 1; done'
expect_starts() {
    local id=$1 count=$2
    for ((i=0;i<100;i++)); do
        if [[ $(docker exec "$id" cat /tmp/starts 2>/dev/null || true) == "$count" ]]; then return 0; fi
        sleep 0.2
    done
    docker inspect "$id" >&2
    return 1
}
for policy in always unless-stopped; do
    docker run -d --name "$policy" --restart "$policy" --network none --label "$mode" alpine sh -ec "$counter" >/dev/null
    expect_starts "$policy" 2
    test "$(docker inspect -f '{{.RestartCount}}' "$policy")" = 1
done
docker create --name unstarted --restart always --network none --label "$mode" alpine true >/dev/null
docker stop -t 1 always unless-stopped >/dev/null
"$engine" shutdown
"$engine" start
expect_starts always 3
test "$(docker inspect -f '{{.State.Status}}' unless-stopped)" = exited
test "$(docker inspect -f '{{.State.Status}}' unstarted)" = created
docker start unless-stopped >/dev/null
expect_starts unless-stopped 3
"$engine" shutdown
"$engine" start
expect_starts always 4
expect_starts unless-stopped 4
docker update --restart=no always >/dev/null
docker stop -t 1 unless-stopped >/dev/null
"$engine" shutdown
"$engine" start
for name in always unless-stopped; do test "$(docker inspect -f '{{.State.Status}}' "$name")" = exited; done
# Own this engine process explicitly to simulate an abrupt exit in the private store.
"$engine" shutdown
"$engine" serve >"$tmp/crash-engine.log" 2>&1 &
pid=$!
for ((i=0;i<100;i++)); do
    if docker inspect unstarted >/dev/null 2>&1; then break; fi
    sleep 0.1
done
docker start unless-stopped >/dev/null
expect_starts unless-stopped 5
docker exec unless-stopped sync
kill -KILL "$pid"
wait "$pid" 2>/dev/null || true
"$engine" start
expect_starts unless-stopped 6
test "$(docker inspect -f '{{.State.Status}}' unstarted)" = created
docker stop -t 1 unless-stopped >/dev/null
echo "Normal exit, manual stop/start, policy updates, orderly restart and crash recovery verified"
