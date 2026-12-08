#!/usr/bin/env python3
"""Exercise Engine wait conditions against a real workload in a private store."""
from contextlib import ExitStack
import http.client
import json
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile


def verify(engine, store):
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def docker(*args):
        return subprocess.check_output(["docker", *args], env=env, text=True).strip()

    class Connection(http.client.HTTPConnection):
        def connect(self):
            self.sock = socket.socket(socket.AF_UNIX)
            self.sock.settimeout(90)
            self.sock.connect(str(store / "docker.sock"))

    with ExitStack() as stack:
        subprocess.run([engine, "start"], env=env, check=True)
        stack.callback(subprocess.run, [engine, "shutdown"], env=env, check=True)
        for mode in ("shared", "dedicated"):
            cid = docker("create", "--network", "none", "--label", f"io.codeyard.runtime={mode}",
                         "alpine", "sh", "-c", "test -f /ran && exit 19; touch /ran; exit 7")

            def wait(condition, expected=200):
                conn = Connection("localhost")
                stack.callback(conn.close)
                conn.request("POST", f"/containers/{cid}/wait?condition={condition}")
                response = conn.getresponse()
                assert response.status == expected, (response.status, condition)
                return conn, response

            def exit_code(response):
                return json.load(response)["StatusCode"]

            wait("unknown", 400)
            assert exit_code(wait("not-running")[1]) == 0
            removal_conn, removal = wait("removed")
            first = wait("next-exit")[1]
            docker("start", cid)
            assert exit_code(first) == 7
            assert docker("wait", cid) == "7"
            next_conn, second = wait("next-exit")
            assert not select.select([next_conn.sock, removal_conn.sock], [], [], 0.2)[0]
            docker("start", cid)
            assert exit_code(second) == 19
            assert not select.select([removal_conn.sock], [], [], 0.2)[0]
            docker("rm", cid)
            assert exit_code(removal) == 19
            cid = docker("create", "--network", "none", "--label", f"io.codeyard.runtime={mode}",
                         "--restart", "on-failure:1", "alpine", "sh", "-ec",
                         "if test -f /attempt; then exit 23; fi; touch /attempt; "
                         "while ! test -f /release; do sleep 0.1; done; exit 7")
            docker("start", cid)
            first_attempt = wait("next-exit")[1]
            final_attempt = wait("not-running")[1]
            docker("exec", cid, "touch", "/release")
            assert exit_code(first_attempt) == 7
            assert exit_code(final_attempt) == 23
            assert docker("wait", cid) == "23"
            assert docker("inspect", "-f", "{{.RestartCount}}", cid) == "1"
            docker("rm", cid)
            print(f"{mode}: manual runs, removal and concurrent waiters across a retry verified", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        verify(sys.argv[1], Path(directory) / "store")
