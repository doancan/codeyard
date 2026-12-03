#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-stop-timeout.sh ENGINE [dedicated|shared]}
mode="io.codeyard.runtime=${2:-dedicated}"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
run=(docker run -d --label "$mode" --network none --stop-timeout 1)
ready() { docker exec "$1" sh -ec 'until test -f /tmp/ready; do sleep 0.1; done'; }
code() { docker inspect -f '{{.State.ExitCode}}' "$1"; }
stubborn=$("${run[@]}" alpine sh -ec 'trap "" TERM; touch /tmp/ready; sync; exec sleep 180')
ready "$stubborn"
SECONDS=0
docker stop "$stubborn"
test "$SECONDS" -lt 7
test "$(code "$stubborn")" = 137
docker start "$stubborn"
ready "$stubborn"
SECONDS=0
docker restart -t 1 "$stubborn"
test "$SECONDS" -lt 7
ready "$stubborn"
docker stop -t 0 "$stubborn"
test "$(code "$stubborn")" = 137
slow=$("${run[@]}" alpine sh -ec 'trap "sleep 11; exit 42" TERM; touch /tmp/ready; while :; do sleep 0.1; done')
ready "$slow"
docker stop -t -1 "$slow"
test "$(code "$slow")" = 42
echo "Configured stop timeout, restart timeout, immediate kill and unbounded graceful stop verified"
