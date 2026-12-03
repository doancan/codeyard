#!/usr/bin/env python3
"""Exercise public diagnostics against stopped, active and mismatched stores."""
import json
import os
from pathlib import Path
import shutil
import socket
import select
import subprocess
import sys
import tempfile
import threading


def verify(bundle, tmp):
    store = tmp / "store"
    cli = bundle / "codeyard-runtime"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args, check=True):
        return subprocess.run(args, env=env, check=check, text=True, capture_output=True, timeout=120)

    def report(status, binary=cli):
        result = run(binary, "doctor", "--json", check=False)
        assert result.returncode == status, (result.returncode, result.stdout, result.stderr)
        assert len(result.stdout.splitlines()) == 1
        data = json.loads(result.stdout)
        assert data["ready"] == (status == 0)
        return {item["name"]: item for item in data["checks"]}

    assert report(1)["engine"]["status"] == "stopped"
    assert run(cli, "diag", "logs").stdout == ""
    offline_report = tmp / "offline.json"
    run(cli, "diag", "report", "--out", offline_report)
    offline = json.loads(offline_report.read_text())
    assert offline["engineLog"] == [] and any(d["status"] == "stopped" for d in offline["checks"])
    assert not store.exists()
    assert run(cli, "doctor", "--bad", check=False).returncode != 0
    run(cli, "start")
    try:
        run("docker", "run", "-d", "--name", "doctor-web", "alpine", "sleep", "180")
        assert all(d["status"] == "ok" for d in report(0).values())
        assert "Docker API" in run(cli, "doctor").stdout
        assert run("docker", "exec", "doctor-web", "echo", "healthy").stdout.strip() == "healthy"

        with (store / "engine.log").open("a") as log:
            log.write("first marker\nAuthorization: Bearer sample-private-value\nlast marker\n")
        assert run(cli, "diag", "logs", "-n", "1").stdout == "last marker\n"
        with subprocess.Popen([cli, "diag", "logs", "-f", "-n", "1"], env=env, stdout=subprocess.PIPE) as follower:
            try:
                assert select.select([follower.stdout], [], [], 10)[0]
                assert follower.stdout.readline() == b"last marker\n"
                with (store / "engine.log").open("a") as log:
                    log.write("follow marker\n")
                assert select.select([follower.stdout], [], [], 10)[0]
                assert follower.stdout.readline() == b"follow marker\n"
            finally:
                follower.terminate()
        generated = subprocess.run([cli, "diag", "report"], env=env, cwd=tmp,
                                   capture_output=True, text=True, check=True, timeout=15)
        path = tmp / generated.stdout.strip()
        original = path.read_bytes()
        saved = json.loads(original)
        assert path.stat().st_mode & 0o777 == 0o600
        assert b"sample-private-value" not in original and "[redacted]" in saved["engineLog"]
        assert "follow marker" in saved["engineLog"]
        assert any(d["name"] == "engine" and d["status"] == "ok" for d in saved["checks"])
        assert run(cli, "diag", "report", "--out", path, check=False).returncode != 0 and path.read_bytes() == original

        # Isolate the diagnostic executable so damage never touches the actual bundle.
        incomplete = tmp / "incomplete"
        incomplete.mkdir()
        shutil.copy2(bundle / "codeyard-runtime-engine", incomplete)
        checks = report(1, incomplete / "codeyard-runtime-engine")
        assert checks["engine"]["status"] == "ok"
        assert run(incomplete / "codeyard-runtime-engine", "doctor", check=False).returncode == 1
        if sys.platform == "linux":
            hidden = subprocess.run([bundle / "codeyard-runtime-engine", "doctor", "--json"],
                                    env=dict(env, PATH=str(incomplete)), capture_output=True, text=True, timeout=15)
            assert hidden.returncode == 1
            qemu = next(d for d in json.loads(hidden.stdout)["checks"] if d["name"] == "qemu-system-aarch64")
            assert qemu["status"] == "error" and qemu["action"]
        for name in ["guest", "compose"]:
            assert checks[name]["status"] == "error" and checks[name]["action"]
    finally:
        run(cli, "shutdown")
    assert report(1)["engine"]["status"] == "stopped"
    path = store / "docker.sock"
    with socket.socket(socket.AF_UNIX) as fake:
        fake.bind(str(path))
        fake.listen(1)
        def serve():
            conn, _ = fake.accept()
            with conn:
                conn.recv(4096)
                conn.sendall(b'HTTP/1.0 200 OK\r\n\r\n{"Platform":{"Name":"other"},"ApiVersion":"1.52"}')
        responder = threading.Thread(target=serve, daemon=True)
        responder.start()
        assert report(1)["engine"]["status"] == "error"
        responder.join(timeout=3)
        assert not responder.is_alive()
    assert report(1)["engine"]["status"] == "error"  # Stale Unix socket.
    print("Verified offline, running workload, incomplete bundle, foreign API and stale socket")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as temp:
        verify(Path(sys.argv[1]).resolve(), Path(temp))
