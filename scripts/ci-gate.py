#!/usr/bin/env python3
"""Decides what a run of .github/workflows/ci.yml has to test, and whether its commit may be merged.

    scripts/ci-gate.py plan                      what this run tests: writes `mode`, `tree` and `proof` to GITHUB_OUTPUT
    scripts/ci-gate.py find TREE [options]       prints the run that tested exactly TREE on all three systems
    scripts/ci-gate.py verdict [--jobs A,B]      fails unless the jobs the plan asked for (or A and B of them) succeeded

A full run that came to an end, whatever its result, leaves the artifact `tested-tree-<git tree>` with the commit it checked
out. A later run of the same tree finds it and tests nothing twice. The artifact is only the way to the run; what counts is
asked from GitHub: the run is one of this workflow in this repository (never a fork's), and the commit has that tree and is
the run's own. The newest such run decides: it must have succeeded with its `merge-ready` job, and when it failed (at night,
say) an older success counts no more. The tree includes the workflow and these scripts, so a change to them is never covered
by an older run.

`find` exits with 3 when there is no such run, and with 4 when GitHub did not say.
--commit SHA --wait-minutes N: waits while a run for SHA is still going.
Needs `gh` signed in (GH_TOKEN).
"""
import argparse
import datetime
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
WORKFLOW = ".github/workflows/ci.yml"
VERDICT_JOB = "merge-ready"
# The Rust toolchain is "stable" and the runner images move: an old result says less about today.
MOST_DAYS = 7
# A run appears a moment after its push.
APPEARS_WITHIN = 120
# Seconds before asking GitHub again after an error.
PAUSES = (5, 15, 45, 120)

# Jobs that never depend on the plan: cheap, and the advisories they look up change without a commit.
ALWAYS = {"fast-checks", "deny", "audit", "licenses"}
LINUX = {"clippy-linux", "windows-check", "linux-tests", "linux-app"}
OTHER_SYSTEMS = {"macos-lint", "macos-tests", "windows-tests", "windows-standalone"}
# What each mode requires beyond ALWAYS, and why the rest did not run.
MODES = {
    "full": (LINUX | OTHER_SYSTEMS, ""),
    "quick": (LINUX, "a draft: its tests on macOS and Windows run when it is marked ready for review"),
    "docs": (set(), "only documentation changed that no test reads"),
    "reuse": (set(), "the same tree passed the full run {proof}"),
    "wait": ({"develop-result"}, "the run of develop's own commit tests the same tree"),
}
JOBS = ALWAYS | LINUX | OTHER_SYSTEMS | {"develop-result"}


class GitHubError(Exception):
    """GitHub did not answer a question; `passing` when asking later may help."""

    def __init__(self, text, passing):
        super().__init__(text)
        self.passing = passing


def gh(*args):
    for pause in (*PAUSES, None):
        try:
            return subprocess.run(["gh", *args], capture_output=True, check=True, timeout=60, encoding="utf-8").stdout
        except subprocess.CalledProcessError as error:
            text = error.stderr.strip() or f"status {error.returncode}"
            # A rate limit is answered with 403 or 429; any other 403 is a missing permission.
            passing = "rate limit" in text or not re.search(r"HTTP 4(?!08|29)\d\d", text)
        except subprocess.TimeoutExpired:
            text, passing = "no answer within 60 seconds", True
        if pause is None or not passing:
            raise GitHubError(f"GitHub API error for `gh {' '.join(args)}`: {text}", passing)
        note(f"asking GitHub again in {pause} s: {text}")
        time.sleep(pause)


def api(path):
    return json.loads(gh("api", path))


def note(text):
    print(text, file=sys.stderr, flush=True)


def summarize(text):
    if path := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(path, "a", encoding="utf-8") as file:
            file.write(text + "\n\n")


def set_outputs(**values):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
        file.writelines(f"{name}={value}\n" for name, value in values.items())


# --- which run tested a tree ---


def tested_commit(repo, run, artifact):
    with tempfile.TemporaryDirectory() as folder:
        gh("run", "download", str(run), "--repo", repo, "--name", artifact, "--dir", folder)
        return (pathlib.Path(folder) / "commit").read_text(encoding="utf-8").strip()


