#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-container-list.sh ENGINE}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$store"
}
trap cleanup EXIT
"$engine" start
create=(docker create --network none --label io.codeyard.runtime=shared)
old=$("${create[@]}" --name worker alpine sh -c 'exit 42')
docker start "$old" >/dev/null
test "$(docker wait "$old")" = 42
"${create[@]}" --name worker-extra alpine sleep 180 >/dev/null
docker start worker-extra >/dev/null
"${create[@]}" --name pending alpine true >/dev/null
names() { docker ps --format '{{.Names}}' "$@"; }
test "$(names)" = worker-extra
test "$(names -a)" = "$(printf '%s\n' pending worker-extra worker)"
test "$(names -l)" = pending
test "$(names -n 2)" = "$(printf '%s\n' pending worker-extra)"
test "$(names --filter status=exited)" = worker
test "$(names -a --filter exited=42)" = worker
test -z "$(names -a --filter exited=0)"
test "$(names -a --filter 'name=^/worker$')" = worker
test "$(names -a --filter 'name=^worker(-extra)?$' -n 1)" = worker-extra
test "$(names -a --filter before=pending --filter since="${old:0:12}")" = worker-extra
if names -a --filter before=absent; then exit 1; fi
if names -a --filter exited=bad; then exit 1; fi
echo 'Creation order, latest, limits, exact names, time boundaries, status and exit codes verified'

blue=$(docker network create list-blue)
green=$(docker network create list-green)
docker volume create list-volume >/dev/null
docker run -d --name writer --network list-blue --label io.codeyard.runtime=shared -v list-volume:/data alpine sleep 180 >/dev/null
docker exec writer sh -ec 'echo listed >/data/probe'
docker run --name reader --network list-blue --label io.codeyard.runtime=shared --mount type=volume,source=list-volume,target=/shared alpine cat /shared/probe | grep -qx listed
test "$(names -a --filter network=list-blue)" = "$(printf '%s\n' reader writer)"
test "$(names --filter network="${blue:0:12}" --filter volume=list-volume)" = writer
test "$(names -a --filter volume=/shared)" = reader
test "$(names -a --filter volume=/shared --filter volume=/data)" = "$(printf '%s\n' reader writer)"
test "$(names --filter network=none)" = worker-extra
docker network connect list-green writer
test "$(names --filter network="$green")" = writer
docker network disconnect list-blue writer
test "$(names -a --filter network=list-blue)" = reader
test "$(names -a --filter network=list-green --filter volume=/data)" = writer
test -z "$(names --filter network=list-blue --filter volume=/data)"
echo 'Live network changes, shared volume contents, mount destinations and combined filters verified'

# Exact names can look like IDs. Resolve them consistently for both reads and writes.
worker_id=$(docker inspect -f '{{.Id}}' worker-extra)
short=${worker_id:0:12}
named=$("${create[@]}" --name "$short" alpine true)
test "$(docker inspect -f '{{.Id}}' "$short")" = "$named"
docker rename "$short" named-worker
test "$(docker inspect -f '{{.Id}}' "$short")" = "$worker_id"
docker rename named-worker "$short"
docker rm "$short" >/dev/null
test "$(docker inspect -f '{{.State.Running}}' "$worker_id")" = true

seen=' '
for ((i=0; i<17; i++)); do
    candidate=$("${create[@]}" --name "prefix-$i" alpine true)
    prefix=${candidate:0:1}
    if [[ $seen == *" $prefix "* ]]; then break; fi
    seen+="$prefix "
done
before=$(docker ps -aq --no-trunc | sort)
if docker rm "$prefix"; then exit 1; fi
test "$(docker ps -aq --no-trunc | sort)" = "$before"
named=$("${create[@]}" --name "$prefix" alpine true)
for ((i=0; i<16; i++)); do
    test "$(docker inspect -f '{{.Id}}' "$prefix")" = "$named"
done
if "${create[@]}" --name "$prefix" alpine true; then exit 1; fi
docker rm "$prefix" >/dev/null
test "$(docker ps -aq --no-trunc | sort)" = "$before"
echo 'Exact names, unique ID prefixes, ambiguous removal and duplicate-name rejection verified'

bridge=$(docker network inspect bridge --format '{{.Id}}')
for backend in dedicated shared; do
    for mode in bridge host none; do
        name="list-$backend-$mode"
        id=$(docker create --name "$name" --network "$mode" --label "io.codeyard.runtime=$backend" alpine sleep 120)
        for state in created running stopped; do
            case $state in
                running) docker start "$id" >/dev/null ;;
                stopped) docker kill "$id" >/dev/null; docker wait "$id" >/dev/null ;;
            esac
            for network in bridge host none; do
                result=$(names -a --filter "id=$id" --filter "network=$network")
                if [[ $network == "$mode" ]]; then test "$result" = "$name"; else test -z "$result"; fi
            done
            curl -fsS --unix-socket "$store/docker.sock" http://localhost/codeyard/inventory |
                python3 -c 'import json,sys
bridge = next(n for n in json.load(sys.stdin)["Networks"] if n["Name"] == "bridge")
assert bridge.get("UsedBy", []).count(sys.argv[1]) == int(sys.argv[2] == "bridge")' "$name" "$mode"
            member=$(docker network inspect -f "{{with index .Containers \"$id\"}}{{.Name}}{{end}}" bridge)
            if [[ $mode == bridge && $state == running ]]; then test "$member" = "$name"; else test -z "$member"; fi
            if [[ $mode == bridge ]]; then
                test "$(docker inspect -f '{{(index .NetworkSettings.Networks "bridge").NetworkID}}' "$id")" = "$bridge"
                test "$(names -a --filter "id=$id" --filter "network=${bridge:0:12}")" = "$name"
            fi
        done
    done
done
echo 'Builtin network name filters and bridge ID prefix verified across both VM modes and three lifecycle states'
