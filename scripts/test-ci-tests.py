#!/usr/bin/env python3
"""scripts/ci-tests.py with a Cargo and a test binary that are scripts: nothing dealt out is lost, and no skip is silent."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("ci-tests.py")
SYSTEM = {"linux": "linux", "darwin": "macos", "win32": "windows"}[sys.platform]

CARGO = '''
import json, os, pathlib, sys
fixture = json.loads(pathlib.Path(os.environ["CI_TESTS_FIXTURE"]).read_text())
args = sys.argv[1:]
with open(os.environ["CI_TESTS_LOG"], "a") as log:
    log.write(json.dumps(args) + "\\n")
if args[0] == "metadata":
    print(json.dumps({"packages": [{"name": "app", "targets": [{"kind": [k], "name": n} for k, n in fixture["targets"]]}]}))
elif "--no-run" in args:
    print("not json")
    print(json.dumps({"reason": "compiler-artifact", "profile": {"test": True}, "target": {"name": "codeyard"}, "executable": fixture["binary"]}))
elif args[0] == "test":
    print(fixture["rest"])
    sys.exit(fixture["rest_status"])
'''

BINARY = '''
import json, os, pathlib, sys
fixture = json.loads(pathlib.Path(os.environ["CI_TESTS_FIXTURE"]).read_text())
args = sys.argv[1:]
if "--list" in args:
    print("\\n".join(f"{name}: test" for name in fixture["tests"]) + "\\nsome::bench: benchmark")
    sys.exit()
names = [a for a in args if not a.startswith("--")]
assert "--exact" in args and pathlib.Path.cwd().name == "app"
with open(os.environ["CI_TESTS_LOG"], "a") as log:
    log.write(json.dumps(["ran", *names]) + "\\n")
ran = [n for n in names if n not in fixture["lost"]]
failed = [n for n in ran if n in fixture["failing"]]
for name in ran:
    if name in fixture["skips"]:
        print(fixture["skips"][name], file=sys.stderr)
print(f"test result: {'FAILED' if failed else 'ok'}. {len(ran) - len(failed)} passed; {len(failed)} failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.1s")
sys.exit(101 if failed else 0)
'''


class CiTestsTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="codeyard-ci-tests-")
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        (self.root / "scripts").mkdir()
        (self.root / "crates" / "app").mkdir(parents=True)
        shutil.copy2(SCRIPT, self.root / "scripts")
        self.allow("")
        for name, text in (("cargo", CARGO), ("codeyard-test", BINARY)):
            (self.root / name).write_text(f"#!{sys.executable}\n{text}", encoding="utf-8")
            (self.root / name).chmod(0o700)
        self.fixture = {"binary": str(self.root / "codeyard-test"), "tests": [f"module::test_{n:04}" for n in range(1400)], "lost": [], "failing": [],
                        "skips": {}, "targets": [["bin", "codeyard"], ["test", "ssh"], ["custom-build", "build-script-build"]],
                        "rest": "test result: ok. 5 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.1s", "rest_status": 0}

    def allow(self, text):
        (self.root / "scripts" / "ci-skips.txt").write_text(text, encoding="utf-8")

    def run_part(self, *args):
        (self.root / "fixture.json").write_text(json.dumps(self.fixture))
        self.log = self.root / "log"
        self.log.write_text("")
        self.summary = self.root / "summary"
        self.summary.write_text("")
        env = {**os.environ, "PATH": f"{self.root}{os.pathsep}{os.environ['PATH']}", "CI_TESTS_FIXTURE": str(self.root / "fixture.json"),
               "CI_TESTS_LOG": str(self.log), "GITHUB_STEP_SUMMARY": str(self.summary)}
        return subprocess.run([sys.executable, "-I", str(self.root / "scripts" / "ci-tests.py"), *args], env=env, capture_output=True, text=True, timeout=60)

    def calls(self):
        return [json.loads(line) for line in self.log.read_text().splitlines()]

    def fails_with(self, message, *args):
        result = self.run_part(*args)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(message, result.stdout)
        self.assertIn(message, self.summary.read_text())

    def test_the_parts_run_every_test_once(self):
        ran = []
        for index in (1, 2, 3):
            result = self.run_part(f"{index}/3")
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            ran += [name for call in self.calls() if call[0] == "ran" for name in call[1:]]
        self.assertEqual(sorted(ran), self.fixture["tests"])

    def test_a_process_gets_no_more_names_than_a_command_line_holds(self):
        self.fixture["tests"] = [f"{'long' * 20}::{n:04}" for n in range(1000)]
        self.assertEqual(self.run_part("1/1").returncode, 0)
        sizes = [sum(len(name) + 1 for name in call[1:]) for call in self.calls() if call[0] == "ran"]
        self.assertGreater(len(sizes), 2)
        self.assertLessEqual(max(sizes), 24_000)

    def test_a_test_that_was_dealt_out_and_did_not_run_fails(self):
        self.fixture["lost"] = ["module::test_0000"]
        self.fails_with("600 tests were dealt out to a process and 599 reported a result", "1/1")

    def test_a_failure_fails_and_the_other_processes_still_run(self):
        self.fixture["failing"] = ["module::test_0000"]
        self.fails_with("1 tests failed", "1/1")
        self.assertEqual(len([call for call in self.calls() if call[0] == "ran"]), 3)

    def test_no_tests_at_all_fail(self):
        self.fixture["tests"] = []
        self.fails_with("no test passed", "1/2")

    def test_a_skip_fails_unless_it_is_listed_for_this_system(self):
        self.fixture["skips"] = {"module::test_0003": "test module::test_0003 ... SKIPPED go: needs go,dlv, which is unavailable (set CODEYARD_REQUIRE_TOOLS=1 to make this an error)",
                                 "module::test_0004": "SKIPPED: needs go,dlv, which is unavailable"}
        self.fails_with(f"does not list for {SYSTEM}: go: needs go,dlv, which is unavailable", "1/1")
        other = "windows" if SYSTEM != "windows" else "linux"
        self.allow(f"{other}: needs go,dlv\n")
        self.fails_with("does not list", "1/1")
        self.allow(f"# a comment\n\n{SYSTEM}: needs go,dlv\n")
        self.assertEqual(self.run_part("1/1").returncode, 0)
        self.assertIn("- 2 × needs go,dlv", self.summary.read_text())
        self.allow("needs go,dlv\n")
        self.assertNotEqual(self.run_part("1/1").returncode, 0, "a line without a system")

    def test_the_rest_is_the_workspace_without_the_apps_own_tests(self):
        result = self.run_part("rest", "--profile", "release-test", "--one-at-a-time")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        tail = ["--profile", "release-test", "--no-fail-fast", "--", "--test-threads=1", "--nocapture"]
        self.assertEqual(self.calls()[1:], [["test", "--locked", "--workspace", "--exclude", "app", *tail], ["test", "--locked", "-p", "app", "--test", "*", *tail]])

    def test_the_rest_fails_with_cargo_and_for_a_target_no_part_covers(self):
        self.fixture["rest_status"] = 101
        self.fails_with("ended with status 101", "rest")
        self.fixture["targets"].append(["bin", "helper"])
        self.fails_with("no part of the tests covers these targets of the app crate: helper", "rest")

    def test_a_part_that_does_not_exist_is_refused(self):
        for part in ("0/3", "4/3", "3", "1/0", "x"):
            self.assertEqual(self.run_part(part).returncode, 2, part)


if __name__ == "__main__":
    unittest.main()
