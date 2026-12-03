#!/usr/bin/env bash
set -euo pipefail
engine=${1:?supply the runtime engine}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
plain=$(docker create --label io.codeyard.runtime=dedicated alpine true)
baseline=$(docker diff "$plain")
if [[ -n $baseline ]]; then echo "unexpected bundled image diff: $baseline" >&2; exit 1; fi
docker rm "$plain" >/dev/null
seed=$(docker run --label io.codeyard.runtime=shared -d alpine sh -ec 'mkdir -p /fixture/remove /fixture/replace; echo first >/fixture/file; ln /fixture/file /fixture/link; echo child >/fixture/remove/child; echo child >/fixture/replace/child; ln -s /tmp /fixture/olddirlink; touch /fixture/mode; sleep 180')
for ((i=0; i<50; i++)); do docker exec "$seed" test -f /fixture/mode && break; sleep .2; done
docker commit "$seed" diff-base:local >/dev/null
docker rm -f "$seed" >/dev/null
modes=(shared dedicated)
if [[ $(uname -s) == Linux ]]; then modes+=(native); fi
for mode in "${modes[@]}"; do
    id=$(docker create --label "io.codeyard.runtime=$mode" --network none -v /mounted diff-base:local sleep 180)
    baseline=$(docker diff "$id")
    if [[ -n $baseline ]]; then echo "unexpected pristine diff: $baseline" >&2; exit 1; fi
    echo copied >"$tmp/copied"
    docker cp "$tmp/copied" "$id:/fixture/copied"
    docker diff "$id" | grep -Fx 'A /fixture/copied'
    test "$(docker inspect -f '{{.State.Status}}' "$id")" = created
    docker start "$id" >/dev/null
    docker exec "$id" sh -ec 'cp -p /fixture/file /tmp/original; echo other >/fixture/file; touch -r /tmp/original /fixture/file; rm /fixture/olddirlink; mkdir /fixture/olddirlink; touch /fixture/olddirlink/child; chmod 600 /fixture/mode; rm -rf /fixture/remove /fixture/replace; ln -s /tmp /fixture/replace; mkdir -p /fixture/new/nested; touch /fixture/new/nested/added /mounted/volume-file'
    for state in running paused exited; do
        case $state in paused) docker pause "$id" >/dev/null;; exited) docker unpause "$id" >/dev/null; docker stop -t 0 "$id" >/dev/null;; esac
        docker diff "$id" >"$tmp/diff"
        for entry in 'A /fixture/copied' 'C /fixture/file' 'C /fixture/mode' 'D /fixture/remove' 'C /fixture/replace' 'A /fixture/new/nested/added' 'C /fixture/olddirlink' 'A /fixture/olddirlink/child'; do
            grep -Fx "$entry" "$tmp/diff" || { cat "$tmp/diff" >&2; exit 1; }
        done
        if [[ $mode == native ]]; then
            grep -Fx 'C /fixture/link' "$tmp/diff"
            grep -Fx 'C /fixture' "$tmp/diff"
            if grep -Eq '^D /fixture/(replace|remove)/' "$tmp/diff"; then exit 1; fi
        fi
        if grep -q 'volume-file' "$tmp/diff"; then exit 1; fi
        test "$(docker inspect -f '{{.State.Status}}' "$id")" = "$state"
    done
    docker rm -v "$id" >/dev/null
    echo "$mode created/running/paused/exited diff verified"
done
