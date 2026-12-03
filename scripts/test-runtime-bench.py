#!/usr/bin/env python3
"""Verify the packaged benchmark against Engine events and real container exits."""
import json
import math
import os
from pathlib import Path
import signal
import statistics
import subprocess
import sys
import tempfile
import time


def verify(cli, store):
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=180).strip()

    assert "usage:" in run(cli, "bench", "--help")
    for invalid in [["--runs", "0"], ["--warmup", "-1"], ["--network", "missing"], ["--backend", "unknown"]]:
        assert subprocess.run([cli, "bench", *invalid], env=env, capture_output=True).returncode
    assert not store.exists()
    run(cli, "start")
    try:
        survivor = run("docker", "run", "-d", "--name", "keep", "alpine", "sleep", "180")
        for backend, network in [("shared", "bridge"), ("dedicated", "none")]:
            since = f"{time.time():.9f}"
            result = json.loads(run(cli, "bench", "--backend", backend, "--network", network, "--runs", "3", "--warmup", "1", "--json"))
            assert (result["backend"], result["network"], result["runs"], result["warmup"]) == (backend, network, 3, 1)
            assert len(result["samples"]) == 3
            totals = []
            for sample in result["samples"]:
                phases = [sample[f"{p}_ms"] for p in ["create", "start", "wait", "remove"]]
                assert min(phases) > 0 and math.isclose(sum(phases), sample["total_ms"], rel_tol=.01)
                totals.append(sample["total_ms"])
            assert result["p50_ms"] == statistics.median(totals) and result["p95_ms"] == max(totals)
            events = run("docker", "events", "--since", since, "--until", f"{time.time():.9f}", "--filter", "type=container",
                         "--filter", f"label=io.codeyard.runtime={backend}", "--format", "{{json .}}")
            history = {}
            for line in events.splitlines():
                event = json.loads(line)
                history.setdefault(event["Actor"]["ID"], []).append(event["Action"])
                if event["Action"] == "die":
                    assert event["Actor"]["Attributes"]["exitCode"] == "0"
            assert len(history) == 4 and all(seq == ["create", "start", "die", "destroy"] for seq in history.values()), history
            assert run("docker", "ps", "-aq", "--no-trunc") == survivor
            print(f"{backend}/{network}: 3 samples, p50 {result['p50_ms']:.1f} ms, p95 {result['p95_ms']:.1f} ms", flush=True)

        with subprocess.Popen([cli, "bench", "--backend", "dedicated", "--runs", "1000"], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
            try:
                deadline = time.monotonic() + 30
                while run("docker", "ps", "-aq", "--no-trunc") == survivor:
                    assert time.monotonic() < deadline and proc.poll() is None
                    time.sleep(.02)
                proc.send_signal(signal.SIGINT)
                stdout, stderr = proc.communicate(timeout=45)
                assert proc.returncode and not stdout and b"canceled" in stderr, (stdout, stderr)
            finally:
                if proc.poll() is None:
                    proc.kill()
        assert run("docker", "ps", "-aq", "--no-trunc") == survivor
        assert run("docker", "exec", survivor, "echo", "alive") == "alive"
    finally:
        run(cli, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp) / "store")
