#!/usr/bin/env bash
set -euo pipefail
bundle=$(cd "${1:?supply the Linux runtime bundle directory}" && pwd)
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT DOCKER_DEFAULT_PLATFORM
cleanup() {
    "$bundle/codeyard-runtime-engine" shutdown >/dev/null 2>&1 || true
    rm -rf "$tmp"
}
trap cleanup EXIT
"$bundle/codeyard-runtime-engine" start
native=(--label io.codeyard.runtime=native --network host)
cid=$(docker run -d "${native[@]}" -p 127.0.0.1::8080 alpine sleep 90)
test -z "$(docker port "$cid")"
test "$(docker exec "$cid" readlink /proc/self/ns/net)" = "$(readlink /proc/self/ns/net)"
test "$(docker exec "$cid" cat /etc/resolv.conf)" = "$(cat /etc/resolv.conf)"
python3 - "$cid" <<'PY'
import socket
import subprocess
import sys
import time

with socket.socket() as server:
    server.bind(("127.0.0.1", 0))
    server.listen()
    server.settimeout(5)
    port = str(server.getsockname()[1])
    with subprocess.Popen(["docker", "exec", sys.argv[1], "nc", "-w", "3", "127.0.0.1", port], stdout=subprocess.PIPE) as workload:
        with server.accept()[0] as conn:
            conn.sendall(b"host-to-container")
        assert workload.communicate(timeout=5)[0] == b"host-to-container"

with socket.socket() as reservation:
    reservation.bind(("127.0.0.1", 0))
    port = str(reservation.getsockname()[1])

with subprocess.Popen(["docker", "exec", sys.argv[1], "nc", "-l", "-s", "127.0.0.1", "-p", port], stdout=subprocess.PIPE) as workload:
    for _ in range(50):
        try:
            client = socket.create_connection(("127.0.0.1", int(port)), timeout=1)
            break
        except ConnectionRefusedError:
            time.sleep(0.1)
    else:
        workload.kill()
        raise RuntimeError("workload did not bind on host loopback")
    with client:
        client.sendall(b"container-listener")
    assert workload.communicate(timeout=5)[0] == b"container-listener"
PY
docker network create private >/dev/null
if docker network connect private "$cid"; then exit 1; fi
docker restart -t 0 "$cid" >/dev/null
test "$(docker exec "$cid" readlink /proc/self/ns/net)" = "$(readlink /proc/self/ns/net)"
sidecar=$(docker create --network "container:$cid" alpine sleep 90)
docker stop -t 0 "$cid" >/dev/null
"$bundle/codeyard-runtime-engine" shutdown
"$bundle/codeyard-runtime-engine" start
docker start "$cid" "$sidecar" >/dev/null
for id in "$cid" "$sidecar"; do
    test "$(docker exec "$id" readlink /proc/self/ns/net)" = "$(readlink /proc/self/ns/net)"
    test "$(docker exec "$id" cat /etc/resolv.conf)" = "$(cat /etc/resolv.conf)"
done
docker rm -f "$sidecar" "$cid" >/dev/null
export HOST_TEST_PORT
HOST_TEST_PORT=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
cat > "$tmp/compose.yaml" <<'YAML'
services:
  web:
    image: alpine
    network_mode: host
    labels:
      io.codeyard.runtime: native
    expose: ["${HOST_TEST_PORT}/tcp"]
    command:
      - sh
      - -ec
      - |
        cat > /tmp/respond <<'HTTP'
        #!/bin/sh
        while IFS= read -r line; do
            [ "$$line" != "$$(printf '\r')" ] || break
        done
        printf 'HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nhost-https'
        HTTP
        chmod +x /tmp/respond
        exec nc -ll -s 127.0.0.1 -p ${HOST_TEST_PORT} -e /tmp/respond
YAML
compose=("$bundle/codeyard-compose" -p hostcheck -f "$tmp/compose.yaml")
"${compose[@]}" up -d
web=$("${compose[@]}" ps -q web)
"$bundle/codeyard-runtime-engine" https --json "$web" > "$tmp/endpoint"
check_https() {
    python3 - "$tmp/endpoint" <<'PY'
import json
import subprocess
import sys
from urllib.parse import urlsplit

with open(sys.argv[1]) as source:
    endpoint = json.load(source)
url = urlsplit(endpoint["URL"])
body = subprocess.check_output(["curl", "-fsS", "--noproxy", "*", "--max-time", "5",
                                "--cacert", endpoint["CA"], "--resolve",
                                f"{url.hostname}:{url.port}:127.0.0.1", endpoint["URL"]])
assert body.strip() == b"host-https"
PY
}
check_https
docker restart -t 0 "$web" >/dev/null
check_https
"${compose[@]}" down -t 0
echo 'Native host loopback, namespace, resolver, Compose HTTPS and restart verified'
