#!/usr/bin/env bash
set -euo pipefail
engine=${1:?pass a runtime engine executable}
export PEER_RUNTIME_BACKEND=${2:-shared}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$engine" start
cat >"$tmp/compose.yaml" <<'YAML'
services:
  main:
    image: alpine
    labels:
      io.codeyard.runtime: ${PEER_RUNTIME_BACKEND}
    extra_hosts: ["peer-check.test=192.0.2.71"]
    dns: ["192.0.2.53"]
    command: ["nc", "-ll", "-s", "127.0.0.1", "-p", "8787", "-e", "/bin/cat"]
  sidecar:
    image: alpine
    network_mode: "service:main"
    command: ["nc", "-ll", "-s", "127.0.0.1", "-p", "8788", "-e", "/bin/cat"]
YAML
compose=("$(dirname "$engine")/codeyard-compose" --project-name peercheck -f "$tmp/compose.yaml")
"${compose[@]}" up -d
main=$("${compose[@]}" ps -q main)
sidecar=$("${compose[@]}" ps -q sidecar)
echo_check='test "$(echo sidecar-ok | nc -w 2 127.0.0.1 8787)" = sidecar-ok'
docker exec "$sidecar" sh -ec "$echo_check"
docker exec "$sidecar" grep -F peer-check.test /etc/hosts
docker exec "$sidecar" grep -F "nameserver 192.0.2.53" /etc/resolv.conf
test "$(docker exec "$main" readlink /proc/self/ns/net)" = "$(docker exec "$sidecar" readlink /proc/self/ns/net)"
docker run --rm --network "container:$main" alpine sh -ec "$echo_check"
if docker network connect peercheck_default "$sidecar" >/dev/null 2>&1; then
    echo "Assigned an independent endpoint to a sidecar" >&2
    exit 1
fi
if docker create --network "container:$main" -p 8787 alpine true >/dev/null 2>&1; then
    echo "Published a port from a sidecar" >&2
    exit 1
fi
docker stop "$sidecar" >/dev/null
docker exec "$main" sh -ec "$echo_check"
docker rename "$main" peer-renamed
docker start "$sidecar" >/dev/null
docker exec "$sidecar" sh -ec "$echo_check"
# Docker pins the running sidecar to the old namespace. Its own listener
# survives an owner restart. Restarting the sidecar joins the new namespace.
namespace() { docker exec "$1" readlink /proc/self/ns/net; }
old=$(namespace "$main")
test "$(namespace "$sidecar")" = "$old"
side_echo='test "$(echo sidecar-alive | nc -w 2 127.0.0.1 8788)" = sidecar-alive'
docker exec "$main" sh -ec "$side_echo"
docker restart -t 1 "$main" >/dev/null
test "$(namespace "$main")" != "$old"
test "$(namespace "$sidecar")" = "$old"
docker exec "$sidecar" sh -ec "$side_echo"
docker exec "$main" sh -ec "$echo_check"
if docker exec "$sidecar" sh -ec "$echo_check"; then
    echo "Running sidecar unexpectedly reached the restarted owner" >&2
    exit 1
fi
docker restart -t 1 "$sidecar" >/dev/null
test "$(namespace "$sidecar")" = "$(namespace "$main")"
docker exec "$sidecar" sh -ec "$echo_check"
boot_before_stop=$(docker exec "$sidecar" cat /proc/sys/kernel/random/boot_id)
docker stop "$main" >/dev/null
test "$(docker exec "$sidecar" cat /proc/sys/kernel/random/boot_id)" = "$boot_before_stop"
docker stop "$sidecar" >/dev/null
if docker start "$sidecar" >/dev/null 2>&1; then
    echo "Started a sidecar with a stopped network owner" >&2
    exit 1
fi
echo 'Compose sidecar loopback, namespace identity, rename, namespace lifetime across restart and stopped owner verified'

if [[ "$PEER_RUNTIME_BACKEND" == dedicated ]]; then
    "$engine" vm-settings set --cpus 2 >/dev/null
    docker start "$main" >/dev/null
    test "$(docker exec "$main" cat /proc/sys/kernel/random/boot_id)" != "$boot_before_stop"
    test "$(docker exec "$main" grep -c '^processor' /proc/cpuinfo)" = 2
    docker stop "$main" >/dev/null
    "$engine" vm-settings reset >/dev/null
    echo 'Last member stop released the dedicated VM; next boot applied updated CPU settings'

    printf 'saved in owner root\n' >"$tmp/marker"
    docker cp "$tmp/marker" "$main:/peer-marker"
    "$engine" shutdown
    "$engine" start
    docker start "$main" "$sidecar" >/dev/null
    docker exec "$sidecar" sh -ec "$echo_check"
    test "$(docker exec "$main" cat /peer-marker)" = 'saved in owner root'
    boot=$(docker exec "$main" cat /proc/sys/kernel/random/boot_id)
    test "$(docker exec "$sidecar" cat /proc/sys/kernel/random/boot_id)" = "$boot"
    other=$(docker run --rm --network none --label io.codeyard.runtime=shared alpine cat /proc/sys/kernel/random/boot_id)
    test "$other" != "$boot"
    docker commit "$main" peer-snapshot:local >/dev/null
    test "$(docker run --rm --network "container:$main" peer-snapshot:local cat /peer-marker)" = 'saved in owner root'
    docker rm -f "$main" >/dev/null
    docker exec "$sidecar" sh -ec "$side_echo"
    docker rm -f "$sidecar" >/dev/null
    test ! -e "$CODEYARD_RUNTIME_STORE/peer-groups/$main"
    echo 'Dedicated group persistence, separate kernel, image access and final cleanup verified'

    # Create directly with Docker's implicit bridge and a named directory mount.
    mkdir "$tmp/data"
    echo volume-marker >"$tmp/data/input"
    docker volume create --opt type=none --opt o=bind --opt "device=$tmp/data" peer-data >/dev/null
    main=$(docker create --name direct-owner --label io.codeyard.runtime=dedicated -v peer-data:/data alpine nc -ll -s 127.0.0.1 -p 8123 -e /bin/cat)
    sidecar=$(docker create --network container:direct-owner -v peer-data:/data:ro alpine sleep 180)
    "$engine" shutdown
    "$engine" start
    docker start "$main" "$sidecar" >/dev/null
    docker exec "$sidecar" sh -ec 'test "$(echo direct-docker | nc -w 2 127.0.0.1 8123)" = direct-docker'
    docker exec "$main" sh -ec 'ip route | grep -q "^default"; cat /data/input >/data/output'
    docker exec "$sidecar" sh -ec 'test "$(cat /data/output)" = volume-marker; if touch /data/unwanted; then exit 1; fi'
    grep -Fxq volume-marker "$tmp/data/output"
    docker rm -f "$main" "$sidecar" >/dev/null
    test ! -d "$CODEYARD_RUNTIME_STORE/peer-groups/$main"
    echo 'Direct Docker group on the default bridge and named bind volume verified'
fi
