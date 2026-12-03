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
backends=(shared dedicated)
if [[ $(uname -s) == Linux ]]; then backends+=(native); fi
for backend in "${backends[@]}"; do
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
if [[ $(uname -s) == Linux ]]; then
    isolated=$(docker create --network none --label io.codeyard.runtime=native --add-host api.local:192.0.2.23 alpine sleep 90)
    echo '192.0.2.24 baked.local' >"$tmp/image-hosts"
    docker cp "$tmp/image-hosts" "$isolated:/etc/hosts"
    docker start "$isolated" >/dev/null
    docker exec "$isolated" grep -Fx '192.0.2.24 baked.local' /etc/hosts
    docker exec "$isolated" grep -Fx '192.0.2.23 api.local' /etc/hosts
    docker stop -t 0 "$isolated" >/dev/null
    docker cp "$isolated:/etc/hosts" "$tmp/original"
    cmp "$tmp/image-hosts" "$tmp/original"
    docker rm "$isolated" >/dev/null
    # Check host-gateway against a real service listening on the engine host.
    mkdir "$tmp/public"
    echo native-host >"$tmp/public/marker"
    python3 - "$tmp" <<'PYHTTP' &
import functools, http.server, sys
from pathlib import Path
root = Path(sys.argv[1])
with http.server.HTTPServer(("", 0), functools.partial(http.server.SimpleHTTPRequestHandler, directory=root / "public")) as server:
    (root / "port").write_text(str(server.server_port))
    server.serve_forever()
PYHTTP
    http_pid=$!
    trap 'kill "$http_pid" 2>/dev/null || true; "$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
    for i in {1..100}; do if [[ -s $tmp/port ]]; then break; fi; sleep .05; done
    result=$(docker run --rm --label io.codeyard.runtime=native --add-host engine.local:host-gateway alpine wget -T 5 -qO- "http://engine.local:$(cat "$tmp/port")/marker")
    test "$result" = native-host
fi
cat >"$tmp/compose.yaml" <<'YAML'
services:
  checker:
    image: alpine
    extra_hosts:
      api.local: "192.0.2.17"
    command: ["sh", "-ec", "grep -Fxq '192.0.2.17 api.local' /etc/hosts"]
YAML
if [[ $(uname -s) == Linux ]]; then
    cat >"$tmp/native.yaml" <<'YAML'
services:
  checker:
    labels:
      io.codeyard.runtime: native
YAML
    files=(-f "$tmp/compose.yaml" -f "$tmp/native.yaml")
else
    files=(-f "$tmp/compose.yaml")
fi
"$engine" compose -p hostscheck "${files[@]}" up --exit-code-from checker
"$engine" compose -p hostscheck "${files[@]}" down
