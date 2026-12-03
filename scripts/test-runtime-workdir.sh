#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-workdir.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
seed=$(docker run -d --network none --label io.codeyard.runtime=shared --workdir /project/new alpine sleep 120)
docker exec "$seed" sh -ec 'test "$(pwd)" = /project/new; echo inherited > marker'
docker commit "$seed" workdir:test >/dev/null
docker rm -f "$seed" >/dev/null
for backend in shared dedicated; do
    id=$(docker run -d --network none --label "io.codeyard.runtime=$backend" workdir:test sleep 120)
    test "$(docker inspect -f '{{.Config.WorkingDir}}' "$id")" = /project/new
    test "$(docker exec "$id" cat marker)" = inherited
    test "$(docker exec -w /tmp "$id" pwd)" = /tmp
    for path in /project/missing relative /project/new/marker; do
        if docker exec -w "$path" "$id" true; then exit 1; fi
    done
    docker exec "$id" test ! -e /project/missing
    docker exec "$id" test ! -e /relative
    test "$(docker exec "$id" pwd)" = /project/new
    docker rm -f "$id" >/dev/null
    echo "$backend inherited cwd, exec override and missing-directory errors verified"
done
if docker create -w relative alpine true; then exit 1; fi
