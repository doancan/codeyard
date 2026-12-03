#!/usr/bin/env bash
# The two registry addresses must reach the same disposable HTTP registry.
set -euo pipefail
runtime=${1:?usage: test-runtime-build-pull-refresh.sh RUNTIME REGISTRY BUILDER_FACING_REGISTRY [DISPOSABLE_CONSUMER_STORE]}
registry=${2:?missing writable registry}
guest_registry=${3:?missing builder-facing registry}
tmp=$(mktemp -d)
consumer=${4:-"$tmp/consumer"}
publisher="$tmp/publisher"
cleanup() {
    for store in "$consumer" "$publisher"; do
        CODEYARD_RUNTIME_STORE="$store" "$runtime" shutdown >/dev/null 2>&1 || true
    done
    rm -rf "$tmp"
}
trap cleanup EXIT
mkdir -p "$consumer" "$publisher" "$tmp/base" "$tmp/child"
repo="cy-refresh-$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
tag="$registry/library/$repo:moving"
printf '{"insecure-registries":["%s"]}\n' "$registry" >"$publisher/daemon.json"
printf '{"registry-mirrors":["http://%s"],"insecure-registries":["%s"]}\n' "$guest_registry" "$guest_registry" >"$consumer/daemon.json"
printf 'FROM alpine:3.22.8\nCOPY version /version\n' >"$tmp/base/Dockerfile"
printf 'FROM %s:moving AS parent\nRUN cp /version /built-from\nFROM parent\nCMD ["cat","/built-from"]\n' "$repo" >"$tmp/child/Dockerfile"
publish() (
    export CODEYARD_RUNTIME_STORE="$publisher"
    echo "$1" >"$tmp/base/version"
    "$runtime" build-native -t "$tag" "$tmp/base" >/dev/null
    "$runtime" push "$tag"
)
digest() {
    curl -fsSI -H 'Accept: application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json' \
        "http://$registry/v2/library/$repo/manifests/moving" | awk 'tolower($1)=="docker-content-digest:" {print $2}' | tr -d '\r'
}
export CODEYARD_RUNTIME_STORE="$consumer"
"$runtime" builder use native
build() {
    "$runtime" build --pull -t pull-check:child "$tmp/child" >"$tmp/build.log" 2>&1 || { cat "$tmp/build.log" >&2; return 1; }
    grep -Fx 'Using BuildKit: --pull' "$tmp/build.log"
    grep -Fq "@$1" "$tmp/build.log"
}
publish first
before=$(digest)
[[ "$before" =~ ^sha256:[[:xdigit:]]{64}$ ]]
build "$before"
first=$("$runtime" inspect --type image --format '{{.Id}}' pull-check:child)
test "$("$runtime" run --rm --network none "$first")" = first
publish second
after=$(digest)
[[ "$after" =~ ^sha256:[[:xdigit:]]{64}$ ]]
test "$before" != "$after"
build "$after"
second=$("$runtime" inspect --type image --format '{{.Id}}' pull-check:child)
test "$first" != "$second"
test "$("$runtime" run --rm --network none "$second")" = second
test "$("$runtime" run --rm --network none "$first")" = first
python3 - "$consumer/build-history.json" "$first" "$second" <<'CHECK'
import json, sys
with open(sys.argv[1]) as history:
    records = {row.get("ImageID"): row for row in json.load(history)}
for image in sys.argv[2:]:
    row = records[image]
    # Alpine and the published version file precede the child's RUN.
    assert row["BaseLayerCount"] == 2 and len(row["Layers"]) == 3, row
CHECK
test "$("$runtime" builder status)" = native
echo "Moved registry tag from $before to $after; both child images returned the expected contents"