def irrelevance(repo, tree, artifact, run, days):
    """Why the run that left `artifact` says nothing about `tree`; None when it does."""
    origin = artifact["workflow_run"]
    if origin["head_repository_id"] != origin["repository_id"]:
        return "it ran for a fork"
    if run["path"].split("@")[0] != WORKFLOW:
        return f"it is a run of {run['path']}"
    # It leaves its artifact too: in a job that runs `always()`, nothing tells that the run was cancelled.
    if run["conclusion"] == "cancelled":
        return "it was cancelled"
    age = datetime.datetime.now(datetime.timezone.utc) - datetime.datetime.fromisoformat(run["run_started_at"].replace("Z", "+00:00"))
    if age > datetime.timedelta(days=days):
        return f"it is {age.days} days old"
    sha = tested_commit(repo, origin["id"], artifact["name"])
    if not re.fullmatch("[0-9a-f]{40}", sha):
        return "it names no commit"
    commit = api(f"repos/{repo}/git/commits/{sha}")
    if commit["tree"]["sha"] != tree:
        return f"its commit {sha} has another tree"
    # A pull request's run tests the merge of its head into the base.
    if run["head_sha"] != sha and run["head_sha"] not in [parent["sha"] for parent in commit["parents"]]:
        return f"its commit {sha} is not the run's"
    return None


