#!/usr/bin/env bash
set -euo pipefail
runtime=${1:?usage: test-runtime-builder-selection.sh RUNTIME}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE=${2:-"$tmp/store"}
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
mkdir "$tmp/context"
printf 'FROM scratch\nCOPY marker /marker\n' >"$tmp/context/Dockerfile"
echo verified >"$tmp/context/marker"

test "$("$runtime" builder status)" = buildkit
"$runtime" builder use native
if "$runtime" builder use unknown; then exit 1; fi
test "$("$runtime" builder)" = native
"$runtime" build -t builder-selection:native "$tmp/context"
"$runtime" build --builder=buildkit -t builder-selection:buildkit-once "$tmp/context"
"$runtime" shutdown
test "$("$runtime" builder status)" = native
"$runtime" builder use buildkit
"$runtime" build --builder native -t builder-selection:native-once "$tmp/context"
"$runtime" build -t builder-selection:buildkit "$tmp/context"
test "$("$runtime" builder status)" = buildkit
for tag in native buildkit-once native-once buildkit; do
    "$runtime" inspect "builder-selection:$tag" --format '{{.Id}}'
done
curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" http://localhost/codeyard/inventory | python3 -c '
import json, sys
expected = {"native":"Native", "buildkit":"BuildKit", "native-once":"Native", "buildkit-once":"BuildKit"}
seen = {}
for build in json.load(sys.stdin)["Builds"]:
    for tag in build["Tags"] or []:
        if tag.split("/")[-1].startswith("builder-selection:"):
            assert build["State"] == "succeeded" and build["ImageID"], build
            seen[tag.rsplit(":", 1)[1]] = build["Builder"]
assert seen == expected, seen
print(seen)
'
