#!/usr/bin/env python3
"""Exercise native build admission across CLI processes in disposable stores."""
import fcntl
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time


def wait_until(probe, process):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if probe():
            return
        assert process.poll() is None, process.returncode
        time.sleep(0.02)
    raise AssertionError("timed out waiting for build admission")


def held(path):
    if not path.exists():
        return False
    with path.open("rb") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
    return False


def main(runtime):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        store = root / "store"
        store.mkdir()
        children = []

        def start(name, cap, *, isolated=False, direct=False):
            ctx = root / name
            ctx.mkdir()
            (ctx / "Dockerfile").write_text(f"FROM scratch\nLABEL marker={name}\n")
            target = root / "other-store" if isolated else store
            env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(target), CODEYARD_RUNTIME_NATIVE_BUILDS=str(cap))
            command = ["build-native"] if direct else ["build", "--builder", "native"]
            with (ctx / "log").open("wb") as log:
                process = subprocess.Popen([runtime, *command, "--iidfile", ctx / "iid",
                                            "-t", f"slot-check:{name}", ctx],
                                           env=env, stdout=log, stderr=log)
            children.append(process)
            return process

        def waiting(name, process, capacity=2):
            wait_until(lambda: f"Waiting for a native build slot (capacity {capacity})" in
                       (root / name / "log").read_text(), process)

        try:
            with (store / "image-store.lock").open("wb") as gate:
                fcntl.flock(gate, fcntl.LOCK_EX)
                first = start("first", 2)
                wait_until(lambda: held(store / "native-builds/0.lock"), first)
                second = start("second", 2, direct=True)
                wait_until(lambda: held(store / "native-builds/1.lock"), second)
                queued = start("cancelled", 8)
                waiting("cancelled", queued)
                queued.send_signal(signal.SIGTERM)
                assert queued.wait(timeout=5) != 0
                record = json.loads((store / "build-history.json").read_bytes())[0]
                assert record["State"] == "cancelled" and not (root / "cancelled/iid").exists(), record
                assert start("isolated", 1, isolated=True).wait(timeout=30) == 0

                resumed = start("resumed", 8)
                waiting("resumed", resumed)
                # A waiting build has not read its Dockerfile yet.
                (root / "resumed/Dockerfile").write_text("FROM scratch\nLABEL marker=after-wait\n")
                first.kill()
                first.wait(timeout=5)
                wait_until(lambda: held(store / "native-builds/0.lock"), resumed)
                fcntl.flock(gate, fcntl.LOCK_UN)
                for name, process in [("second", second), ("resumed", resumed)]:
                    assert process.wait(timeout=30) == 0, (root / name / "log").read_text()
                image = (root / "resumed/iid").read_text().strip().removeprefix("sha256:")
                blob, = (store / "images").glob("*.oci/blobs/sha256/" + image)
                assert json.loads(blob.read_bytes())["config"]["Labels"]["marker"] == "after-wait"
            # An idle store takes a new capacity; ordinary completion wakes a waiter.
            with (store / "image-store.lock").open("rb") as gate:
                fcntl.flock(gate, fcntl.LOCK_EX)
                next_build = start("next", 1)
                wait_until(lambda: held(store / "native-builds/0.lock"), next_build)
                last = start("last", 8)
                waiting("last", last, capacity=1)
                fcntl.flock(gate, fcntl.LOCK_UN)
                assert next_build.wait(timeout=30) == 0 and last.wait(timeout=30) == 0
        finally:
            for process in children:
                if process.poll() is None:
                    process.kill()
                process.wait()
        print("Verified two active native builds, queue cancellation, owner exit, store isolation and resumed image")


if __name__ == "__main__":
    main(sys.argv[1])
