#!/usr/bin/env python3
"""Verify dedicated VM TCP listeners on engine host loopback."""
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time

engine = sys.argv[1]
with tempfile.TemporaryDirectory() as store, socket.socket() as occupied:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST="unix://" + store + "/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    occupied.bind(("127.0.0.1", 0))
    occupied.listen()
    port = occupied.getsockname()[1]

    def await_echo():
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=2) as client:
                    client.sendall(b"vm-host\n")
                    if client.makefile("rb").readline() == b"vm-host\n":
                        return
            except OSError:
                pass
            time.sleep(0.1)
        raise RuntimeError("guest listener did not become reachable on host loopback")

    def await_release():
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            with socket.socket() as probe:
                probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                try:
                    probe.bind(("127.0.0.1", port))
                    return
                except OSError:
                    time.sleep(0.1)
        raise RuntimeError("host port still occupied")

    try:
        run(engine, "start")
        cid = run("docker", "run", "-d", "--network", "host", "alpine", "sleep", "120")

        def start_service():
            run("docker", "exec", "-d", cid, "sh", "-ec",
                'echo $$ >/tmp/server.pid; exec nc -ll -s 127.0.0.1 -p "$1" -e /bin/cat', "sh", str(port))

        start_service()
        # Give the engine time to observe both listeners. The existing host
        # service must retain the port until it explicitly releases it.
        run("docker", "exec", cid, "sh", "-ec",
            'for i in $(seq 1 40); do grep -q ":$1 .* 0A " /proc/net/tcp && exit 0; sleep .1; done; exit 1',
            "sh", f"{port:04X}")
        time.sleep(2)
        with socket.create_connection(("127.0.0.1", port), timeout=2) as client:
            occupied.settimeout(2)
            server, _ = occupied.accept()
            with server:
                client.shutdown(socket.SHUT_WR)
                assert server.recv(1) == b""
                server.sendall(b"host")
                assert client.makefile("rb").read(4) == b"host"
        occupied.close()
        await_echo()
        run("docker", "exec", cid, "sh", "-ec", 'kill "$(cat /tmp/server.pid)"')
        await_release()
        start_service()
        await_echo()
        run("docker", "rm", "-f", cid)
        await_release()
        compose_file = Path(store) / "compose.yaml"
        compose_file.write_text(f"""services:
  echo:
    image: alpine
    network_mode: host
    command: ["nc", "-ll", "-s", "0.0.0.0", "-p", "{port}", "-e", "/bin/cat"]
""")
        compose = [str(Path(engine).with_name("codeyard-compose")), "-p", "hostcheck", "-f", str(compose_file)]
        run(*compose, "up", "-d")
        await_echo()
        run(*compose, "down", "-t", "0")
        await_release()
        print("Undeclared guest TCP listener reached from host; port released on service and VM exit")
    finally:
        run(engine, "shutdown")
