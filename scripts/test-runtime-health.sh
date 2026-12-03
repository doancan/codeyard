#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-health.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start

await_health() {
    for ((try=0; try<120; try++)); do
        if [[ $(docker inspect -f '{{.State.Health.Status}}' "$id") == "$1" ]]; then return; fi
        sleep .25
    done
    docker inspect -f '{{json .State.Health}}' "$id" >&2
    return 1
}

for mode in shared dedicated; do
    id=$(docker run -d --label "io.codeyard.runtime=$mode" --network none \
        --health-cmd 'if test -f /hang; then (sleep 5; touch /leaked) & wait; fi; echo probe; test -f /ready' \
        --health-interval 300ms --health-timeout 1500ms --health-retries 2 alpine sleep 180)
    await_health unhealthy
    docker exec "$id" touch /ready
    await_health healthy
    test "$(docker ps --filter health=healthy -q --no-trunc)" = "$id"
    docker exec "$id" touch /hang
    await_health unhealthy
    docker inspect -f '{{json .State.Health.Log}}' "$id" | grep -q 'timed out'
    docker exec "$id" rm /hang
    await_health healthy
    sleep 5
    docker exec "$id" test ! -f /leaked
    docker rm -f "$id" >/dev/null
    echo "$mode health failures, recovery and timed-out descendants verified"
done

cat >"$tmp/compose.yaml" <<'YAML'
services:
  upstream:
    image: alpine
    command: [sh, -c, "sleep 3; touch /ready; exec sleep 120"]
    healthcheck:
      test: [CMD, test, -f, /ready]
      interval: 1s
      timeout: 2s
      start_period: 15s
      start_interval: 1s
  downstream:
    image: alpine
    command: [sleep, "120"]
    depends_on:
      upstream:
        condition: service_healthy
YAML
compose=("$(dirname "$engine")/codeyard-compose" -p healthtest -f "$tmp/compose.yaml")
"${compose[@]}" up -d --wait --wait-timeout 90
source_id=$("${compose[@]}" ps -q upstream)
test "$(docker inspect -f '{{.State.Health.Status}} {{.State.Health.FailingStreak}}' "$source_id")" = 'healthy 0'
test "$(docker inspect -f '{{.State.Running}}' "$("${compose[@]}" ps -q downstream)")" = true
docker commit "$source_id" health-inherited:local >/dev/null
docker save -o "$tmp/image.tar" health-inherited:local
docker rmi health-inherited:local >/dev/null
docker load -i "$tmp/image.tar"
test "$(docker image inspect -f '{{json .Config.Healthcheck.StartInterval}}' health-inherited:local)" = 1000000000
id=$(docker run -d --health-interval 1s health-inherited:local sleep 120)
await_health healthy
test "$(docker inspect -f '{{json .Config.Healthcheck.StartInterval}}' "$id")" = 1000000000
disabled=$(docker run -d --no-healthcheck health-inherited:local sleep 120)
test "$(docker inspect -f '{{if .State.Health}}enabled{{else}}disabled{{end}}' "$disabled")" = disabled
"${compose[@]}" down
echo 'Compose service_healthy dependency, CMD probe, inherited and disabled probes verified'
