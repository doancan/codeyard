#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-offline-tmpfs.sh ENGINE}
stage=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$stage/store" DOCKER_HOST="unix://$stage/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$stage"
}
trap cleanup EXIT
"$engine" start
printf underlying >"$stage/source"
for backend in shared dedicated; do
    id=$(docker create --network none --label "io.codeyard.runtime=$backend" \
        --tmpfs /tmp --mount type=tmpfs,dst=/var/tmp alpine:3.22.8 sh -ec '
            for dir in /tmp /var/tmp; do
                test "$(stat -f -c %T "$dir")" = tmpfs
                test ! -e "$dir/offline"
                echo running >"$dir/transient"
            done')
    for dir in /tmp /var/tmp; do
        docker cp "$stage/source" "$id:$dir/offline"
        docker cp "$id:$dir/offline" "$stage/result"
        cmp "$stage/source" "$stage/result"
    done
    test "$(docker inspect -f '{{.State.Status}}' "$id")" = created
    docker start -a "$id"
    test "$(docker inspect -f '{{.State.ExitCode}}' "$id")" = 0
    for dir in /tmp /var/tmp; do
        docker cp "$id:$dir/offline" "$stage/result"
        cmp "$stage/source" "$stage/result"
        if docker cp "$id:$dir/transient" "$stage/result" 2>"$stage/error"; then exit 1; fi
        grep -F 'file does not exist' "$stage/error" >/dev/null
    done
    test "$(docker inspect -f '{{.State.Status}}' "$id")" = exited
    docker rm "$id" >/dev/null
    echo "Verified offline tmpfs paths on $backend"
done
