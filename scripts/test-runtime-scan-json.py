#!/usr/bin/env python3
"""Check the public scan CLI against a real Grype database in a disposable store."""
from collections import Counter
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile


def main(runtime):
    with tempfile.TemporaryDirectory() as root:
        env = {**os.environ, "CODEYARD_RUNTIME_STORE": root}

        def scan(*args):
            return subprocess.check_output([runtime, "scan", *args], env=env)

        plain = scan("alpine")
        assert b"Matches: " in plain
        previous = json.loads(scan("--history", "--json", "alpine"))
        assert len(previous) == 1

        # Mix an older single-file report with new atomic report directories.
        prior_path = Path(previous[0]["path"])
        legacy_path = prior_path.parent.parent / "20200101T000000.000000000Z-legacy.json"
        legacy_path.write_text(json.dumps({"matches": []}))

        output = scan("--json", "alpine")
        report = json.loads(output)
        assert report["descriptor"]["name"] == "grype"
        assert report["distro"]["name"] == "alpine"
        assert isinstance(report["matches"], list)

        # The packaged Alpine image has a stable runtime ID. Grype identifies
        # the OCI configuration exported for this architecture.
        image = re.search(rb"^Image: alpine \((sha256:[0-9a-f]{64})\)$", plain, re.MULTILINE)[1].decode()
        latest, earlier, legacy = json.loads(scan(image, "--json", "--history"))
        assert earlier == previous[0] and latest["path"] != earlier["path"]
        assert Path(latest["path"]).read_bytes() == output
        assert legacy["path"] == str(legacy_path) and "sbom" not in legacy
        for entry in [latest, earlier, legacy]:
            matches = json.loads(Path(entry["path"]).read_bytes())["matches"]
            assert entry["summary"] == {
                "total": len(matches),
                "fixable": sum(bool(m["vulnerability"].get("fix", {}).get("versions")) for m in matches),
                "severities": Counter(m["vulnerability"]["severity"] for m in matches),
            }
        for entry in [latest, earlier]:
            bom = json.loads(Path(entry["sbom"]).read_bytes())
            assert bom["bomFormat"] == "CycloneDX"
            assert any(c.get("name") == "busybox" for c in bom["components"])
        assert scan("--history", image).decode().splitlines() == [latest["path"], earlier["path"], str(legacy_path)]
        print(f"{image}: {len(report['matches'])} matches, stdout matches the new history report")


if __name__ == "__main__":
    main(sys.argv[1])
