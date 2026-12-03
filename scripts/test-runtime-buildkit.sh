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

if [[ ${2:-} == --buildx ]]; then
    export BUILDX_CONFIG="$tmp/buildx"
    builder=$(docker buildx create --driver docker-container "$DOCKER_HOST")
    docker buildx build --builder "$builder" --platform linux/arm64 --load \
        --build-arg MARK=buildx -t codeyard-build-check:buildx "$tmp/context"
    test "$(docker run --rm codeyard-build-check:buildx)" = buildx:payload
    docker buildx rm "$builder"
    echo 'buildx docker-container build and load verified'
fi
