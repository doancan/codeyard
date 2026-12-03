#!/usr/bin/env python3
"""Check Docker image date filters against runnable images one nanosecond apart."""
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import uuid


def verify(engine, work, peer):
    repo = "date-check-" + uuid.uuid4().hex
    store = work / "store"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=180).strip()

    run(engine, "start")
    names = ("early", "middle", "twin", "late")
    try:
        base, fixture = work / "base.tar", work / "dates.tar"
        run("docker", "save", "-o", base, "alpine:3.22.8")
        with tarfile.open(base) as src, tarfile.open(fixture, "w") as dst:
            entry, = json.load(src.extractfile("manifest.json"))
            cfg = json.load(src.extractfile(entry["Config"]))
            layer, = entry["Layers"]
            dst.addfile(src.getmember(layer), src.extractfile(layer))
            entries = []
            ids = {}

            def add(name, data):
                member = tarfile.TarInfo(name)
                member.size = len(data)
                dst.addfile(member, io.BytesIO(data))

            for tag, nanos in zip(names, (1, 2, 2, 3)):
                cfg["created"] = f"2024-01-01T00:00:00.{nanos:09d}Z"
                cfg["config"].update(Labels={"suite": repo}, Cmd=["echo", tag])
                # Deliberately make two real content IDs share a short prefix.
                attempt = 0
                while True:
                    cfg["author"] = f"fixture {attempt}"
                    data = json.dumps(cfg).encode()
                    digest = hashlib.sha256(data).hexdigest()
                    if tag != "twin" or digest[:3] == ids["early"][:3]:
                        break
                    attempt += 1
                ids[tag] = digest
                config_path = digest + ".json"
                add(config_path, data)
                entries.append(dict(entry, Config=config_path, RepoTags=[f"{repo}:{tag}"]))
            add("manifest.json", json.dumps(entries).encode())

        def check(cli):
            run(*cli, "load", "-i", fixture)
            run(*cli, "tag", f"{repo}:middle", f"{repo}:alias")
            image_id = run(*cli, "image", "inspect", "-f", "{{.Id}}", f"{repo}:twin")
            short = image_id.split(":")[1][:12]

            def listed(*filters):
                args = ["--filter", f"label=suite={repo}"]
                for f in filters:
                    args.extend(["--filter", f])
                return set(run(*cli, "image", "ls", *args, "--format", "{{.Tag}}").splitlines())

            assert listed(f"before={repo}:alias") == {"early"}
            assert listed(f"since={short}") == {"late"}
            assert listed(f"since={repo}:early", f"before={repo}:late") == {"alias", "middle", "twin"}
            assert listed(f"before={repo}:late", f"before={image_id}") == {"early"}
            missing = subprocess.run([*cli, "image", "ls", "--filter", f"since={repo}:absent"], env=env, capture_output=True)
            assert missing.returncode, missing
            assert run(*cli, "run", "--rm", "--network", "none", f"{repo}:late") == "late"

        check(["docker"])
        if peer:
            cli = ["docker", "--context", peer]
            try:
                check(cli)
            finally:
                subprocess.run([*cli, "rmi", *(f"{repo}:{tag}" for tag in (*names, "alias"))], env=env,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        short = run("docker", "image", "ls", "-q", f"{repo}:early")
        assert short == ids["early"][:12]
        for ref in (short, "sha256:" + short, ids["early"]):
            assert run("docker", "image", "inspect", "-f", "{{.Id}}", ref) == "sha256:" + ids["early"]
            run("docker", "history", ref)
            assert run("docker", "run", "--rm", "--pull", "never", "--network", "none", ref) == "early"
        # A hex-named repository remains accessible even when its name is an ID prefix.
        run("docker", "tag", f"{repo}:late", short + ":latest")
        assert run("docker", "run", "--rm", "--pull", "never", "--network", "none", short) == "late"
        run("docker", "rmi", short + ":latest")
        run("docker", "tag", f"{repo}:late", f"{repo}:early")
        assert run("docker", "run", "--rm", "--pull", "never", "--network", "none", short) == "early"
        saved = work / "by-id.tar"
        run("docker", "save", "-o", saved, short)
        with tarfile.open(saved) as archive:
            item, = json.load(archive.extractfile("manifest.json"))
            assert not item["RepoTags"], item
        for command in (["image", "inspect"], ["image", "rm"], ["create", "--pull", "never"]):
            failed = subprocess.run(["docker", *command, short[:3]], env=env, capture_output=True)
            assert failed.returncode and b"ambiguous" in failed.stderr.lower(), failed
        holder = run("docker", "create", short)
        assert subprocess.run(["docker", "rmi", short], env=env, capture_output=True).returncode
        run("docker", "rm", holder)
        run("docker", "rmi", short)
        assert run("docker", "image", "inspect", "-f", "{{.Id}}", f"{repo}:early") == "sha256:" + ids["late"]
        print("Short IDs, tag movement, ambiguous IDs, archive tags and removal guards verified")
        print("Strict nanosecond bounds, aliases, short IDs, combined filters and executable image verified")
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp), sys.argv[2] if len(sys.argv) > 2 else None)
