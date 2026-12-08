#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-restart-policy.sh ENGINE [dedicated|shared]}
unset DOCKER_CONTEXT
mode="io.codeyard.runtime=${2:-dedicated}"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
run=(docker run -d --label "$mode" --network none)
recovered=$("${run[@]}" --restart on-failure alpine sh -ec '
    if [ ! -f /tmp/attempt ]; then touch /tmp/attempt; echo first; exit 23; fi; echo recovered')
test "$(docker wait "$recovered")" = 0
test "$(docker inspect -f '{{.RestartCount}} {{.State.Status}}' "$recovered")" = '1 exited'
test "$(docker logs "$recovered")" = $'first\nrecovered'
failed=$("${run[@]}" --restart on-failure:2 alpine sh -c 'echo attempt; exit 7')
test "$(docker wait "$failed")" = 7
test "$(docker inspect -f '{{.RestartCount}}' "$failed")" = 2
test "$(docker logs "$failed")" = $'attempt\nattempt\nattempt'
manual=$("${run[@]}" --restart on-failure alpine sleep 180)
docker exec "$manual" true
docker stop -t 1 "$manual" >/dev/null
sleep 1
test "$(docker inspect -f '{{.RestartCount}} {{.State.Status}}' "$manual")" = '0 exited'
docker start "$recovered" >/dev/null
test "$(docker wait "$recovered")" = 0
test "$(docker inspect -f '{{.RestartCount}}' "$recovered")" = 0
docker update --restart=no "$failed" >/dev/null
docker start "$failed" >/dev/null
test "$(docker wait "$failed")" = 7
test "$(docker inspect -f '{{.RestartCount}} {{.HostConfig.RestartPolicy.Name}}' "$failed")" = '0 no'
docker update --restart=on-failure:2 "$failed" >/dev/null
docker start "$failed" >/dev/null
test "$(docker wait "$failed")" = 7
"$engine" shutdown
"$engine" start
test "$(docker inspect -f '{{.RestartCount}} {{.State.Status}}' "$failed")" = '2 exited'
echo "Failure recovery, retry limit, final exit code, logs, manual stop and persisted count verified"

# An idempotent start during backoff must preserve the timer and its waiters.
loop=$("${run[@]}" --restart=on-failure alpine sh -c 'exit 37')
docker wait "$loop" >"$tmp/loop-exit" &
waiter=$!
count=
for ((i=0;i<300;i++)); do
    read -r attempt state <<<"$(docker inspect -f '{{.RestartCount}} {{.State.Status}}' "$loop")"
    if [[ $state == restarting && $attempt -ge 4 ]]; then count=$attempt; break; fi
    sleep 0.1
done
test -n "$count"
status=$(curl -sS -o /dev/null -w '%{http_code}' --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" -X POST "http://localhost/containers/$loop/start")
test "$status" = 304
test -z "$(docker ps -aq --filter id="$loop" --filter exited=37)"
test "$(docker inspect -f '{{.RestartCount}}' "$loop")" -ge "$count"
docker update --restart=no "$loop" >/dev/null
wait "$waiter"
test "$(cat "$tmp/loop-exit")" = 37
test "$(docker ps -aq --no-trunc --filter id="$loop" --filter exited=37)" = "$loop"
"$engine" shutdown
"$engine" start
test "$(docker inspect -f '{{.HostConfig.RestartPolicy.Name}} {{.State.Status}}' "$loop")" = 'no exited'
echo 'Start during retry, pending wait and durable policy cancellation verified'
