#!/usr/bin/env bash
set -euo pipefail
bundle=$(cd "${1:?supply the Linux runtime bundle directory}" && pwd)
runtime="$bundle/codeyard-runtime"
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT DOCKER_DEFAULT_PLATFORM
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT

mkdir "$tmp/context"
cat >"$tmp/context/Dockerfile" <<'DOCKERFILE'
FROM alpine:3.22.8
COPY stamp /native-stamp
ENV SERVICE=native
USER nobody
CMD ["sh","-ec","printf '%s:%s:%s:' \"$SERVICE\" \"$(id -u)\" \"$PWD\"; cat /proc/sys/kernel/random/boot_id"]
DOCKERFILE
echo native > "$tmp/context/stamp"
image=$("$runtime" build-native "$tmp/context")
boot=$(cat /proc/sys/kernel/random/boot_id)
test "$("$runtime" run --native -w /tmp -e SERVICE=host-kernel "$image")" = "host-kernel:65534:/tmp:$boot"

id=$(docker create --network none --label io.codeyard.runtime=native --memory 64m --cpus 0.5 --pids-limit 32 -u 0 "$image" sh -ec '
  trap "cat /sys/fs/cgroup/memory.max" USR2
  trap "exit 27" USR1
  trap "exit 19" TERM
  test "$(cat /native-stamp)" = native
  echo ready >>/runs
  cat /runs
  cat /sys/fs/cgroup/cpu.max /sys/fs/cgroup/memory.max /sys/fs/cgroup/pids.max
  while :; do sleep .1; done')
docker start "$id" >/dev/null
for i in {1..100}; do
    if docker logs "$id" | grep -qx '32'; then break; fi
    sleep .1
done
docker logs "$id" | grep -qx '50000 100000'
docker logs "$id" | grep -qx '67108864'
docker logs "$id" | grep -qx '32'
docker pause "$id" >/dev/null
test "$(docker inspect -f '{{.State.Paused}}' "$id")" = true
peer=$(docker run -d --network none --label io.codeyard.runtime=native --memory 32m "$image" sleep 317)
docker top "$peer" -eo pid,args | awk 'NR==2 && $2=="sleep" && $3==317 {found=1} END {exit !(found && NR==2)}'
docker stats --no-stream --format '{{.PIDs}}' "$peer" | grep -qx 1
python3 - "$id" <<'PYCOUNTERS'
import http.client, json, os, pathlib, socket, sys
cid = sys.argv[1]
def get(endpoint):
    client = http.client.HTTPConnection("localhost")
    client.sock = socket.socket(socket.AF_UNIX)
    client.sock.settimeout(15)
    client.sock.connect(os.environ["DOCKER_HOST"].removeprefix("unix://"))
    client.request("GET", f"/containers/{cid}/{endpoint}")
    response = client.getresponse()
    assert response.status == 200, response.read()
    data = json.load(response)
    client.close()
    return data

pid = (pathlib.Path(os.environ["CODEYARD_RUNTIME_STORE"]) / "containers" / cid / "native.pid").read_text().strip()
membership = pathlib.Path(f"/proc/{pid}/cgroup").read_text().split("0::/")[1].strip()
group = pathlib.Path("/sys/fs/cgroup") / membership
assert group.name == cid
top = get("top")
assert {row[0] for row in top["Processes"]} == set((group / "cgroup.procs").read_text().split())
stats = get("stats?stream=false&one-shot=true")
assert stats["pids_stats"]["current"] == int((group / "pids.current").read_text())
assert stats["memory_stats"]["limit"] == int((group / "memory.max").read_text())
assert stats["memory_stats"]["usage"] > 0
usage = dict(line.split() for line in (group / "cpu.stat").read_text().splitlines())
assert stats["cpu_stats"]["cpu_usage"]["total_usage"] == int(usage["usage_usec"]) * 1000
assert stats["cpu_stats"]["online_cpus"] == sum(line.startswith("cpu") and line[3].isdigit() for line in pathlib.Path("/proc/stat").read_text().splitlines())
PYCOUNTERS
docker rm -f "$peer" >/dev/null
docker unpause "$id" >/dev/null
docker update --memory 96m "$id" >/dev/null
docker kill --signal USR2 "$id" >/dev/null
for i in {1..100}; do
    if docker logs "$id" | grep -qx '100663296'; then break; fi
    sleep .1
done
docker logs "$id" | grep -qx '100663296'
docker kill --signal USR1 "$id" >/dev/null
test "$(docker wait "$id")" = 27
docker start "$id" >/dev/null
for i in {1..100}; do
    if [[ $(docker logs "$id" | grep -cx ready) == 3 ]]; then break; fi
    sleep .1
done
test "$(docker logs "$id" | grep -cx ready)" = 3
docker stop -t 3 "$id" >/dev/null
test "$(docker inspect -f '{{.State.ExitCode}}' "$id")" = 19
docker rm "$id" >/dev/null
test ! -e "$tmp/store/containers/$id/native-bundle"

"$runtime" run --native --read-only --cap-drop ALL --tmpfs /scratch:mode=1777 alpine:3.22.8 sh -ec '
  if touch /unwritable 2>/dev/null; then exit 1; fi
  echo written >/scratch/value
  test "$(cat /scratch/value)" = written
  grep -q "CapEff:.*0000000000000000" /proc/self/status'
if docker create --network none -p 8080 --label io.codeyard.runtime=native alpine:3.22.8 true; then exit 1; fi
echo 'Native Linux host kernel, user, environment, writable root persistence, signals, pause, resource limits, read-only root and tmpfs verified'


id=$(docker run -d --read-only --tmpfs /work:mode=1777 --network none --label io.codeyard.runtime=native -e BASE=original "$image" sleep 180)
set +e
printf 'piped input\n' | "$runtime" exec -i -e EXTRA=passed -w /work -u nobody "$id" sh -ec '
    read -r line
    printf "%s:%s:%s:%s:%s" "$line" "$BASE" "$EXTRA" "$PWD" "$(id -u)"
    echo separate >&2
    exit 23' >"$tmp/exec.out" 2>"$tmp/exec.err"
code=$?
set -e
test "$code" = 23
test "$(cat "$tmp/exec.out")" = "piped input:original:passed:/work:65534"
test "$(cat "$tmp/exec.err")" = separate
docker exec -d "$id" sh -c 'echo detached >/work/detached'
for i in {1..50}; do
    if docker exec "$id" test -f /work/detached; then break; fi
    sleep .1
done
test "$(docker exec "$id" cat /work/detached)" = detached

printf 'round trip\n' >"$tmp/payload"
docker cp "$tmp/payload" "$id:/work/copied"
test "$(docker exec "$id" cat /work/copied)" = 'round trip'
docker cp "$id:/work/copied" "$tmp/returned"
cmp "$tmp/payload" "$tmp/returned"
if docker cp "$tmp/payload" "$id:/readonly"; then exit 1; fi
if docker cp "$id:/missing" "$tmp/missing"; then exit 1; fi

python3 - "$id" <<'PYTTY'
import http.client, json, os, socket, subprocess, sys
sock = os.environ["DOCKER_HOST"].removeprefix("unix://")
def connect():
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(12)
    s.connect(sock)
    return s

def request(method, path, body=None):
    client = http.client.HTTPConnection("localhost")
    client.sock = connect()
    client.request(method, path, json.dumps(body), {"Content-Type": "application/json"})
    res = client.getresponse()
    data = res.read()
    client.close()
    assert 200 <= res.status < 300, (res.status, data)
    return json.loads(data) if data else None

command = 'stty size; read -r line; stty size; echo "received:$line"; exit 7'
session = request("POST", f"/containers/{sys.argv[1]}/exec", {
    "AttachStdin": True, "AttachStdout": True, "AttachStderr": True,
    "Tty": True, "Cmd": ["sh", "-c", command]})["Id"]
with connect() as s:
    body = json.dumps({"Tty": True, "ConsoleSize": [25, 91]}).encode()
    s.sendall((f"POST /exec/{session}/start HTTP/1.1\r\nHost: localhost\r\n"
               f"Connection: Upgrade\r\nUpgrade: tcp\r\nContent-Type: application/json\r\n"
               f"Content-Length: {len(body)}\r\n\r\n").encode() + body)
    stream = s.makefile("rb")
    assert b"101" in stream.readline()
    while stream.readline().strip():
        pass
    initial = stream.readline().strip()
    assert initial == b"25 91", initial
    request("POST", f"/exec/{session}/resize?h=36&w=111")
    s.sendall(b"terminal-input\n")
    output = stream.read().splitlines()
    assert b"36 111" in output and b"received:terminal-input" in output, output
assert request("GET", f"/exec/{session}/json")["ExitCode"] == 7
stale = request("POST", f"/containers/{sys.argv[1]}/exec", {"Cmd": ["true"]})["Id"]
subprocess.run(["docker", "exec", "-d", sys.argv[1], "sleep", "90"], check=True)
subprocess.run(["docker", "restart", "-t", "0", sys.argv[1]], check=True, timeout=15)
client = http.client.HTTPConnection("localhost")
client.sock = connect()
client.request("POST", f"/exec/{stale}/start", "{}", {"Content-Type": "application/json"})
assert client.getresponse().status == 409
client.close()
PYTTY
docker rm -f "$id" >/dev/null
echo 'Native exec streams, exit status, detached execution, PTY resize and live file transfers verified'

# The persistent root is accessible before first start and after exit.
id=$(docker create --network none --label io.codeyard.runtime=native alpine:3.22.8 sh -ec 'cat /tmp/input >/tmp/output')
docker cp "$tmp/payload" "$id:/tmp/input"
test "$(docker inspect -f '{{.State.Status}}' "$id")" = created
docker start "$id" >/dev/null
test "$(docker wait "$id")" = 0
docker cp "$id:/tmp/output" "$tmp/offline-output"
cmp "$tmp/payload" "$tmp/offline-output"
echo updated >"$tmp/payload"
docker cp "$tmp/payload" "$id:/tmp/input"
test "$(docker inspect -f '{{.State.Status}}' "$id")" = exited
docker start "$id" >/dev/null
test "$(docker wait "$id")" = 0
docker cp "$id:/tmp/output" "$tmp/offline-output"
cmp "$tmp/payload" "$tmp/offline-output"
docker rm "$id" >/dev/null
id=$(docker create --network none --read-only --label io.codeyard.runtime=native alpine:3.22.8 true)
if docker cp "$tmp/payload" "$id:/tmp/input"; then exit 1; fi
docker cp "$id:/etc/alpine-release" "$tmp/release"
test -s "$tmp/release"
docker rm "$id" >/dev/null

# Export includes the underlying image directory hidden by a runtime mount.
id=$(docker create --network none --tmpfs /etc/opt --label io.codeyard.runtime=native alpine:3.22.8 sh -ec '
  test ! -f /etc/opt/underlying
  echo temporary >/etc/opt/transient
  echo ready >/persistent
  exec sleep 90')
docker cp "$tmp/payload" "$id:/etc/opt/underlying"
docker export -o "$tmp/root.tar" "$id"
tar -xOf "$tmp/root.tar" etc/opt/underlying | cmp "$tmp/payload" -
docker start "$id" >/dev/null
for i in {1..50}; do
    if docker exec "$id" test -f /persistent; then break; fi
    sleep .1
done
for state in running paused exited; do
    case "$state" in
        paused) docker pause "$id" >/dev/null ;;
        exited) docker unpause "$id" >/dev/null; docker kill "$id" >/dev/null; docker wait "$id" >/dev/null ;;
    esac
    docker export -o "$tmp/root.tar" "$id"
    tar -xOf "$tmp/root.tar" etc/opt/underlying | cmp "$tmp/payload" -
    test "$(tar -xOf "$tmp/root.tar" persistent)" = ready
    if tar -tf "$tmp/root.tar" etc/opt/transient >/dev/null 2>&1; then exit 1; fi
    test "$(docker inspect -f '{{.State.Status}}' "$id")" = "$state"
