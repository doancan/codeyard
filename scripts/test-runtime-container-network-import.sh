#!/usr/bin/env bash
set -euo pipefail
launcher=${1:?usage: test-runtime-container-network-import.sh LAUNCHER [SOURCE_CONTEXT]}
engine="$(dirname "$launcher")/codeyard-runtime-engine"
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/dest" DOCKER_HOST="unix://$stage/dest/docker.sock"
unset DOCKER_CONTEXT
peer=${2:-source}
src=(docker --context "$peer")
net="cy-import-$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
extra="$net-extra"
id=
cleanup() {
    if [[ -n $id ]]; then "${src[@]}" rm -f "$id" >/dev/null 2>&1 || true; fi
    "${src[@]}" network rm "$net" "$extra" >/dev/null 2>&1 || true
    if [[ -d $stage/source ]]; then CODEYARD_RUNTIME_STORE="$stage/source" "$engine" shutdown >/dev/null 2>&1 || true; fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$stage"
}
trap cleanup EXIT
if [[ $# == 1 ]]; then
    export DOCKER_CONFIG="$stage/docker"
    CODEYARD_RUNTIME_STORE="$stage/source" "$engine" start
    docker context create "$peer" --docker "host=unix://$stage/source/docker.sock" >/dev/null
fi

"${src[@]}" network create --attachable --internal -o com.docker.network.driver.mtu=1380 --subnet 10.214.2.0/24 --label purpose=transfer "$net" >/dev/null
"${src[@]}" network create --subnet 10.214.4.0/24 "$extra" >/dev/null
id=$("${src[@]}" run -d --network "$net" --network-alias endpoint --mac-address 02:42:ab:cd:00:01 --ip 10.214.2.57 --label io.codeyard.runtime=shared busybox:1.37 sh -ec 'echo migrated >/tmp/page; exec httpd -f -p 8090 -h /tmp')
"${src[@]}" network connect --alias second-endpoint --ip 10.214.4.58 "$extra" "$id"
"${src[@]}" exec "$id" wget -qO- http://127.0.0.1:8090/page || { "${src[@]}" logs "$id"; exit 1; }
"$engine" start
docker network create --subnet 10.214.3.0/24 "$extra" >/dev/null
if "$launcher" import-container "$peer" "$id" restored; then exit 1; fi
test -z "$(docker ps -aq)"
test "$(docker network inspect -f '{{(index .IPAM.Config 0).Subnet}}' "$extra")" = 10.214.3.0/24
if docker network inspect "$net" >/dev/null 2>&1; then exit 1; fi
docker network rm "$extra" >/dev/null
docker network create --attachable --internal -o com.docker.network.driver.mtu=1400 --subnet 10.214.2.0/24 --label purpose=transfer "$net" >/dev/null
if "$launcher" import-container "$peer" "$id" restored; then exit 1; fi
test -z "$(docker ps -aq)"
test "$(docker network inspect -f '{{index .Options "com.docker.network.driver.mtu"}}' "$net")" = 1400
docker network rm "$net" >/dev/null
new=$("$launcher" import-container "$peer" "$id" restored)
test "$(docker network inspect -f '{{.Internal}} {{index .Labels "purpose"}}' "$net")" = 'true transfer'
test "$(docker network inspect -f '{{.Attachable}}' "$net")" = true
test "$(docker network inspect -f '{{index .Options "com.docker.network.driver.mtu"}}' "$net")" = 1380
docker start "$new" >/dev/null
for network in "$net" "$extra"; do
    format="{{(index .NetworkSettings.Networks \"$network\").MacAddress}}"
    expected=$("${src[@]}" inspect -f "$format" "$id")
    test -n "$expected"
    test "$(docker inspect -f "$format" "$new")" = "$expected"
    docker exec "$new" sh -ec 'grep -Fx "$1" /sys/class/net/*/address' sh "$expected"
done
dev=$(docker exec "$new" ip -o -4 addr show | awk '$4 ~ /^10[.]214[.]2[.]57\// {print $2}')
test "$(docker exec "$new" cat "/sys/class/net/${dev%%@*}/mtu")" = 1380
docker exec "$new" wget -qO- http://127.0.0.1:8090/page || { docker logs "$new"; exit 1; }
test "$(docker inspect -f "{{(index .NetworkSettings.Networks \"$net\").IPAddress}}" "$new")" = 10.214.2.57
test "$(docker inspect -f "{{(index .NetworkSettings.Networks \"$extra\").IPAddress}}" "$new")" = 10.214.4.58
test "$(docker run --rm --network "$extra" --label io.codeyard.runtime=shared alpine wget -T 5 -qO- http://second-endpoint:8090/page)" = migrated
test "$(docker run --rm --network "$net" --label io.codeyard.runtime=shared alpine wget -qO- http://endpoint:8090/page)" = migrated
docker rm -f "$new" >/dev/null
before=$(docker network inspect -f '{{.Id}}' "$net")
"$launcher" import-container "$peer" "$id" second >/dev/null
test "$(docker network inspect -f '{{.Id}}' "$net")" = "$before"
echo 'Verified address, HTTP by alias, network settings, conflict protection and network reuse'
