#!/usr/bin/env bash
# Exercise both directions of the shared VM's balloon with resident tmpfs pages.
set -euo pipefail
bundle=$(cd "${1:?supply the Apple Silicon runtime bundle directory}" && pwd)
tmp=$(mktemp -d /tmp/cy-balloon.XXXXXX)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$bundle/codeyard-runtime-engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$bundle/codeyard-runtime-engine" start
id=$(docker run --label io.codeyard.runtime=shared --memory 760m --network none --tmpfs /load:size=600m -d alpine sleep 180)

# Linux counts balloon pages in 4 KiB units for this arm64 guest.
wait_pages() {
    local stat=$1 minimum=$2 pages
    for ((attempt=0; attempt<30; attempt++)); do
        pages=$(docker exec "$id" awk -v stat="$stat" '$1 == stat { print $2 }' /proc/vmstat)
        if [[ -n $pages && $pages -ge $minimum ]]; then return 0; fi
        sleep 1
    done
    docker exec "$id" cat /proc/meminfo >&2
    echo "$stat: expected at least $minimum pages, got $pages" >&2
    return 1
}
wait_pages balloon_inflate 65536
docker exec "$id" sh -ec 'dd if=/dev/zero of=/load/ballast bs=1M count=440 2>/dev/null'
wait_pages balloon_deflate 65536
test "$(docker exec "$id" stat -c %s /load/ballast)" = 461373440
docker exec "$id" rm /load/ballast
wait_pages balloon_inflate 131072
echo 'Shared VM lent 256 MiB, restored it under load and lent it again.'
