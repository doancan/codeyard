#!/usr/bin/env bash
set -euo pipefail
runtime=${1:?usage: test-runtime-build-id.sh RUNTIME [DISPOSABLE_STORE]}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE=${2:-"$tmp/store"}
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
cd "$tmp"
mkdir context
"$runtime" builder use native
check_id() {
    local id
    id=$("$runtime" inspect --type image --format '{{.Id}}' "$1")
    [[ "$id" =~ ^sha256:[0-9a-f]{64}$ ]]
    test "$(cat output.id)" = "$id"
    printf '%s\n' "$id" | cmp - stdout
}
printf 'FROM alpine:3.22.8\nRUN echo native-command-output\n' >context/Dockerfile
echo stale >output.id
"$runtime" build -q --iidfile output.id -t id-test:native context >stdout 2>stderr
check_id id-test:native
if grep -q native-command-output stderr; then exit 1; fi
printf 'FROM alpine:3.22.8\nRUN echo failed-command-output; exit 9\n' >context/Dockerfile
if "$runtime" build-native --quiet --iidfile=output.id context >stdout 2>stderr; then exit 1; fi
test ! -s stdout
test ! -e output.id
grep -Fx failed-command-output stderr
grep -F 'exited with status 9' stderr
echo payload >context/marker
printf 'FROM scratch\nADD marker /marker\n' >context/Dockerfile
"$runtime" build --quiet --iidfile output.id -t id-test:fallback context >stdout 2>stderr
check_id id-test:fallback
"$runtime" build --builder buildkit --iidfile output.id -t id-test:managed context >stdout 2>stderr
test "$(cat output.id)" = "$("$runtime" inspect --type image --format '{{.Id}}' id-test:managed)"
printf 'FROM scratch\nADD missing /file\n' >context/Dockerfile
if "$runtime" build -q --iidfile output.id context >stdout 2>stderr; then exit 1; fi
test ! -s stdout
test ! -e output.id
grep -F 'missing' stderr >/dev/null
# Quiet controls terminal rendering; the Builds panel still needs the full worker log.
for pair in "native:native-command-output" "fallback:ADD marker /marker"; do
    build=$(curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" http://localhost/codeyard/inventory | python3 -c '
import json,sys
name="index.docker.io/library/id-test:"+sys.argv[1]
print(next(r["ID"] for r in json.load(sys.stdin)["Builds"] if name in (r["Tags"] or [])))
' "${pair%%:*}")
    curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" "http://localhost/codeyard/build-log?id=$build" | python3 -c '
import json,sys
assert sys.argv[1] in json.load(sys.stdin)["Output"]
' "${pair#*:}"
done
echo 'Native and managed image IDs match inspect; failed builds cleared stale IDs'
