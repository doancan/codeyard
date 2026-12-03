#!/usr/bin/env bash
# Run the Linux launcher, Engine socket and QEMU guest together.
set -euo pipefail
bundle=$(realpath "${1:?usage: test-linux-runtime.sh RUNTIME_DIRECTORY}")
# A foreign ELF can run through binfmt_misc, so successful execution alone
# does not establish that the bundle was built for this Linux host.
python3 - "$bundle" <<'PYHOST'
import platform
import struct
import sys
from pathlib import Path

assert platform.system() == "Linux"
machine = {"x86_64": 62, "aarch64": 183}[platform.machine()]
for name in ("codeyard-runtime-engine", "codeyard-compose"):
    with (Path(sys.argv[1]) / name).open("rb") as binary:
        header = binary.read(20)
    assert header[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<H", header, 18)[0] == machine, name
print(f"Native engine and Compose binaries verified on Linux {platform.machine()}", flush=True)
PYHOST
"$bundle/codeyard-compose" version
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store"
runtime="$bundle/codeyard-runtime"
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
rc=0
output=$("$runtime" run --network none -e MESSAGE=linux-native alpine sh -c 'echo "$MESSAGE"; echo linux-stderr >&2; exit 23' 2>"$tmp/stderr") || rc=$?
[[ $rc == 23 && $output == linux-native && $(cat "$tmp/stderr") == linux-stderr ]]
mkdir "$tmp/files,shared"
echo bind-probe >"$tmp/files,shared/value"
value=$("$runtime" run -v "$tmp/files,shared:/input:ro" -v records:/data alpine sh -ec 'cat /input/value >/data/value; ! touch /input/denied 2>/dev/null; cat /data/value')
[[ $value == bind-probe && ! -e "$tmp/files,shared/denied" ]]
[[ $("$runtime" run -v records:/data:ro alpine cat /data/value) == bind-probe ]]
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
mkdir "$tmp/ticks"
id=$("$runtime" run -v "$tmp/ticks:/ticks" -d --memory 32m --name http-test -p "$port:8080" -p "$port:8080/udp" busybox:1.37 sh -c 'while :; do echo x >>/ticks/log; sleep 0.1; done & udpsvd -E 0.0.0.0 8080 cat & echo linux-http >/tmp/index.html; exec httpd -f -p 8080 -h /tmp')
# A detached container can return before the emulated guest finishes booting.
"$runtime" exec "$id" true
python3 - "$port" <<'PY'
import sys,time,urllib.request
deadline = time.monotonic() + 60
while True:
    try:
        with urllib.request.urlopen("http://127.0.0.1:" + sys.argv[1], timeout=2) as response:
            assert response.read().strip() == b"linux-http"
        break
    except OSError:
        if time.monotonic() > deadline:
            raise
        time.sleep(0.2)
PY
python3 - "$port" <<'PYUDP'
import socket, sys
target = ("127.0.0.1", int(sys.argv[1]))
with socket.socket(type=socket.SOCK_DGRAM) as first, socket.socket(type=socket.SOCK_DGRAM) as second:
    for peer, message in [(first, b"first\x00packet"), (second, b"second"), (first, b"again")]:
        peer.settimeout(5)
        peer.sendto(message, target)
        reply, sender = peer.recvfrom(1024)
        assert reply == message and sender == target
PYUDP
api="http://localhost/containers/$id"
curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" -X POST "$api/codeyard-https?port=$port" >"$tmp/https.json"
python3 - "$tmp/https.json" <<'PYTLS'
import json, subprocess, sys, urllib.parse
with open(sys.argv[1]) as source:
    service = json.load(source)
url = urllib.parse.urlsplit(service["URL"])
assert url.hostname == "http-test.localhost"
body = subprocess.check_output(["curl", "-fsS", "--noproxy", "*", "--cacert", service["CA"],
                                "--resolve", f"{url.hostname}:{url.port}:127.0.0.1", service["URL"]])
assert body.strip() == b"linux-http"
PYTLS
rc=0
output=$("$runtime" exec "$id" sh -c 'cat /tmp/index.html; echo exec-error >&2; exit 23' 2>"$tmp/exec-error") || rc=$?
[[ $rc == 23 && $output == linux-http && $(cat "$tmp/exec-error") == exec-error ]]
[[ $(printf 'stdin-data' | "$runtime" exec -i "$id" cat) == stdin-data ]]
[[ $("$runtime" exec -t "$id" sh -c 'test -t 0 && stty size' </dev/null | tr -d '\r') == '24 80' ]]
timeout 30 "$runtime" exec "$id" sh -c 'touch /tmp/exec-ready; while [ ! -e /tmp/continue ]; do sleep 0.1; done' &
pending=$!
timeout 30 "$runtime" exec "$id" sh -ec 'while [ ! -e /tmp/exec-ready ]; do sleep 0.1; done; touch /tmp/continue'
wait "$pending"
check_limit() {
    curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" "$api/stats?stream=false" |
        python3 -c 'import json,sys; s=json.load(sys.stdin); assert s["memory_stats"]["limit"] == int(sys.argv[1]) and s["memory_stats"]["usage"] > 0 and s["pids_stats"]["current"] > 0 and s["cpu_stats"]["cpu_usage"]["total_usage"] > 0' "$1"
}
post_action() {
    curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" -X POST "$api/$1"
}
post_action pause
curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" "$api/top" |
    python3 -c 'import json, sys; names = {row[1] for row in json.load(sys.stdin)["Processes"]}; assert {"httpd", "udpsvd"} <= names and "codeyard-agent" not in names, names'
before=$(wc -l <"$tmp/ticks/log")
sleep 0.5
[[ $(wc -l <"$tmp/ticks/log") -eq $before ]]
if "$runtime" exec "$id" true >/dev/null 2>&1; then exit 1; fi
post_action unpause
for _ in {1..50}; do
    [[ $(wc -l <"$tmp/ticks/log") -gt $before ]] && break
    sleep 0.1
done
[[ $(wc -l <"$tmp/ticks/log") -gt $before ]]
check_limit 33554432
curl -fsS --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" -H 'Content-Type: application/json' \
    -d '{"Memory":16777216}' "$api/update" >/dev/null
check_limit 16777216
# The allocator crosses the cgroup limit. The supervising shell and web server survive.
"$runtime" exec "$id" sh -c 'awk "BEGIN { for (i=0; i<2000000; i++) a[i]=i }"; test "$?" = 137'
post_action pause
post_action restart
"$runtime" exec "$id" true
check_limit 16777216
post_action pause
post_action stop
echo "Linux CLI exit status, environment, read-only bind, persistent volume, published TCP/UDP, local HTTPS, concurrent exec, stdin, TTY, top, pause/unpause, live stats and memory limit enforcement across restart verified"
