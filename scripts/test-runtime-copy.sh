#!/usr/bin/env bash
# Exercise the installed Docker client against a private dedicated runtime.
set -euo pipefail
engine="${1:?usage: test-runtime-copy.sh PATH_TO_ENGINE}"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store"
export DOCKER_HOST="unix://$CODEYARD_RUNTIME_STORE/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
id=$(docker create --label io.codeyard.runtime=dedicated --network none alpine sleep 180)
api="http://localhost/containers/$id"
mkdir -p "$tmp/input/nested" "$tmp/output"
echo queued >"$tmp/staged"
tar -C "$tmp" -cf - staged | curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" \
    -X PUT --data-binary @- "$api/archive?path=/tmp"
docker start "$id" >/dev/null
docker cp "$id:/tmp/staged" "$tmp/boot-copy"
cmp "$tmp/staged" "$tmp/boot-copy"
dd if=/dev/urandom of="$tmp/input/nested/data" bs=1048576 count=3 2>/dev/null
chmod 770 "$tmp/input/nested/data"
ln -s nested/data "$tmp/input/link"
docker cp "$tmp/input" "$id:/tmp/input"
[[ $(docker exec "$id" stat -c %a /tmp/input/nested/data) == 770 ]]
docker cp "$id:/tmp/input" "$tmp/output"
cmp "$tmp/input/nested/data" "$tmp/output/input/nested/data"
[[ $(readlink "$tmp/output/input/link") == nested/data ]]
code=$(curl -sS --head --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" -o /dev/null -w '%{http_code}' "$api/archive?path=/missing-copy-source")
[[ $code == 404 ]]
docker exec "$id" rm /tmp/staged
docker restart "$id" >/dev/null
docker exec "$id" test ! -e /tmp/staged
docker exec "$id" test -f /tmp/input/nested/data
echo "Dedicated live Docker copy, missing paths, modes, symlinks and queued import verified"
