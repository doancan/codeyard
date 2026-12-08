#!/usr/bin/env python3
"""Check startup cadence, health history and retry streaks across a restart."""
from datetime import datetime
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def utc_timestamp(value):
    seconds, _, fraction = value.rstrip("Z").partition(".")
    return datetime.fromisoformat(seconds).replace(microsecond=int((fraction + "000000")[:6]))


def verify(engine, root, backends):
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(root), DOCKER_HOST=f"unix://{root}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=120).strip()

    def wait_health(container, predicate):
        deadline = time.monotonic() + 45
        while True:
            state = json.loads(run("docker", "inspect", "-f", "{{json .State.Health}}", container))
            if predicate(state):
                return state
            if time.monotonic() >= deadline:
                raise RuntimeError(state)
            time.sleep(0.1)

    run(engine, "start")
    try:
        seed = run("docker", "run", "-d", "--network", "none", "--label", "io.codeyard.runtime=shared",
                   "--health-cmd", "if test -f /ready; then echo ready; else echo waiting; exit 1; fi",
                   "--health-start-period", "2m", "--health-start-interval", "500ms",
                   "--health-interval", "4s", "--health-retries", "1", "alpine", "sleep", "120")
        run("docker", "exec", seed, "true")
        run("docker", "commit", seed, "health-cadence:test")
        run("docker", "rm", "-f", seed)
        for backend in backends:
            container = run("docker", "run", "-d", "--network", "none", "--label", f"io.codeyard.runtime={backend}",
                            "health-cadence:test", "sleep", "120")
            state = wait_health(container, lambda s: any(p["Output"].strip() == "waiting" for p in s["Log"]))
            assert (state["Status"], state["FailingStreak"]) == ("starting", 0), state
            run("docker", "exec", container, "touch", "/ready")
            state = wait_health(container, lambda s: sum(p["ExitCode"] == 0 for p in s["Log"]) >= 2)
            first, second = state["Log"][-2:]
            gap = utc_timestamp(second["Start"]) - utc_timestamp(first["End"])
            assert state["Status"] == "healthy" and gap.total_seconds() >= 3.9, state
            run("docker", "exec", container, "rm", "/ready")
            failed = wait_health(container, lambda s: s["Status"] == "unhealthy")
            assert failed["FailingStreak"] >= 1, failed
            last = failed["Log"][-1]
            run("docker", "restart", "-t", "0", container)
            restarted = wait_health(container, lambda s: s["Log"] and utc_timestamp(s["Log"][-1]["End"]) > utc_timestamp(last["End"]))
            assert last in restarted["Log"] and len(restarted["Log"]) <= 5, restarted
            assert (restarted["Status"], restarted["FailingStreak"]) == ("starting", 0), restarted
            run("docker", "exec", container, "touch", "/ready")
            wait_health(container, lambda s: s["Status"] == "healthy")
            run("docker", "rm", "-f", container)
            print(f"{backend}: regular interval {gap.total_seconds():.2f}s, restart history and recovery verified", flush=True)
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp), sys.argv[2:] or ("shared", "dedicated"))
