#!/usr/bin/env python3
"""Route two container hostnames through one HTTP and one TLS port."""
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time

bundle = Path(sys.argv[1]).resolve()
cli = bundle / "codeyard-runtime"
linux_resolver = sys.argv[2:] == ["--linux-system-dns"]

def lookup(port, name, kind, tcp=False):
    qname = b"".join(bytes([len(label)]) + label.encode() for label in name.split(".")) + b"\0"
    packet = struct.pack("!6H", 41, 256, 1, 0, 0, 0) + qname + struct.pack("!HH", kind, 1)
    with socket.socket(type=socket.SOCK_STREAM if tcp else socket.SOCK_DGRAM) as sock:
        sock.settimeout(3)
        sock.connect(("127.0.0.1", port))
        if tcp:
            sock.sendall(struct.pack("!H", len(packet)) + packet)
            with sock.makefile("rb") as stream:
                data = stream.read(struct.unpack("!H", stream.read(2))[0])
        else:
            sock.sendall(packet)
            data = sock.recv(4096)
    ident, flags, questions, answers, _, _ = struct.unpack_from("!6H", data)
    assert ident == 41 and flags & 0x8000 and questions == 1
    address = None
    if answers:
        assert answers == 1 and kind in (1, 28)
        address = socket.inet_ntop(socket.AF_INET if kind == 1 else socket.AF_INET6, data[-(4 if kind == 1 else 16):])
    return flags & 15, address

