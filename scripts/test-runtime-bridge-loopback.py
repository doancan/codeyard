#!/usr/bin/env python3
"""Verify a dedicated default bridge can opt into or out of Mac loopback access."""
import http.server
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import threading
import time

engine = Path(sys.argv[1]).resolve()
token = secrets.token_hex(16)


class Probe(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(token.encode())

    def log_message(self, *args):
        pass


def verify(port, enabled):
    with tempfile.TemporaryDirectory() as store:
        env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST=f"unix://{store}/docker.sock")
        env.pop("DOCKER_CONTEXT", None)
        env.pop("CODEYARD_BRIDGE_HOST_LOOPBACK", None)
        if not enabled:
            env["CODEYARD_BRIDGE_HOST_LOOPBACK"] = "off"

        def run(*args):
            return subprocess.check_output(args, env=env, text=True, timeout=60).strip()

        def fetch(name, host):
            return subprocess.run(["docker", "exec", name, "wget", "-T", "2", "-qO-", f"http://{host}:{port}/"],
                                  env=env, capture_output=True, text=True, timeout=10)

        try:
            run(engine, "start")
            run("docker", "network", "create", "--internal", "private")
            for network in ("bridge", "private", "none"):
                run("docker", "run", "-d", "--label", "io.codeyard.runtime=dedicated", "--name", network,
                    "--network", network, "alpine", "sleep", "120")
            gateway = run("docker", "exec", "bridge", "awk", '$2 == "host.docker.internal" {print $1; exit}', "/etc/hosts")
            assert gateway
            if enabled:
                deadline = time.monotonic() + 15
                while fetch("bridge", "host.docker.internal").stdout != token:
                    if time.monotonic() >= deadline:
                        raise AssertionError("Mac loopback HTTP response missing on default bridge")
                    time.sleep(0.2)
                assert fetch("bridge", "127.0.0.1").returncode != 0
            else:
                assert fetch("bridge", "host.docker.internal").returncode != 0
            for name in ("private", "none"):
                run("docker", "exec", name, "true")
                assert fetch(name, gateway).returncode != 0
                assert fetch(name, "host.docker.internal").returncode != 0
        finally:
            run(engine, "shutdown")


if sys.platform != "darwin":
    raise SystemExit("requires macOS")
with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Probe) as server:
    worker = threading.Thread(target=server.serve_forever)
    worker.start()
    try:
        for enabled in (True, False):
            verify(server.server_port, enabled)
    finally:
        server.shutdown()
        worker.join()
print("Mac loopback HTTP, bridge opt-out, guest localhost and internal/offline isolation verified")
