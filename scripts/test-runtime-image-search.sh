#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-image-search.sh ENGINE}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$store"
}
trap cleanup EXIT
"$engine" start
ref=$(docker search --limit 5 --filter is-official=true --filter stars=1 --format '{{.Name}}' docker.io/library/busybox)
test "$ref" = busybox
test -z "$(docker search --limit 1 --filter is-official=false --format '{{.Name}}' busybox)"
test -z "$(docker search --filter is-automated=true --format '{{.Name}}' busybox)"
if docker search --filter stars=invalid busybox; then exit 1; fi
docker pull "$ref:1.37" >/dev/null
test "$(docker run --rm --network none "$ref:1.37" echo search-ok)" = search-ok
echo 'Docker Hub search, filters, pull and execution verified'
