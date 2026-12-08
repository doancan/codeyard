#!/usr/bin/env bash
set -euo pipefail
cli=${1:?pass the packaged codeyard-runtime executable}
stage=$(mktemp -d /tmp/cy-cli.XXXXXX)
export DOCKER_CONFIG="$stage/client"
export CODEYARD_RUNTIME_STORE="$stage/selected"
unset DOCKER_CONTEXT DOCKER_HOST DOCKER_TLS DOCKER_TLS_VERIFY DOCKER_CERT_PATH
cleanup() {
    "$cli" shutdown >/dev/null 2>&1 || true
    CODEYARD_RUNTIME_STORE="$stage/other" "$cli" shutdown >/dev/null 2>&1 || true
    rm -rf "$stage"
}
trap cleanup EXIT
"$cli" --help | grep -F "Docker CLI commands targeting this runtime"
test ! -d "$CODEYARD_RUNTIME_STORE"
CODEYARD_RUNTIME_STORE="$stage/other" "$cli" start
docker context create other --docker "host=unix://$stage/other/docker.sock" >/dev/null
docker context use other >/dev/null
docker run -d --name worker alpine sh -c 'echo other; sleep 180' >/dev/null
export DOCKER_CONTEXT=other DOCKER_HOST="unix://$stage/other/docker.sock"
export DOCKER_TLS_VERIFY=1 DOCKER_TLS=1 DOCKER_CERT_PATH="$stage/nonexistent-certs"
test -z "$("$cli" ps -aq)"
"$cli" create --name worker alpine sh -c 'echo selected; sleep 180' >/dev/null
"$cli" start worker >/dev/null
"$cli" exec worker true
test "$("$cli" logs worker)" = selected
test "$("$cli" ps --format '{{.Names}}')" = worker
printf 'binary\0data\n' >"$stage/data"
"$cli" cp "$stage/data" worker:/tmp/saved
"$cli" cp worker:/tmp/saved "$stage/out"
cmp "$stage/data" "$stage/out"
"$cli" stop -t 0 worker >/dev/null
test "$("$cli" inspect -f '{{.State.Status}}' worker)" = exited
"$cli" rm worker >/dev/null
"$cli" network create tool-net >/dev/null
"$cli" network inspect tool-net >/dev/null
"$cli" network rm tool-net >/dev/null
"$cli" volume create tool-data >/dev/null
"$cli" volume rm tool-data >/dev/null
"$cli" images --format '{{.Repository}}' | grep -Fx alpine
if "$cli" inspect nonexistent >"$stage/stdout" 2>"$stage/stderr"; then exit 1; else test "$?" = 1; fi
test -s "$stage/stderr"
unset DOCKER_CONTEXT DOCKER_HOST DOCKER_TLS_VERIFY DOCKER_TLS DOCKER_CERT_PATH
test "$(docker context show)" = other
test "$(docker inspect -f '{{.State.Running}}' worker)" = true
test "$(docker logs worker)" = other
echo 'CLI lifecycle, binary copy, networks, volumes and Docker context isolation verified'
