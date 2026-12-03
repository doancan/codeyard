#!/usr/bin/env python3
"""Measure a busy process across create, live quota change, and engine restart."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

PROBE = """
import time
start = time.monotonic()
cpu = time.process_time()
while time.monotonic() - start < 3:
    pass
print((time.process_time() - cpu) / (time.monotonic() - start))
"""


def verify(engine, store):
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=240).strip()

    run(engine, "start")
    try:
        run("docker", "pull", "python:3.13-alpine")
        launcher = engine.with_name("codeyard-runtime")
        cli = run(launcher, "run", "--shared", "--cpus=0.25", "python:3.13-alpine", "python", "-c", PROBE)
        compose_file = Path(store) / "compose.yaml"
        compose_file.write_text("""services:
  probe:
    image: python:3.13-alpine
    cpus: 0.25
    network_mode: none
    command: ["sleep", "240"]
""")
        compose = [launcher, "compose", "-p", "cpuquota", "-f", compose_file]
        run(*compose, "up", "-d")
        try:
            container = run(*compose, "ps", "-q", "probe")
            assert run("docker", "inspect", "-f", "{{.HostConfig.NanoCpus}}", container) == "250000000"
            service = run("docker", "exec", container, "python", "-c", PROBE)
        finally:
            run(*compose, "down")
        for entry, observed in (("CLI", cli), ("Compose", service)):
            print(f"{entry} CPU fraction: {observed}", flush=True)
            assert 0.17 < float(observed) < 0.31
        for backend in ("shared", "dedicated"):
            container = run("docker", "run", "-d", "--network", "none", "--label",
                            f"io.codeyard.runtime={backend}", "--cpus", "0.1",
                            "python:3.13-alpine", "sleep", "240")
            probe = ["docker", "exec", container, "python", "-c", PROBE]
            low = float(run(*probe))
            assert 0.055 < low < 0.15, (backend, low)
            started = run("docker", "inspect", "-f", "{{.State.StartedAt}}", container)
            run("docker", "update", "--cpus", "0.5", "--pids-limit", "24", container)
            high = float(run(*probe))
            assert 0.30 < high < 0.57, (backend, high)
            assert run("docker", "inspect", "-f", "{{.State.StartedAt}}", container) == started
            assert run("docker", "inspect", "-f", "{{.HostConfig.NanoCpus}}", container) == "500000000"
            run("docker", "stop", "-t", "0", container)
            run("docker", "update", "--cpus", "0.2", container)
            run(engine, "shutdown")
            run(engine, "start")
            run("docker", "start", container)
            restored = float(run(*probe))
            assert 0.12 < restored < 0.26, (backend, restored)
            run("docker", "rm", "-f", container)
            print(f"{backend} observed CPU fractions: {low:.2f}, {high:.2f}, {restored:.2f}", flush=True)
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as store:
        verify(Path(sys.argv[1]).resolve(), store)
