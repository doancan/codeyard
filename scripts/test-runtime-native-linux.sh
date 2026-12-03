#!/usr/bin/env bash
set -euo pipefail
bundle=$(cd "${1:?supply the Linux runtime bundle directory}" && pwd)
runtime="$bundle/codeyard-runtime"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT DOCKER_DEFAULT_PLATFORM
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT

mkdir "$tmp/context"
cat >"$tmp/context/Dockerfile" <<'DOCKERFILE'
FROM alpine:3.22.8
COPY stamp /native-stamp
ENV SERVICE=native
USER nobody
CMD ["sh","-ec","printf '%s:%s:%s:' \"$SERVICE\" \"$(id -u)\" \"$PWD\"; cat /proc/sys/kernel/random/boot_id"]
DOCKERFILE
echo native > "$tmp/context/stamp"
image=$("$runtime" build-native "$tmp/context")
boot=$(cat /proc/sys/kernel/random/boot_id)
test "$("$runtime" run --native -w /tmp -e SERVICE=host-kernel "$image")" = "host-kernel:65534:/tmp:$boot"

id=$(docker create --network none --label io.codeyard.runtime=native --memory 64m --cpus 0.5 --pids-limit 32 -u 0 "$image" sh -ec '
  trap "cat /sys/fs/cgroup/memory.max" USR2
  trap "exit 27" USR1
  trap "exit 19" TERM
  test "$(cat /native-stamp)" = native
  echo ready >>/runs
  cat /runs
  cat /sys/fs/cgroup/cpu.max /sys/fs/cgroup/memory.max /sys/fs/cgroup/pids.max
  while :; do sleep .1; done')
docker start "$id" >/dev/null
for i in {1..100}; do
    if docker logs "$id" | grep -qx '32'; then break; fi
    sleep .1
done
docker logs "$id" | grep -qx '50000 100000'
docker logs "$id" | grep -qx '67108864'
docker logs "$id" | grep -qx '32'
docker pause "$id" >/dev/null
test "$(docker inspect -f '{{.State.Paused}}' "$id")" = true
docker unpause "$id" >/dev/null
docker update --memory 96m "$id" >/dev/null
docker kill --signal USR2 "$id" >/dev/null
for i in {1..100}; do
    if docker logs "$id" | grep -qx '100663296'; then break; fi
    sleep .1
done
docker logs "$id" | grep -qx '100663296'
docker kill --signal USR1 "$id" >/dev/null
test "$(docker wait "$id")" = 27
docker start "$id" >/dev/null
for i in {1..100}; do
    if [[ $(docker logs "$id" | grep -cx ready) == 3 ]]; then break; fi
    sleep .1
done
test "$(docker logs "$id" | grep -cx ready)" = 3
docker stop -t 3 "$id" >/dev/null
test "$(docker inspect -f '{{.State.ExitCode}}' "$id")" = 19
docker rm "$id" >/dev/null
test ! -e "$tmp/store/containers/$id/native-bundle"

"$runtime" run --native --read-only --cap-drop ALL --tmpfs /scratch:mode=1777 alpine:3.22.8 sh -ec '
  if touch /unwritable 2>/dev/null; then exit 1; fi
  echo written >/scratch/value
  test "$(cat /scratch/value)" = written
  grep -q "CapEff:.*0000000000000000" /proc/self/status'
if docker create --network bridge --label io.codeyard.runtime=native alpine:3.22.8 true; then exit 1; fi
echo 'Native Linux host kernel, user, environment, writable root persistence, signals, pause, resource limits, read-only root and tmpfs verified'

# Own the engine process used for this crash test and only signal that process.
"$runtime" shutdown
"$bundle/codeyard-runtime-engine" serve >"$tmp/engine.log" 2>&1 &
owner=$!
for i in {1..100}; do
    if docker version >/dev/null 2>&1; then break; fi
    sleep .1
done
id=$(docker run -d --network none --label io.codeyard.runtime=native alpine:3.22.8 sh -ec 'echo started >>/runs; cat /runs; sleep 90')
for i in {1..100}; do
    if docker logs "$id" | grep -qx started; then break; fi
    sleep .1
done
docker logs "$id" | grep -qx started
kill -KILL "$owner"
wait "$owner" || true
"$runtime" start
test "$(docker inspect -f '{{.State.Status}}' "$id")" = exited
if runc --root "$CODEYARD_RUNTIME_STORE/native-runtime" state "$id" >/dev/null 2>&1; then exit 1; fi
docker start "$id" >/dev/null
for i in {1..100}; do
    if [[ $(docker logs "$id" | grep -cx started) == 3 ]]; then break; fi
    sleep .1
done
test "$(docker logs "$id" | grep -cx started)" = 3
docker rm -f "$id" >/dev/null
echo 'Engine loss reaped the native process and recovery retained the container filesystem'
