#!/usr/bin/env python3
"""Runs one part of the workspace's tests for CI (.github/workflows/ci.yml), the same way on Linux, macOS and Windows.

    scripts/ci-tests.py INDEX/COUNT [--profile NAME] [--one-at-a-time]    a share of the app crate's own tests
    scripts/ci-tests.py rest        [--profile NAME] [--one-at-a-time]    everything else in the workspace

The parts 1/N to N/N and `rest` together are `cargo test --workspace`; scripts/test-ci-gate.py checks that the workflow names
all of them. The app's tests are listed by the test binary, dealt out one by one (so every module is spread over all parts)
and run by exact name, some hundred per process.

What would otherwise look like success fails here: a test that was dealt out and did not run, a test process that ended early
with status 0, a run with no tests, an ignored test that scripts/ci-ignored.txt does not name, and a test that returned early (it
prints SKIPPED) for a reason scripts/ci-skips.txt does not list for this system.
"""
import argparse
import collections
import json
import os
import pathlib
import re
import subprocess
import sys
import threading

ROOT = pathlib.Path(__file__).resolve().parent.parent
SYSTEMS = {"linux": "linux", "darwin": "macos", "win32": "windows"}
# Names per process: a process that ran thousands gets slower with every one. Windows allows 32,767 characters on a command line.
MOST_NAMES, MOST_CHARACTERS = 600, 24_000
RESULT = re.compile(r"test result: \S+ (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured")
IGNORED = re.compile(r"\btest (\S.*?) \.\.\. ignored\b")
# Cargo names each test binary and each crate's doc tests before starting them; the harness says how many tests it will run.
STARTED = re.compile(r"^(?:\x1b\[[\d;]*m)* +(?:\x1b\[[\d;]*m)*(Running|Doc-tests)(?:\x1b\[[\d;]*m)* (.+?)\s*$")
ANNOUNCED = re.compile(r"^running (\d+) tests?\s*$")
SKIPPED = re.compile(r"\bSKIPPED:? (.*)")
HINT = re.compile(r" \(set CODEYARD_\w+=1 to make this an error\)")


class Tally:
    """What test processes said."""

    def __init__(self):
        self.passed = self.failed = self.ignored = 0
        self.skips = []
        self.ignored_names = []
        self.announced = 0
        # Started by Cargo and without a result so far.
        self.waiting_for = None
        self.silent = []

    def read(self, line):
        if start := STARTED.search(line):
            self.finish()
            self.waiting_for = f"{start[1]} {start[2]}"
        elif announced := ANNOUNCED.search(line):
            self.announced += int(announced[1])
        elif ignored := IGNORED.search(line):
            self.ignored_names.append(re.sub(r" \(line \d+\)", "", ignored[1]).replace("\\", "/"))
        elif result := RESULT.search(line):
            passed, failed, ignored, measured = map(int, result.groups())
            self.passed += passed + measured
            self.failed += failed
            self.ignored += ignored
            self.waiting_for = None
        elif skip := SKIPPED.search(line):
            self.skips.append(HINT.sub("", skip[1]).strip())

    def finish(self):
        if self.waiting_for:
            self.silent.append(self.waiting_for)
        self.waiting_for = None

    @property
    def total(self):
        return self.passed + self.failed + self.ignored


def run(command, tally, **options):
    """Runs `command`, passing its output on while reading it; its exit status."""
    process = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, **options)

    def pump():
        for line in iter(process.stdout.readline, b""):
            sys.stdout.buffer.write(line)
            sys.stdout.buffer.flush()
            tally.read(line.decode("utf-8", "replace"))

    reader = threading.Thread(target=pump, daemon=True)
    reader.start()
    status = process.wait()
    # A daemon a test left behind can hold the pipe open: what the tests said is read by then.
    reader.join(10)
    return status


def batches(names):
    batch, characters = [], 0
    for name in names:
        if batch and (len(batch) == MOST_NAMES or characters + len(name) + 1 > MOST_CHARACTERS):
            yield batch
            batch, characters = [], 0
        batch.append(name)
        characters += len(name) + 1
    if batch:
        yield batch


def app_test_binary(profile):
    build = subprocess.run(
        ["cargo", "test", "--locked", "-p", "app", "--bin", "codeyard", *profile, "--no-run", "--message-format=json"],
        cwd=ROOT, stdout=subprocess.PIPE, check=True)
    found = None
    for line in build.stdout.decode("utf-8", "replace").splitlines():
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if (message.get("reason") == "compiler-artifact" and message.get("profile", {}).get("test")
                and message.get("target", {}).get("name") == "codeyard" and message.get("executable")):
            found = message["executable"]
    if not found:
        raise SystemExit("ci-tests: the app test binary was not built")
    return found


