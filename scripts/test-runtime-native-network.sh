#!/usr/bin/env bash
set -euo pipefail
runtime=$(cd "${1:?supply the Linux runtime bundle directory}" && pwd)/codeyard-runtime
tmp=$(mktemp -d)
export CODEYARD_RUNTIME_STORE="$tmp/store" DOCKER_HOST="unix://$tmp/store/docker.sock"
unset DOCKER_CONTEXT DOCKER_DEFAULT_PLATFORM
trap '"$runtime" shutdown >/dev/null 2>&1 || true; rm -rf "$tmp"' EXIT
"$runtime" start
docker network create --internal --subnet 172.26.42.0/24 app >/dev/null
docker network create --internal --ipv6 --subnet fd42:1234::/64 private >/dev/null
image=alpine:3.22.8
native=(--label io.codeyard.runtime=native)
reader=$(docker run -d "${native[@]}" --network app "$image" sleep 90)
web=$(docker run -d "${native[@]}" --name web --network app --network-alias api --ip 172.26.42.20 \
    -p 127.0.0.1::8080 -p 127.0.0.1::8081/udp "$image" sh -ec 'nc -u -l -p 8081 -e cat & exec nc -lk -p 8080 -e cat')
test "$(docker exec "$reader" sh -ec 'echo native | nc -w 2 api 8080')" = native
if docker exec "$reader" ip route | grep -q "^default "; then exit 1; fi
test "$(docker run --rm --network app --label io.codeyard.runtime=shared "$image" sh -ec 'echo vm | nc -w 2 web 8080')" = vm
docker run --rm --network private "${native[@]}" "$image" sh -ec '! echo isolated | nc -w 1 172.26.42.20 8080'
dual=$(docker create "${native[@]}" --network app "$image" sleep 90)
docker network connect --ip6 fd42:1234::22 private "$dual"
docker start "$dual" >/dev/null
docker exec -d "$dual" nc -lk -s :: -p 8085 -e cat
docker run --rm --network private "${native[@]}" "$image" sh -ec '
    for i in 1 2 3 4 5; do
        if [ "$(echo ipv6 | nc -w 2 fd42:1234::22 8085)" = ipv6 ]; then exit 0; fi
        sleep 1
    done
    exit 1'
test "$(docker exec "$dual" sh -ec 'echo both | nc -w 2 api 8080')" = both
# Move the running service to its second network without replacing its process.
pid=$(docker inspect -f '{{.State.Pid}}' "$web")
test "$pid" -gt 0
test "$pid" = "$(cat "$tmp/store/containers/$web/native.pid")"
advertised=$(docker inspect -f '{{(index .NetworkSettings.Networks "app").MacAddress}}' "$web")
test "$(docker exec "$web" cat /sys/class/net/eth0/address)" = "$advertised"
docker network connect --alias moved private "$web"
test "$(docker exec "$dual" sh -ec 'echo added | nc -w 2 moved 8080')" = added
python3 - "$web" <<'PYDETACH'
import socket, subprocess, sys
web = sys.argv[1]
address = subprocess.check_output(["docker", "port", web, "8080/tcp"], text=True).strip()
host, port = address.rsplit(":", 1)
with socket.create_connection((host, int(port)), timeout=5) as sock:
    sock.sendall(b"before\n")
    assert sock.makefile("rb").readline() == b"before\n"
    subprocess.run(["docker", "network", "disconnect", "app", web], check=True)
    assert sock.recv(1) == b""
PYDETACH
if docker exec "$reader" grep -qw api /etc/hosts; then exit 1; fi
if docker exec "$reader" sh -ec 'echo removed | nc -w 1 172.26.42.20 8080'; then exit 1; fi
test "$(docker exec "$dual" sh -ec 'echo retained | nc -w 2 moved 8080')" = retained
test "$(docker inspect -f '{{.State.Pid}}' "$web")" = "$pid"
docker rm -f "$dual" >/dev/null
python3 - "$web" <<'PYNET'
import socket, subprocess, sys
for port, kind in [("8080/tcp", socket.SOCK_STREAM), ("8081/udp", socket.SOCK_DGRAM)]:
    address, number = subprocess.check_output(["docker", "port", sys.argv[1], port], text=True).strip().rsplit(":", 1)
    assert address == "127.0.0.1"
    with socket.socket(socket.AF_INET, kind) as sock:
        sock.settimeout(5)
        sock.connect((address, int(number)))
        sock.sendall(b"published\n")
        received = sock.recv(128)
        assert received == b"published\n", received
PYNET
docker network disconnect private "$web"
test -z "$(docker exec "$web" ip route)"
docker restart -t 0 "$web" >/dev/null
test -z "$(docker exec "$web" ip route)"
docker network connect --ip 172.26.42.20 --alias api app "$web"
docker restart -t 0 "$web" >/dev/null
test "$(docker exec "$reader" sh -ec 'echo restarted | nc -w 2 api 8080')" = restarted
docker rm -f "$web" >/dev/null
if docker exec "$reader" grep -qw api /etc/hosts; then exit 1; fi
site=$(docker create "${native[@]}" --name site --network app "$image" nc -lk -p 8082 -e /tmp/respond)
cat >"$tmp/respond" <<'HTTP'
#!/bin/sh
while IFS= read -r line; do
    [ "$line" != "$(printf '\r')" ] || break
done
printf 'HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nnative'
HTTP
chmod +x "$tmp/respond"
docker cp "$tmp/respond" "$site:/tmp/respond"
docker start "$site" >/dev/null
"$runtime" https --json "$site" 8082/tcp >"$tmp/endpoint"
for state in started restarted; do
    if [ "$state" = restarted ]; then docker restart -t 0 "$site" >/dev/null; fi
    python3 - "$tmp/endpoint" <<'PYTLS'
import http.client, json, socket, ssl, sys, urllib.parse
with open(sys.argv[1]) as file:
    endpoint = json.load(file)
url = urllib.parse.urlsplit(endpoint["URL"])
context = ssl.create_default_context(cafile=endpoint["CA"])
with socket.create_connection(("127.0.0.1", url.port), timeout=5) as raw:
    with context.wrap_socket(raw, server_hostname=url.hostname) as tls:
        tls.sendall(f"GET / HTTP/1.1\r\nHost: {url.netloc}\r\nConnection: close\r\n\r\n".encode())
        response = http.client.HTTPResponse(tls)
        response.begin()
        assert response.status == 200 and response.read() == b"native"
PYTLS
done
docker rm -f "$site" >/dev/null
docker rm -f "$reader" >/dev/null
