#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-network-prune.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
docker network create --label group=test primary >/dev/null
docker network create --label group=test secondary >/dev/null
docker network create --label group=test unstarted >/dev/null
old=$(docker network create --label group=test old)
docker network create --label group=test --label preserve=yes keep >/dev/null
docker network create --label group=other unrelated >/dev/null
docker network create --label group=test recent >/dev/null
client=$(docker create --label io.codeyard.runtime=dedicated --network primary --network secondary alpine sleep 180)
created=$(docker create --label io.codeyard.runtime=dedicated --network unstarted alpine true)

# A pre-timestamp store dates its networks by their original inventory files.
"$engine" shutdown
python3 - "$tmp/store/networks/$old/network.json" <<'PY'
import json, os, pathlib, sys
p = pathlib.Path(sys.argv[1])
record = json.loads(p.read_text())
del record["Created"]
p.write_text(json.dumps(record))
os.utime(p, (946684800, 946684800))
PY
"$engine" start
for invalid in 'until=bogus' 'unknown=bad'; do
    if docker network prune -f --filter "$invalid"; then exit 1; fi
done
test "$(docker network inspect -f '{{.Name}}' old)" = old
for cutoff in 0001-01-01T00:00:00Z 946684799.999999999 1999-12-31; do
    output=$(docker network prune -f --filter "until=$cutoff")
    test -z "$output"
done
output=$(docker network prune -f --filter label=group=test --filter until=1h)
test "$output" = $'Deleted Networks:\nold'
test "$(docker network inspect -f '{{.Name}}' recent)" = recent
docker start "$client" >/dev/null
docker exec "$client" sh -ec 'test -d /sys/class/net/eth1; test -d /sys/class/net/eth2'
output=$(docker network prune -f --filter label=group=test --filter 'label!=preserve=yes')
test "$output" = $'Deleted Networks:\nrecent'
docker stop -t 1 "$client" >/dev/null
output=$(docker network prune -f)
test "$output" = $'Deleted Networks:\nkeep\nunrelated'
for network in primary secondary unstarted bridge; do
    test "$(docker network inspect -f '{{.Name}}' "$network")" = "$network"
done
docker start "$client" >/dev/null
docker exec "$client" sh -ec 'test -d /sys/class/net/eth1; test -d /sys/class/net/eth2'
docker rm -f "$client" "$created" >/dev/null
output=$(docker network prune -f)
test "$output" = $'Deleted Networks:\nprimary\nsecondary\nunstarted'
test -z "$(docker network prune -f)"
test "$(docker network ls --format '{{.Name}}')" = bridge
echo "Network prune filters, legacy creation time, reserved endpoints, restart and repeat cleanup verified"
