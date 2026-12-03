#!/usr/bin/env bash
# Requires the Docker CLI and gzip, bzip2, xz and zstd encoders.
set -euo pipefail
engine=${1:?usage: test-runtime-compressed-load.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
container=$("$engine" run --shared -d alpine sleep 300)
"$engine" exec "$container" sh -c 'printf archive-payload >/payload'
image=$(docker commit "$container" archive-test:main)
docker tag archive-test:main archive-test:alias
docker save archive-test:main archive-test:alias -o "$tmp/images.tar"
base=$(docker image inspect --format '{{.Id}}' alpine)
for codec in gzip bzip2 xz zstd; do
    "$codec" -1 -c "$tmp/images.tar" > "$tmp/compressed"
    docker tag alpine archive-test:main
    docker tag alpine archive-test:alias
    python3 - "$tmp/compressed" "$tmp/truncated" <<'PY'
from pathlib import Path
import sys
Path(sys.argv[2]).write_bytes(Path(sys.argv[1]).read_bytes()[:-8])
PY
    if docker load -i "$tmp/truncated" >"$tmp/load.log" 2>&1; then
        echo "truncated $codec archive unexpectedly loaded" >&2
        exit 1
    fi
    for tag in main alias; do
        test "$(docker image inspect --format '{{.Id}}' "archive-test:$tag")" = "$base"
    done
    docker load <"$tmp/compressed" >/dev/null
    for tag in main alias; do
        test "$(docker image inspect --format '{{.Id}}' "archive-test:$tag")" = "$image"
    done
    test "$("$engine" run --shared --network none archive-test:alias cat /payload)" = archive-payload
    echo "$codec image load and truncated archive checks passed"
done
