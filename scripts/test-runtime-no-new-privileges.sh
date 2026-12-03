#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-no-new-privileges.sh ENGINE}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$store"
}
trap cleanup EXIT
"$engine" start
probe='grep -Eq "^NoNewPrivs:[[:space:]]+1$" /proc/self/status'
for backend in shared dedicated; do
    id=$(docker create --label "io.codeyard.runtime=$backend" --network none --user 65534:65534 \
        --security-opt no-new-privileges alpine sh -ec 'exec sleep 120')
    for pass in 1 2; do
        docker start "$id" >/dev/null
        docker exec "$id" sh -ec "$probe"
        docker exec -u 0 "$id" sh -ec "$probe"
        # Locate the primary workload on both shared and dedicated PID namespaces.
        docker exec "$id" sh -ec 'grep -Eq "^NoNewPrivs:[[:space:]]+1$" /proc/$(pidof sleep)/status'
        docker stop -t 0 "$id" >/dev/null
        if [[ $pass == 1 ]]; then "$engine" shutdown; "$engine" start; fi
    done
    docker rm "$id" >/dev/null
    echo "$backend: primary workload and both exec users retained NoNewPrivs across restart"
done
launcher="$(dirname "$engine")/codeyard-runtime"
"$launcher" run --dedicated --network none --security-opt=no-new-privileges=true alpine sh -ec "$probe"
cat >"$store/compose.yaml" <<'YAML'
services:
  probe:
    image: alpine
    network_mode: none
    security_opt:
      - no-new-privileges:true
    command: ["sleep", "120"]
YAML
compose=("$launcher" compose -p nnp -f "$store/compose.yaml")
"${compose[@]}" up -d
id=$("${compose[@]}" ps -q probe)
docker exec "$id" sh -ec "$probe"
"${compose[@]}" down -t 0
if docker create --security-opt unknown=value alpine true; then exit 1; fi
