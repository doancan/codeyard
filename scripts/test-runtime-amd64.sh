#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-amd64.sh ENGINE [--build]}
tmp=$(mktemp -d)
unset DOCKER_CONTEXT DOCKER_TLS_VERIFY
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
cleanup() {
    if (( $? != 0 )); then
        if [[ -n ${id:-} ]]; then docker logs "$id" >&2 || true; fi
        cat "$tmp/store/engine.log" >&2 || true
    fi
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$engine" start
image=alpine:3.22
docker pull --platform linux/amd64 "$image" >"$tmp/pull"
index=$(sed -n 's/^Digest: //p' "$tmp/pull")
[[ "$index" =~ ^sha256:[0-9a-f]{64}$ ]]
pinned="${image%:*}@$index"
for arch in arm64 amd64; do
    docker pull --platform "linux/$arch" "$pinned" >"$tmp/pull"
    grep -Fxq "Digest: $index" "$tmp/pull"
    test "$(docker image inspect -f '{{.Architecture}}' "$pinned")" = "$arch"
    case $arch in arm64) machine=aarch64 ;; amd64) machine=x86_64 ;; esac
    test "$(docker run --rm --platform "linux/$arch" --network none "$pinned" uname -m)" = "$machine"
done
test "$(docker image inspect -f '{{.Architecture}}' "$image")" = amd64
launcher="$(dirname "$engine")/codeyard-runtime"
test "$(DOCKER_DEFAULT_PLATFORM=linux/amd64 "$launcher" run --shared --pull=never "$image" uname -m)" = x86_64
test "$(DOCKER_DEFAULT_PLATFORM=linux/amd64 "$launcher" run --platform linux/arm64 --pull=never alpine:3.22.8 uname -m)" = aarch64
if DOCKER_DEFAULT_PLATFORM=linux/amd64 "$launcher" run --pull=never alpine:3.22.8 true >"$tmp/mismatch" 2>&1; then exit 1; fi
grep -q 'No such image for linux/amd64' "$tmp/mismatch"
native=$(docker run -d --network none --label io.codeyard.runtime=shared alpine sleep 180)
for mode in shared dedicated; do
    id=$(docker run -d --platform linux/amd64 --network none --label "io.codeyard.runtime=$mode" "$image" \
        sh -ec 'uname -m >/arch.tmp; mv /arch.tmp /architecture; exec sleep 180')
    test "$(docker exec "$id" sh -ec 'for i in 1 2 3 4 5; do test ! -f /architecture || exec cat /architecture; sleep 1; done; exit 1')" = x86_64
    test "$(docker exec "$id" uname -m)" = x86_64
    test "$(docker exec "$id" /lib/ld-musl-x86_64.so.1 /bin/busybox echo dynamic)" = dynamic
    if [[ $mode == shared ]]; then
        test "$(docker exec "$native" uname -m)" = aarch64
        test "$(docker exec "$native" cat /proc/sys/kernel/random/boot_id)" = "$(docker exec "$id" cat /proc/sys/kernel/random/boot_id)"
    fi
    docker rm -f "$id" >/dev/null
done
echo 'amd64 startup, exec, dynamic linking and a native arm64 peer verified'

if [[ ${2:-} == --build ]]; then
    mkdir "$tmp/context"
    cat >"$tmp/context/Dockerfile" <<'DOCKERFILE'
FROM alpine:3.22
RUN uname -m >/built-for
CMD ["cat", "/built-for"]
DOCKERFILE
    DOCKER_BUILDKIT=0 docker build --platform linux/amd64 -t amd64-check:local "$tmp/context"
    test "$(docker image inspect -f '{{.Architecture}}' amd64-check:local)" = amd64
    test "$(docker run --rm --platform linux/amd64 amd64-check:local)" = x86_64
    echo 'amd64 Dockerfile RUN, image platform and execution verified'
fi