def failure(repo, run):
    """What a run lacks to have passed; None when it passed."""
    if run["conclusion"] != "success":
        return f"its result is {run['conclusion'] or run['status']}"
    jobs = api(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")["jobs"]
    if [job["conclusion"] for job in jobs if job["name"] == VERDICT_JOB] != ["success"]:
        return f"its job {VERDICT_JOB} did not succeed"
    return None


def proof_of(repo, tree, days):
    """The newest full run of `tree` when it passed, or None."""
    artifacts = api(f"repos/{repo}/actions/artifacts?name=tested-tree-{tree}&per_page=100")["artifacts"]
    for artifact in sorted((a for a in artifacts if not a["expired"]), key=lambda a: a["created_at"], reverse=True):
        run = api(f"repos/{repo}/actions/runs/{artifact['workflow_run']['id']}")
        if reason := irrelevance(repo, tree, artifact, run, days):
            note(f"run {run['id']} does not count: {reason}")
            continue
        if reason := failure(repo, run):
            note(f"the newest full run of this tree, {run['id']}, did not pass: {reason}")
            return None
        return run["id"]
    return None


def find(repo, tree, days, commit=None, wait_minutes=0):
    started = time.monotonic()
    while True:
        try:
            # Asked first: a run that ends between the two questions has left its artifact by the next round.
            runs = api(f"repos/{repo}/actions/workflows/ci.yml/runs?head_sha={commit}&per_page=100")["workflow_runs"] if commit else []
            if proof := proof_of(repo, tree, days):
                return proof
        except GitHubError as error:
            if not error.passing or time.monotonic() - started >= wait_minutes * 60:
                raise
            note(f"still waiting: {error}")
            time.sleep(PAUSES[-1])
            continue
        going = [run["id"] for run in runs if run["status"] != "completed"]
        waited = time.monotonic() - started
        if waited >= wait_minutes * 60 or not (going or (commit and not runs and waited < APPEARS_WITHIN)):
            for run in runs:
                note(f"run {run['id']} ({run['event']}): {run['conclusion'] or run['status']}")
            return None
        note(f"waiting for the runs of {commit}: {going or 'none yet'}")
        time.sleep(30)


# --- what this run tests ---


def code_that_reads_docs(root):
    """The Rust and TypeScript sources without their comment lines."""
    lines = []
    for folder, kinds in (("crates", ("*.rs",)), ("sdk", ("*.ts", "*.mjs", "*.json"))):
        for kind in kinds:
            for path in (root / folder).rglob(kind):
                if "node_modules" not in path.parts and path.is_file():
                    text = path.read_text(encoding="utf-8", errors="replace")
                    lines += [line for line in text.splitlines() if not line.lstrip().startswith("//")]
    return "\n".join(lines)


def is_inert(path, code):
    """Whether `path` is documentation that no test can notice: neither it nor its folder is named by the code."""
    parts = path.split("/")
    if parts[0] != "docs" and not (len(parts) == 1 and path.endswith(".md")):
        return False
    folders = ["/".join(parts[:n]) for n in range(2, len(parts))]
    return parts[-1] not in code and not any(folder in code for folder in folders)


def only_inert_documentation(repo, number, root):
    pages = json.loads(gh("api", "--paginate", "--slurp", f"repos/{repo}/pulls/{number}/files?per_page=100"))
    files = [file for page in pages for file in page]
    # GitHub lists at most 3000 files. A rename changes the old place too.
    if not files or len(files) >= 3000:
        return False
    code = code_that_reads_docs(root)
    return all(is_inert(path, code) for file in files for path in (file["filename"], file.get("previous_filename")) if path)


def plan(env, tree):
    """(mode, proof) of this run."""
    repo, event = env["REPO"], env["EVENT"]
    # The nightly run looks for what changes without a commit, and `fresh` asks for it.
    if event == "schedule" or env.get("FRESH") == "true":
        return "full", ""
    try:
        proof = proof_of(repo, tree, MOST_DAYS)
    except (GitHubError, KeyError, ValueError) as error:
        print(f"::warning::Looking for an earlier run of this tree failed ({error}): testing it")
        proof = None
    if proof:
        return "reuse", proof
    if event != "pull_request":
        return "full", ""
    if only_inert_documentation(repo, env["PR"], ROOT):
        return "docs", ""
    if env["DRAFT"] == "true":
        return "quick", ""
    if env["BASE"] == "main" and env["HEAD"] == "develop" and env["HEAD_REPO"] == repo:
        # The merge has develop's own tree unless main has something develop lacks.
        if api(f"repos/{repo}/git/commits/{env['HEAD_SHA']}")["tree"]["sha"] == tree:
            return "wait", ""
    return "full", ""


# --- the verdict ---


def judge(needs, only=None):
    """(problems, lines of the summary) for the results of this run's jobs."""
    outputs = needs.get("plan", {}).get("outputs", {})
    if needs.get("plan", {}).get("result") != "success" or outputs.get("mode") not in MODES:
        return ["the plan of this run failed: nothing says what had to be tested"], []
    wanted, reason = MODES[outputs["mode"]]
    wanted, reason = wanted | ALWAYS, reason.format(proof=outputs.get("proof"))
    results = {name: job["result"] for name, job in needs.items() if name != "plan"}
    asked = set(only) if only else JOBS
    problems = [f"{name} is not a job this gate knows (scripts/ci-gate.py)" for name in sorted(results.keys() - JOBS)]
    lines = []
    for name in sorted(asked):
        result = results.get(name, "missing")
        if name in wanted or result not in ("skipped", "missing"):
            lines.append(f"- {name}: {result}")
            if result != "success":
                problems.append(f"{name}: {result}")
        else:
            why = "only for a pull request from develop into main" if name == "develop-result" else reason
            lines.append(f"- {name}: not run ({why})")
            if result == "missing":
                problems.append(f"{name}: missing")
    return problems, lines


def verdict(only):
    needs = json.loads(os.environ["NEEDS"])
    problems, lines = judge(needs, only)
    outputs = needs.get("plan", {}).get("outputs", {})
    mode = outputs.get("mode", "unknown")
    title = "Checked" if only else "This is a draft: not tested on every system yet" if mode == "quick" else "This commit may be merged"
    heading = f"### {'Not passed' if problems else title} (plan: {mode})"
    text = "\n".join([heading, "", *lines])
    if mode == "reuse":
        text += f"\n\nTested by https://github.com/{os.environ['REPO']}/actions/runs/{outputs['proof']}"
    print(text)
    summarize(text)
    for problem in problems:
        print(f"::error::{problem}")
    if not only:
        set_outputs(record=str(mode == "full").lower())
    return 1 if problems else 0


def main():
    try:
        return run_command()
    except GitHubError as error:
        print(f"::error::{error}", file=sys.stderr)
        return 4


def run_command():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("plan")
    finder = commands.add_parser("find")
    finder.add_argument("tree")
    finder.add_argument("--commit")
    finder.add_argument("--wait-minutes", type=int, default=0)
    finder.add_argument("--most-days", type=int, default=MOST_DAYS)
    commands.add_parser("verdict").add_argument("--jobs", type=lambda names: names.split(","))
    options = parser.parse_args()
    if options.command == "verdict":
        return verdict(options.jobs)
    if options.command == "find":
        proof = find(os.environ["REPO"], options.tree, options.most_days, options.commit, options.wait_minutes)
        if proof is None:
            note(f"no successful full run tested the tree {options.tree}")
            return 3
        print(proof)
        return 0
    tree = subprocess.run(["git", "rev-parse", "HEAD^{tree}"], cwd=ROOT, stdout=subprocess.PIPE, check=True, encoding="utf-8").stdout.strip()
    mode, proof = plan(os.environ, tree)
    set_outputs(mode=mode, tree=tree, proof=proof)
    print(f"mode {mode}, tree {tree}{f', tested by run {proof}' if proof else ''}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
