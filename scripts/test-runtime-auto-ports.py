#!/usr/bin/env python3
"""Check kernel-assigned TCP/UDP ports with Docker and the Codeyard launcher."""
import json
import os
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
import urllib.parse
from pathlib import Path


def verify(bundle, store):
    engine = bundle / "codeyard-runtime-engine"
    cli = bundle / "codeyard-runtime"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True).strip()

    def port(container, key):
        address, value = run("docker", "port", container, key).split(":")
        assert address == "127.0.0.1", address
        return int(value)

    def probe(container):
        tcp = port(container, "8080/tcp")
        udp = port(container, "8080/udp")
        deadline = time.monotonic() + 60
        while True:
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{tcp}/", timeout=2) as response:
                    assert response.read().strip() == b"auto-port"
                with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as peer:
                    peer.settimeout(2)
                    message = b"port\x00probe"
                    peer.sendto(message, ("127.0.0.1", udp))
                    data, addr = peer.recvfrom(100)
                    assert data == message and addr == ("127.0.0.1", udp)
                break
            except (OSError, TimeoutError):
                if time.monotonic() > deadline:
                    raise
                time.sleep(0.2)
        endpoint = json.loads(run(cli, "https", "--json", container))
        assert endpoint["URL"].startswith(f"https://{container}.localhost:")
        url = urllib.parse.urlsplit(endpoint["URL"])
        assert run("curl", "-fsS", "--noproxy", "*", "--cacert", endpoint["CA"],
                   "--resolve", f"{url.hostname}:{url.port}:127.0.0.1", endpoint["URL"]) == "auto-port"
        return tcp

    run(engine, "start")
    try:
        service = ["busybox:1.37", "sh", "-ec",
                   "udpsvd -E 0.0.0.0 8080 cat & echo auto-port >/tmp/index.html; exec httpd -f -p 8080 -h /tmp"]
        for mode in ["shared", "dedicated"]:
            run("docker", "run", "-d", "--label", f"io.codeyard.runtime={mode}", "--name", mode,
                "--expose", "8080/tcp", "--expose", "8080/udp", "-P", *service)
            probe(mode)
            run("docker", "restart", mode)
            probe(mode)
        assert port("shared", "8080/tcp") != port("dedicated", "8080/tcp")
        run("docker", "commit", "shared", "auto-port-fixture:local")
        run("docker", "run", "-d", "--name", "inherited", "-P", "auto-port-fixture:local")
        probe("inherited")
        run("docker", "run", "-d", "--name", "single", "-p", "8080", "-p", "8080/udp", *service)
        probe("single")
        run(cli, "run", "--shared", "--network", "bridge", "-d", "--name", "explicit", "-p", "8080", "-p", "8080/udp", *service)
        assigned = probe("explicit")
        run("docker", "stop", "explicit")
        with socket.socket() as released:
            released.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            released.bind(("127.0.0.1", assigned))
        print("Dynamic TCP/UDP, publish-all, concurrent containers, restart and HTTPS discovery verified")
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as work:
        verify(Path(sys.argv[1]).resolve(), Path(work) / "store")
