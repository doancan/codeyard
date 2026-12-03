#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-hostname.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
docker network create host-test >/dev/null
for mode in shared dedicated; do
    for net in none host-test; do
        id=$(docker run -d --label "io.codeyard.runtime=$mode" --network "$net" \
             --hostname worker --domainname demo.internal alpine sh -ec 'while :; do printf "HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok" | nc -l -p 8080 >/dev/null; done')
        test "$(docker inspect -f '{{.Config.Hostname}} {{.Config.Domainname}}' "$id")" = 'worker demo.internal'
        for attempt in 1 2; do
            test "$(docker exec "$id" hostname)" = worker
            test "$(docker exec "$id" cat /proc/sys/kernel/domainname)" = demo.internal
            if [[ $net == host-test ]]; then
                test "$(docker exec "$id" hostname -f)" = worker.demo.internal
                test "$(docker exec "$id" wget -qO- -T 3 http://worker.demo.internal:8080/)" = ok
            fi
            if [[ $attempt == 1 ]]; then
                docker stop -t 0 "$id" >/dev/null
                "$engine" shutdown
                "$engine" start
                docker start "$id" >/dev/null
            fi
        done
        docker rm -f "$id" >/dev/null
    done
    id=$(docker create --label "io.codeyard.runtime=$mode" --network none alpine hostname)
    docker start "$id" >/dev/null
    test "$(docker wait "$id")" = 0
    test "$(docker logs "$id")" = "${id:0:12}"
    docker rm "$id" >/dev/null
    echo "$mode: kernel hostname, domain, address resolution, restart and default hostname verified"
done
