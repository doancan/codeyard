#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-signals.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
for mode in shared dedicated; do
    cid=$(docker run -d --network none --label "io.codeyard.runtime=$mode" --restart on-failure:1 alpine sh -ec '
        if test -f /first; then echo recovered; exit; fi
        trap "echo reload > /seen" HUP
        trap "exit 42" USR1
        touch /first
        while :; do sleep 0.1; done')
    docker exec "$cid" sh -ec 'while ! test -f /first; do sleep 0.1; done'
    docker kill --signal SIGHUP "$cid" >/dev/null
    docker exec "$cid" sh -ec 'for n in $(seq 1 50); do test ! -f /seen || break; sleep 0.1; done; test "$(cat /seen)" = reload'
    test "$(docker inspect -f '{{.State.Status}} {{.RestartCount}}' "$cid")" = 'running 0'
    docker kill --signal 10 "$cid" >/dev/null
    test "$(docker wait "$cid")" = 0
    test "$(docker logs "$cid")" = recovered
    test "$(docker inspect -f '{{.RestartCount}}' "$cid")" = 1
    if docker kill "$cid" >"$tmp/out" 2>&1; then exit 1; fi
    echo "$mode: caught HUP, numeric USR1, restart after trapped exit, stopped-target error verified"
done
