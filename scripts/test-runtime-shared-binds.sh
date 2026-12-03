#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-shared-binds.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
cleanup() {
    if (( $? != 0 )); then
        cat "$tmp/store/engine.log" >&2 || true
        docker logs writer >&2 || true
        docker logs reader >&2 || true
    fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$engine" start
mkdir "$tmp/work tree" "$tmp/next"
echo host >"$tmp/work tree/input"
run=(docker run -d --label io.codeyard.runtime=shared --network none)
"${run[@]}" --name anchor alpine sleep 180
boot=$(docker exec anchor cat /proc/sys/kernel/random/boot_id)
"${run[@]}" --name writer -v "$tmp/work tree:/work" alpine sleep 180
docker exec writer sh -ec 'test "$(cat /work/input)" = host; mkdir /work/build; echo guest >/work/build/result; mv /work/build/result /work/result'
test "$(cat "$tmp/work tree/result")" = guest
"${run[@]}" --name reader -v "$tmp/work tree:/view:ro" alpine sleep 180
docker exec reader sh -ec 'test "$(cat /view/result)" = guest; ! touch /view/forbidden'
echo edited >"$tmp/work tree/input"
test "$(docker exec reader cat /view/input)" = edited
test "$(docker exec reader cat /proc/sys/kernel/random/boot_id)" = "$boot"
docker rm -f writer
docker exec reader test -f /view/result
"${run[@]}" --name replacement -v "$tmp/next:/work" alpine sh -ec 'echo next >/work/value'
test "$(docker wait replacement)" = 0
test "$(cat "$tmp/next/value")" = next
test ! -e "$tmp/work tree/value"
echo "Live bind attachment, host and container writes, read-only access and slot reuse verified"
