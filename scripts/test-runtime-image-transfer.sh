#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-image-transfer.sh ENGINE [DOCKER_CONTEXT]}
peer_context=${2:-}
peer_container=
peer_tags=()
peer() { docker --context "$peer_context" "$@"; }
launcher="$(dirname "$engine")/codeyard-runtime"
tmp=$(mktemp -d)
unset DOCKER_CONTEXT
store() {
    export CODEYARD_RUNTIME_STORE="$tmp/$1" DOCKER_HOST="unix://$tmp/$1/docker.sock"
}
cleanup() {
    if [[ -n "$peer_container" ]]; then peer rm -f "$peer_container" >/dev/null || true; fi
    if [[ ${#peer_tags[@]} -gt 0 ]]; then peer rmi "${peer_tags[@]}" >/dev/null || true; fi
    for name in source destination; do
        store "$name"
        "$engine" shutdown >/dev/null 2>&1 || true
    done
    rm -rf "$tmp"
}
trap cleanup EXIT
store source
"$engine" start
repo="localhost:5001/migration/$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
id=$(docker run --pull never --label io.codeyard.runtime=shared --label transfer.fixture=true -d alpine sleep 120)
"$engine" exec "$id" sh -c 'echo v1 >/payload'
docker commit "$id" "$repo:first" >/dev/null
docker tag "$repo:first" "$repo:alias"
"$engine" exec "$id" sh -c 'echo v2 >/payload'
docker commit "$id" "$repo:second" >/dev/null
docker tag "$repo:first" localhost:5001/migration/other:unrelated
old_id=$(docker commit "$id" "$repo:temporary")
docker tag "$repo:first" "$repo:temporary"
test "$(docker image ls --filter dangling=true -q --no-trunc)" = "$old_id"
test "$(docker image inspect --format '{{len .RepoTags}}' "$old_id")" = 0
holder=$(docker create "$old_id" true)
if docker image rm "$old_id" >/dev/null 2>&1; then exit 1; fi
docker rm "$holder" >/dev/null
docker image rm "$old_id" >/dev/null
test -z "$(docker image ls --filter dangling=true -q)"
tagged_id=$(docker image inspect --format '{{.Id}}' "$repo:first")
if docker image rm "$tagged_id" >/dev/null 2>&1; then exit 1; fi
docker image rm "$repo:temporary" >/dev/null
docker save -o "$tmp/repo.tar" "$repo"
docker save -o "$tmp/tag.tar" "$repo:second"
python3 - "$tmp" "$repo" <<'PY'
import json, sys, tarfile
for archive,tags in [('repo',{'first','second','alias'}),('tag',{'second'})]:
    with tarfile.open(f'{sys.argv[1]}/{archive}.tar') as t:
        items=json.load(t.extractfile('manifest.json'))
    names={tag for item in items for tag in item['RepoTags']}
    assert names=={sys.argv[2]+':'+tag for tag in tags}, names
PY
store destination
"$engine" start
docker --config "$tmp/client" context create transfer-test --docker "host=unix://$tmp/source/docker.sock" >/dev/null
DOCKER_CONFIG="$tmp/client" "$launcher" import-images transfer-test "$repo"
if DOCKER_CONFIG="$tmp/client" "$launcher" import-images transfer-test "$repo:first" "$repo:missing"; then
    echo "missing source tag unexpectedly imported" >&2
    exit 1
fi
for entry in first:v1 alias:v1 second:v2; do
  value=$("$engine" run --shared --network none "$repo:${entry%:*}" cat /payload)
  test "$value" = "${entry#*:}"
  echo "${entry%:*} -> $value"
done

test "$(docker image inspect --format '{{len .RepoTags}}' "$repo:alias")" = 2
listed_tags=$(docker image ls --filter "reference=$repo:*" --format '{{.Tag}}' | sort)
test "$listed_tags" = "$(printf '%s\n' alias first second)"
test "$(docker image ls "$repo" --filter label=transfer.fixture=true --format '{{.Tag}}' | sort)" = "$listed_tags"
test -z "$(docker image ls "$repo" --filter label=transfer.fixture=false -q)"
test "$(docker image ls "$repo:second" -q --no-trunc)" = "$(docker image inspect --format '{{.Id}}' "$repo:second")"
docker tag "$repo:first" "$repo:orphan"
docker image rm "$repo:orphan" >/dev/null
test -z "$(docker image ls "$repo:orphan" -q)"
echo "Repository, tag and label listings verified"
if [[ -n "$peer_context" ]]; then
    peer_tags=("$repo:first" "$repo:alias" "$repo:second")
    peer load -i "$tmp/repo.tar"
    for entry in first:v1 alias:v1 second:v2; do
        test "$(peer run --rm --pull never --network none "$repo:${entry%:*}" cat /payload)" = "${entry#*:}"
    done
    peer_container=$(peer create --network none "$repo:second" sh -c 'echo external >/payload')
    peer start -a "$peer_container"
    peer_tags+=("$repo:external" "$repo:restored")
    peer commit --change 'ENV TRANSFER=roundtrip' "$peer_container" "$repo:external" >/dev/null
    peer tag "$repo:external" "$repo:restored"
    peer save -o "$tmp/external.tar" "$repo:external" "$repo:restored"
    config_id=$(python3 - "$tmp/external.tar" <<'PYCODE'
import hashlib, json, sys, tarfile
with tarfile.open(sys.argv[1]) as archive:
    configs = {entry["Config"] for entry in json.load(archive.extractfile("manifest.json"))}
    assert len(configs) == 1
    print("sha256:" + hashlib.sha256(archive.extractfile(configs.pop()).read()).hexdigest())
PYCODE
)
    DOCKER_CONTEXT="$peer_context" "$launcher" import-images "$peer_context" "$repo:external" "$repo:restored"
    for tag in external restored; do
        test "$(docker image inspect --format '{{.Id}}' "$repo:$tag")" = "$config_id"
        layers=$(peer image inspect --format '{{json .RootFS.Layers}}' "$repo:$tag")
        test "$(docker image inspect --format '{{json .RootFS.Layers}}' "$repo:$tag")" = "$layers"
        test "$("$engine" run --shared --network none "$repo:$tag" sh -c 'echo "$TRANSFER-$(cat /payload)"')" = roundtrip-external
    done
    echo "External image round trip verified with $peer_context"
fi
