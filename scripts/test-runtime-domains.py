#!/usr/bin/env python3
"""Route two container hostnames through one HTTP and one TLS port."""
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time

bundle = Path(sys.argv[1]).resolve()
cli = bundle / "codeyard-runtime"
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
            create("one", "dedicated", "--label", "io.codeyard.runtime=dedicated")
            create("two", "shared", "--label", "io.codeyard.runtime=shared",
                   "--label", "io.codeyard.https.name=api.demo", "--expose", "8000",
                   "--label", "io.codeyard.domains.port=8080")
            expect("one.localhost", "dedicated", http, https)
            expect("api.demo.localhost", "shared", http, https)
            assert json.loads(run(cli, "domains", "set", "--http", str(http)).stdout)["HTTPS"] == https
            assert run(cli, "domains", "set", "--http", "0", check=False).returncode
            assert configure(http, busy, check=False).returncode
            expect("one.localhost", "dedicated", http, https)
            configure(https, http)
            expect("api.demo.localhost", "shared", https, http)
            run("docker", "rename", "one", "new")
            assert probe("one.localhost", "http", https).returncode
            expect("new.localhost", "dedicated", https, http)
            create("collision", "duplicate", "--label", "io.codeyard.https.name=api.demo")
            assert probe("api.demo.localhost", "http", https).returncode
            run("docker", "rm", "-f", "collision")
            expect("api.demo.localhost", "shared", https, http)
            run(cli, "shutdown")
            state = json.loads(run(cli, "domains").stdout)
            assert (state["HTTP"], state["HTTPS"]) == (https, http)
            run("docker", "start", "new")
            expect("new.localhost", "dedicated", https, http)
            run(cli, "domains", "off")
            assert probe("new.localhost", "https", http).returncode
            print("Shared HTTP/HTTPS hostnames, IPv4/IPv6, port conflict rollback, live swap, "
                  "rename, duplicate hostname, engine restart and disable verified")
        finally:
            run(cli, "shutdown")
