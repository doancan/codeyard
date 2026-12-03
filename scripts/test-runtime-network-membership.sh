#!/usr/bin/env bash
# Exercise Docker live network changes without replacing the workload.
set -euo pipefail
engine=${1:?usage: test-runtime-network-membership.sh ENGINE [shared|dedicated]}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
http_pid=
trap 'if [[ -n $http_pid ]]; then kill "$http_pid" 2>/dev/null || true; fi; "$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
docker network create --subnet 192.0.2.0/24 blue >/dev/null
docker network create --subnet 198.51.100.0/24 green >/dev/null
backend=${2:-shared}
run=(docker run -d --label "io.codeyard.runtime=$backend")
for network in blue green; do
    "${run[@]}" --name "$network-site" --network "$network" busybox:1.37 sh -ec 'echo "$0" >/tmp/index.html; exec busybox httpd -f -p 8080 -h /tmp' "$network" >/dev/null
done
client=$("${run[@]}" --network blue alpine sleep 300)
fetch() {
    docker exec "$1" sh -ec 'for i in 1 2 3 4 5; do if wget -T 2 -qO- "http://$1:8080/"; then exit 0; fi; sleep 1; done; exit 1' sh "$2"
}
test "$(fetch "$client" blue-site)" = blue
start=$(docker inspect -f '{{.State.StartedAt}}' "$client")
docker exec "$client" sh -ec 'touch /tmp/probing; while [ ! -f /tmp/done ]; do test "$(wget -T 2 -qO- http://blue-site:8080/)" = blue; sleep 0.05; done' &
probe=$!
docker exec "$client" sh -ec 'while [ ! -f /tmp/probing ]; do sleep 0.05; done'
docker network connect --alias visitor --ip 198.51.100.42 green "$client"
test "$(fetch "$client" green-site)" = green
test "$(fetch "$client" blue-site)" = blue
docker exec green-site sh -ec 'for i in 1 2 3 4 5; do grep -q "^198.51.100.42 .*visitor" /etc/hosts && exit 0; sleep 1; done; exit 1'
if docker network connect green "$client"; then exit 1; fi
docker exec "$client" touch /tmp/done
wait "$probe"
docker network disconnect blue "$client"
test "$(fetch "$client" green-site)" = green
if [[ $backend == shared ]]; then
    docker exec "$client" sh -ec 'ip route | grep -q "^default via 198.51.100.1"'
fi
docker exec "$client" sh -ec '! wget -T 2 -qO- http://192.0.2.2:8080/'
docker network disconnect green "$client"
docker exec "$client" sh -ec 'test "$(ls /sys/class/net)" = lo'
docker network connect green "$client"
test "$(fetch "$client" green-site)" = green
test "$(docker inspect -f '{{.State.StartedAt}}' "$client")" = "$start"
docker stop "$client" >/dev/null
docker network connect blue "$client"
docker network disconnect green "$client"
docker start "$client" >/dev/null
test "$(fetch "$client" blue-site)" = blue
docker network disconnect blue "$client"
docker restart "$client" >/dev/null
docker exec "$client" sh -ec 'test "$(ls /sys/class/net)" = lo'
docker network connect blue "$client"
test "$(fetch "$client" blue-site)" = blue
docker exec "$client" sh -ec 'grep -qw host.docker.internal /etc/hosts; ip route | grep -q "^default "'
gateway=$(docker exec "$client" cat /etc/hosts | awk '$2 == "host.docker.internal" {print $1; exit}')
if [[ $(uname -s) == Linux ]]; then gateway=127.0.0.1; fi
mkdir "$tmp/http"
echo reconnected >"$tmp/http/probe"
(cd "$tmp/http" && exec python3 -u -c 'import http.server, sys
srv = http.server.HTTPServer((sys.argv[1], 0), http.server.SimpleHTTPRequestHandler)
print(srv.server_port, flush=True)
srv.serve_forever()' "$gateway") >"$tmp/port" 2>"$tmp/http.log" &
http_pid=$!
for i in {1..50}; do [[ -s "$tmp/port" ]] && break; sleep 0.1; done
test "$(docker exec "$client" wget -T 5 -qO- "http://host.docker.internal:$(cat "$tmp/port")/probe")" = reconnected
docker rm -f "$client" >/dev/null
client=$("${run[@]}" --network blue --network green alpine sleep 120)
test "$(fetch "$client" blue-site)" = blue
test "$(fetch "$client" green-site)" = green
echo "$backend live connect/disconnect, isolation, reconnect, stopped changes and dual-network creation verified"
