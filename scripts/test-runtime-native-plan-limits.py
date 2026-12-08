#!/usr/bin/env python3
"""Exercise whole-Dockerfile limits through the public native builder."""
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile


def main(runtime):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        context = root / "context"
        context.mkdir()
        store = root / "store"
        env = {**os.environ, "CODEYARD_RUNTIME_STORE": str(store)}
        iid = root / "result"
        # The selected stage has a continued instruction and the other stages
        # are unreachable. A global ARG, each FROM and each LABEL count once.
        chosen = "ARG KEY=ok\nFROM scratch AS chosen\nLABEL marker=\\\naccepted\n"
        rest = "FROM scratch\n" * 9999 + "LABEL skipped=yes\n" * 89998
        for extra, error in [("", None), ("LABEL over=yes\n", "100001 instructions"), ("FROM scratch\n", "10000 stages")]:
            # For the stage-only overflow, trade one LABEL for the extra FROM.
            body = rest.removesuffix("LABEL skipped=yes\n") if extra.startswith("FROM") else rest
            (context / "Dockerfile").write_text("# comment\n" + chosen + body + extra)
            result = subprocess.run([runtime, "build", "--builder", "native", "-q", "--target", "chosen", "--iidfile", str(iid),
                                     "-t", "plan-limit:test", str(context)], env=env, capture_output=True, text=True)
            history = json.loads((store / "build-history.json").read_text())[0]
            assert history["Builder"] == "Native"
            if error:
                assert result.returncode and error in result.stderr, (result.returncode, result.stderr)
                assert history["State"] == "failed" and error in history["Error"] and not iid.exists()
            else:
                assert result.returncode == 0, result.stderr
                image = iid.read_text().strip()
                assert history["State"] == "succeeded" and image == result.stdout.strip() == history["ImageID"]
                blob, = (store / "images").glob("*.oci/blobs/sha256/" + image.removeprefix("sha256:"))
                assert json.loads(blob.read_bytes())["config"]["Labels"]["marker"] == "accepted"
        # Every reachable external FROM and COPY reads the store, even for a
        # repeated tag. COPY between stages, local COPY and scratch do not.
        (context / "marker").write_bytes(b"lookup boundary")
        dockerfile = context / "Dockerfile"
        dockerfile.write_text("FROM scratch\nCOPY marker /marker\n")
        subprocess.run([runtime, "build", "--builder", "native", "-q", "-t", "lookup-base:test", str(context)], env=env, check=True, capture_output=True)
        stages = ["FROM missing-unused:test AS unused", "COPY --from=missing-source:test /ignored /ignored",
                  "FROM lookup-base:test AS s0", "COPY --from=lookup-base:test /marker /observed"]
        for n in range(1, 511):
            stages += [f"FROM lookup-base:test AS s{n}", f"COPY --from=s{n-1} /observed /observed"]
        stages += ["FROM s510 AS chosen", "COPY marker /local"]
        dockerfile.write_text("\n".join(stages) + "\n")
        build = [runtime, "build", "--builder", "native", "--target", "chosen", "--iidfile", str(iid), "-q", str(context)]
        subprocess.run(build, env=env, check=True, capture_output=True)
        image = iid.read_text().strip()
        blob, = (store / "images").glob("*.oci/blobs/sha256/" + image.removeprefix("sha256:"))
        layout = blob.parents[2]
        index = json.loads((layout / "index.json").read_bytes())
        manifest = json.loads((blob.parent / index["manifests"][0]["digest"].removeprefix("sha256:")).read_bytes())
        for layer, member in zip(manifest["layers"][-2:], ["observed", "local"]):
            data = (blob.parent / layer["digest"].removeprefix("sha256:")).read_bytes()
            with tarfile.open(fileobj=io.BytesIO(data)) as archive:
                assert archive.extractfile(member).read() == b"lookup boundary"
        with dockerfile.open("a") as out:
            out.write("COPY --from=missing-overflow:test /marker /over\n")
        result = subprocess.run(build, env=env, capture_output=True, text=True)
        assert result.returncode and "513 image lookups; maximum is 512" in result.stderr and not iid.exists()
        dockerfile.write_text("FROM scratch AS parent\nONBUILD LABEL triggered=yes\nFROM parent AS chosen\nFROM scratch\n" + "LABEL unused=yes\n" * 99996)
        result = subprocess.run(build, env=env, capture_output=True, text=True)
        assert result.returncode and "100001 instructions including ONBUILD triggers" in result.stderr and not iid.exists()
        # Each trigger discovers one otherwise unreachable stage. An explicit
        # COPY shortcut makes all the same stages reachable in the first pass.
        for depth, shortcut in [(16, False), (17, False), (17, True)]:
            lines = ["FROM scratch AS s0", "COPY marker /marker"]
            for n in range(1, depth + 1):
                lines += [f"FROM scratch AS parent{n}", f"ONBUILD COPY --from=s{n-1} /marker /marker",
                          f"FROM parent{n} AS s{n}"]
            lines.append(f"FROM s{depth} AS chosen")
            if shortcut:
                lines.extend(f"COPY --from=s{n} /marker /extra{n}" for n in range(depth))
            dockerfile.write_text("\n".join(lines) + "\n")
            result = subprocess.run(build, env=env, capture_output=True, text=True)
            history = json.loads((store / "build-history.json").read_text())[0]
            assert history["Builder"] == "Native"
            if depth == 17 and not shortcut:
                assert result.returncode and "more than 16 rounds" in result.stderr and not iid.exists(), result
                assert history["State"] == "failed"
            else:
                assert result.returncode == 0 and iid.read_text().strip() == history["ImageID"], result
                assert history["State"] == "succeeded"
        print("Native stage, instruction, lookup and ONBUILD round limits verified")


if __name__ == "__main__":
    main(sys.argv[1])
