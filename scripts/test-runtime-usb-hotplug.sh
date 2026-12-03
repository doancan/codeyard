#!/usr/bin/env bash
# Pass the port of a disposable test peripheral that can leave the host.
set -euo pipefail
launcher=${1:?usage: test-runtime-usb-hotplug.sh LAUNCHER PORT}
port=${2:?provide the Linux port of a test USB peripheral}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$launcher" shutdown >/dev/null 2>&1 || true
    rm -rf "$store"
}
trap cleanup EXIT
vendor=$(cat "/sys/bus/usb/devices/$port/idVendor")
product=$(cat "/sys/bus/usb/devices/$port/idProduct")
"$launcher" start
id=$(docker run -d --network none --label io.codeyard.runtime=dedicated --name usb-target alpine sleep 600)
# Nested software emulation can take several client readiness timeouts to boot.
for ((i=0;i<12;i++)); do
    if docker exec "$id" true; then break; fi
    sleep 1
done
docker exec "$id" true
started=$(docker inspect -f '{{.State.StartedAt}}' "$id")
probe='for d in /sys/bus/usb/devices/*; do
    [ -f "$d/idVendor" ] || continue
    [ "$(cat "$d/idVendor")" = "$1" ] && [ "$(cat "$d/idProduct")" = "$2" ] || continue
    node=$(printf "/dev/bus/usb/%03d/%03d" "$(cat "$d/busnum")" "$(cat "$d/devnum")")
    test -c "$node" && od -An -tx1 -N18 "$node"; exit $?
done
exit 1'
descriptor() { docker exec "$id" sh -ec "$probe" sh "$vendor" "$product"; }
if descriptor; then exit 1; fi
"$launcher" usb attach "$port" usb-target
for ((i=0;i<20;i++)); do if descriptor; then break; fi; sleep .25; done
descriptor
if "$launcher" usb attach "$port" usb-target; then exit 1; fi
"$launcher" usb detach "$port" usb-target
for ((i=0;i<20;i++)); do if ! descriptor; then break; fi; sleep .25; done
if descriptor; then exit 1; fi
docker exec "$id" true
test "$(docker inspect -f '{{.State.StartedAt}}' "$id")" = "$started"
docker rm -f "$id" >/dev/null
echo "USB attach, descriptor read and live detach passed"
