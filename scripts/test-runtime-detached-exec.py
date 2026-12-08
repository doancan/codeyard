#!/usr/bin/env python3
"""Verify detached exec lifetime, input EOF and exit status in real guests."""
import json
import os
import socket
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def verify(cli, store):
    sock = store / "docker.sock"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{sock}")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=90).strip()

    def api(path, body=None, status=200):
        args = ["curl", "-sS", "--noproxy", "*", "--unix-socket", str(sock), "-w", "\\n%{http_code}"]
        if body is not None:
            args.extend(["-H", "Content-Type: application/json", "-d", json.dumps(body)])
        text, code = subprocess.check_output(
            [*args, "http://localhost" + path], env=env, text=True, timeout=30).rsplit("\n", 1)
        assert int(code) == status, (code, text)
        return json.loads(text) if text else None

    run(cli, "start")
    try:
        for mode in ("shared", "dedicated"):
            cid = run("docker", "run", "-d", "--network", "none", "--label", f"io.codeyard.runtime={mode}", "alpine", "sleep", "300")
            for index, flags in enumerate((["--detach"], ["-di"], ["-dit"])):
                gate = f"/tmp/release-{index}"
                stdin_check = 'test -t 0 || exit 92' if flags == ["-dit"] else 'if read line; then exit 91; fi'
                command = stdin_check + '; while test ! -f "$1"; do sleep .1; done; echo done >"$1.result"; exit 23'
                assert run(cli, "exec", *flags, cid, "sh", "-c", command, "sh", gate) == ""
                ids = api(f"/containers/{cid}/json")["ExecIDs"]
                assert len(ids) == 1, ids
                path = f"/exec/{ids[0]}"
                assert api(path + "/json")["Running"]
                api(path + "/start", {"Detach": True}, 409)
                run(cli, "exec", cid, "touch", gate)
                deadline = time.monotonic() + 20
                while (state := api(path + "/json"))["Running"]:
                    if time.monotonic() > deadline:
                        raise RuntimeError(f"detached exec did not finish: {state}")
                    time.sleep(.1)
                assert state["ExitCode"] == 23, state
                assert not api(f"/containers/{cid}/json")["ExecIDs"]
                assert run(cli, "exec", cid, "cat", gate + ".result") == "done"
            # Lose the attached client before stdout is produced. The Engine must
            # still publish the workload's eventual exit code.
            exec_id = api(f"/containers/{cid}/exec", {
                "Cmd": ["sh", "-c", "while test ! -f /tmp/disconnected; do sleep .1; done; head -c 1048576 /dev/zero; exit 29"],
                "AttachStdout": True,
            }, 201)["Id"]
            with socket.socket(socket.AF_UNIX) as client:
                client.settimeout(15)
                client.connect(str(sock))
                client.sendall((f"POST /exec/{exec_id}/start HTTP/1.1\r\nHost: localhost\r\n"
                                "Connection: Upgrade\r\nUpgrade: tcp\r\nContent-Type: application/json\r\n"
                                "Content-Length: 2\r\n\r\n{}").encode())
                header = b""
                while b"\r\n\r\n" not in header:
                    chunk = client.recv(4096)
                    assert chunk
                    header += chunk
                assert header.startswith(b"HTTP/1.1 101")
            run(cli, "exec", cid, "touch", "/tmp/disconnected")
            deadline = time.monotonic() + 30
            while (state := api(f"/exec/{exec_id}/json"))["Running"]:
                assert time.monotonic() < deadline, state
                time.sleep(.1)
            assert state["ExitCode"] == 29, state
            events = run("docker", "events", "--since", "5m", "--until", f"{time.time():.9f}",
                         "--filter", f"container={cid}", "--filter", "event=exec_die",
                         "--format", '{{index .Actor.Attributes "execID"}} {{index .Actor.Attributes "exitCode"}}')
            assert f"{exec_id} 29" in events.splitlines()
            stale = api(f"/containers/{cid}/exec", {"Cmd": ["touch", "/tmp/stale"]}, 201)["Id"]
            run("docker", "restart", "-t", "0", cid)
            api(f"/exec/{stale}/start", {"Detach": True}, 409)
            run(cli, "exec", cid, "test", "!", "-e", "/tmp/stale")
            run("docker", "rm", "-f", cid)
            print(f"{mode}: detached stdin/TTY, active IDs, exit 23 and restart isolation verified", flush=True)
    finally:
        run(cli, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp) / "store")
