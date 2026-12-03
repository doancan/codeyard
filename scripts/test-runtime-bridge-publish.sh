#!/usr/bin/env bash
set -euo pipefail
engine=${1:?usage: test-runtime-bridge-publish.sh ENGINE}
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT
trap '"$engine" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$engine" start
option=com.docker.network.bridge.host_binding_ipv4
docker network create -o "$option=0.0.0.0" publish >/dev/null
"$engine" shutdown
"$engine" start
test "$(docker network inspect -f "{{index .Options \"$option\"}}" publish)" = 0.0.0.0
for mode in shared dedicated; do
    id=$(docker run -d --network publish --label "io.codeyard.runtime=$mode" \
        -p 80/tcp -p 127.0.0.1::81 -p 82/udp busybox:1.37 sh -ec \
        'mkdir -p /www; echo serving >/www/index.html; udpsvd -E 0.0.0.0 82 cat & httpd -p 81 -h /www; exec httpd -f -p 80 -h /www')
    for service in 80 81; do
        mapping=$(docker port "$id" "$service/tcp")
        expected=0.0.0.0
        if [[ "$service" == 81 ]]; then expected=127.0.0.1; fi
        test "${mapping%:*}" = "$expected"
        curl --retry 12 --retry-delay 1 --retry-connrefused --retry-all-errors -fsS "http://127.0.0.1:${mapping##*:}" >"$tmp/result"
        grep -Fxq serving "$tmp/result"
    done
    "$engine" https --json "$id" "${mapping##*:}" >"$tmp/https.json"
    python3 - "$tmp/https.json" <<'PYTLS'
import json
import subprocess
import sys
from urllib.parse import urlsplit

with open(sys.argv[1]) as source:
    service = json.load(source)
url = urlsplit(service["URL"])
body = subprocess.check_output(["curl", "-fsS", "--noproxy", "*", "--cacert", service["CA"],
                                "--resolve", f"{url.hostname}:{url.port}:127.0.0.1", service["URL"]])
assert body.strip() == b"serving"
PYTLS
    mapping=$(docker port "$id" 82/udp)
    test "${mapping%:*}" = 0.0.0.0
    python3 - "${mapping##*:}" <<'PYUDP'
import socket
import sys

with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
    client.settimeout(5)
    client.sendto(b"bridge", ("127.0.0.1", int(sys.argv[1])))
    assert client.recv(64) == b"bridge"
PYUDP
    docker rm -f "$id" >/dev/null
done