def run_share(index, count, profile, harness, tally):
    # The extension tests of the app run the real exthost, the SSH tests start the agent; `-p app` builds neither.
    subprocess.run(["cargo", "build", "--locked", "-p", "ext-host", "-p", "agent", *profile], cwd=ROOT, check=True)
    binary = app_test_binary(profile)
    # Where and how `cargo test` runs it.
    package = ROOT / "crates" / "app"
    options = {"cwd": package, "env": {**os.environ, "CARGO_MANIFEST_DIR": str(package)}}
    listed = subprocess.run([binary, "--list", "--format", "terse"], stdout=subprocess.PIPE, check=True, **options)
    every = sorted(line[: -len(": test")] for line in listed.stdout.decode("utf-8").splitlines() if line.endswith(": test"))
    names = every[index - 1 :: count]
    print(f"part {index} of {count}: {len(names)} of {len(every)} tests of the app", flush=True)
    problems = []
    for batch in batches(names):
        before = tally.total
        status = run([binary, "--exact", *harness, *batch], tally, **options)
        if status:
            problems.append(f"a test process ended with status {status}")
        if tally.total - before != len(batch):
            problems.append(f"{len(batch)} tests were dealt out to a process and {tally.total - before} reported a result")
    return problems


def run_rest(profile, harness, tally):
    metadata = json.loads(subprocess.run(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=ROOT, stdout=subprocess.PIPE, check=True).stdout)
    app = next(package for package in metadata["packages"] if package["name"] == "app")
    unknown = [t["name"] for t in app["targets"] if t["kind"] not in (["test"], ["custom-build"]) and (t["kind"], t["name"]) != (["bin"], "codeyard")]
    if unknown:
        return [f"no part of the tests covers these targets of the app crate: {', '.join(unknown)}"]
    problems = []
    for selection in (["--workspace", "--exclude", "app"], ["-p", "app", "--test", "*"]):
        status = run(["cargo", "test", "--locked", *selection, *profile, "--no-fail-fast", "--", *harness], tally, cwd=ROOT)
        if status:
            problems.append(f"cargo test {' '.join(selection)} ended with status {status}")
        tally.finish()
    problems += [f"it ended without a test result: {name}" for name in tally.silent]
    if tally.announced != tally.total:
        problems.append(f"{tally.announced} tests were started and {tally.total} reported a result")
    return problems


def allowed_skips(text, system):
    """The reasons scripts/ci-skips.txt lists for `system`: lines of `<system>: <part of the message>`."""
    reasons = []
    for line in text.splitlines():
        if line.strip() and not line.startswith("#"):
            name, colon, reason = line.partition(": ")
            if not colon or name not in SYSTEMS.values() or not reason.strip():
                raise SystemExit(f"ci-skips.txt: expected '<linux|macos|windows>: <reason>', got: {line}")
            if name == system:
                reasons.append(reason.strip())
    return reasons


def unlisted_ignored(text, tally):
    """What is wrong with the ignored tests, given the names in scripts/ci-ignored.txt."""
    listed = {line.strip() for line in text.splitlines() if line.strip() and not line.startswith("#")}
    problems = [f"ignored, and scripts/ci-ignored.txt does not name it: {name}" for name in sorted(set(tally.ignored_names) - listed)]
    if len(tally.ignored_names) != tally.ignored:
        problems.append(f"{tally.ignored} tests were ignored and {len(tally.ignored_names)} of them named")
    return problems


def report(part, system, tally, problems, allowed):
    unexpected = collections.Counter(skip for skip in tally.skips if not any(reason in skip for reason in allowed))
    problems = [*problems]
    if not tally.passed:
        problems.append("no test passed")
    if tally.failed:
        problems.append(f"{tally.failed} tests failed")
    problems += [f"skipped for a reason that scripts/ci-skips.txt does not list for {system}: {skip}" for skip in unexpected]
    lines = [f"### Tests on {system}, part {part}", "",
             f"{tally.passed} passed, {tally.failed} failed, {tally.ignored} ignored; {len(tally.skips)} of the passed ones returned early"]
    if tally.skips:
        lines.append("")
        lines += [f"- {count} × {reason}" for reason, count in collections.Counter(
            next((reason for reason in allowed if reason in skip), skip) for skip in tally.skips).most_common()]
    text = "\n".join(lines)
    print(f"\n{text}\n")
    for problem in problems:
        print(f"::error::{problem}")
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as file:
            file.write(text + "".join(f"\n- **{problem}**" for problem in problems) + "\n\n")
    return 1 if problems else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("part", help="INDEX/COUNT (INDEX from 1) or 'rest'")
    parser.add_argument("--profile", help="the Cargo profile to build with (default: the one of cargo test)")
    parser.add_argument("--one-at-a-time", action="store_true", help="one test at a time, its output as it comes")
    options = parser.parse_args()
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8", errors="replace")
    system = SYSTEMS[sys.platform]
    allowed = allowed_skips((ROOT / "scripts" / "ci-skips.txt").read_text(encoding="utf-8"), system)
    profile = ["--profile", options.profile] if options.profile else []
    # A passing test's output is kept back unless asked for, and its SKIPPED line with it.
    harness = ["--test-threads=1", "--nocapture"] if options.one_at_a_time else ["--show-output"]
    tally = Tally()
    if options.part == "rest":
        problems = run_rest(profile, harness, tally)
    else:
        share = re.fullmatch(r"([1-9]\d?)/([1-9]\d?)", options.part)
        if not share or int(share[1]) > int(share[2]):
            parser.error("PART is INDEX/COUNT with INDEX from 1 to COUNT, or 'rest'")
        problems = run_share(int(share[1]), int(share[2]), profile, harness, tally)
    problems += unlisted_ignored((ROOT / "scripts" / "ci-ignored.txt").read_text(encoding="utf-8"), tally)
    return report(options.part, system, tally, problems, allowed)


if __name__ == "__main__":
    sys.exit(main())
