#!/usr/bin/env python3
"""Exercise whole-Dockerfile limits through the public native builder."""
import json
import os
from pathlib import Path
import subprocess
import sys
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
        print("Native build produced the selected image at both limits and rejected both overflows")


if __name__ == "__main__":
    main(sys.argv[1])
