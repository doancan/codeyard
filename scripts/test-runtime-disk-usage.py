#!/usr/bin/env python3
"""Verify Docker disk usage against actual files and container references."""
import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def verify(engine, store):
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=120).strip()

    def usage(query=""):
        return json.loads(run("curl", "-fsS", "--unix-socket", store / "docker.sock", "http://localhost/system/df" + query))

    run(engine, "start")
    try:
        for mode in ("shared", "dedicated"):
            cid = run("docker", "run", "-d", "--network", "none", "--label", f"io.codeyard.runtime={mode}",
                      "--name", mode, "-v", f"{mode}-data:/data", "alpine", "sleep", "180")
            run("docker", "exec", cid, "sh", "-ec", "dd if=/dev/urandom of=/data/file bs=1M count=1; cp /data/file /payload; sync")
        image = run("docker", "commit", cid, "usage-check:first")
        run("docker", "tag", image, "usage-check:second")
        run("docker", "create", "--name", "holder", "-v", "shared-data:/a", "-v", "shared-data:/b", image, "true")
        run("docker", "stop", "-t", "0", "shared")
        run("docker", "volume", "create", "unused-volume")
        report = usage()
        images = {i["Id"]: i for i in report["Images"]}
        size = (store / "images" / (image.split(":")[1] + ".tar.gz.disk")).stat().st_blocks * 512
        assert size > 0 and images[image]["Size"] == size and report["LayersSize"] == size
        assert images[image]["Containers"] == 1 and len(images[image]["RepoTags"]) == 2
        rows = {i["Names"][0]: i for i in report["Containers"]}
        assert rows["/shared"]["State"] == "exited" and rows["/dedicated"]["State"] == "running"
        assert all(rows[n]["SizeRw"] > 0 for n in ("/shared", "/dedicated")), rows
        volumes = {v["Name"]: v["UsageData"] for v in report["Volumes"]}
        assert [volumes[v]["RefCount"] for v in ["shared-data", "dedicated-data", "unused-volume"]] == [2, 1, 0]
        assert volumes["dedicated-data"]["Size"] == (store / "volumes/dedicated-data/ext4.disk").stat().st_blocks * 512
        filtered = usage("?type=image&type=volume")
        assert "Images" in filtered and "Volumes" in filtered and not filtered.get("Containers") and not filtered.get("BuildCache")
        assert "Local Volumes" in run("docker", "system", "df")
        verbose = run("docker", "system", "df", "-v")
        assert all(name in verbose for name in ["usage-check", "shared-data", "holder"]), verbose
        # Exercise the same host file lock used when a builder attaches its cache disk.
        cache = store / "builder/root-volume"
        cache.mkdir(parents=True, exist_ok=True)
        (cache / "ext4.disk").write_bytes(b"cache" * 4096)
        with (cache / ".lock").open("w") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            entry, = usage("?type=build-cache")["BuildCache"]
            assert entry["InUse"] and entry["Size"] == (cache / "ext4.disk").stat().st_blocks * 512
        entry, = usage("?type=build-cache")["BuildCache"]
        assert not entry["InUse"]
        print("Docker summary, verbose view, aliases, writable disks and distinct volume references verified")
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp) / "store")
