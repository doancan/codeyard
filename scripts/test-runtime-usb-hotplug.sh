#!/usr/bin/env bash
# Pass the port of a disposable test peripheral that can leave the host.
set -euo pipefail
launcher=${1:?usage: test-runtime-usb-hotplug.sh LAUNCHER PORT [--serial-loopback|--peer-group|--live-peer]}
port=${2:?provide the Linux port of a test USB peripheral}
mode=${3:-}
peer=
if [[ $# -gt 3 ]]; then exit 2; fi
case "$mode" in ""|--serial-loopback|--peer-group|--live-peer) ;; *) exit 2 ;; esac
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
id=$(docker create --network none --label io.codeyard.runtime=dedicated --name usb-target alpine sleep 600)
if [[ $mode == --peer-group ]]; then
    peer=$(docker create --network container:usb-target alpine sleep 600)
fi
docker start "$id" >/dev/null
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
descriptor() { docker exec "${1:-$id}" sh -ec "$probe" sh "$vendor" "$product"; }
await_descriptor() {
    for ((i=0;i<30;i++)); do if descriptor "${1:-$id}"; then return 0; fi; sleep .25; done
    descriptor "${1:-$id}"
}
if descriptor; then exit 1; fi
if [[ $mode == --live-peer ]]; then
    peer=$(docker create --network container:usb-target alpine sleep 600)
fi
if [[ -n ${peer:-} ]]; then
    docker start "$peer" >/dev/null
    if "$launcher" usb attach "$port" "$peer"; then exit 1; fi
fi
"$launcher" usb attach "$port" usb-target
await_descriptor
if [[ $mode == --serial-loopback ]]; then
    # The designated serial adapter must echo its TX line back to RX.
    serial=$(docker exec "$id" sh -ec 'for i in $(seq 1 100); do
        for tty in /dev/ttyUSB* /dev/ttyACM*; do
            if [ -c "$tty" ]; then echo "$tty"; exit; fi
        done
        sleep .1
    done; exit 1')
    docker exec --user 65534:20 "$id" timeout 20 sh -ec '
        test "$(id -u):$(id -g)" = 65534:20
        stty -F "$1" raw -echo 115200
        exec 3<>"$1"
        msg="Codeyard USB serial loopback"
        printf %s "$msg" >&3
        reply=$(dd bs=1 count="${#msg}" <&3 2>/dev/null)
        test "$reply" = "$msg"
    ' sh "$serial"
fi
if "$launcher" usb attach "$port" usb-target; then exit 1; fi
"$launcher" usb detach "$port" usb-target
for ((i=0;i<20;i++)); do if ! descriptor; then break; fi; sleep .25; done
if descriptor; then exit 1; fi
if [[ $mode == --serial-loopback ]]; then
    docker exec "$id" sh -ec 'for i in $(seq 1 100); do [ ! -e "$1" ] && exit; sleep .1; done; exit 1' sh "$serial"
    echo "Serial loopback and TTY removal passed"
fi
docker exec "$id" true
test "$(docker inspect -f '{{.State.StartedAt}}' "$id")" = "$started"
if [[ -n ${peer:-} ]]; then
    before=$(docker exec "$peer" cat /proc/sys/kernel/random/boot_id)
    "$launcher" usb attach "$port" usb-target
    await_descriptor
    docker stop -t 1 "$id" >/dev/null
    test "$(docker exec "$peer" cat /proc/sys/kernel/random/boot_id)" = "$before"
    docker exec "$peer" sh -ec 'test ! -e /dev/bus/usb'
    other=$(docker run -d --network none --label io.codeyard.runtime=dedicated alpine sleep 600)
    docker exec "$other" true
    "$launcher" usb attach "$port" "$other"
    await_descriptor "$other"
    docker start "$id" >/dev/null
    if descriptor || "$launcher" usb attach "$port" usb-target; then exit 1; fi
    "$launcher" usb detach "$port" "$other"
    docker rm -f "$peer" "$other" >/dev/null
    echo "Owner stop released USB for another VM while the sidecar stayed running"
fi
docker rm -f "$id" >/dev/null
echo "USB attach, descriptor read and live detach passed"
