#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-volume-seed.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
mkdir "$tmp/context"
cp "$(dirname "$engine")/guest/alpine.tar.gz" "$tmp/context/base.tar.gz"
cat >"$tmp/context/Dockerfile" <<'DOCKERFILE'
FROM scratch
ADD base.tar.gz /
RUN mkdir -p /seed/sub && echo initial >/seed/sub/file && chmod 640 /seed/sub/file && chown 123:124 /seed/sub/file && ln -s sub/file /seed/link
VOLUME ["/seed"]
CMD ["cat", "/seed/link"]
DOCKERFILE
DOCKER_BUILDKIT=0 docker build -t seed-check:local "$tmp/context"
for mode in shared dedicated; do
    opts=(--label "io.codeyard.runtime=$mode" --network none)
    mkdir "$tmp/host-$mode" "$tmp/host-ro-$mode"
    docker volume create --opt type=none --opt o=bind --opt "device=$tmp/host-$mode" "$mode-host" >/dev/null
    docker volume create --opt type=none --opt o=bind,ro --opt "device=$tmp/host-ro-$mode" "$mode-driver-ro" >/dev/null
    id=$(docker create "${opts[@]}" -v "$mode-host:/seed:ro" seed-check:local)
    test "$(cat "$tmp/host-$mode/sub/file")" = initial
    test "$(readlink "$tmp/host-$mode/link")" = sub/file
    docker start "$id" >/dev/null
    test "$(docker wait "$id")" = 0
    test "$(docker logs "$id")" = initial
    docker rm "$id" >/dev/null
    docker run --rm "${opts[@]}" -v "$mode-driver-ro:/seed" seed-check:local sh -ec 'test -z "$(ls -A /seed)"'
    test -z "$(ls -A "$tmp/host-ro-$mode")"
    id=$(docker create "${opts[@]}" seed-check:local)
    name=$(docker inspect -f '{{(index .Mounts 0).Name}}' "$id")
    test "${#name}" = 64
    test "$(docker run --rm "${opts[@]}" -v "$name:/data:ro" alpine cat /data/link)" = initial
    docker start "$id" >/dev/null
    test "$(docker wait "$id")" = 0
    test "$(docker logs "$id")" = initial
    docker rm -v "$id" >/dev/null
    test "$(docker run --rm "${opts[@]}" -v "$mode-data:/seed:ro" seed-check:local sh -ec 'test -L /seed/link; test "$(stat -c %u:%g:%a /seed/sub/file)" = 123:124:640; if touch /seed/nope 2>/dev/null; then exit 1; fi; cat /seed/link')" = initial
    docker run --rm "${opts[@]}" -v "$mode-data:/data" alpine sh -ec 'echo edited >/data/sub/file'
    test "$(docker run --rm "${opts[@]}" -v "$mode-data:/seed" seed-check:local)" = edited
    docker run --rm "${opts[@]}" --mount "type=volume,source=$mode-empty,target=/seed,volume-nocopy" seed-check:local sh -ec 'test -z "$(ls -A /seed)"'
    docker run --rm "${opts[@]}" -v "$mode-short:/seed:ro,nocopy" seed-check:local sh -ec 'test -z "$(ls -A /seed)"'
    echo "$mode Dockerfile VOLUME, create-time contents, read-only mount, metadata, existing data and nocopy verified"
done
# The dedicated VM exclusively owns this disk when the next container is created.
holder=$(docker run -d --label io.codeyard.runtime=dedicated --network none -v deferred:/empty alpine sleep 120)
docker exec "$holder" true
id=$(docker create --network none -v deferred:/seed seed-check:local)
docker rm -f "$holder" >/dev/null
docker start "$id" >/dev/null
test "$(docker wait "$id")" = 0
test "$(docker logs "$id")" = initial
echo 'Deferred preparation of a previously attached disk verified'
