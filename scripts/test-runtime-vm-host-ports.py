#!/usr/bin/env python3
"""Verify dedicated VM TCP and UDP listeners on engine host loopback."""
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

    def await_release(kind=socket.SOCK_STREAM):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            with socket.socket(socket.AF_INET, kind) as probe:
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
        run("docker", "exec", "-d", cid, "sh", "-ec",
            'echo $$ >/tmp/udp.pid; exec nc -u -l -s 127.0.0.1 -p "$1" -e /bin/cat', "sh", str(port))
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
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp:
            udp.settimeout(1)
            udp.connect(("127.0.0.1", port))
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                udp.send(b"first")
                try:
                    if udp.recv(64) == b"first":
                        break
                except (TimeoutError, ConnectionRefusedError):
                    pass
            else:
                raise RuntimeError("guest UDP server unreachable")
            # BusyBox connects the bound socket to the first client. Allow
            # rediscovery before checking that the association still works.
            time.sleep(2)
            for payload in (b"second", bytes(range(256)) * 4):
                udp.send(payload)
                assert udp.recv(2048) == payload
        run("docker", "exec", cid, "sh", "-ec", 'kill "$(cat /tmp/udp.pid)"')
        await_release(socket.SOCK_DGRAM)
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
        print("TCP and UDP shared a host port, datagrams survived rediscovery, and listeners closed on exit")
    finally:
        run(engine, "shutdown")
