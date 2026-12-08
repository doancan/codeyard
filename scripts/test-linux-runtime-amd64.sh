#!/usr/bin/env bash
# Verify the kernel and workload architecture through the Docker API.
set -euo pipefail
bundle=$(realpath "${1:?supply the amd64 Linux bundle directory}")
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$bundle/codeyard-runtime-engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$bundle/codeyard-runtime-engine" start
test "$(docker info --format '{{.Architecture}}')" = x86_64
test "$(docker version --format '{{.Server.Arch}}')" = amd64
id=$(docker run -d --label io.codeyard.runtime=dedicated \
    -v state:/data busybox:1.37 sleep 180)
test "$(docker image inspect -f '{{.Architecture}}' busybox:1.37)" = amd64
docker exec "$id" sh -ec 'test "$(uname -m)" = x86_64; grep -q "^vendor_id" /proc/cpuinfo; echo amd64 >/data/value'
docker cp "$bundle/agents/codeyard-agent-x86_64-unknown-linux-musl" "$id:/tmp/workspace-agent"
docker exec "$id" chmod +x /tmp/workspace-agent
[[ $(docker exec "$id" /tmp/workspace-agent --version) =~ ^[0-9]+$ ]]
docker restart "$id" >/dev/null
docker exec "$id" sh -ec 'test "$(cat /data/value)" = amd64'
docker rm -f "$id" >/dev/null
echo "Dedicated x86-64 kernel, exec, restart and named volume verified"
