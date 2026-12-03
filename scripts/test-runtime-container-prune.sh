#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-container-prune.sh ENGINE [dedicated|shared]}
mode="io.codeyard.runtime=${2:-dedicated}"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
docker volume create records >/dev/null
docker network create project >/dev/null
service=$(docker run -d --label "$mode" --label suite=prune --network project alpine sleep 180)
docker exec "$service" true
saved=$(docker run -d --label "$mode" --label suite=prune -v records:/data alpine sh -ec 'echo persisted >/data/probe; echo changed >/tmp/private')
test "$(docker wait "$saved")" = 0
new=$(docker create --label "$mode" --label suite=prune alpine true)
keep=$(docker create --label "$mode" --label suite=prune --label keep=true alpine true)
unrelated=$(docker create --label "$mode" alpine true)
docker pause "$service" >/dev/null
if docker container prune -f --filter until=invalid; then exit 1; fi
if docker container prune -f --filter unsupported=value; then exit 1; fi
output=$(docker container prune -f --filter until=1h)
test "$output" = 'Total reclaimed space: 0B'
output=$(docker container prune -f --filter label=suite=prune --filter 'label!=keep')
printf '%s\n' "$output" | grep -Fx "$saved"
printf '%s\n' "$output" | grep -Fx "$new"
if printf '%s\n' "$output" | grep -Fx 'Total reclaimed space: 0B'; then exit 1; fi
test "$(docker inspect -f '{{.State.Paused}}' "$service")" = true
test "$(docker inspect -f '{{.State.Status}}' "$keep")" = created
test "$(docker inspect -f '{{.State.Status}}' "$unrelated")" = created
docker unpause "$service" >/dev/null
docker exec "$service" true
test "$(docker run --rm --label "$mode" -v records:/data alpine cat /data/probe)" = persisted
output=$(docker container prune -f)
printf '%s\n' "$output" | grep -Fx "$keep"
printf '%s\n' "$output" | grep -Fx "$unrelated"
test "$(docker container prune -f)" = 'Total reclaimed space: 0B'
test "$(docker inspect -f '{{.State.Running}}' "$service")" = true
docker stop -t 1 "$service" >/dev/null
output=$(docker container prune -f)
printf '%s\n' "$output" | grep -Fx "$service"
"$engine" shutdown
"$engine" start
ids=$(docker ps -aq)
test -z "$ids"
test "$(docker volume inspect -f '{{.Name}}' records)" = records
test "$(docker network inspect -f '{{.Name}}' project)" = project
echo "Container prune filters, reservations, named volume contents and restart verified"
