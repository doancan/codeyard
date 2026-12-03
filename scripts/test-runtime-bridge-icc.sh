#!/usr/bin/env bash
set -euo pipefail
engine=${1:?supply the engine path}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$store"' EXIT
"$engine" start
option=com.docker.network.bridge.enable_icc
if docker network create -o "$option=invalid" invalid; then exit 1; fi
docker network create --subnet 192.0.2.0/24 --ipv6 --subnet fd42:52::/64 -o "$option=false" closed >/dev/null
docker network create --subnet 198.51.100.0/24 --ipv6 --subnet fd42:53::/64 -o "$option=true" open >/dev/null
"$engine" shutdown
"$engine" start
test "$(docker network inspect -f "{{index .Options \"$option\"}}" closed)" = false
for i in 1 2 3 4; do
    backend=shared
    if (( i > 2 )); then backend=dedicated; fi
    docker run -d --name "peer$i" --label "io.codeyard.runtime=$backend" --network closed \
        --ip "192.0.2.1$i" --ip6 "fd42:52::1$i" -p 8080 alpine sh -ec 'nc -lk -s :: -p 8081 -e /bin/cat & exec nc -lk -s 0.0.0.0 -p 8080 -e /bin/cat' >/dev/null
    docker exec "peer$i" true
    docker network connect --ip "198.51.100.1$i" --ip6 "fd42:53::1$i" open "peer$i"
done
for pair in '1 2' '1 3' '3 1' '3 4'; do
    read -r src dst <<<"$pair"
    docker exec "peer$src" sh -ec '
        test "$(echo allowed | timeout 5 nc -w 4 "198.51.100.1$1" 8080)" = allowed
        if echo blocked | timeout 2 nc -w 1 "192.0.2.1$1" 8080 | grep -Fxq blocked; then exit 1; fi
        test "$(echo allowed | timeout 5 nc -w 4 "fd42:53::1$1" 8081)" = allowed
        if echo blocked | timeout 2 nc -w 1 "fd42:52::1$1" 8081 | grep -Fxq blocked; then exit 1; fi
    ' sh "$dst"
done
# A port published on the host still reaches the service on a closed bridge.
for peer in peer1 peer3; do
    published=$(docker port "$peer" 8080/tcp)
    python3 - "${published##*:}" <<'PY'
import socket
import sys

with socket.create_connection(("127.0.0.1", int(sys.argv[1])), timeout=5) as client:
    client.sendall(b"published\n")
    assert client.makefile("rb").readline() == b"published\n"
PY
done

gateway=com.docker.network.bridge.gateway_mode_ipv4
inhibit=com.docker.network.bridge.inhibit_ipv4
if docker network create -o "$gateway=isolated" external; then exit 1; fi
for setting in "$gateway=nat" "$gateway=isolated" "$inhibit=true"; do
    docker network create --internal --subnet 203.0.113.0/24 -o "$setting" backend >/dev/null
    for i in 1 3; do docker network connect --ip "203.0.113.1$i" backend "peer$i"; done
    # Shared and dedicated applications retain their direct project link.
    docker exec peer1 sh -ec 'test "$(echo internal | timeout 5 nc -w 4 203.0.113.13 8080)" = internal'
    # Trigger normal ARP resolution; an addressed gateway returns a link-layer address.
    docker exec peer1 sh -c 'timeout 4 nc -w 3 203.0.113.1 12345 </dev/null || true'
    neighbor=$(docker exec peer1 ip neigh show 203.0.113.1)
    if [[ $setting == "$gateway=nat" ]]; then
        [[ $neighbor == *lladdr* ]]
    else
        [[ $neighbor != *lladdr* ]]
    fi
    for i in 1 3; do docker network disconnect backend "peer$i"; done
    docker network rm backend >/dev/null
done
