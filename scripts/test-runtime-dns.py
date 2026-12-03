#!/usr/bin/env python3
"""Resolve a short service name using a DNS server on a private project bridge."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

SERVER = """
import socket
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
s.bind(('', 53))
open('/tmp/ready', 'w').close()
while True:
    query, peer = s.recvfrom(512)
    pos = 12
    labels = []
    while query[pos]:
        n = query[pos]
        labels.append(query[pos+1:pos+1+n])
        pos += 1+n
    question = query[12:pos+5]
    hit = labels == [b'lookup', b'test', b'internal'] and query[pos+1:pos+3] == bytes.fromhex('0001')
    flags = '81800001000100000000' if hit else '81830001000000000000'
    answer = bytes.fromhex('c00c00010001000000010004c000022a') if hit else b''
    s.sendto(query[:2] + bytes.fromhex(flags) + question + answer, peer)
"""


def verify(engine, store):
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=240).strip()

    run(engine, "start")
    try:
        run("docker", "network", "create", "--subnet", "192.0.2.0/24", "dns-test")
        image = "python:3.13-alpine"
        server = run("docker", "run", "-d", "--network", "dns-test", "--ip", "192.0.2.53",
                     "--label", "io.codeyard.runtime=shared", image, "python", "-c", SERVER)
        run("docker", "exec", server, "sh", "-ec", "for i in 1 2 3 4 5; do test -f /tmp/ready && exit 0; sleep 1; done; exit 1")
        for mode in ("shared", "dedicated"):
            client = run("docker", "create", "--network", "dns-test", "--label", f"io.codeyard.runtime={mode}",
                         "--dns", "192.0.2.53", "--dns-search", "test.internal", "--dns-option", "ndots:1",
                         "--dns-option", "timeout:1", image, "sleep", "180")
            conf = json.loads(run("docker", "inspect", client))[0]["HostConfig"]
            assert (conf["Dns"], conf["DnsSearch"], conf["DnsOptions"]) == (["192.0.2.53"], ["test.internal"], ["ndots:1", "timeout:1"]), conf
            for _ in range(2):
                run("docker", "start", client)
                contents = run("docker", "exec", client, "cat", "/etc/resolv.conf").splitlines()
                assert "nameserver 192.0.2.53" in contents and "options ndots:1 timeout:1" in contents, contents
                assert run("docker", "exec", client, "python", "-c", "import socket; print(socket.gethostbyname('lookup'))") == "192.0.2.42"
                run("docker", "stop", "-t", "0", client)
            run("docker", "rm", client)
            print(f"{mode}: DNS server, search suffix, resolver options and restart verified", flush=True)
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp))
