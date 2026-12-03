#!/usr/bin/env python3
"""Check Docker log filters against two runs and a live writer."""
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

STAMP = r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{9}Z"


def verify(engine, store):
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def docker(*args):
        return subprocess.run(["docker", *args], env=env, text=True, capture_output=True, check=True, timeout=60)

    subprocess.run([engine, "start"], env=env, check=True)
    try:
        for mode in ["shared", "dedicated"]:
            cid = docker("create", "--network", "none", "--label", f"io.codeyard.runtime={mode}", "alpine",
                         "sh", "-ec", "if test -f /again; then echo second; exit; fi; touch /again; "
                         "printf 'one\\ntwo\\npar'; sleep 0.3; printf 'tial\\n'; sleep 0.2; echo err >&2").stdout.strip()
            docker("start", cid)
            assert docker("wait", cid).stdout.strip() == "0"
            result = docker("logs", "--tail", "2", cid)
            assert (result.stdout, result.stderr) == ("partial\n", "err\n"), result
            result = docker("logs", "--timestamps", cid)
            assert re.fullmatch(f"{STAMP} one\n{STAMP} two\n{STAMP} partial\n", result.stdout), result
            assert re.fullmatch(f"{STAMP} err\n", result.stderr), result
            first = result.stdout.split()[0]
            docker("start", cid)
            docker("wait", cid)
            result = docker("logs", "--timestamps", "--tail", "1", cid)
            last = result.stdout.split()[0]
            assert result.stdout.rstrip().endswith(" second") and not result.stderr, result
            result = docker("logs", "--since", last, cid)
            assert (result.stdout, result.stderr) == ("second\n", ""), result
            result = docker("logs", "--until", first, cid)
            assert result.stdout.startswith("one\n") and "second" not in result.stdout and not result.stderr, result
            assert not docker("logs", "--tail", "0", cid).stdout
            print(f"{mode}: line tails, timestamps, stdout/stderr and restart time windows verified", flush=True)

        cid = docker("run", "-d", "--label", "io.codeyard.runtime=shared", "alpine", "sh", "-ec",
                     "echo before; touch /ready; while ! test -f /go; do sleep 0.1; done; echo hidden >&2; echo after; sleep 120").stdout.strip()
        docker("exec", cid, "sh", "-ec", "while ! test -f /ready; do sleep 0.1; done")
        # Wait for the flushed HTTP headers so the append is after the tail snapshot.
        import http.client
        import socket

        class Connection(http.client.HTTPConnection):
            def connect(self):
                self.sock = socket.socket(socket.AF_UNIX)
                self.sock.settimeout(10)
                self.sock.connect(str(store / "docker.sock"))

        connection = Connection("localhost")
        connection.request("GET", f"/containers/{cid}/logs?stdout=1&follow=1&tail=0&until={time.time()+3:.6f}")
        response = connection.getresponse()
        docker("exec", cid, "touch", "/go")
        data = response.read()
        connection.close()
        assert response.status == 200 and data[8:] == b"after\n", data
        print("Live tail and until deadline verified", flush=True)
    finally:
        subprocess.run([engine, "shutdown"], env=env, check=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(sys.argv[1], Path(tmp) / "store")
