#!/usr/bin/env python3
"""Check native build limits with a local Docker archive and a disposable store."""
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


def write_archive(path):
    # Each KEY=value entry is exactly 4 MiB. The two stored images differ by one byte.
    value = "a" * ((4 << 20) - 2)
    manifest = []
    with tarfile.open(path, "w") as archive:
        def add(name, data):
            member = tarfile.TarInfo(name)
            member.size = len(data)
            archive.addfile(member, io.BytesIO(data))

        for tag, extra in [("exact", ""), ("over", "x")]:
            env = [k + "=" + value for k in "ABCD"]
            env[-1] += extra
            config = json.dumps({"architecture": "arm64", "os": "linux", "config": {"Env": env},
                                 "rootfs": {"type": "layers", "diff_ids": []}}).encode()
            blob = hashlib.sha256(config).hexdigest() + ".json"
            add(blob, config)
            manifest.append({"Config": blob, "RepoTags": ["env-boundary:" + tag], "Layers": []})
        add("manifest.json", json.dumps(manifest).encode())


def main(runtime):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        store = root / "store"
        context = root / "context"
        context.mkdir()
        iid = root / "iid"
        archive = root / "fixtures.tar"
        write_archive(archive)
        env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
        env.pop("DOCKER_CONTEXT", None)
        subprocess.run([runtime, "start"], env=env, check=True)
        try:
            subprocess.run(["docker", "load", "-i", archive], env=env, check=True)
            for tag, instruction, error in [
                ("exact", "LABEL boundary=${A}ab", None),
                ("exact", "LABEL boundary=${A}abc", "4 MiB"),
                ("exact", "ENV E=", "16 MiB"),
                ("over", "LABEL reached=yes", "16 MiB"),
            ]:
                (context / "Dockerfile").write_text(f"FROM env-boundary:{tag}\n{instruction}\n")
                result = subprocess.run([runtime, "build", "--builder", "native", "--iidfile", iid, "-q", str(context)],
                                        env=env, capture_output=True, text=True, timeout=90)
                record = json.loads((store / "build-history.json").read_bytes())[0]
                assert record["Builder"] == "Native"
                if error:
                    assert result.returncode and error in result.stderr and not iid.exists(), result.stderr
                    assert record["State"] == "failed"
                else:
                    assert result.returncode == 0 and iid.read_text().strip() == record["ImageID"], result.stderr
                    blob, = (store / "images").glob("*.oci/blobs/sha256/" + record["ImageID"].removeprefix("sha256:"))
                    label = json.loads(blob.read_bytes())["config"]["Labels"]["boundary"]
                    assert len(label) == 4 << 20 and label.endswith("ab")
        finally:
            subprocess.run([runtime, "shutdown"], env=env, check=True)
        print("Verified native word and environment limits with imported images")


if __name__ == "__main__":
    main(sys.argv[1])
