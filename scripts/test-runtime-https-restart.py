#!/usr/bin/env python3
"""Exercise bookmarked local HTTPS URLs across container and Engine restarts."""
import errno
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit


def verify(bundle, store):
    engine = bundle / "codeyard-runtime-engine"
    cli = bundle / "codeyard-runtime"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    addresses = ["127.0.0.1"]
    try:
        with socket.socket(socket.AF_INET6) as probe:
            probe.bind(("::1", 0))
        addresses.append("[::1]")
    except OSError as err:
        if err.errno not in (errno.EADDRNOTAVAIL, errno.EPROTONOSUPPORT, errno.EAFNOSUPPORT):
            raise

    def expect(ep, name):
        url = urlsplit(ep["URL"])
        for address in addresses:
            deadline = time.monotonic() + 45
            while True:
                reply = subprocess.run(["curl", "-fsS", "--max-time", "3", "--noproxy", "*", "--cacert", ep["CA"],
                                        "--resolve", f"{url.hostname}:{url.port}:{address}", ep["URL"]],
                                       capture_output=True, text=True)
                if reply.returncode == 0:
                    assert reply.stdout.strip() == name, reply
                    break
                if time.monotonic() >= deadline:
                    raise RuntimeError(reply.stderr)
                time.sleep(0.15)

    run(engine, "start")
    try:
        for mode in ["shared", "dedicated"]:
            run("docker", "run", "-d", "--label", f"io.codeyard.runtime={mode}", "--name", mode,
                "-p", "8080", "alpine", "sh", "-ec",
                'while true; do printf "HTTP/1.0 200 OK\\r\\n\\r\\n%s\\n" "$0" | nc -l -p 8080 >/dev/null; done', mode)
            ep = json.loads(run(cli, "https", "--json", mode))
            expect(ep, mode)
            run("docker", "restart", "-t", "0", mode)
            expect(ep, mode)
            backend = run("docker", "port", mode, "8080/tcp")
            run("docker", "stop", "-t", "0", mode)
            with socket.socket() as previous_backend:
                previous_backend.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                previous_backend.bind(("127.0.0.1", int(backend.split(":")[1])))
                previous_backend.listen()
                run(engine, "shutdown")
                run(engine, "start")
                run("docker", "start", mode)
                assert run("docker", "port", mode, "8080/tcp") != backend
                expect(ep, mode)
            run("docker", "stop", "-t", "0", mode)
            family, address = (socket.AF_INET6, "::1") if mode == "dedicated" and "[::1]" in addresses else (socket.AF_INET, "127.0.0.1")
            with socket.socket(family) as occupied:
                occupied.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                occupied.bind((address, urlsplit(ep["URL"]).port))
                occupied.listen()
                run("docker", "start", mode)
                replacement = json.loads(run(cli, "https", "--json", mode))
                assert replacement["URL"] != ep["URL"] and replacement["CA"] == ep["CA"]
                expect(replacement, mode)
            run("docker", "rm", "-f", mode)
            print(f"{mode}: HTTPS via {addresses}, both restarts and conflict on {address} verified", flush=True)
            # A response delimited by EOF must finish while the client still has
            # its write half open. Consume the request before closing the service.
            service = r"""echo "$0" >/tmp/body
cat >/tmp/respond <<'SH'
#!/bin/sh
while IFS= read -r line && [ "${#line}" -gt 1 ]; do :; done
printf 'HTTP/1.0 200 OK\r\nConnection: close\r\n\r\n'
cat /tmp/body
SH
chmod +x /tmp/respond
exec nc -ll -p 8080 -e /tmp/respond"""
            extra = ["--expose", "8080"] if mode == "shared" else ["--expose", "8001", "--expose", "8002"]
            run("docker", "run", "-d", "--label", f"io.codeyard.runtime={mode}", "--name", mode,
                "--network", "none", *extra, "alpine", "sh", "-ec", service, mode)
            ep = json.loads(run(cli, "https", "--json", mode, "8080/tcp"))
            if mode == "shared":
                assert json.loads(run(cli, "https", "--json", mode)) == ep
            else:
                ambiguous = subprocess.run([cli, "https", mode], env=env, capture_output=True, text=True)
                assert ambiguous.returncode and "8001/tcp, 8002/tcp" in ambiguous.stderr, ambiguous
            invalid = subprocess.run([cli, "https", mode, "8080/udp"], env=env, capture_output=True)
            assert invalid.returncode
            expect(ep, mode)
            assert run("docker", "port", mode) == ""
            run("docker", "restart", "-t", "0", mode)
            expect(ep, mode)
            run("docker", "stop", "-t", "0", mode)
            run(engine, "shutdown")
            run(engine, "start")
            run("docker", "start", mode)
            expect(ep, mode)
            assert run("docker", "port", mode) == ""
            run("docker", "rm", "-f", mode)
            print(f"{mode}: direct HTTPS without a published port survived both restarts", flush=True)
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp) / "store")
