#!/usr/bin/env bash
# Requires a disposable store seeded with the managed BuildKit worker.
set -euo pipefail
runtime=${1:?runtime}
export CODEYARD_RUNTIME_STORE=${2:?disposable store}
ctx=$(mktemp -d)
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$ctx"' EXIT
build() {
    "$runtime" build --builder native -t "$1" "$ctx"
}
record() {
    python3 - "$CODEYARD_RUNTIME_STORE" "$1" <<'PY'
import json, sys
from pathlib import Path
r = json.loads((Path(sys.argv[1]) / "build-history.json").read_bytes())[0]
assert r["State"] == "succeeded" and r["Builder"].lower() == sys.argv[2], r
PY
}
printf 'FROM alpine:3.22.8\nONBUILD COPY payload /triggered\nONBUILD ENV STATE=ran\n' >"$ctx/Dockerfile"
build cy-onbuild-parent:test
record native
printf 'triggered-content\n' >"$ctx/payload"
printf 'FROM cy-onbuild-parent:test\nLABEL stage=$STATE\n' >"$ctx/Dockerfile"
build cy-onbuild-child:test
record native
python3 - "$CODEYARD_RUNTIME_STORE" <<'PYCONFIG'
import json, sys
from pathlib import Path
root = Path(sys.argv[1])
child, parent = json.loads((root / "build-history.json").read_bytes())[:2]
def config(record):
    blob, = (root / "images").glob("*.oci/blobs/sha256/" + record["ImageID"].removeprefix("sha256:"))
    return json.loads(blob.read_bytes())["config"]
assert config(parent)["OnBuild"] == ["COPY payload /triggered", "ENV STATE=ran"]
assert not config(child).get("OnBuild") and config(child)["Labels"]["stage"] == "ran"
PYCONFIG
test "$("$runtime" run --rm --network none cy-onbuild-child:test sh -c 'echo "$STATE"; cat /triggered')" = $'ran\ntriggered-content'
mv "$ctx/payload" "$ctx/other"
printf 'FROM cy-onbuild-child:test\nLABEL generation=2\n' >"$ctx/Dockerfile"
build cy-onbuild-grandchild:test
record native
printf 'FROM alpine:3.22.8 AS parent\nONBUILD COPY other /same-file\nFROM parent AS child\nFROM child\n' >"$ctx/Dockerfile"
build cy-onbuild-stages:test
record native
test "$("$runtime" run --rm --network none cy-onbuild-stages:test cat /same-file)" = triggered-content
printf 'FROM alpine:3.22.8\nONBUILD COPY --from=tool /intermediate /observed\n' >"$ctx/Dockerfile"
build cy-onbuild-copy-parent:test
record native
printf 'FROM scratch AS tool\nCOPY other /intermediate\nFROM cy-onbuild-copy-parent:test\n' >"$ctx/Dockerfile"
build cy-onbuild-copy-child:test >"$ctx/log" 2>&1 || { cat "$ctx/log"; exit 1; }
record native
test "$("$runtime" run --rm --network none cy-onbuild-copy-child:test cat /observed)" = triggered-content
cat >"$ctx/Dockerfile" <<'DOCKERFILE'
FROM alpine:3.22.8 AS parent
ONBUILD COPY --from=0 /triggered /numeric
ONBUILD COPY --from=tool /forward /named
ONBUILD COPY --from=cy-onbuild-child:test /triggered /external
DOCKERFILE
build cy-onbuild-mixed-parent:test
cat >"$ctx/Dockerfile" <<'DOCKERFILE'
FROM cy-onbuild-child:test AS first
FROM cy-onbuild-mixed-parent:test AS child
FROM scratch AS tool
COPY other /forward
DOCKERFILE
"$runtime" build --builder native --target child -t cy-onbuild-mixed-child:test "$ctx"
record native
test "$("$runtime" run --rm --network none cy-onbuild-mixed-child:test cat /numeric /named /external)" = $'triggered-content\ntriggered-content\ntriggered-content'
printf 'FROM scratch AS first\nFROM cy-onbuild-mixed-parent:test AS child\nFROM child AS tool\n' >"$ctx/Dockerfile"
if "$runtime" build --builder native --target child -t cy-onbuild-cycle:test "$ctx" >"$ctx/log" 2>&1; then
    exit 1
fi
grep -F 'circular build stage dependency' "$ctx/log"
printf 'FROM alpine:3.22.8\nONBUILD WORKDIR /via-worker\n' >"$ctx/Dockerfile"
build cy-onbuild-worker-parent:test
record native
printf 'FROM cy-onbuild-worker-parent:test\nCMD ["pwd"]\n' >"$ctx/Dockerfile"
build cy-onbuild-worker-child:test
record buildkit
test "$("$runtime" run --rm --network none cy-onbuild-worker-child:test pwd)" = /via-worker
echo 'Verified inherited instructions, stage and image copy sources, cycle detection and BuildKit fallback.'
