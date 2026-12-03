#!/usr/bin/env bash
set -euo pipefail
runner=${1:?pass a runtime executable or docker-context}
backend=${2:?pass shared, dedicated, or a Docker context}
image=${3:-alpine}
tmp=$(mktemp -d)
ids=()
if [[ $runner == docker-context ]]; then
    cli=(docker --context "$backend")
    flags=()
else
    export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
    unset DOCKER_CONTEXT
    cli=(docker)
    flags=(--label "io.codeyard.runtime=$backend")
    "$runner" start
fi
d() { "${cli[@]}" "$@"; }
cleanup() {
    for id in ${ids[@]+"${ids[@]}"}; do d rm -f "$id" >/dev/null 2>&1 || true; done
    if [[ $runner != docker-context ]]; then "$runner" shutdown >/dev/null 2>&1 || true; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
# Dedicated groups currently require a member before first start.
owner=$(d create ${flags[@]+"${flags[@]}"} --network none --add-host peer.test:192.0.2.71 --dns 192.0.2.53 "$image" sleep 180)
ids+=("$owner")
if [[ $runner != docker-context && $backend == dedicated ]]; then
    reserved=$(d create --network "container:$owner" "$image" true)
    ids+=("$reserved")
fi
d start "$owner" >/dev/null
ns() { d exec "$1" readlink /proc/self/ns/net; }
start_time() { d inspect --format '{{.State.StartedAt}}' "$1"; }
before=$(start_time "$owner")
network=$(ns "$owner")
peer=$(d run -d --network "container:$owner" "$image" nc -ll -s 127.0.0.1 -p 8123 -e cat)
ids+=("$peer")
test "$(ns "$peer")" = "$network"
test "$(start_time "$owner")" = "$before"
middle=$(d run -d --network "container:$peer" "$image" sleep 180)
ids+=("$middle")
# Remove its peer as soon as Docker acknowledges the detached start.
d rm -f "$peer" >/dev/null
d run --rm --network "container:$middle" "$image" sh -ec 'grep -q peer.test /etc/hosts; grep -q 192.0.2.53 /etc/resolv.conf'
d exec -d "$middle" nc -ll -s 127.0.0.1 -p 8124 -e cat
d rm -f "$owner" >/dev/null
test "$(ns "$middle")" = "$network"
d exec "$middle" grep -q peer.test /etc/hosts
d run --rm --read-only --network "container:$middle" "$image" sh -ec '
    test "$(readlink /proc/self/ns/net)" = "$1"
    test "$(echo joined | nc -w 2 127.0.0.1 8124)" = joined
    test -f /etc/hosts && test ! -s /etc/hosts
    test -f /etc/resolv.conf && test ! -s /etc/resolv.conf
' sh "$network"
echo 'Live join preserved owner start time; nested join survived removal of intermediate and original owners'