with tempfile.TemporaryDirectory() as store:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args, check=True):
        return subprocess.run(args, env=env, capture_output=True, text=True, check=check, timeout=90)

    def create(name, token, *options):
        run("docker", "run", "-d", "--name", name, *options, "--expose", "8080", "alpine", "sh", "-ec",
            r"""echo "$0" >/tmp/body
cat >/tmp/serve <<'SH'
#!/bin/sh
while IFS= read -r line && [ "${#line}" -gt 1 ]; do :; done
printf 'HTTP/1.0 200 OK\r\nConnection: close\r\n\r\n'
cat /tmp/body
SH
chmod +x /tmp/serve
exec nc -ll -p 8080 -e /tmp/serve""", token)

    def probe(host, scheme, port, address="127.0.0.1"):
        return run("curl", "-fsS", "--noproxy", "*", "--cacert", ca, "--max-time", "3",
                   "--resolve", f"{host}:{port}:{address}", f"{scheme}://{host}:{port}/", check=False)

    def expect(host, token, plain, secure):
        for scheme, port in (("http", plain), ("https", secure)):
            for addr in ("127.0.0.1", "[::1]"):
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    result = probe(host, scheme, port, addr)
                    if result.returncode == 0 and result.stdout.strip() == token:
                        break
                    time.sleep(.2)
                else:
                    raise RuntimeError(f"{host} {scheme} {addr}: {result}; {run('docker', 'ps', '-a').stdout}")

    def configure(plain, secure, check=True):
        return run(cli, "domains", "set", "--http", str(plain), "--https", str(secure), check=check)

    with socket.socket() as a, socket.socket() as b, socket.socket() as occupied:
        for sock in (a, b, occupied):
            sock.bind(("127.0.0.1", 0))
        http, https, busy = (sock.getsockname()[1] for sock in (a, b, occupied))
        a.close()
        b.close()
        try:
            info = json.loads(configure(http, https).stdout)
            assert (info["HTTP"], info["HTTPS"]) == (http, https)
            ca = info["CA"]
            with socket.socket() as available:
                available.bind(("127.0.0.1", 0))
                dns = 53 if linux_resolver else available.getsockname()[1]
            assert json.loads(run(cli, "domains", "dns").stdout)["Port"] == 0
            assert json.loads(run(cli, "domains", "dns", str(dns)).stdout)["Port"] == dns
            with socket.socket(type=socket.SOCK_DGRAM) as used:
                used.bind(("127.0.0.1", 0))
                assert run(cli, "domains", "dns", str(used.getsockname()[1]), check=False).returncode
            assert lookup(dns, "unrelated.example", 1) == (5, None)
            assert lookup(dns, "one.localhost", 1) == (3, None)
            create("one", "dedicated", "--label", "io.codeyard.runtime=dedicated")
            create("two", "shared", "--label", "io.codeyard.runtime=shared",
                   "--label", "io.codeyard.https.name=api.demo", "--expose", "8000",
                   "--label", "io.codeyard.domains.port=8080")
            expect("one.localhost", "dedicated", http, https)
            expect("api.demo.localhost", "shared", http, https)
            for name in ("one.localhost", "api.demo.localhost"):
                for tcp in (True, False):
                    assert lookup(dns, name, 1, tcp) == (0, "127.0.0.1")
                    assert lookup(dns, name, 28, tcp) == (0, "::1")
                    assert lookup(dns, name, 16, tcp) == (0, None)
            if linux_resolver or sys.platform == "darwin":
                # A private mount namespace lets glibc use the runtime DNS server
                # without touching the host/container resolver configuration.
                prefix = []
                if linux_resolver:
                    resolv = Path(store) / "resolv.conf"
                    resolv.write_text("nameserver 127.0.0.1\noptions timeout:1 attempts:1\n")
                    prefix = ["unshare", "--mount", "--propagation", "private", "sh", "-ec",
                              'mount --bind "$1" /etc/resolv.conf; shift; exec "$@"', "sh", str(resolv)]
                run(*prefix, sys.executable, "-c", """
import http.client, ssl, sys
c = http.client.HTTPSConnection("api.demo.localhost", int(sys.argv[1]), timeout=4,
                                context=ssl.create_default_context(cafile=sys.argv[2]))
c.request("GET", "/")
r = c.getresponse()
assert r.status == 200 and r.read().strip() == b"shared"
""", str(https), ca)
            assert json.loads(run(cli, "domains", "set", "--http", str(http)).stdout)["HTTPS"] == https
            assert run(cli, "domains", "set", "--http", "0", check=False).returncode
            assert configure(http, busy, check=False).returncode
            expect("one.localhost", "dedicated", http, https)
            configure(https, http)
            expect("api.demo.localhost", "shared", https, http)
            run("docker", "rename", "one", "new")
            assert lookup(dns, "one.localhost", 1) == (3, None)
            assert lookup(dns, "new.localhost", 1) == (0, "127.0.0.1")
            assert probe("one.localhost", "http", https).returncode
            expect("new.localhost", "dedicated", https, http)
            create("collision", "duplicate", "--label", "io.codeyard.https.name=api.demo")
            assert lookup(dns, "api.demo.localhost", 1) == (2, None)
            assert probe("api.demo.localhost", "http", https).returncode
            run("docker", "rm", "-f", "collision")
            expect("api.demo.localhost", "shared", https, http)
            run(cli, "shutdown")
            state = json.loads(run(cli, "domains").stdout)
            assert (state["HTTP"], state["HTTPS"]) == (https, http)
            assert json.loads(run(cli, "domains", "dns").stdout)["Port"] == dns
            assert lookup(dns, "new.localhost", 1) == (3, None)
            run("docker", "start", "new")
            expect("new.localhost", "dedicated", https, http)
            assert lookup(dns, "new.localhost", 1) == (0, "127.0.0.1")
            run(cli, "domains", "dns", "off")
            with socket.socket() as closed:
                assert closed.connect_ex(("127.0.0.1", dns)) != 0
            run(cli, "domains", "off")
            assert probe("new.localhost", "https", http).returncode
            print("Shared HTTP/HTTPS hostnames, IPv4/IPv6, port conflict rollback, live swap, "
                  "authoritative DNS over UDP/TCP, rename, duplicate hostname, engine restart and disable verified")
        finally:
            run(cli, "shutdown")
