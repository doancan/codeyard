#!/usr/bin/env bash
set -euo pipefail
engine=${1:?supply the engine path}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$store"' EXIT
"$engine" start
docker network create --ipv6 --subnet 192.0.2.0/24 --ip-range 192.0.2.64/30 \
    --aux-address appliance=192.0.2.65 --aux-address router=192.0.2.9 \
    --subnet fd42:71::/64 --ip-range fd42:71::40/126 --aux-address appliance6=fd42:71::41 pool
address() {
    docker inspect -f '{{with index .NetworkSettings.Networks "pool"}}{{.IPAddress}} {{.GlobalIPv6Address}}{{end}}' "$1"
}
expect_failure() {
    if "$@"; then echo "unexpected success: $*" >&2; exit 1; fi
}
check_tcp() {
    docker exec client sh -ec '
        for attempt in 1 2 3 4 5; do
            if [ "$(echo range | nc -w 2 "$1" 8080)" = range ]; then exit 0; fi
            sleep 1
        done
        exit 1' sh "$1"
}
expect_failure docker network create --subnet 192.0.2.0/24 --ip-range 198.51.100.8/29 invalid-range
expect_failure docker network create --subnet 192.0.2.0/24 --aux-address conflict=192.0.2.1 invalid-reservation
create=(docker create --network pool)
listener=(alpine nc -lk -s :: -p 8080 -e /bin/cat)
docker run -d --label io.codeyard.runtime=dedicated --name server --network pool "${listener[@]}"
docker run -d --label io.codeyard.runtime=shared --name client --network pool alpine sleep 600
test "$(address server)" = '192.0.2.64 fd42:71::40'
test "$(address client)" = '192.0.2.66 fd42:71::42'
check_tcp fd42:71::40
"${create[@]}" --name last alpine true
test "$(address last)" = '192.0.2.67 fd42:71::43'
expect_failure "${create[@]}" alpine true
"${create[@]}" --ip 192.0.2.12 --ip6 fd42:71::12 --name manual alpine true
test "$(address manual)" = '192.0.2.12 fd42:71::12'
docker stop client server
"$engine" shutdown
"$engine" start
expect_failure "${create[@]}" alpine true
test "$(docker network inspect -f '{{with index .IPAM.Config 0}}{{.IPRange}} {{index .AuxiliaryAddresses "router"}}{{end}}' pool)" = '192.0.2.64/30 192.0.2.9'
docker rm last
for address4 in 192.0.2.65 192.0.2.9; do expect_failure "${create[@]}" --ip "$address4" alpine true; done
expect_failure "${create[@]}" --ip6 fd42:71::41 alpine true
docker start client server
docker create --network bridge --name reusable alpine true
docker network connect pool reusable
test "$(address reusable)" = '192.0.2.67 fd42:71::43'
docker network disconnect pool reusable
"${create[@]}" --name reused alpine true
test "$(address reused)" = '192.0.2.67 fd42:71::43'
check_tcp 192.0.2.64
echo 'Dual-stack IP ranges, reservations, exhaustion, static addresses and persistence verified'
