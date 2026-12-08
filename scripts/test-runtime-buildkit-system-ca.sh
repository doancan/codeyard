#!/usr/bin/env bash
# Run on a Debian-family Linux engine with a guest-reachable test registry.
# Mount a private copy of the system CA bundle for the engine and its children.
set -euo pipefail
engine=${1:?usage: ENGINE REGISTRY PUBLIC_CA}
registry=${2:?missing registry authority}
ca=${3:?missing public CA}
: "${CODEYARD_TEST_REGISTRY_PASSWORD:?missing disposable registry password}"
if [[ ${4:-} != --private-mount ]]; then
    exec unshare --mount --propagation private "$0" "$engine" "$registry" "$ca" --private-mount
fi
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock" DOCKER_CONFIG="$tmp/docker"
unset DOCKER_CONTEXT DOCKER_TLS_VERIFY SSL_CERT_FILE SSL_CERT_DIR
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    umount /etc/ssl/certs
    rm -rf "$tmp"
}
bundle=/etc/ssl/certs/ca-certificates.crt
cp "$bundle" "$tmp/original"
cp -a /etc/ssl/certs "$tmp/certs"
# Replace a distribution symlink with a private regular file before writing.
rm -f "$tmp/certs/ca-certificates.crt"
cat "$tmp/original" "$ca" >"$tmp/certs/ca-certificates.crt"
mount --bind "$tmp/certs" /etc/ssl/certs
trap cleanup EXIT
mkdir -p "$DOCKER_CONFIG" "$tmp/base" "$tmp/build"
printf '%s\n' '{"auths":{"example.invalid":{}}}' >"$DOCKER_CONFIG/config.json"
if [[ -n ${CODEYARD_TEST_IMAGE_CACHE:-} ]]; then
    mkdir -p "$CODEYARD_RUNTIME_STORE"
    cp -a "$CODEYARD_TEST_IMAGE_CACHE" "$CODEYARD_RUNTIME_STORE/images"
fi
mkdir -p "$tmp/roots"
export SSL_CERT_DIR="$tmp/roots"
"$engine" start
printf '%s' "$CODEYARD_TEST_REGISTRY_PASSWORD" | docker login "$registry" -u fixture --password-stdin
marker=$(cat /proc/sys/kernel/random/uuid)
tag="$registry/test/buildkit:$marker"
printf '%s\n' "$marker" >"$tmp/base/marker"
printf 'FROM alpine\nCOPY marker /marker\n' >"$tmp/base/Dockerfile"
"$engine" build --builder native -t "$tag" "$tmp/base"
docker push "$tag"
docker rmi "$tag"
printf 'FROM %s\nRUN cp /marker /built\n' "$tag" >"$tmp/build/Dockerfile"
build() { DOCKER_BUILDKIT=0 docker build --pull --no-cache -t ca-result "$tmp/build"; }
build
test "$(docker run --rm --network none ca-result cat /built)" = "$marker"
cat "$tmp/original" >"$bundle"
if build >"$tmp/error" 2>&1; then echo 'build accepted removed CA' >&2; exit 1; fi
grep -Ei 'certificate signed by unknown authority' "$tmp/error" || { cat "$tmp/error" >&2; exit 1; }
# The bundle now has its original contents. Add only a directory entry.
cp "$ca" "$tmp/roots/enterprise.pem"
build
test "$(docker run --rm --network none ca-result cat /built)" = "$marker"
rm "$tmp/roots/enterprise.pem"
if build >"$tmp/error" 2>&1; then echo 'build accepted removed directory CA' >&2; exit 1; fi
grep -Ei 'certificate signed by unknown authority' "$tmp/error" || { cat "$tmp/error" >&2; exit 1; }
# The engine reads the default directories when SSL_CERT_DIR is unset.
"$engine" shutdown
unset SSL_CERT_DIR
"$engine" start
install -m 644 "$ca" "$tmp/certs/codeyard-fixture.pem"
build
test "$(docker run --rm --network none ca-result cat /built)" = "$marker"
rm "$tmp/certs/codeyard-fixture.pem"
if build >"$tmp/error" 2>&1; then echo 'build accepted removed default directory CA' >&2; exit 1; fi
grep -Ei 'certificate signed by unknown authority' "$tmp/error" || { cat "$tmp/error" >&2; exit 1; }
test ! -e "$CODEYARD_RUNTIME_STORE/daemon.json"
echo 'Managed BuildKit resolved authenticated FROM using the system bundle, SSL_CERT_DIR and the default certificate directory independently and rejected each after removal'
