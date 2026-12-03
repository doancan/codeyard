#!/usr/bin/env bash
set -euo pipefail
engine=${1:?supply the engine path}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
test "$("$engine" run --network none --add-host local-api=192.0.2.23 alpine grep -Fx '192.0.2.23 local-api' /etc/hosts)" = '192.0.2.23 local-api'
docker network create project >/dev/null
for backend in shared dedicated; do
    for network in none project bridge; do
        args=(--network "$network" --label "io.codeyard.runtime=$backend" --add-host service.local:127.0.0.1 --add-host 'v6.local=[2001:db8::8]')
        if [[ "$network" != none ]]; then args+=(--add-host gateway.local:host-gateway); fi
        id=$(docker run -d "${args[@]}" alpine nc -lk -s 127.0.0.1 -p 8080 -e /bin/cat)
        check() {
            docker exec "$id" sh -ec '
                test "$(echo serving | timeout 4 nc -w 3 service.local 8080)" = serving
                grep -Fxq "2001:db8::8 v6.local" /etc/hosts
                if [ "$1" != none ]; then
                    gateway=$(grep " host.docker.internal$" /etc/hosts | head -1 | cut -d " " -f1)
                    test -n "$gateway"
                    grep -Fxq "$gateway gateway.local" /etc/hosts
                fi' sh "$network"
        }
        check
        docker restart "$id" >/dev/null
        check
        docker rm -f "$id" >/dev/null
    done
done
cat >"$tmp/compose.yaml" <<'YAML'
services:
  checker:
    image: alpine
    extra_hosts:
      api.local: "192.0.2.17"
    command: ["sh", "-ec", "grep -Fxq '192.0.2.17 api.local' /etc/hosts"]
YAML
"$engine" compose -p hostscheck -f "$tmp/compose.yaml" up --exit-code-from checker
"$engine" compose -p hostscheck -f "$tmp/compose.yaml" down
