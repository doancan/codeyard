#!/usr/bin/env bash
# Verify requested endpoint identity in inspect, the guest interface and a peer's ARP cache.
set -euo pipefail
launcher=${1:?usage: test-runtime-network-mac.sh LAUNCHER MODE}
mode=${2:?expected dedicated, shared or native}
work=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$work/store" DOCKER_HOST="unix://$work/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$launcher" shutdown >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
"$launcher" start
docker network create --internal --subnet 10.210.31.0/24 one >/dev/null
docker network create --internal --subnet 10.210.32.0/24 two >/dev/null
mac=02:42:00:ab:cd:01
extra=02:42:00:ab:cd:02
opts=(--label "io.codeyard.runtime=$mode")
id=$(docker run -d "${opts[@]}" --network one --ip 10.210.31.20 --mac-address "$mac" busybox:1.37 sh -ec 'echo reached >/tmp/index.html; exec httpd -f -h /tmp -p 8080')
verify() {
    local network=$1 mac=$2 ip=$3
    test "$(docker inspect -f "{{(index .NetworkSettings.Networks \"$network\").MacAddress}}" "$id")" = "$mac"
    test "$(docker network inspect -f "{{(index .Containers \"$id\").MacAddress}}" "$network")" = "$mac"
    docker exec "$id" sh -ec 'grep -Fx "$1" /sys/class/net/*/address' sh "$mac"
    docker run --rm "${opts[@]}" --network "$network" alpine sh -ec '
        test "$(wget -T 3 -qO- "http://$1:8080/")" = reached
        awk -v ip="$1" -v mac="$2" '\''$1==ip && $4==mac {seen=1} END {exit !seen}'\'' /proc/net/arp' sh "$ip" "$mac"
}
verify one "$mac" 10.210.31.20
if docker create "${opts[@]}" --network one --mac-address "$mac" alpine true >"$work/error" 2>&1; then exit 1; fi
grep -F 'already allocated' "$work/error"
if docker create "${opts[@]}" --network one --mac-address '01:00:5e:00:00:01' alpine true >"$work/error" 2>&1; then exit 1; fi
grep -F 'invalid unicast' "$work/error"
curl -fsS --unix-socket "$work/store/docker.sock" -H 'Content-Type: application/json' \
    -d "{\"Container\":\"$id\",\"EndpointConfig\":{\"MacAddress\":\"$extra\",\"IPAMConfig\":{\"IPv4Address\":\"10.210.32.20\"}}}" \
    http://localhost/networks/two/connect
verify two "$extra" 10.210.32.20
docker stop -t 0 "$id" >/dev/null
"$launcher" shutdown
"$launcher" start
docker start "$id" >/dev/null
verify one "$mac" 10.210.31.20
verify two "$extra" 10.210.32.20
docker network disconnect one "$id"
verify two "$extra" 10.210.32.20
docker run --rm "${opts[@]}" --network one --mac-address "$mac" alpine true
echo "$mode: custom MAC, peer ARP, live attachment, restart, primary removal and address reuse passed"
