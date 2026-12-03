#!/usr/bin/env bash
# Supply a writable test registry on the Engine host.
set -euo pipefail
engine=${1:?usage: test-runtime-image-refresh.sh ENGINE REGISTRY}
launcher="$(dirname "$engine")/codeyard-runtime"
tag=${2:?missing test registry}/refresh-$(python3 -c 'import uuid; print(uuid.uuid4().hex)'):dev
tmp=$(mktemp -d)
unset DOCKER_CONTEXT
use_store() {
    export CODEYARD_RUNTIME_STORE="$tmp/$1" DOCKER_HOST="unix://$tmp/$1/docker.sock"
}
cleanup() {
    for store in publisher consumer; do
        use_store "$store"
        "$engine" shutdown >/dev/null 2>&1 || true
    done
    rm -rf "$tmp"
}
trap cleanup EXIT
use_store publisher
"$engine" start
source_id=$(docker run -d --label io.codeyard.runtime=shared alpine sleep 300)
publish() {
    docker exec "$source_id" sh -c "echo $1 >/version"
    docker commit "$source_id" "$tag" >/dev/null
    docker push "$tag" >/dev/null
}
publish first
use_store consumer
"$engine" start
if "$launcher" run --pull=never "$tag" true >"$tmp/absent" 2>&1; then exit 1; fi
grep -q 'No such image' "$tmp/absent"
test -z "$(docker image ls -q "$tag")"
test "$("$launcher" run --shared --pull missing "$tag" cat /version)" = first
if "$launcher" run --pull=never --platform linux/amd64 "$tag" true >"$tmp/absent" 2>&1; then exit 1; fi
grep -q 'No such image for linux/amd64' "$tmp/absent"
docker pull "$tag" >"$tmp/pull"
first_digest=$(sed -n 's/^Digest: //p' "$tmp/pull")
test -n "$first_digest"
old=$(docker image inspect --format '{{.Id}}' "$tag")
cid=$(docker run -d --name first-version --label io.codeyard.runtime=shared "$tag" sleep 300)
use_store publisher
publish second
use_store consumer
test "$("$launcher" run --shared --pull=never "$tag" cat /version)" = first
test "$("$launcher" run --shared "$tag" cat /version)" = first
test "$("$launcher" run --dedicated --pull=always "$tag" cat /version)" = second
new=$(docker image inspect --format '{{.Id}}' "$tag")
test "$old" != "$new"
test "$(docker exec "$cid" cat /version)" = first
docker restart "$cid" >/dev/null
test "$(docker exec "$cid" cat /version)" = first
test "$(docker run --rm --label io.codeyard.runtime=dedicated "$tag" cat /version)" = second
api=(curl -sS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock")
"${api[@]}" -f http://localhost/codeyard/inventory >"$tmp/inventory"
python3 - "$tmp/inventory" "$old" "$new" "$tag" <<'PY'
import json, sys
file, old, new, tag = sys.argv[1:]
images = json.load(open(file))["Images"]
before = [r for r in images if r["ID"] == old]
after = [r for r in images if r["ID"] == new]
assert len(before) == 1 and before[0]["Name"] == old and before[0]["UsedBy"] == ["first-version"], before
assert len(after) == 1 and after[0]["Name"] == tag and not after[0].get("UsedBy"), after
PY
test "$("${api[@]}" -X DELETE -o /dev/null -w '%{http_code}' "http://localhost/images/$tag?expectedID=$old")" = 409
docker stop "$cid" >/dev/null
if docker image rm "$old" >/dev/null 2>&1; then exit 1; fi
docker rm "$cid" >/dev/null
docker image rm "$old" >/dev/null
test "$(docker image inspect --format '{{.Id}}' "$tag")" = "$new"
pinned="${tag%:*}@$first_digest"
docker pull "$pinned" >/dev/null
test "$(docker image inspect --format '{{.Id}}' "$pinned")" = "$old"
test "$(docker run --rm --network none "$pinned" cat /version)" = first
echo "Updated tag, pinned running and restarted workload, inventory and guarded deletion verified"