done
docker rm "$id" >/dev/null

# A short-lived check may leave a descendant holding its output pipe. The
# health result belongs to the command, and the probe cgroup owns its children.
id=$(docker run -d --network none --label io.codeyard.runtime=native -w /tmp -u nobody \
    -e SERVICE=health --health-interval 300ms --health-timeout 1s --health-retries 1 \
    --health-cmd 'test "$(id -u):$PWD:$SERVICE" = "65534:/tmp:health" || exit 3
        (sleep 2; touch /tmp/probe-survived) &
        head -c 5000 /dev/zero | tr "\000" x' "$image" sleep 90)
for i in {1..60}; do
    if [[ $(docker inspect -f '{{.State.Health.Status}}' "$id") = healthy ]]; then break; fi
    sleep .1
done
docker inspect -f '{{json .State.Health}}' "$id" | python3 -c 'import json,sys; h=json.load(sys.stdin); assert h["Status"]=="healthy" and h["Log"][-1]["Output"]=="x"*4096, h'
sleep 2
docker exec "$id" test ! -e /tmp/probe-survived
docker rm -f "$id" >/dev/null

# Own the engine process used for this crash test and only signal that process.
"$runtime" shutdown
"$bundle/codeyard-runtime-engine" serve >"$tmp/engine.log" 2>&1 &
owner=$!
for i in {1..100}; do
    if docker version >/dev/null 2>&1; then break; fi
    sleep .1
done
id=$(docker run -d --network none --label io.codeyard.runtime=native alpine:3.22.8 sh -ec 'echo started >>/runs; cat /runs; sleep 90')
for i in {1..100}; do
    if docker logs "$id" | grep -qx started; then break; fi
    sleep .1
done
docker logs "$id" | grep -qx started
kill -KILL "$owner"
wait "$owner" || true
"$runtime" start
test "$(docker inspect -f '{{.State.Status}}' "$id")" = exited
if runc --root "$CODEYARD_RUNTIME_STORE/native-runtime" state "$id" >/dev/null 2>&1; then exit 1; fi
docker start "$id" >/dev/null
for i in {1..100}; do
    if [[ $(docker logs "$id" | grep -cx started) == 3 ]]; then break; fi
    sleep .1
done
test "$(docker logs "$id" | grep -cx started)" = 3
docker rm -f "$id" >/dev/null
echo 'Engine loss reaped the native process and recovery retained the container filesystem'
