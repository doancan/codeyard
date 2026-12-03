#!/usr/bin/env bash
# The disposable store must have the bundled Alpine root and managed BuildKit worker available.
set -euo pipefail
runtime=${1:?usage: test-runtime-build-local-base.sh RUNTIME DISPOSABLE_STORE}
export CODEYARD_RUNTIME_STORE=${2:?missing disposable runtime store}
ctx=$(mktemp -d)
cleanup() {
    "$runtime" shutdown >/dev/null 2>&1 || true
    rm -rf "$ctx"
}
trap cleanup EXIT
mkdir "$ctx/base" "$ctx/child"
# A real registry cannot supply the tag at this address.
repo=127.0.0.1:1/codeyard/base:local
printf 'FROM alpine:3.22.8\nCOPY marker /version\n' >"$ctx/base/Dockerfile"
printf 'ARG BASE\nFROM ${BASE} AS parent\nFROM parent\nRUN cp /version /observed\nCMD ["cat","/observed"]\n' >"$ctx/child/Dockerfile"
for version in first second; do
    echo "$version" >"$ctx/base/marker"
    "$runtime" build-native -t "$repo" "$ctx/base" >/dev/null
    "$runtime" build --builder buildkit --build-arg "BASE=$repo" -t "cy-local-child:$version" "$ctx/child"
    test "$("$runtime" run --rm --network none "cy-local-child:$version")" = "$version"
done
test "$("$runtime" run --rm --network none cy-local-child:first)" = first
if "$runtime" build --builder buildkit --pull --build-arg "BASE=$repo" "$ctx/child" >"$ctx/pull.log" 2>&1; then
    echo "Expected an explicit refresh to contact the unavailable registry" >&2
    exit 1
fi
grep -F '127.0.0.1:1' "$ctx/pull.log" | grep -F 'connection refused' >/dev/null
echo 'Both local base revisions verified offline, explicit registry refresh verified.'
