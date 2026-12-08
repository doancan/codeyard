#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-buildkit.sh ENGINE [--buildx]}
tmp=$(mktemp -d)
unset DOCKER_CONTEXT DOCKER_TLS_VERIFY BUILDX_BUILDER
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
mkdir "$tmp/context"
# Include the bundled Alpine base so this build's RUN step works offline.
cp "$(dirname "$engine")/guest/alpine.tar.gz" "$tmp/context/base.tar.gz"
echo payload >"$tmp/context/message"
cat >"$tmp/context/Dockerfile" <<'DOCKERFILE'
FROM scratch
ADD base.tar.gz /
COPY message /message
ARG MARK
RUN printf '%s:%s\n' "$MARK" "$(cat /message)" >/result
CMD ["cat", "/result"]
DOCKERFILE
build() {
    # Use the Docker build endpoint. Codeyard starts upstream BuildKit in the VM.
    DOCKER_BUILDKIT=0 docker build --platform linux/arm64 --build-arg MARK=verified "$@" "$tmp/context"
}
build -t codeyard-build-check:one -t codeyard-build-check:alias
test "$(docker run --rm codeyard-build-check:alias)" = verified:payload
build -t codeyard-build-check:cached >"$tmp/build.log"
grep -q CACHED "$tmp/build.log"
test "$(docker run --rm codeyard-build-check:cached)" = verified:payload
echo 'Dockerfile COPY, RUN, build arguments, image tags and persistent BuildKit cache verified'

# The runtime command must select its own engine even with external Docker settings.
runtime="$(dirname "$engine")/codeyard-runtime"
echo excluded >"$tmp/context/omitted"
echo omitted >"$tmp/context/.dockerignore"
cp "$tmp/context/Dockerfile" "$tmp/context/Offline.Dockerfile"
cat >>"$tmp/context/Offline.Dockerfile" <<'DOCKERFILE'
COPY . /inputs
RUN test ! -e /inputs/omitted && test ! -e /sys/class/net/eth0
DOCKERFILE
DOCKER_HOST=unix:///missing-codeyard-build-test.sock DOCKER_BUILDKIT=1 "$runtime" build -f "$tmp/context/Offline.Dockerfile" --network none \
    --label 'org.codeyard.test=offline build' --build-arg MARK=offline -t codeyard-build-check:offline "$tmp/context"
test "$(docker image inspect --format '{{index .Config.Labels "org.codeyard.test"}}' codeyard-build-check:offline)" = 'offline build'
test "$(docker run --rm codeyard-build-check:offline)" = offline:payload
echo 'Runtime build command, offline RUN, context exclusions and output label verified'

if [[ ${2:-} == --buildx ]]; then
    export BUILDX_CONFIG="$tmp/buildx"
    builder=$(docker buildx create --driver docker-container "$DOCKER_HOST")
    docker buildx build --builder "$builder" --platform linux/arm64 --load \
        --build-arg MARK=buildx -t codeyard-build-check:buildx "$tmp/context"
    test "$(docker run --rm codeyard-build-check:buildx)" = buildx:payload
    docker buildx rm "$builder"
    echo 'buildx docker-container build and load verified'
fi
