#!/usr/bin/env python3
"""Verify the kernel process limit with a fixed number of child process attempts."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

PROBE = """
import errno, os, signal
children = []
try:
    for i in range(12):
        try:
            pid = os.fork()
        except OSError as error:
            if error.errno != errno.EAGAIN:
                raise
            break
        if pid == 0:
            signal.pause()
            os._exit(0)
        children.append(pid)
    print(len(children), flush=True)
finally:
    for pid in children:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
"""


def verify(engine, store):
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=240).strip()

    run(engine, "start")
    try:
        run("docker", "pull", "python:3.13-alpine")
        for backend in ("shared", "dedicated"):
            for limit, expected in ((8, 7), (-1, 12)):
                container = run("docker", "create", "--network", "none", "--label", f"io.codeyard.runtime={backend}",
                                "--pids-limit", str(limit), "python:3.13-alpine", "python", "-c", PROBE)
                assert run("docker", "inspect", "-f", "{{.HostConfig.PidsLimit}}", container) == str(limit)
                for attempt in range(2):
                    run("docker", "start", container)
                    assert run("docker", "wait", container) == "0", run("docker", "logs", container)
                    assert run("docker", "logs", container).splitlines() == [str(expected)] * (attempt + 1)
                run("docker", "rm", container)
            container = run("docker", "run", "-d", "--network", "none", "--label", f"io.codeyard.runtime={backend}",
                            "python:3.13-alpine", "sleep", "240")
            started = run("docker", "inspect", "-f", "{{.State.StartedAt}}", container)
            probe = ["docker", "exec", container, "python", "-c", PROBE]
            assert run(*probe) == "12"
            run("docker", "update", "--pids-limit", "8", "--memory", "100m", container)
            assert run(*probe) == "6"
            assert run("docker", "inspect", "-f", "{{.HostConfig.PidsLimit}} {{.HostConfig.Memory}}", container) == "8 104857600"
            run("docker", "update", "--pids-limit=-1", container)
            assert run(*probe) == "12"
            assert run("docker", "inspect", "-f", "{{.State.StartedAt}}", container) == started
            run("docker", "stop", "-t", "0", container)
            run("docker", "update", "--pids-limit", "10", container)
            run(engine, "shutdown")
            run(engine, "start")
            run("docker", "start", container)
            assert run(*probe) == "8"
            run("docker", "rm", "-f", container)
            print(f"{backend}: live combined update, cap removal and stopped update across Engine restart verified", flush=True)
            print(f"{backend}: limit of 8 enforced, explicit unlimited allowed 12 children, restart verified", flush=True)
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp))
