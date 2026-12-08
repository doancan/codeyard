#!/usr/bin/env bash
set -euo pipefail
engine=${1:?specify the engine path}
backend=${2:?specify shared or dedicated}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$store"' EXIT
"$engine" start
docker network create --ipv6 --subnet fd42:42::/64 project
docker network create --ipv6 extra
docker network create --ipv6 --subnet fd42:42::/80 overlap
run=(docker run -d --label "io.codeyard.runtime=$backend")
site=$("${run[@]}" --name site --network project --network-alias web --ip6 fd42:42::42 alpine sh -ec 'exec nc -lk -s fd42:42::42 -p 8080 -e /bin/cat')
client=$("${run[@]}" --name client --network extra python:3.13-alpine sleep 600)
docker exec "$client" true
docker exec "$site" true
docker network connect project "$client"
if docker network connect overlap "$client"; then exit 1; fi
address() { docker inspect -f '{{(index .NetworkSettings.Networks "project").GlobalIPv6Address}}' "$1"; }
test "$(docker network inspect -f '{{.EnableIPv6}}' project)" = true
test "$(address "$site")" = fd42:42::42
test "$(address "$client")" = fd42:42::1
test "$(docker network inspect -f "{{(index .Containers \"$site\").IPv6Address}}" project)" = fd42:42::42/64
echo_v6() {
    docker exec "$client" sh -ec '
        ip -6 addr | grep -q "fd42:42::1/64"
        for i in 1 2 3 4 5; do
            grep -q "^fd42:42::42 .* web$" /etc/hosts && break
            sleep 1
        done'
    docker exec "$client" python -c '
import socket
peer = socket.getaddrinfo("web", 8080, socket.AF_INET6, socket.SOCK_STREAM)[0][4]
assert peer[0] == "fd42:42::42"
with socket.socket(socket.AF_INET6) as s:
    s.settimeout(3)
    s.connect(peer)
    s.sendall(b"v6\n")
    assert s.makefile("rb").readline() == b"v6\n"
'
}
echo_v6
if docker create --network project --ip6 fd42:42::42 alpine true; then exit 1; fi
docker network disconnect project "$client"
if docker exec "$client" python -c 'import socket; socket.create_connection(("fd42:42::42", 8080), timeout=2)'; then exit 1; fi
docker network connect --ip6 fd42:42::1 project "$client"
echo_v6
docker stop "$client" "$site"
"$engine" shutdown
"$engine" start
docker start "$site" "$client"
echo_v6
echo "$backend IPv6 addressing, TCP, alias lookup, isolation, reconnect and persistence verified"
