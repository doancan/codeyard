#!/usr/bin/env bash
set -euo pipefail
engine=${1:?supply the engine path}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
if docker create --cpu-shares 262145 alpine true; then exit 1; fi
for config in light:256 heavy:4096; do
    docker run -d --label io.codeyard.runtime=shared --network none --name "${config%:*}" \
        --cpu-shares "${config#*:}" alpine sh -c 'while :; do :; done' >/dev/null
done
# Both busy loops compete on one shared vCPU. Sample the kernel CPU usage counters.
check_priority() {
    python3 - "$tmp/store/docker.sock" "$1" "$2" <<'PY'
import json
import subprocess
import sys
import time

def usage(name):
    raw = subprocess.check_output(["curl", "-fsS", "--unix-socket", sys.argv[1],
                                   f"http://localhost/containers/{name}/stats?stream=false"])
    return json.loads(raw)["cpu_stats"]["cpu_usage"]["total_usage"]

fast, slow = sys.argv[2:]
before = [usage(fast), usage(slow)]
time.sleep(3)
high, low = usage(fast) - before[0], usage(slow) - before[1]
assert high > 2 * low and low > 0, (fast, high, slow, low)
print(f"{fast} used {high / low:.1f} times the CPU time of {slow}")
PY
}
check_priority heavy light
docker update --cpu-shares 4096 light >/dev/null
docker update --cpu-shares 256 heavy >/dev/null
check_priority light heavy
docker rm -f light heavy >/dev/null
docker run -d --label io.codeyard.runtime=dedicated --name single --network none -c 1024 alpine sleep 120 >/dev/null
docker exec single true
docker update --cpu-shares 2048 --cpus 0.5 single >/dev/null
docker restart single >/dev/null
docker exec single true
test "$(docker inspect -f '{{.HostConfig.CpuShares}}' single)" = 2048
docker rm -f single >/dev/null
