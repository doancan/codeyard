#!/usr/bin/env python3
"""Check the read-only filesystem operations used by Finder on live VM roots."""
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from urllib.parse import urlencode

launcher = str(Path(sys.argv[1]).resolve())
with tempfile.TemporaryDirectory(prefix="cy-files-", dir="/tmp") as temp:
    store = Path(temp) / "store"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*cmd):
        return subprocess.check_output(cmd, env=env, timeout=90)

    def browse(cid, op, path, **params):
        query = urlencode(dict(id=cid, op=op, path=path, **params))
        return json.loads(run("curl", "-fsS", "--unix-socket", store / "docker.sock",
                              f"http://localhost/codeyard/files?{query}"))

    def data(result):
        assert not result.get("Errno"), result
        return base64.b64decode(result.get("Data", ""))

    try:
        run(launcher, "start")
        for backend in ("shared", "dedicated", "standalone"):
            mounts = []
            if backend == "standalone":
                for i in range(17):
                    mounts.extend(["--tmpfs", f"/scratch{i}"])
            cid = run("docker", "run", "-d", "--label", "io.codeyard.runtime=" +
                      ("shared" if backend == "shared" else "dedicated"), *mounts,
                      "--tmpfs", "/view", "--network", "none", "alpine", "sleep", "180").decode().strip()
            run("docker", "exec", cid, "sh", "-ec",
                'mkdir /view/many; for n in $(seq 1 540); do touch "/view/many/f$n"; done; '
                'printf abcdefg >/view/text; ln -s /view/text /view/link; ln -s /view /view/dir; '
                'touch "/view/$(printf \'\\377\')"; mkfifo /view/pipe')
            pos, names = 0, []
            while True:
                page = browse(cid, "list", "/view/many", offset=pos)
                assert not page.get("Errno"), page
                names.extend(base64.b64decode(e["Name"]) for e in page.get("Entries", []))
                if page.get("EOF"):
                    break
                assert page["Next"] != pos
                pos = page["Next"]
            assert sorted(names) == sorted(f"f{i}".encode() for i in range(1, 541))
            assert data(browse(cid, "read", "/view/text", offset=2, count=3)) == b"cde"
            assert browse(cid, "read", "/view/text", offset=99, count=3)["EOF"]
            assert browse(cid, "stat", b"/view/\xff")["Entries"][0]["Size"] == 0
            assert data(browse(cid, "readlink", "/view/link")) == b"/view/text"
            for path in ("/view/link", "/view/dir/text", "/view/pipe", "/dev/zero", "/proc/version"):
                assert browse(cid, "read", path, count=1).get("Errno"), path
            run("docker", "exec", cid, "sh", "-ec", "printf updated >/view/text")
            assert data(browse(cid, "read", "/view/text", count=10)) == b"updated"
            run("docker", "stop", "-t", "0", cid)
            assert subprocess.run(["curl", "-s", "-o", "/dev/null", "-w", "%{http_code}",
                                   "--unix-socket", store / "docker.sock",
                                   f"http://localhost/codeyard/files?id={cid}&op=stat&path=/"],
                                  capture_output=True, timeout=10, check=True).stdout == b"503"
            assert run("docker", "inspect", "-f", "{{.State.Running}}", cid).strip() == b"false"
            run("docker", "rm", cid)
            print(f"{backend}: mounted tmpfs, directory cookies, raw names, links and live range reads passed", flush=True)
    finally:
        run(launcher, "shutdown")
