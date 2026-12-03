#!/usr/bin/env bash
set -euo pipefail
runtime=${1:?usage: test-runtime-builder-fallback.sh RUNTIME [DISPOSABLE_STORE]}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE=${2:-"$tmp/store"}
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
ctx="$tmp/context"
mkdir "$ctx"
tar -xzOf "$(dirname "$runtime")/guest/alpine.tar.gz" ./bin/busybox >"$ctx/busybox"
tar -xzOf "$(dirname "$runtime")/guest/alpine.tar.gz" ./lib/ld-musl-aarch64.so.1 >"$ctx/musl"
chmod 755 "$ctx"/{musl,busybox}
echo verified >"$ctx/marker"
cat >"$ctx/Custom" <<'DOCKERFILE'
FROM scratch AS first
COPY busybox /bin/busybox
COPY musl /lib/ld-musl-aarch64.so.1
RUN ["/bin/busybox", "echo", "executed-once"]
FROM first AS package
ADD marker /marker
ARG MESSAGE
LABEL result=$MESSAGE
FROM scratch
DOCKERFILE
"$runtime" builder use native
"$runtime" build --platform linux/arm64 --target package -f Custom --build-arg 'MESSAGE=selected stage' -t fallback:local "$ctx" >"$tmp/out" 2>&1 || { cat "$tmp/out"; exit 1; }
grep -F 'Using BuildKit: line 6: ADD' "$tmp/out"
test "$(grep -Ec '^#[0-9]+ [0-9.]+ executed-once$' "$tmp/out")" = 1
if grep -Fxq executed-once "$tmp/out"; then exit 1; fi
test "$("$runtime" inspect --format '{{index .Config.Labels "result"}}' fallback:local)" = 'selected stage'
test "$("$runtime" run --rm fallback:local /bin/busybox cat /marker)" = verified
test "$("$runtime" builder status)" = native

# An unsupported instruction in an unrelated stage keeps the native path.
printf 'FROM scratch AS unused\nADD marker /unused\nFROM scratch\nCOPY marker /result\n' >"$ctx/Dockerfile"
"$runtime" build -t fallback:native "$ctx"
# A real command failure must not restart the build in another backend.
printf 'FROM alpine:3.22.8\nRUN echo only-native; exit 7\n' >"$ctx/Dockerfile"
if "$runtime" build -t fallback:failed "$ctx" >"$tmp/failure" 2>&1; then exit 1; fi
grep -Fx 'only-native' "$tmp/failure"
grep -F 'exited with status 7' "$tmp/failure"
if grep -Fq 'Using BuildKit' "$tmp/failure"; then exit 1; fi

curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" http://localhost/codeyard/inventory | python3 -c '
import json,sys
builds = json.load(sys.stdin)["Builds"]
assert [(b["Builder"], b["State"]) for b in builds] == [("Native","failed"),("Native","succeeded"),("BuildKit","succeeded")], builds
print("Verified fallback, native selection and terminal failure")
'
