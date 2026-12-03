#!/usr/bin/env bash
set -euo pipefail
runner=${1:?pass a runtime executable or docker-context}
backend=${2:?pass shared, dedicated, or a Docker context}
image=${3:-alpine}
setup=${4:-}
owner_network=${5:-none}
if [[ -z $setup ]]; then
    setup=standalone
    if [[ $runner != docker-context && $backend == dedicated && $(uname -s) == Linux && $(uname -m) != aarch64 ]]; then setup=predeclared; fi
fi
case "$setup" in standalone|predeclared) ;; *) echo "expected standalone or predeclared" >&2; exit 2 ;; esac
tmp=$(mktemp -d)
ids=()
project=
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
    if [[ -n $project ]]; then d network rm "$project" >/dev/null 2>&1 || true; fi
    if [[ $runner != docker-context ]]; then "$runner" shutdown >/dev/null 2>&1 || true; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
if [[ $owner_network == project ]]; then
    project=$(d network create "cy-peer-${tmp##*/}")
    owner_network=$project
fi
# Standalone mode must start the owner before creating any other container.
owner=$(d create ${flags[@]+"${flags[@]}"} --network "$owner_network" --add-host peer.test:192.0.2.71 --dns 192.0.2.53 "$image" sleep 180)
ids+=("$owner")
if [[ $setup == predeclared ]]; then
    reserved=$(d create --network "container:$owner" "$image" true)
    ids+=("$reserved")
fi
d start "$owner" >/dev/null
ns() { d exec "$1" readlink /proc/self/ns/net; }
start_time() { d inspect --format '{{.State.StartedAt}}' "$1"; }
before=$(start_time "$owner")
network=$(ns "$owner")
# PID 1 is sleep in this workload. Its start tick and kernel boot ID identify this instance.
owner_process() { d exec "$owner" sh -ec 'cat /proc/sys/kernel/random/boot_id; cut -d" " -f22 /proc/1/stat'; }
original_process=$(owner_process)
if [[ $owner_network != host && $owner_network != none ]]; then
    owner_address=$(d exec "$owner" ip -o -4 addr show scope global | awk '{print $4}')
    test -n "$owner_address"
fi
if [[ $runner != docker-context && $backend == dedicated && $setup == standalone ]]; then
    other_boot=$(d run --rm --network "$owner_network" "${flags[@]}" "$image" cat /proc/sys/kernel/random/boot_id)
    test "$other_boot" != "${original_process%%$'\n'*}"
fi
d exec -d "$owner" nc -ll -s 127.0.0.1 -p 8122 -e cat
probe_owner() { d exec "$1" sh -ec 'test "$(echo owner-ready | nc -w 2 127.0.0.1 8122)" = owner-ready'; }
for ((i=0; i<40; i++)); do
    if probe_owner "$owner"; then break; fi
    sleep 0.25
done
probe_owner "$owner"
peer=$(d run -d --network "container:$owner" "$image" nc -ll -s 127.0.0.1 -p 8123 -e cat)
ids+=("$peer")
test "$(ns "$peer")" = "$network"
probe_owner "$peer"
if [[ -n ${owner_address:-} ]]; then
    test "$(d exec "$peer" ip -o -4 addr show scope global | awk '{print $4}')" = "$owner_address"
    if [[ $runner != docker-context && $backend == dedicated ]]; then
        address=${owner_address%/*}
        d exec -d "$peer" nc -ll -s "$address" -p 8125 -e cat
        d run --rm --network "$owner_network" --label io.codeyard.runtime=shared "$image" sh -ec '
            test "$(echo cross-vm | nc -w 3 "$1" 8125)" = cross-vm
        ' sh "$address"
    fi
fi
test "$(owner_process)" = "$original_process"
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
