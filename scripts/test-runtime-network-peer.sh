#!/usr/bin/env bash
set -euo pipefail
engine=${1:?pass a runtime engine executable}
export PEER_RUNTIME_BACKEND=${2:-shared}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$engine" start
cat >"$tmp/compose.yaml" <<'YAML'
services:
  main:
    image: alpine
    labels:
      io.codeyard.runtime: ${PEER_RUNTIME_BACKEND}
    extra_hosts: ["peer-check.test=192.0.2.71"]
    dns: ["192.0.2.53"]
    command: ["nc", "-ll", "-s", "127.0.0.1", "-p", "8787", "-e", "/bin/cat"]
  sidecar:
    image: alpine
    network_mode: "service:main"
    command: ["sleep", "180"]
YAML
compose=("$(dirname "$engine")/codeyard-compose" --project-name peercheck -f "$tmp/compose.yaml")
"${compose[@]}" up -d
main=$("${compose[@]}" ps -q main)
sidecar=$("${compose[@]}" ps -q sidecar)
echo_check='test "$(echo sidecar-ok | nc -w 2 127.0.0.1 8787)" = sidecar-ok'
docker exec "$sidecar" sh -ec "$echo_check"
docker exec "$sidecar" grep -F peer-check.test /etc/hosts
docker exec "$sidecar" grep -F "nameserver 192.0.2.53" /etc/resolv.conf
test "$(docker exec "$main" readlink /proc/self/ns/net)" = "$(docker exec "$sidecar" readlink /proc/self/ns/net)"
docker run --rm --network "container:$main" alpine sh -ec "$echo_check"
if docker network connect peercheck_default "$sidecar" >/dev/null 2>&1; then
    echo "Assigned an independent endpoint to a sidecar" >&2
    exit 1
fi
if docker create --network "container:$main" -p 8787 alpine true >/dev/null 2>&1; then
    echo "Published a port from a sidecar" >&2
    exit 1
fi
docker stop "$sidecar" >/dev/null
docker exec "$main" sh -ec "$echo_check"
docker rename "$main" peer-renamed
docker start "$sidecar" >/dev/null
docker exec "$sidecar" sh -ec "$echo_check"
docker stop "$main" >/dev/null
docker exec "$sidecar" true
docker stop "$sidecar" >/dev/null
if docker start "$sidecar" >/dev/null 2>&1; then
    echo "Started a sidecar with a stopped network owner" >&2
    exit 1
fi
echo 'Compose sidecar loopback, namespace identity, restart after rename and stopped owner verified'
