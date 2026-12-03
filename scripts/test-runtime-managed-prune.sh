#!/usr/bin/env bash
# Use an isolated store to verify persistent workloads survive general cleanup.
set -euo pipefail
runner=${1:?usage: test-runtime-managed-prune.sh RUNTIME [--cluster]}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$runner" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
machine=("$runner" machine)
"${machine[@]}" create keep --distro alpine
"${machine[@]}" exec keep sh -ec 'echo retained > /root/prune-marker'
"${machine[@]}" stop keep
if [[ ${2:-} == --cluster ]]; then
    "$runner" k8s start
    "$runner" k8s kubectl create configmap prune-marker --from-literal=value=retained
    "$runner" k8s stop
fi
cache="$CODEYARD_RUNTIME_STORE/builder/root-volume"
mkdir -p "$cache"
dd if=/dev/zero of="$cache/ext4.disk" bs=1024 count=4 2>/dev/null
for kind in container system; do
    ordinary=$(docker create --network none alpine true)
    docker "$kind" prune -f | grep -F "$ordinary"
    docker inspect codeyard-machine-keep >/dev/null
    test -s "$cache/ext4.disk"
    if [[ ${2:-} == --cluster ]]; then
        test "$("$runner" k8s status)" = exited
    fi
done
python3 - "$cache" <<'PYCACHE'
import fcntl, json, os, subprocess, sys
from pathlib import Path
cache = Path(sys.argv[1])
disk = cache / "ext4.disk"
def prune():
    return json.loads(subprocess.check_output(["curl", "-fsS", "--unix-socket",
        os.environ["CODEYARD_RUNTIME_STORE"] + "/docker.sock", "-X", "POST", "http://localhost/build/prune?all=1"]))
with (cache / ".lock").open("a") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    assert prune()["SpaceReclaimed"] == 0 and disk.exists()
size = disk.stat().st_blocks * 512
result = prune()
assert not disk.exists() and result["SpaceReclaimed"] == size and result["CachesDeleted"] == ["codeyard-buildkit"]
PYCACHE
"${machine[@]}" start keep
test "$("${machine[@]}" exec keep cat /root/prune-marker)" = retained
"${machine[@]}" delete keep
test "$("${machine[@]}" list --json)" = '[]'
echo "Ordinary containers pruned, stopped machine and its file preserved through both cleanup commands"
if [[ ${2:-} == --cluster ]]; then
    "$runner" k8s start
    test "$("$runner" k8s kubectl get configmap prune-marker -o 'jsonpath={.data.value}')" = retained
    "$runner" k8s delete
    test "$("$runner" k8s status)" = absent
    echo "Stopped cluster preserved its config map until explicit deletion"
fi
