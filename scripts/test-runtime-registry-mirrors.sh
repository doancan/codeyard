#!/usr/bin/env bash
# Usage: test-runtime-registry-mirrors.sh ENGINE WRITABLE_REGISTRY [BUILDER_FACING_REGISTRY]
set -euo pipefail
engine=${1:?missing engine}
registry=${2:?missing writable registry}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$engine" start
repo="cy-mirror-$(python3 -c 'import uuid;print(uuid.uuid4().hex)')"
tag="$registry/library/$repo:test"
source=$(docker run -d --network none alpine sleep 120)
docker exec "$source" sh -c 'echo fetched-from-mirror >/marker'
image=$(docker commit "$source" "$tag")
docker push "$tag" >/dev/null
docker rm -f "$source" >/dev/null
docker rmi "$tag" >/dev/null
printf '{"registry-mirrors":["http://%s"]}\n' "$registry" > "$CODEYARD_RUNTIME_STORE/daemon.json"
if docker pull "$repo:test" >"$tmp/error" 2>&1; then exit 1; fi
grep -q insecure-registries "$tmp/error"
# The first endpoint is HTTP only. It must fail when configured as HTTPS.
printf '{"registry-mirrors":["https://%s","http://%s"],"insecure-registries":["%s"]}\n' "$registry" "$registry" "$registry" > "$CODEYARD_RUNTIME_STORE/daemon.json"
docker pull "$repo:test" >/dev/null
test "$(docker image inspect -f '{{.Id}}' "$repo:test")" = "$image"
test "$(docker run --rm --network none "$repo:test" cat /marker)" = fetched-from-mirror
origin=$(curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" "http://localhost/images/$repo:test/json" | python3 -c 'import sys,json;print(json.load(sys.stdin)["CodeyardPullMirror"])')
test "$origin" = "http://$registry"
hash=$(curl -fsSI -H 'Accept: application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json' "http://$registry/v2/library/$repo/manifests/test" | awk 'tolower($1)=="docker-content-digest:" { print $2 }' | tr -d '\r')
test -n "$hash"
digest="$repo@$hash"
docker pull "$digest" >/dev/null
test "$(docker run --rm --network none "$digest" cat /marker)" = fetched-from-mirror
echo "Registry mirror configuration reload, tag, digest and executable workload verified"


if [[ -n ${3:-} ]]; then
    guest_registry=$3
    # A unique repository and a marker created above prove where FROM was resolved.
    printf '{"registry-mirrors":["http://%s"],"insecure-registries":["%s"]}\n' "$guest_registry" "$guest_registry" > "$CODEYARD_RUNTIME_STORE/daemon.json"
    mkdir "$tmp/context"
    cat >"$tmp/context/Dockerfile" <<DOCKERFILE
FROM $repo:test
RUN cat /marker >/built-from
CMD ["cat", "/built-from"]
DOCKERFILE
    DOCKER_BUILDKIT=0 docker build --no-cache -t mirror-build:verified "$tmp/context"
    test "$(docker run --rm --network none mirror-build:verified)" = fetched-from-mirror
    echo "Managed BuildKit FROM, RUN and exported workload verified through mirror"
fi
