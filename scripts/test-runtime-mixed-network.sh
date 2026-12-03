#!/usr/bin/env bash
set -euo pipefail
engine=${1:?supply the engine path}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$store"' EXIT
"$engine" start
mtu_option=com.docker.network.driver.mtu
for bad in bad 67 1501; do
    if docker network create -o "$mtu_option=$bad" invalid-mtu; then exit 1; fi
done
if docker network create --ipv6 -o "$mtu_option=1279" invalid-v6-mtu; then exit 1; fi
docker network create --ipv6 -o "$mtu_option=1360" --subnet 192.0.2.0/24 --subnet fd42:51::/64 project
cat >"$store/mtu.yaml" <<'YAML'
services:
  worker:
    image: alpine
    command: ["sleep", "300"]
    networks: [other]
networks:
  other:
    name: other
    enable_ipv6: true
    attachable: true
    driver_opts:
      com.docker.network.driver.mtu: "1440"
YAML
"$engine" compose -f "$store/mtu.yaml" -p mtutest up -d
listener='nc -lk -s 0.0.0.0 -p 8080 -e /bin/cat & exec nc -lk -s :: -p 8081 -e /bin/cat'
docker run -d --name dedicated --label io.codeyard.runtime=dedicated --network project --ip 192.0.2.40 --ip6 fd42:51::40 alpine sh -ec "$listener"
docker run -d --name shared --label io.codeyard.runtime=shared --network other alpine sh -ec "$listener"
docker exec dedicated true
docker exec shared true
attach() { docker network connect --alias colocated --ip 192.0.2.41 --ip6 fd42:51::41 project shared; }
roundtrip() {
    local value
    value=$(docker exec "$1" sh -ec 'echo mixed | timeout 5 nc -w 4 "$1" "$2"' sh "$2" "$3")
    [[ "$value" == mixed ]]
}
check_mtu() {
    local dev
    dev=$(docker exec "$1" ip -o -4 addr show | awk -v addr="$2/" 'index($4, addr)==1 {print $2}')
    dev=${dev%%@*}
    test "$(docker exec "$1" cat "/sys/class/net/$dev/mtu")" = "$3"
}
traffic() {
    test "$(docker network inspect -f '{{.Attachable}}' other)" = true
    test "$(docker network inspect -f '{{index .Options "com.docker.network.driver.mtu"}}' project)" = 1360
    check_mtu dedicated 192.0.2.40 1360
    check_mtu shared 192.0.2.41 1360
    local other
    other=$(docker inspect -f '{{(index .NetworkSettings.Networks "other").IPAddress}}' shared)
    check_mtu shared "$other" 1440
    docker exec dedicated ping -q -c 1 -W 3 -s 1332 192.0.2.41
    docker exec dedicated ping -6 -q -c 1 -W 3 -s 1312 fd42:51::41
    docker exec shared ping -q -c 1 -W 3 -s 1332 192.0.2.40
    docker exec shared ping -6 -q -c 1 -W 3 -s 1312 fd42:51::40
    roundtrip shared 192.0.2.40 8080
    roundtrip shared fd42:51::40 8081
    roundtrip dedicated 192.0.2.41 8080
    roundtrip dedicated fd42:51::41 8081
    docker exec dedicated sh -ec 'for i in 1 2 3 4 5; do grep -qw colocated /etc/hosts && exit 0; sleep 1; done; exit 1'
    roundtrip dedicated colocated 8081
    roundtrip shared dedicated 8081
}
attach
traffic
docker network connect other dedicated
attached_ip=$(docker inspect -f '{{(index .NetworkSettings.Networks "other").IPAddress}}' dedicated)
check_mtu dedicated "$attached_ip" 1440
docker network disconnect other dedicated
# Keep a different project listening on the exact same addresses while the
# first project's endpoint leaves. Stale or cross-project forwarding is observable.
docker network create --ipv6 --subnet 192.0.2.0/24 --subnet fd42:51::/64 parallel
docker run -d --name decoy --label io.codeyard.runtime=shared --network parallel --ip 192.0.2.41 --ip6 fd42:51::41 alpine sh -ec "$listener"
docker run -d --name observer --label io.codeyard.runtime=dedicated --network parallel --ip 192.0.2.40 --ip6 fd42:51::40 alpine sleep 300
docker exec decoy true
roundtrip observer 192.0.2.41 8080
roundtrip observer fd42:51::41 8081
docker network disconnect project shared
if roundtrip dedicated fd42:51::41 8081 || roundtrip dedicated 192.0.2.41 8080 || roundtrip shared fd42:51::40 8081; then exit 1; fi
roundtrip observer fd42:51::41 8081
docker rm -f observer decoy
docker network rm parallel
attach
traffic
docker stop dedicated shared
"$engine" shutdown
"$engine" start
docker start shared dedicated
traffic
echo 'Mixed-backend bidirectional IPv4/IPv6 TCP, membership isolation and cold restart verified'
