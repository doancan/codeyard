#!/usr/bin/env python3
"""Read live container files through the macOS kernel's read-only Finder mount."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlencode

launcher = str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix="cy-finder-test-", dir="/tmp") as tmp:
    base = Path(tmp).resolve()
    store, view = base / "store", base / "Finder"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), CODEYARD_FINDER_DIR=str(view),
               DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, timeout=90)

    def mounted():
        return os.path.ismount(view)

    def wait_for(check):
        for _ in range(100):
            if check():
                return
            time.sleep(.1)
        raise AssertionError(check)

    def inventory():
        return json.loads(run("curl", "-fsS", "--unix-socket", store / "docker.sock", "http://localhost/codeyard/inventory"))

    def finder_path(cid, path):
        return subprocess.run(["curl", "-fsS", "--unix-socket", str(store / "docker.sock"),
                               f"http://localhost/containers/{cid}/codeyard-finder-path?" + urlencode({"path": path})],
                              env=env, capture_output=True, timeout=15)

    try:
        run(launcher, "start")
        wait_for(mounted)
        assert inventory()["FinderAvailable"]
        for backend in ("dedicated", "shared"):
            run("docker", "run", "-d", "--name", backend, "--label", "io.codeyard.runtime=" + backend,
                "--network", "none", "--tmpfs", "/view", "alpine", "sleep", "180")
            run("docker", "exec", backend, "sh", "-ec",
                "mkdir /view/nested; printf first >/view/data; ln -s /view/data /view/nested/link")
            folder = view / backend / "view"
            cid = run("docker", "inspect", "-f", "{{.Id}}", backend).decode().strip()

            result = finder_path(cid, "/view/data")
            assert result.returncode == 0, result.stderr
            selected = Path(json.loads(result.stdout))
            assert selected == view / ("@" + cid) / "view/data"
            assert selected.read_bytes() == b"first"
            assert finder_path(cid, "/../outside").returncode and finder_path(cid, "/absent").returncode
            run("docker", "rename", backend, backend + "-renamed")
            assert selected.read_bytes() == b"first"
            run("docker", "rename", backend + "-renamed", backend)
            assert backend in os.listdir(view)
            assert sorted(os.listdir(folder)) == ["data", "nested"]
            assert (folder / "nested/link").resolve(strict=True) == folder / "data"
            assert (folder / "nested/link").read_bytes() == b"first"
            run("docker", "exec", backend, "sh", "-ec", "printf other >/view/data")
            assert (folder / "data").read_bytes() == b"other"
            try:
                (folder / "data").write_bytes(b"forbidden")
            except OSError:
                pass
            else:
                raise AssertionError("mount accepted a write")
            with (folder / "data").open("rb", buffering=0) as previous:
                run("docker", "rm", "-f", backend)
                wait_for(lambda: backend not in os.listdir(view))
                run("docker", "run", "-d", "--name", backend, "--network", "none", "alpine", "sleep", "180")
                run("docker", "exec", backend, "sh", "-ec", "mkdir /view; printf replacement >/view/data")
                assert (folder / "data").read_bytes() == b"replacement"
                try:
                    old = previous.read()
                except OSError:
                    pass
                else:
                    assert old != b"replacement"
            run("docker", "rm", "-f", backend)
            wait_for(lambda: backend not in os.listdir(view))
            print(f"{backend}: Finder directory, live content, confined link, write rejection and removal passed", flush=True)
    finally:
        run(launcher, "shutdown")
    assert not mounted()
    # Kill only this disposable engine, then recover its stale kernel mount.
    with subprocess.Popen([str(Path(launcher).with_name("codeyard-runtime-engine")), "serve"],
                          env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as proc:
        try:
            wait_for(mounted)
        finally:
            proc.kill()
            proc.wait(timeout=20)
    try:
        run(launcher, "start")
        assert mounted() and os.listdir(view) == []
    finally:
        run(launcher, "shutdown")
    assert not mounted()
    marker = view / "existing"
    marker.write_text("keep")
    try:
        run(launcher, "start")
        assert not mounted() and marker.read_text() == "keep"
        assert not inventory().get("FinderAvailable")
        cid = run("docker", "run", "-d", "--network", "none", "alpine", "sleep", "60").decode().strip()
        assert finder_path(cid, "/etc/hosts").returncode
        run("docker", "rm", "-f", cid)
    finally:
        run(launcher, "shutdown")
