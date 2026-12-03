#!/usr/bin/env bash
# Run with a packaged engine and the Docker CLI on PATH.
set -euo pipefail
engine=${1:?usage: test-runtime-volumes-from.sh ENGINE [shared|dedicated|native]}
mode=${2:-shared}
work=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$work/store" DOCKER_HOST="unix://$work/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    if [[ $? != 0 ]]; then tail -20 "$CODEYARD_RUNTIME_STORE/engine.log" >&2 || true; fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$work"
}
trap cleanup EXIT
"$engine" start
mkdir "$work/bind"
echo host > "$work/bind/value"
opts=(--label "io.codeyard.runtime=$mode" --network none)
docker run -d "${opts[@]}" --name source -v named:/named -v /anon -v "$work/bind:/bound:ro" \
    --tmpfs /scratch alpine sleep 300 >/dev/null
docker exec source sh -ec 'echo named >/named/value; echo anonymous >/anon/value'
anon=$(docker inspect -f '{{range .Mounts}}{{if eq .Destination "/anon"}}{{.Name}}{{end}}{{end}}' source)
test -n "$anon"
live=("${opts[@]}")
if [[ $mode == dedicated ]]; then
    # An ext4 block volume supports one guest kernel at a time.
    live=(--label io.codeyard.runtime=dedicated --network container:source)
fi
docker run --rm "${live[@]}" --volumes-from source:ro alpine sh -ec '
    test "$(cat /named/value /anon/value /bound/value)" = "$(printf "named\nanonymous\nhost")"
    for p in named anon bound; do ! touch "/$p/probe" || exit 1; done
    ! grep -q " /scratch " /proc/mounts'
docker run --rm "${live[@]}" --volumes-from source:rw alpine sh -ec '
    echo changed >/named/value; ! touch /bound/probe'
docker exec source grep -Fx changed /named/value
docker stop -t 1 source >/dev/null
docker create "${opts[@]}" --volumes-from source --name child alpine sleep 240 >/dev/null
test "$(docker inspect -f '{{json .HostConfig.VolumesFrom}}' child)" = '["source"]'
docker rm -v source >/dev/null
"$engine" shutdown
"$engine" start
docker start child >/dev/null
docker exec child sh -ec 'grep -Fx changed /named/value; grep -Fx anonymous /anon/value; grep -Fx host /bound/value'
docker stop -t 1 child >/dev/null
docker create "${opts[@]}" --name heir --volumes-from child:ro -v override:/named alpine sh -ec '
    test ! -e /named/value; touch /named/override; grep -Fx anonymous /anon/value; ! touch /anon/probe' >/dev/null
docker rm -v child >/dev/null
docker start -a heir
test "$(docker inspect -f '{{.State.ExitCode}}' heir)" = 0
docker rm -v heir >/dev/null
if docker volume inspect "$anon" >/dev/null 2>&1; then echo "anonymous volume survived last rm -v" >&2; exit 1; fi
docker volume inspect named override >/dev/null
# Host directories can also be inherited between independent, simultaneously running VMs.
mkdir "$work/second"
echo second > "$work/second/value"
docker run -d "${opts[@]}" --name first -v "$work/bind:/bound:ro" alpine sleep 120 >/dev/null
docker create "${opts[@]}" --name second -v "$work/second:/bound" alpine true >/dev/null
docker run --rm "${opts[@]}" --volumes-from first alpine grep -Fx host /bound/value
docker run --rm "${opts[@]}" --volumes-from first --volumes-from second alpine sh -ec '
    grep -Fx second /bound/value; echo written >/bound/written'
grep -Fx written "$work/second/written"
docker rm -f first second >/dev/null
if docker create --volumes-from absent alpine true >"$work/error" 2>&1; then exit 1; fi
grep -F 'No such container: absent' "$work/error"
echo "$mode: live access, read-only inheritance, stopped-source handoff, restart and last-owner removal passed"
