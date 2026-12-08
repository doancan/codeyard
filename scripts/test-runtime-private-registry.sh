#!/usr/bin/env bash
# Test against a disposable TLS registry with Basic auth and an untrusted certificate.
# Pass a builder-reachable registry address to exercise Dockerfile FROM as well.
set -euo pipefail
engine=${1:?usage: ENGINE REGISTRY [--build]}
registry=${2:?missing registry host and port}
: "${CODEYARD_TEST_REGISTRY_PASSWORD:?missing disposable registry password}"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_CONFIG="$tmp/docker"
export DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT DOCKER_TLS_VERIFY
mkdir -p "$DOCKER_CONFIG"
# Keep login credentials in this disposable config, including on Docker Desktop.
echo '{"auths":{"example.invalid":{}}}' >"$DOCKER_CONFIG/config.json"
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$engine" start
if [[ -n ${CODEYARD_TEST_REGISTRY_RULE:-} ]]; then
    echo '{"insecure-registries":["192.0.2.0/24"]}' >"$CODEYARD_RUNTIME_STORE/daemon.json"
fi
login() { docker login "$registry" -u fixture --password-stdin; }
if printf '%s' "$CODEYARD_TEST_REGISTRY_PASSWORD" | login >"$tmp/error" 2>&1; then
    echo "unexpectedly authenticated without a registry exception" >&2
    exit 1
fi
python3 -c 'import json,sys; json.dump({"insecure-registries":[sys.argv[1]]},sys.stdout)' "${CODEYARD_TEST_REGISTRY_RULE:-$registry}" >"$CODEYARD_RUNTIME_STORE/daemon.json"
if echo incorrect | login >"$tmp/error" 2>&1; then exit 1; fi
printf '%s' "$CODEYARD_TEST_REGISTRY_PASSWORD" | login
marker=$(python3 -c 'import uuid;print(uuid.uuid4().hex)')
tag="$registry/codeyard/private:$marker"
source=$(docker run -d --network none alpine sleep 120)
docker exec "$source" sh -c "echo $marker >/marker"
docker commit "$source" "$tag" >/dev/null
docker rm -f "$source" >/dev/null
docker push "$tag"
docker rmi "$tag" >/dev/null
if [[ ${3:-} == --build ]]; then
    mkdir "$tmp/context"
    printf 'FROM %s\nRUN cp /marker /built\n' "$tag" >"$tmp/context/Dockerfile"
    build() { DOCKER_BUILDKIT=0 docker build --pull --no-cache -t cy-private-built "$tmp/context"; }
    expect_untrusted_build() {
        if build >"$tmp/error" 2>&1; then return 1; fi
        grep -Eiq 'x509|certificate' "$tmp/error" || { cat "$tmp/error" >&2; return 1; }
    }
    if [[ -n ${CODEYARD_TEST_REGISTRY_RULE:-} ]]; then expect_untrusted_build; fi
fi
docker pull "$tag"
test "$(docker run --rm --network none "$tag" cat /marker)" = "$marker"
if [[ ${3:-} == --build ]]; then
    build
    test "$(docker run --rm --network none cy-private-built cat /built)" = "$marker"
fi
printf '{}\n' >"$CODEYARD_RUNTIME_STORE/daemon.json"
if printf '%s' "$CODEYARD_TEST_REGISTRY_PASSWORD" | login >"$tmp/error" 2>&1; then exit 1; fi
if [[ ${3:-} == --build && -n ${CODEYARD_TEST_REGISTRY_RULE:-} ]]; then expect_untrusted_build; fi
echo 'Private registry TLS policy reload, login, push and executable pull verified'
