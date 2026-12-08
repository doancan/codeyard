#!/usr/bin/env python3
"""Check Docker history against an executable OCI image with a metadata-only step."""
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


def verify(engine, work):
    store = work / "store"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)
    env.pop("CY_HISTORY_UNSET", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=180).strip()

    run(engine, "start")
    try:
        base = work / "base.tar"
        fixture = work / "fixture.tar"
        run("docker", "save", "-o", base, "alpine:3.22.8")
        with tarfile.open(base) as src, tarfile.open(fixture, "w") as dst:
            item, = json.load(src.extractfile("manifest.json"))
            config = json.load(src.extractfile(item["Config"]))
            config.update(created="2024-06-01T12:34:56.123456789Z", author="Fixture Author", variant="v8")
            config["history"] = [
                {"created_by": "ADD alpine", "created": "2024-01-01T00:00:00Z"},
                {"created_by": "CMD uname -m", "empty_layer": True, "comment": "fixture"},
            ]
            config["config"]["Env"] = ["OVERRIDE=original", "KEEP=one=two", "EMPTY=original", "CY_HISTORY_UNSET=original"]
            config["config"]["Cmd"] = ["uname", "-m"]
            encoded = json.dumps(config).encode()
            item["Config"] = hashlib.sha256(encoded).hexdigest() + ".json"
            item["RepoTags"] = ["history-check:fixture"]
            layer, = item["Layers"]
            dst.addfile(src.getmember(layer), src.extractfile(layer))
            for name, data in [(item["Config"], encoded), ("manifest.json", json.dumps([item]).encode())]:
                member = tarfile.TarInfo(name)
                member.size = len(data)
                dst.addfile(member, io.BytesIO(data))
        run("docker", "load", "-i", fixture)
        run("docker", "tag", "history-check:fixture", "history-check:alias")
        assert run("docker", "run", "--rm", "--network", "none", "history-check:alias") == "aarch64"
        image_id = run("docker", "image", "inspect", "-f", "{{.Id}}", "history-check:alias")
        assert run("docker", "image", "history", "--no-trunc", "--format", "{{.CreatedBy}}", image_id).splitlines() == ["CMD uname -m", "ADD alpine"]
        rows = json.loads(run("curl", "-fsS", "--unix-socket", store / "docker.sock", "http://localhost/images/history-check:alias/history"))
        top, base = rows
        assert top["Id"] == image_id and set(top["Tags"]) == {"history-check:alias", "history-check:fixture"}, rows
        assert (top["Size"], top["Comment"], top["Created"]) == (0, "fixture", 0), rows
        assert base["Size"] > 0 and base["Created"] == 1704067200 and base["Id"] == "<missing>", rows
        inspect = json.loads(run("docker", "image", "inspect", image_id))[0]
        assert (inspect["Created"], inspect["Author"], inspect["Comment"], inspect["Variant"]) == (
            config["created"], config["author"], "fixture", "v8"), inspect
        container = run("docker", "run", "-d", "--network", "none", "--label", "io.codeyard.runtime=shared",
                        "-e", "OVERRIDE=runtime", "-e", "EMPTY=", "-e", "CY_HISTORY_UNSET", "history-check:alias", "sleep", "120")
        check_env = 'test "$OVERRIDE" = runtime && test "$KEEP" = one=two && test "${EMPTY+x}:$EMPTY" = x: && test -z "${CY_HISTORY_UNSET+x}"'
        run("docker", "exec", container, "sh", "-ec", check_env + " && echo persisted >/marker")
        run("docker", "run", "--rm", "--network", "none", "--label", "io.codeyard.runtime=dedicated",
            "-e", "OVERRIDE=runtime", "-e", "EMPTY=", "-e", "CY_HISTORY_UNSET", "history-check:alias", "sh", "-ec", check_env)
        committed = run("docker", "commit", "-a", "Commit Author", "-m", "saved workload", container, "commit-check:test")
        run("docker", "rm", "-f", container)
        archive = work / "commit.tar"
        run("docker", "save", "-o", archive, "commit-check:test")
        run("docker", "image", "rm", "commit-check:test")
        run("docker", "load", "-i", archive)
        with tarfile.open(archive) as src:
            item, = json.load(src.extractfile("manifest.json"))
            cfg = json.load(src.extractfile(item["Config"]))
        restored = json.loads(run("docker", "image", "inspect", "commit-check:test"))[0]
        assert restored["Variant"] == "v8" and restored["Config"]["Env"] == ["OVERRIDE=runtime", "KEEP=one=two", "EMPTY="], restored
        run("docker", "run", "--rm", "--network", "none", committed, "sh", "-ec", check_env)
        assert cfg["created"] and restored["Created"] == cfg["created"], restored
        assert (restored["Id"], restored["Author"], restored["Comment"]) == (committed, "Commit Author", "saved workload"), restored
        assert run("docker", "run", "--rm", "--network", "none", committed, "cat", "/marker") == "persisted"
        seed = run("docker", "run", "-d", "--label", "io.codeyard.runtime=shared", "--network", "none",
                   "--entrypoint", "/bin/sh", committed, "-c", "echo default; exec sleep 120")
        run("docker", "exec", seed, "true")
        run("docker", "commit", seed, "entrypoint-check:test")
        run("docker", "rm", "-f", seed)
        for mode in ("shared", "dedicated"):
            args = ["--label", f"io.codeyard.runtime={mode}", "--network", "none"]
            created = run("docker", "create", *args, "entrypoint-check:test")
            if mode == "shared":
                # Reopen the legacy representation that only stored caller overrides.
                run(engine, "shutdown")
                path = store / "containers" / created / "state.json"
                legacy = json.loads(path.read_bytes())
                for key in ("Cmd", "Entrypoint"):
                    legacy["Spec"].pop(key)
                path.write_text(json.dumps(legacy))
                run(engine, "start")
            record = json.loads(run("docker", "inspect", created))[0]
            inspected = record["Config"]
            assert record["Path"] == "/bin/sh" and record["Args"] == inspected["Cmd"], record
            assert inspected["Entrypoint"] == ["/bin/sh"] and inspected["Cmd"] == ["-c", "echo default; exec sleep 120"], inspected
            run("docker", "rm", created)
            assert run("docker", "run", "--rm", *args, "--entrypoint", "/bin/echo", "entrypoint-check:test") == ""
            assert run("docker", "run", "--rm", *args, "--entrypoint=", "entrypoint-check:test", "cat", "/marker") == "persisted"
            assert run("docker", "run", "--rm", *args, "entrypoint-check:test", "-c", "echo replacement") == "replacement"
        missing = subprocess.run(["docker", "create", "--entrypoint=", "entrypoint-check:test"], env=env, capture_output=True)
        assert missing.returncode and b"no command specified" in missing.stderr, missing
        print("Inherited, replaced and cleared entrypoints verified on shared and dedicated workloads")
        print("Inspect metadata, commit author and message, archive timestamp and restored workload verified")
        print("Executable image, layer order, metadata step, timestamps, aliases and image ID verified")
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp))
