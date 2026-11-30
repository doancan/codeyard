#!/usr/bin/env python3
"""Exercise prebuild selection using real commits and isolated workflow data."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


FINDER = Path(__file__).with_name("find-prebuilt.sh")


class FindPrebuiltTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="codeyard-prebuild-")
        self.addCleanup(folder.cleanup)
        self.repo = Path(folder.name)
        self.git("init", "-q")
        self.git("config", "user.name", "Codeyard fixture")
        self.git("config", "user.email", "codeyard@example.invalid")
        scripts = self.repo / "scripts"
        scripts.mkdir()
        self.finder = Path(shutil.copy2(FINDER, scripts))
        self.git("add", "scripts")
        self.git("commit", "-qm", "First revision")
        self.older = self.git("rev-parse", "HEAD")
        self.git("commit", "--allow-empty", "-qm", "Candidate revision")
        self.candidate = self.git("rev-parse", "HEAD")
        self.assertNotEqual(self.older, self.candidate)
        self.assertEqual(self.git("rev-parse", f"{self.older}^{{tree}}"), self.git("rev-parse", "HEAD^{tree}"))
        self.bin = self.repo / "bin"
        self.bin.mkdir()
        gh = self.bin / "gh"
        gh.write_text(f"#!{sys.executable}\n" + '''
import json
import os
from pathlib import Path
import sys

args = sys.argv[1:]
fixture = json.loads(Path(os.environ["PREBUILD_FIXTURE"]).read_text())
if args[:4] == ["run", "list", "--workflow", "prebuild.yml"]:
    for number, commit, event in fixture["runs"]:
        if "--event" not in args or event == args[args.index("--event") + 1]:
            print(f"{number}\\t{commit}\\tcompleted\\tsuccess")
elif args[:4] == ["run", "list", "--workflow", "ci.yml"]:
    print("failure" if args[args.index("--commit") + 1] == fixture["failed"] else "success")
elif args[:3] == ["api", "--paginate", "--slurp"]:
    print(json.dumps([{"artifacts": [
        {"name": name, "expired": False, "expires_at": "2099-01-01T00:00:00Z"}
        for name in ("prebuilt-macos", "agents-linux", "agents-macos", "release-windows")
    ]}]))
else:
    sys.exit("unexpected gh invocation")
'''.lstrip(), encoding="utf-8")
        gh.chmod(0o700)

    def git(self, *args):
        return subprocess.check_output(["git", *args], cwd=self.repo, text=True).strip()

    def find(self, runs, *args, failed=None):
        fixture = self.repo / "workflow.json"
        fixture.write_text(json.dumps(dict(runs=runs, failed=failed)), encoding="utf-8")
        return subprocess.run(
            ["bash", self.finder, "--wait-minutes", "0", *args],
            env={**os.environ, "PATH": f"{self.bin}{os.pathsep}{os.environ['PATH']}", "PREBUILD_FIXTURE": str(fixture)},
            capture_output=True, text=True, check=False, timeout=10,
        )

    def test_unsigned_reuses_build_from_an_identical_tree(self):
        result = self.find([(101, self.older, "push")])
        self.assertEqual((result.returncode, result.stdout), (0, "101\n"), result.stderr)

    def test_signed_falls_back_to_a_fresh_build_without_an_exact_push(self):
        result = self.find([(201, self.candidate, "pull_request"), (101, self.older, "push")], "--exact-revision")
        self.assertEqual((result.returncode, result.stdout), (0, ""), result.stderr)

    def test_signed_requires_exact_push_and_retains_ci_failure_gate(self):
        runs = [(301, self.older, "push"), (201, self.candidate, "pull_request"), (101, self.candidate, "push")]
        result = self.find(runs, "--exact-revision")
        self.assertEqual((result.returncode, result.stdout), (0, "101\n"), result.stderr)
        result = self.find(runs, "--exact-revision", failed=self.candidate)
        self.assertEqual((result.returncode, result.stdout), (3, ""), result.stderr)
        self.assertIn("the full CI run", result.stderr)


if __name__ == "__main__":
    unittest.main()
