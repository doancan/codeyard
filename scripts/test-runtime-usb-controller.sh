#!/usr/bin/env bash
# Exercise the virtual USB bus without assigning any host peripherals.
set -euo pipefail
engine=${1:?usage: test-runtime-usb-controller.sh ENGINE}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$store"
}
trap cleanup EXIT
"$engine" start
probe='set -eu
count=0
for hub in /sys/bus/usb/devices/usb*; do
    test "$(cat "$hub/bDeviceClass")" = 09
    node=$(printf "/dev/bus/usb/%03d/%03d" "$(cat "$hub/busnum")" "$(cat "$hub/devnum")")
    test -c "$node"
    # Match the USB device descriptor from the character node with sysfs.
    dd if="$node" of=/dev/shm/node bs=18 count=1 2>/dev/null
    dd if="$hub/descriptors" of=/dev/shm/descriptor bs=18 count=1 2>/dev/null
    test "$(wc -c </dev/shm/node)" -eq 18
    cmp /dev/shm/node /dev/shm/descriptor
    printf "%s %s:%s\n" "$node" "$(cat "$hub/idVendor")" "$(cat "$hub/idProduct")"
    count=$((count+1))
done
test "$count" -gt 0'
id=$(docker create --label io.codeyard.runtime=dedicated --network none --read-only alpine sh -ec "$probe")
for pass in 1 2; do
    docker start "$id" >/dev/null
    code=$(docker wait "$id")
    if [[ $code != 0 ]]; then docker logs "$id" >&2; exit 1; fi
done
docker logs "$id"
docker rm "$id" >/dev/null

owner=$(docker create --label io.codeyard.runtime=dedicated --network none --read-only alpine sleep 240)
peer=$(docker create --network "container:$owner" alpine sleep 240)
docker start "$owner" "$peer" >/dev/null
docker exec "$owner" sh -ec "$probe"
docker exec "$peer" sh -ec 'test ! -e /dev/bus/usb'
docker rm -f "$owner" >/dev/null
docker exec "$peer" sh -ec 'test ! -e /dev/bus/usb'
docker rm -f "$peer" >/dev/null
docker run --rm --label io.codeyard.runtime=shared alpine sh -ec 'test ! -e /dev/bus/usb'
echo "Private VM owner read USB descriptors while the sidecar and shared workload had no USB nodes"
