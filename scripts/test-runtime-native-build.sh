#!/usr/bin/env bash
set -euo pipefail
bundle=$(cd "${1:?supply a runtime bundle directory}" && pwd)
runtime="$bundle/codeyard-runtime"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
mkdir "$tmp/context"
cat >"$tmp/context/Dockerfile" <<'DOCKERFILE'
FROM alpine:3.22.8
ENV NAME=yard
LABEL owner="$NAME"
HEALTHCHECK --start-interval=2s CMD true
USER 1001
CMD ["sh","-c","printf '%s:%s:' \"$NAME\" \"$(id -u)\"; cat /etc/alpine-release"]
DOCKERFILE
native() {
    "$runtime" build-native -t native-check:local "$tmp/context"
}
original=$(native)
echo 'RUN false' >>"$tmp/context/Dockerfile"
if native; then exit 1; fi
echo 'FROM native-check:local' >"$tmp/context/Child"
echo 'ENV NAME=child' >>"$tmp/context/Child"
child=$("$runtime" build-native -f Child "$tmp/context")
test "$original" != "$child"
test ! -e "$tmp/store/docker.sock"
test ! -e "$tmp/store/builder"
test "$("$runtime" run --network none native-check:local)" = 'yard:1001:3.22.8'
test "$("$runtime" run --network none "$child")" = 'child:1001:3.22.8'
docker inspect --type=image "$original" "$child" >"$tmp/images.json"
python3 - "$tmp/images.json" <<'PY'
import json, sys
a,b = json.load(open(sys.argv[1]))
assert a["RootFS"]["Layers"] == b["RootFS"]["Layers"] and len(a["RootFS"]["Layers"]) == 1
for image in (a,b):
    assert image["Config"]["Healthcheck"]["StartInterval"] == 2000000000
    assert image["Config"]["Labels"]["owner"] == "yard"
PY
docker history --no-trunc --format '{{.CreatedBy}}' "$child" | grep -F 'ENV NAME=child'
echo 'Local native builds, inherited filesystem and configuration, and failed retag verified'
