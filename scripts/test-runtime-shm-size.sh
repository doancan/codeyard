#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-shm-size.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
for mode in shared dedicated; do
    create=(docker create --label "io.codeyard.runtime=$mode" --network none)
    for pair in default:65536 96m:98304; do
        command=("${create[@]}")
        if [[ $pair != default:* ]]; then command+=(--shm-size "${pair%:*}"); fi
        id=$("${command[@]}" alpine df -k /dev/shm)
        kib=${pair#*:}
        test "$(docker inspect -f '{{.HostConfig.ShmSize}}' "$id")" = "$((kib * 1024))"
        docker start "$id" >/dev/null
        test "$(docker wait "$id")" = 0
        test "$(docker logs "$id" | awk 'END {print $2}')" = "${pair#*:}"
        docker rm "$id" >/dev/null
    done
    id=$("${create[@]}" --shm-size 2m alpine sh -ec '
        test "$(stat -c %a /dev/shm)" = 1777
        test ! -e /dev/shm/block
        dd if=/dev/zero of=/dev/shm/block bs=1M count=2 2>/dev/null
        if echo x >/dev/shm/extra; then exit 1; fi
        test "$(wc -c </dev/shm/block)" -eq 2097152
        echo full')
    for attempt in 1 2; do
        docker start "$id" >/dev/null
        test "$(docker wait "$id")" = 0
        test "$(docker logs "$id" 2>&1 | grep -cx full)" = "$attempt"
    done
    docker rm "$id" >/dev/null
    echo "$mode: default and expanded mount sizes, capacity exhaustion, permissions and fresh mount on restart verified"
done
