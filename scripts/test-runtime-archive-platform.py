#!/usr/bin/env python3
"""Exercise platform-filtered Docker save/load with executable arm64 and amd64 images."""
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


def verify(engine, work, archive):
    store = work / "store"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=180).strip()

    def save_both(repo, output):
        # Older Docker CLIs accept only one --platform value. Exercise the
        # repeated Engine parameter on those clients' hosts as well.
        run("curl", "-fsSG", "--unix-socket", store / "docker.sock", "http://localhost/images/get",
            "--data-urlencode", f"names={repo}", "--data-urlencode", 'platform={"os":"linux","architecture":"amd64"}',
            "--data-urlencode", 'platform={"os":"linux","architecture":"arm64"}', "-o", output)

    run(engine, "start")
    try:
        if archive is None:
            for arch in ("amd64", "arm64"):
                run("docker", "pull", "--platform", f"linux/{arch}", "alpine:3.22")
                run("docker", "tag", "alpine:3.22", f"archive-check:{arch}")
            archive = work / "export.tar"
            save_both("archive-check", archive)
        mixed = work / "mixed.tar"
        with tarfile.open(archive) as src, tarfile.open(mixed, "w") as dst:
            for member in src:
                data = src.extractfile(member) if member.isfile() else None
                if member.name == "manifest.json":
                    manifest = json.load(data)
                    assert len(manifest) == 2
                    for item in manifest:
                        arch = json.load(src.extractfile(item["Config"]))["architecture"]
                        item["RepoTags"] = ["load-check:common", f"load-check:{arch}"]
                    payload = json.dumps(manifest).encode()
                    member.size = len(payload)
                    data = io.BytesIO(payload)
                dst.addfile(member, data)
        for arch, machine in [("arm64", "aarch64"), ("amd64", "x86_64")]:
            run("docker", "load", "--platform", f"linux/{arch}", "-i", mixed)
            for tag in ("common", arch):
                ref = f"load-check:{tag}"
                assert run("docker", "image", "inspect", "-f", "{{.Architecture}}", ref) == arch
                assert run("docker", "run", "--rm", "--network", "none", "--platform", f"linux/{arch}", ref, "uname", "-m") == machine
            history = ["docker", "image", "history", "--no-trunc", "--format", "{{.ID}} {{.CreatedBy}}"]
            ref = "load-check:common"
            baseline = run(*history, ref)
            assert baseline and run(*history, "--platform", f"linux/{arch}", ref) == baseline
            variant = "v8" if arch == "arm64" else "v1"
            assert run(*history, "--platform", f"linux/{arch}/{variant}", ref) == baseline
            other = "amd64" if arch == "arm64" else "arm64"
            mismatch = subprocess.run([*history, "--platform", f"linux/{other}", ref], env=env, capture_output=True)
            assert mismatch.returncode and f"linux/{other}".encode() in mismatch.stderr, mismatch
            bad = run("curl", "-sSG", "--unix-socket", store / "docker.sock", "-o", os.devnull, "-w", "%{http_code}",
                      "--data-urlencode", "platform={}", f"http://localhost/images/{ref}/history")
            assert bad == "400", bad
            status = run("curl", "-sSG", "--unix-socket", store / "docker.sock", "-o", os.devnull, "-w", "%{http_code}",
                         "--data-urlencode", "platform=" + json.dumps({"os": "linux", "architecture": arch, "variant": "v99"}),
                         f"http://localhost/images/{ref}/history")
            assert status == "404", status
            output = work / "one.tar"
            run("docker", "save", "--platform", f"linux/{arch}", "-o", output, "load-check")
            with tarfile.open(output) as src:
                items = json.load(src.extractfile("manifest.json"))
                assert len(items) == 1 and json.load(src.extractfile(items[0]["Config"]))["architecture"] == arch
            if arch == "arm64":
                missing = subprocess.run(["docker", "load", "--platform", "linux/amd64", "-i", output], env=env, capture_output=True)
                assert missing.returncode and b"unavailable" in missing.stderr, missing
                assert not run("docker", "image", "ls", "-q", "load-check:amd64")
        save_both("load-check", work / "both.tar")
        with tarfile.open(work / "both.tar") as src:
            items = json.load(src.extractfile("manifest.json"))
            assert {json.load(src.extractfile(i["Config"]))["architecture"] for i in items} == {"amd64", "arm64"}
        print("Platform-specific history, archive aliases, unavailable platforms, exports and both executable architectures verified")
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp), Path(sys.argv[2]) if len(sys.argv) > 2 else None)
