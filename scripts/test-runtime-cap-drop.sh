#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-cap-drop.sh ENGINE}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$store"' EXIT
"$engine" start
probe='set -eu
touch /tmp/owned
if chown 12345:12345 /tmp/owned; then exit 1; fi
if [ "$1" = all ]; then
    for field in CapEff CapPrm CapInh CapAmb CapBnd; do
        grep -Eq "^$field:[[:space:]]+0+$" /proc/self/status
    done
fi'
for backend in shared dedicated; do
    options=(--network none --label "io.codeyard.runtime=$backend")
    docker run --rm "${options[@]}" alpine sh -ec 'touch /tmp/control && chown 12345:12345 /tmp/control'
    for value in cap_chown ALL; do
        mode=individual
        if [[ $value == ALL ]]; then mode=all; fi
        id=$(docker create "${options[@]}" --cap-drop "$value" alpine sh -ec "$probe; exec sleep 120" sh "$mode")
        for pass in 1 2; do
            docker start "$id" >/dev/null
            docker exec -u 0 "$id" sh -ec "$probe" sh "$mode"
            docker stop -t 0 "$id" >/dev/null
            if [[ $pass == 1 ]]; then "$engine" shutdown; "$engine" start; fi
        done
        docker rm "$id" >/dev/null
    done
    echo "$backend: CHOWN and ALL enforced for primary and exec workloads across restart"
done
if docker create --cap-drop NOSUCHCAP alpine true; then exit 1; fi
launcher="$(dirname "$engine")/codeyard-runtime"
"$launcher" run --shared --cap-drop=CHOWN alpine sh -ec "$probe" sh individual
cat >"$store/compose.yaml" <<'YAML'
services:
  probe:
    image: alpine
    network_mode: none
    cap_drop: [ALL]
    command: ["sleep", "120"]
YAML
compose=("$launcher" compose -p captest -f "$store/compose.yaml")
"${compose[@]}" up -d
docker exec "$("${compose[@]}" ps -q probe)" sh -ec "$probe" sh all
"${compose[@]}" down -t 0
