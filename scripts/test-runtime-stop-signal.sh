#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-stop-signal.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
flags=(--network none --stop-timeout 4)
base=$(docker run -d "${flags[@]}" --label io.codeyard.runtime=shared --stop-signal SIGUSR1 alpine sleep 180)
docker exec "$base" true
docker commit "$base" stop-image:test >/dev/null
docker rm -f "$base" >/dev/null
test "$(docker image inspect -f '{{.Config.StopSignal}}' stop-image:test)" = SIGUSR1
ready() { docker exec "$1" sh -ec 'until test -f /ready; do sleep 0.1; done'; }
cmd='trap "rm /ready; echo usr1; exit 41" USR1; trap "rm /ready; echo usr2; exit 42" USR2; trap "rm /ready; echo hup; exit 43" HUP; touch /ready; while :; do sleep 0.1; done'
for mode in shared dedicated; do
    flags=(--network none --stop-timeout 4 --label "io.codeyard.runtime=$mode")
    id=$(docker run -d "${flags[@]}" stop-image:test sh -ec "$cmd")
    ready "$id"
    docker stop "$id" >/dev/null
    test "$(docker inspect -f '{{.State.ExitCode}}' "$id")" = 41
    id=$(docker run -d "${flags[@]}" --stop-signal SIGUSR2 stop-image:test sh -ec "$cmd")
    ready "$id"
    docker restart --signal HUP "$id" >/dev/null
    ready "$id"
    test "$(docker logs "$id")" = hup
    docker pause "$id" >/dev/null
    docker stop "$id" >/dev/null
    test "$(docker inspect -f '{{.State.ExitCode}} {{.Config.StopSignal}}' "$id")" = '42 SIGUSR2'
    docker start "$id" >/dev/null
    ready "$id"
    docker stop --signal USR1 "$id" >/dev/null
    test "$(docker inspect -f '{{.State.ExitCode}}' "$id")" = 41
    echo "$mode: image default, create override, stop and restart overrides, and paused stop verified"
done
