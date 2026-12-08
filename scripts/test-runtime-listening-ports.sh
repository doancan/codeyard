#!/usr/bin/env bash
set -euo pipefail
engine=${1:?pass the runtime engine executable}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
for backend in shared dedicated; do
    web=$(docker run -d --label "io.codeyard.runtime=$backend" alpine sh -ec '
        cat >/tmp/respond <<EOFHTTP
#!/bin/sh
printf "HTTP/1.0 200 OK\\r\\nContent-Length: 2\\r\\n\\r\\nok"
cat >/dev/null
EOFHTTP
        chmod +x /tmp/respond
        exec nc -ll -s 127.0.0.1 -p 8765 -e /tmp/respond')
    docker exec "$web" sh -ec 'for i in $(seq 1 100); do grep -q ":223D .* 0A " /proc/net/tcp && exit 0; sleep .1; done; exit 1'
    if [[ $backend == shared ]]; then
        peer=$(docker run -d --network "container:$web" alpine nc -ll -s 0.0.0.0 -p 8766 -e cat)
        docker exec "$peer" sh -ec 'for i in $(seq 1 100); do grep -q ":223E .* 0A " /proc/net/tcp && exit 0; sleep .1; done; exit 1'
    fi
    "$engine" https --json "$web" > "$tmp/service.json"
    python3 - "$tmp/service.json" <<'PY'
import json
import subprocess
import sys
from urllib.parse import urlsplit

with open(sys.argv[1]) as source:
    service = json.load(source)
url = urlsplit(service["URL"])
out = subprocess.check_output(["curl", "-fsS", "--noproxy", "*", "--max-time", "6", "--cacert",
                               service["CA"], "--resolve", f"{url.hostname}:{url.port}:127.0.0.1", service["URL"]])
assert out == b"ok"
PY
    if [[ $backend == shared ]]; then docker rm -f "$peer" >/dev/null; fi
    docker rm -f "$web" >/dev/null
    echo "$backend workload listener discovered and served via HTTPS"
done
