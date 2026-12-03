#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-network-list.sh ENGINE}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$store"
}
trap cleanup EXIT
"$engine" start
blue=$(docker network create --label project=list net-blue)
docker network create --label project=list net-blue-extra >/dev/null
names() { docker network ls --format '{{.Name}}' "$@" | sort; }
test "$(names -f type=builtin -f dangling=false)" = bridge
test "$(names -f type=custom -f driver=bridge -f scope=local -f label=project=list)" = "$(printf '%s\n' net-blue net-blue-extra)"
test -z "$(names -f scope=swarm)"
test "$(names -f "id=${blue:0:12}" -f 'name=^net-blue$')" = net-blue
blue_short=$(docker network ls -q -f 'name=^net-blue$')
extra_short=$(docker network ls -q -f 'name=^net-blue-extra$')
test "$(docker network inspect -f '{{.Id}}' "$blue_short")" = "$blue"
id=$(docker create --label io.codeyard.runtime=shared --network "$blue_short" alpine sleep 120)
test "$(names -f dangling=true -f 'name=^net-blue$')" = net-blue
docker start "$id" >/dev/null
# Wait for the guest process to start before requesting live network changes.
for ((attempt=0; attempt<60; attempt++)); do
    if docker exec "$id" true 2>/dev/null; then break; fi
    sleep 0.25
done
docker exec "$id" true
test "$(names -f type=custom -f dangling=true)" = net-blue-extra
test "$(names -f type=custom -f dangling=false)" = net-blue
docker network connect "$extra_short" "$id"
test -z "$(names -f dangling=true)"
docker network disconnect "$blue_short" "$id"
test "$(names -f dangling=true)" = net-blue
docker network rm "$blue_short" >/dev/null
docker kill "$id" >/dev/null
docker wait "$id" >/dev/null
test "$(names -f dangling=true)" = net-blue-extra
if docker network ls -f dangling=bad; then exit 1; fi
if docker network ls -f type=bad; then exit 1; fi
# Seventeen IDs guarantee a shared first hex digit. An ambiguous operation must
# leave each candidate intact, while an exact network name still wins.
seen=' '
for ((i=0; i<17; i++)); do
    candidate=$(docker network create "collision-$i")
    prefix=${candidate:0:1}
    if [[ $seen == *" $prefix "* ]]; then break; fi
    seen+="$prefix "
done
before=$(docker network ls --no-trunc -q | sort)
membership=$(docker inspect -f '{{json .NetworkSettings.Networks}}' "$id")
for op in inspect connect disconnect rm; do
    args=("$prefix")
    if [[ $op == connect || $op == disconnect ]]; then args+=("$id"); fi
    if output=$(docker network "$op" "${args[@]}" 2>&1); then exit 1; fi
    [[ $output == *"ambiguous network ID"* ]]
done
test "$(docker network ls --no-trunc -q | sort)" = "$before"
test "$(docker inspect -f '{{json .NetworkSettings.Networks}}' "$id")" = "$membership"
named=$(docker network create "$prefix")
test "$(docker network inspect -f '{{.Id}}' "$prefix")" = "$named"
docker network rm "$prefix" >/dev/null
echo 'Network filters verified before start, during live membership changes and after exit'
