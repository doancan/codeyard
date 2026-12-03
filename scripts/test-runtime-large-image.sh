#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-large-image.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
dedicated=(--network none --label io.codeyard.runtime=dedicated)
shared=(--network none --label io.codeyard.runtime=shared)
# A failed cold boot must wake attached clients and leave a retained job retryable.
mkdir "$CODEYARD_RUNTIME_STORE/.shared-image-cache.disk"
touch "$CODEYARD_RUNTIME_STORE/.shared-image-cache.disk/block"
python3 - <<'CHECK'
import subprocess
p = subprocess.run(["docker", "run", "--rm", "--name", "failed-boot", "--network", "none",
                    "--label", "io.codeyard.runtime=shared", "alpine", "true"], timeout=20)
assert p.returncode == 125, p.returncode
CHECK
test -z "$(docker ps -aq --filter name=failed-boot)"
retry=$(docker create "${shared[@]}" alpine echo recovered)
if docker start "$retry"; then exit 1; fi
test "$(docker inspect -f '{{.State.Status}} {{.State.ExitCode}}' "$retry")" = 'exited 125'
rm "$CODEYARD_RUNTIME_STORE/.shared-image-cache.disk/block"
rmdir "$CODEYARD_RUNTIME_STORE/.shared-image-cache.disk"
docker start "$retry" >/dev/null
test "$(docker wait "$retry")" = 0
test "$(docker logs "$retry")" = recovered
docker rm "$retry" >/dev/null
id=$(docker run -d "${dedicated[@]}" alpine sleep 600)
docker exec "$id" sh -ec 'mkdir /payload; dd if=/dev/zero of=/payload/large bs=1M count=400 2>/dev/null; printf cache-test >>/payload/large'
expected=$(docker exec "$id" sha256sum /payload/large)
docker commit "$id" large-image:local >/dev/null
docker rm -f "$id" >/dev/null
test "$(docker run --rm "${shared[@]}" -m 64m large-image:local sha256sum /payload/large)" = "$expected"
"$engine" shutdown
"$engine" start
# Create must populate the volume even before the first workload starts.
id=$(docker create "${dedicated[@]}" -v copied:/payload:ro large-image:local)
test "$(docker run --rm "${dedicated[@]}" -v copied:/payload:ro alpine sha256sum /payload/large)" = "$expected"
docker rm "$id" >/dev/null
test ! -e "$CODEYARD_RUNTIME_STORE/.shared-image-cache.disk"
echo "400 MiB image execution and cold-cache volume initialization verified ($expected)"
