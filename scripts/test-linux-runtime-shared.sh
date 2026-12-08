#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-linux-runtime-shared.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
cleanup() {
    status=$?
    if (( status != 0 )); then
        cat "$tmp/store/engine.log" >&2 || true
        docker logs first >&2 || true
        docker logs second >&2 || true
    fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$engine" start
run=(docker run -d --label io.codeyard.runtime=shared --network none -v common:/data)
"${run[@]}" --name first alpine sh -ec 'echo one >/first; echo common >/data/value; sleep 180'
docker exec first test -f /first
"${run[@]}" --name second alpine sleep 180
test "$(docker exec second cat /data/value)" = common
docker exec second sh -ec 'test ! -e /first; echo two >/second'
test "$(docker exec first cat /proc/sys/kernel/random/boot_id)" = "$(docker exec second cat /proc/sys/kernel/random/boot_id)"
docker stop -t 2 first
docker exec second test -f /second
"$engine" shutdown
"$engine" start
docker start second
test "$(docker exec second cat /second)" = two
test "$(docker exec second cat /data/value)" = common
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
docker run -d --label io.codeyard.runtime=shared --name web -p "127.0.0.1:$port:8080" \
    busybox:1.37 sh -ec 'echo shared >/tmp/index.html; exec httpd -f -p 8080 -h /tmp'
docker exec web sh -ec 'until wget -qO /dev/null http://127.0.0.1:8080; do sleep 0.1; done'
test "$(curl -fsS --max-time 5 "http://127.0.0.1:$port/")" = shared
echo "Shared VM identity, isolated roots, concurrent volume access, disk persistence and TCP publishing verified"
