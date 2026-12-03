#!/usr/bin/env python3
"""Reach a host-only TCP service from shared and dedicated host-mode VMs."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
import secrets
import subprocess
import sys
import tempfile
import threading
import time

engine = sys.argv[1]
token = secrets.token_hex(12)

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(token.encode())

    def log_message(self, *args):
        pass

with tempfile.TemporaryDirectory() as store, ThreadingHTTPServer(("127.0.0.1", 0), Handler) as host:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST="unix://" + store + "/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    thread = threading.Thread(target=host.serve_forever, daemon=True)
    thread.start()
    port = host.server_port
    url = f"http://127.0.0.1:{port}/"

    def expect_host(cid):
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            result = subprocess.run(["docker", "exec", cid, "wget", "-T", "2", "-qO-", url],
                                    env=env, capture_output=True, timeout=30)
            if result.returncode == 0 and result.stdout == token.encode():
                return
            time.sleep(.2)
        raise RuntimeError(f"host-only HTTP service unreachable from {cid}")

    try:
        run(engine, "start")
        for backend in ("dedicated", "shared"):
            cid = run("docker", "run", "-d", "--label", "io.codeyard.runtime=" + backend,
                      "--network", "host", "alpine", "sleep", "90")
            expect_host(cid)
            run("docker", "exec", "-d", cid, "sh", "-ec",
                'echo $$ >/tmp/local.pid; exec nc -ll -s 127.0.0.1 -p "$1" -e cat', "sh", str(port))
            run("docker", "exec", cid, "sh", "-ec",
                'for i in $(seq 1 40); do grep -q ":$1 .* 0A " /proc/net/tcp && exit 0; sleep .1; done; exit 1',
                "sh", f"{port:04X}")
            assert run("docker", "exec", cid, "sh", "-ec",
                       'echo local | nc -w 2 127.0.0.1 "$1"', "sh", str(port)) == "local"
            run("docker", "exec", cid, "sh", "-ec", 'kill "$(cat /tmp/local.pid)"')
            expect_host(cid)
            if backend == "shared":
                remaining = run("docker", "run", "-d", "--label", "io.codeyard.runtime=shared",
                                "--network", "host", "alpine", "sleep", "90")
                expect_host(remaining)
            isolated = run("docker", "run", "-d", "--label", "io.codeyard.runtime=" + backend,
                           "--network", "none", "alpine", "sleep", "90")
            result = subprocess.run(["docker", "exec", isolated, "wget", "-T", "2", "-O-", url],
                                    env=env, capture_output=True, timeout=30)
            if result.returncode == 0 or b"Connection refused" not in result.stderr:
                raise RuntimeError(f"{backend} isolated VM probe: {result}")
            run("docker", "rm", "-f", isolated)
            run("docker", "rm", "-f", cid)
            if backend == "shared":
                expect_host(remaining)
                run("docker", "rm", "-f", remaining)
            print(f"{backend}: host HTTP, guest-local precedence, host HTTP after guest release, and none isolation verified", flush=True)
    finally:
        run(engine, "shutdown")
        host.shutdown()
        thread.join()
