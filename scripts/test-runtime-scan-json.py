#!/usr/bin/env python3
"""Check the public scan CLI against a real Grype database in a disposable store."""
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import json
import os
import re
import shutil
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
        matches = json.loads(prior_path.read_bytes())["matches"]
        levels = ["Critical", "High", "Medium", "Low", "Negligible"]
        ordered = sorted(matches, key=lambda m: levels.index(m["vulnerability"]["severity"])
                         if m["vulnerability"]["severity"] in levels else len(levels))
        lines = plain.decode().splitlines()
        if ordered:
            header = next(i for i, line in enumerate(lines) if line.startswith("SEVERITY "))
            assert lines[header].split() == ["SEVERITY", "VULNERABILITY", "PACKAGE", "TYPE", "INSTALLED", "FIXED", "IN"]
            expected = []
            for m in ordered:
                v, a = m["vulnerability"], m["artifact"]
                expected.append([v["severity"], v["id"], a["name"], a["type"], a["version"],
                                 ", ".join(v.get("fix", {}).get("versions") or []) or "-"])
            assert [re.split(r" {2,}", line) for line in lines[header + 1:lines.index("Report: " + str(prior_path))]] == expected
        legacy_path = prior_path.parent.parent / "20200101T000000.000000000Z-1.json"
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
        # Seed real report contents in both historical formats. Two new scans
        # finish against the same image ID, one invoked through its tag.
        directory = legacy_path.parent
        seeds = []
        for n in range(18):
            name = f"20190101T000000.{n:09d}Z-1"
            if n % 2:
                path = directory / (name + ".json")
                path.write_bytes(prior_path.read_bytes())
                seeds.append(path)
            else:
                group = directory / name
                shutil.copytree(prior_path.parent, group)
                seeds.append(group / "report.json")
        note = seeds[0].parent / "personal-note.txt"
        note.write_text("preserve")
        other = directory.parent / ("a" * 64)
        other.mkdir()
        other_file = other / seeds[1].name
        other_file.write_bytes(seeds[1].read_bytes())
        before = json.loads(scan("--history", "--json", image))
        assert len(before) == 21
        failing = Path(root) / "test-bin"
        failing.mkdir()
        grype = failing / "grype"
        grype.write_text("#!/bin/sh\nexit 17\n")
        grype.chmod(0o700)
        failed = subprocess.run([runtime, "scan", image], env={**env, "PATH": str(failing) + os.pathsep + env["PATH"]},
                                capture_output=True)
        assert failed.returncode and b"exit status 17" in failed.stderr
        assert json.loads(scan("--history", "--json", image)) == before
        with ThreadPoolExecutor(max_workers=2) as executor:
            outputs = list(executor.map(lambda ref: scan("--json", ref), (image, "alpine")))
        after = json.loads(scan("--history", "--json", image))
        assert len(after) == 20 and after[2:] == before[:-3]
        assert sorted(Path(entry["path"]).read_bytes() for entry in after[:2]) == sorted(outputs)
        assert all(not path.exists() for path in seeds[:3])
        assert list(seeds[0].parent.iterdir()) == [note] and note.read_text() == "preserve"
        assert not seeds[2].parent.exists()
        assert other_file.is_file()
        print(f"{image}: {len(report['matches'])} matches, newest 20 retained after concurrent scans")


if __name__ == "__main__":
    main(sys.argv[1])
