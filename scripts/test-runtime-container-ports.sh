#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-container-ports.sh ENGINE}
store=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$store" DOCKER_HOST="unix://$store/docker.sock"
unset DOCKER_CONTEXT
cleanup() {
    "$engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$store"
}
trap cleanup EXIT
"$engine" start
id=$(docker create --name port-list --label io.codeyard.runtime=shared --expose 8484/udp \
    -p 127.0.0.1::8080 alpine sh -c 'while :; do printf "HTTP/1.0 200 OK\r\nContent-Length: 4\r\n\r\nlive" | nc -l -p 8080; done')
matches() { docker ps -aq --filter id="$id" "$@"; }
test -z "$(matches --filter expose=8080)"
docker start "$id" >/dev/null
host=$(docker port "$id" 8080/tcp)
port=${host##*:}
test "$(curl --retry 8 --retry-all-errors -fsS --max-time 4 "http://$host/")" = live
test -n "$(matches --filter publish="$port")"
test -n "$(matches --filter expose=8079-8081)"
test -n "$(matches --filter expose=8484/udp)"
test -n "$(matches --filter expose=8484/udp --filter publish=1)"
test -z "$(matches --filter expose=8484/tcp)"
test -z "$(matches --filter publish=8484/udp)"
if matches --filter expose=9000-8000; then exit 1; fi
if matches --filter publish=127.0.0.1:8080; then exit 1; fi
docker kill "$id" >/dev/null
docker wait "$id" >/dev/null
test -z "$(matches --filter publish="$port")"
test -z "$(matches --filter expose=8484/udp)"
echo 'Published HTTP service, dynamic host port, UDP exposure, ranges and stopped container verified'
