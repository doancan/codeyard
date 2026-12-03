#!/usr/bin/env bash
# The same disposable HTTP registry authority must work from both host and worker.
set -euo pipefail
rt=${1:?usage: test-runtime-build-published-base.sh RUNTIME DISPOSABLE_STORE HTTP_REGISTRY [built|bundled]}
export CODEYARD_RUNTIME_STORE=${2:?missing disposable store}
reg=${3:?missing disposable registry}
ctx=$(mktemp -d)
store=$CODEYARD_RUNTIME_STORE
mkdir -p "$store" "$ctx/base" "$ctx/child" "$ctx/publisher"
if test -e "$store/daemon.json"; then cp "$store/daemon.json" "$ctx/previous"; fi
cleanup(){
    "$rt" shutdown >/dev/null 2>&1 || true
    CODEYARD_RUNTIME_STORE="$ctx/publisher" "$rt" shutdown >/dev/null 2>&1 || true
    if test -e "$ctx/previous"; then cp "$ctx/previous" "$store/daemon.json"; else rm -f "$store/daemon.json"; fi
    rm -rf "$ctx"
}
trap cleanup EXIT
printf '{"insecure-registries":["%s"]}\n' "$reg" > "$store/daemon.json"
cp "$store/daemon.json" "$ctx/publisher/daemon.json"
repo="$reg/testing/cy-source-$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
printf 'FROM alpine:3.22.8\nCOPY marker /marker\n' >"$ctx/base/Dockerfile"
if [[ ${4:-built} == bundled ]]; then
    "$rt" info >/dev/null
    for tag in moving unpublished; do
        docker --host "unix://$store/docker.sock" tag alpine:3.22.8 "$repo:$tag"
    done
else
    echo first >"$ctx/base/marker"
    "$rt" build-native -t "$repo:moving" -t "$repo:unpublished" "$ctx/base"
fi
"$rt" push "$repo:moving"
echo second >"$ctx/base/marker"
CODEYARD_RUNTIME_STORE="$ctx/publisher" "$rt" build-native -t "$repo:moving" "$ctx/base"
CODEYARD_RUNTIME_STORE="$ctx/publisher" "$rt" push "$repo:moving"
printf 'ARG BASE\nFROM ${BASE}\nCMD ["cat","/marker"]\n' >"$ctx/child/Dockerfile"
for tag in moving unpublished; do
    "$rt" build --builder buildkit --build-arg "BASE=$repo:$tag" -t "source-check:$tag" "$ctx/child"
    if [[ ${4:-built} == bundled && $tag == unpublished ]]; then
        version=$("$rt" run --rm --network none "source-check:$tag" cat /etc/alpine-release)
        test "$version" = 3.22.8
        echo "unpublished gave bundled Alpine $version"
        continue
    fi
    value=$("$rt" run --rm --network none "source-check:$tag")
    case "$tag:$value" in moving:second|unpublished:first) echo "$tag gave $value";; *) exit 1;; esac
done
