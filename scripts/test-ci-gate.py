#!/usr/bin/env python3
"""scripts/ci-gate.py: which earlier run counts, what a run has to test, when a commit may be merged, and ci.yml against it."""

import contextlib
import copy
import datetime
import importlib.util
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest import mock

SCRIPTS = Path(__file__).resolve().parent
WORKFLOW = (SCRIPTS.parent / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
spec = importlib.util.spec_from_file_location("ci_gate", SCRIPTS / "ci-gate.py")
gate = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gate)

REPO, OWN, FORK = "owner/repo", 1, 2
TREE, OTHER_TREE = "a" * 40, "b" * 40
HEAD, BASE, MERGE = "1" * 40, "2" * 40, "3" * 40


def ago(**kwargs):
    return (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(**kwargs)).strftime("%Y-%m-%dT%H:%M:%SZ")


class GitHub:
    """One full run of a pull request's merge commit that succeeded; a test changes what it is about."""

    def __init__(self):
        self.artifacts = [{"name": f"tested-tree-{TREE}", "expired": False, "created_at": ago(hours=1),
                           "workflow_run": {"id": 7, "repository_id": OWN, "head_repository_id": OWN}}]
        self.run = {"id": 7, "path": gate.WORKFLOW, "status": "completed", "conclusion": "success", "head_sha": HEAD, "run_started_at": ago(hours=2)}
        self.jobs = [{"name": "merge-ready", "conclusion": "success"}, {"name": "linux-app (rest)", "conclusion": "success"}]
        self.recorded = MERGE
        self.commits = {MERGE: {"tree": {"sha": TREE}, "parents": [{"sha": BASE}, {"sha": HEAD}]},
                        HEAD: {"tree": {"sha": TREE}, "parents": [{"sha": BASE}]}}
        self.runs_of_commit = []
        self.other_runs = {}
        self.errors = []
        self.files = [{"filename": "crates/app/src/main.rs"}]

    def newer_run(self, **changes):
        """Run 9 of the same tree, newer than run 7."""
        self.other_runs[9] = {**self.run, "id": 9, **changes}
        self.artifacts.append({**self.artifacts[0], "created_at": ago(minutes=5), "workflow_run": {**self.artifacts[0]["workflow_run"], "id": 9}})

    def __call__(self, *args):
        if self.errors and (error := self.errors.pop(0)):
            raise error
        if args[:2] == ("run", "download"):
            assert args[2] in ("7", "9") and args[args.index("--name") + 1] == f"tested-tree-{TREE}"
            (Path(args[args.index("--dir") + 1]) / "commit").write_text(self.recorded + "\n")
            return ""
        path = args[-1].removeprefix(f"repos/{REPO}/")
        if path.startswith("actions/artifacts?"):
            answer = {"artifacts": self.artifacts if f"name=tested-tree-{TREE}&" in path else []}
        elif path == "actions/runs/7":
            answer = self.run
        elif path == "actions/runs/9":
            answer = self.other_runs[9]
        elif re.match("actions/runs/[79]/jobs", path):
            answer = {"jobs": self.jobs}
        elif path.startswith("git/commits/"):
            answer = self.commits[path.removeprefix("git/commits/")]
        elif path.startswith("actions/workflows/ci.yml/runs?head_sha="):
            answer = {"workflow_runs": self.runs_of_commit.pop(0) if len(self.runs_of_commit) > 1 else (self.runs_of_commit or [[]])[0]}
        elif re.match(r"pulls/\d+/files", path):
            answer = [self.files]
        else:
            raise AssertionError(f"unexpected gh {args}")
        return json.dumps(answer)


class WithGitHub(unittest.TestCase):
    def setUp(self):
        self.github = GitHub()
        self.slept = []
        self.said = io.StringIO()
        for patch in (mock.patch.object(gate, "gh", self.github), mock.patch.object(gate.time, "sleep", self.slept.append),
                      contextlib.redirect_stderr(self.said), contextlib.redirect_stdout(self.said)):
            patch.__enter__()
            self.addCleanup(patch.__exit__, None, None, None)


class ProofTests(WithGitHub):
    def proof(self, tree=TREE):
        return gate.proof_of(REPO, tree, gate.MOST_DAYS)

    def refused(self, why):
        self.assertIsNone(self.proof())
        self.assertIn(why, self.said.getvalue())

    def test_a_full_run_of_the_same_tree_counts(self):
        self.assertEqual(self.proof(), 7)

    def test_a_run_of_a_branch_counts_by_its_own_commit(self):
        self.github.recorded = HEAD
        self.assertEqual(self.proof(), 7)

    def test_another_tree_has_no_proof(self):
        self.assertIsNone(self.proof(OTHER_TREE))

    def test_a_run_for_a_fork_never_counts(self):
        self.github.artifacts[0]["workflow_run"]["head_repository_id"] = FORK
        self.refused("fork")

    def test_only_a_run_that_succeeded_counts(self):
        for result in ("failure", "cancelled", "timed_out", "startup_failure", None):
            self.github.run.update(conclusion=result, status="completed" if result else "in_progress")
            self.refused(result or "in_progress")

    def test_the_verdict_job_must_have_succeeded(self):
        for conclusion in ("skipped", "failure", "cancelled"):
            self.github.jobs[0]["conclusion"] = conclusion
            self.refused("merge-ready did not succeed")
        # The run of a draft has it under another name.
        self.github.jobs[0].update(name="draft, not ready to merge", conclusion="success")
        self.refused("merge-ready did not succeed")

    def test_the_newest_run_of_a_tree_decides(self):
        self.github.newer_run(conclusion="failure")
        self.refused("the newest full run of this tree, 9, did not pass: its result is failure")
        self.github.other_runs[9]["conclusion"] = "success"
        self.assertEqual(self.proof(), 9)

    def test_a_newer_run_that_was_cancelled_changes_nothing(self):
        self.github.newer_run(conclusion="cancelled")
        self.assertEqual(self.proof(), 7)
        self.assertIn("run 9 does not count: it was cancelled", self.said.getvalue())

    def test_a_newer_run_that_says_nothing_about_the_tree_changes_nothing(self):
        self.github.newer_run(conclusion="failure", path=".github/workflows/fuzz.yml")
        self.assertEqual(self.proof(), 7)
        self.github.other_runs[9].update(path=gate.WORKFLOW, head_sha=OTHER_TREE)
        self.assertEqual(self.proof(), 7)
        self.github.artifacts[1]["workflow_run"]["head_repository_id"] = FORK
        self.assertEqual(self.proof(), 7)

    def test_another_workflow_cannot_claim_a_tree(self):
        self.github.run["path"] = ".github/workflows/fuzz.yml"
        self.refused("fuzz.yml")

    def test_an_old_run_and_an_expired_artifact_do_not_count(self):
        self.github.run["run_started_at"] = ago(days=8)
        self.refused("8 days old")
        self.assertEqual(gate.proof_of(REPO, TREE, 35), 7)
        self.github.artifacts[0]["expired"] = True
        self.assertIsNone(gate.proof_of(REPO, TREE, 35))

    def test_the_recorded_commit_must_have_the_tree_and_be_the_runs(self):
        self.github.commits[MERGE]["tree"]["sha"] = OTHER_TREE
        self.refused("another tree")
        self.github.commits[MERGE].update(tree={"sha": TREE}, parents=[{"sha": BASE}])
        self.refused("is not the run's")
        self.github.recorded = "../../x"
        self.refused("names no commit")


class FindTests(WithGitHub):
    def test_it_waits_for_a_run_that_is_still_going(self):
        going = [{"id": 8, "status": "in_progress", "conclusion": None, "event": "push"}]
        found = self.github.artifacts
        self.github.artifacts = []
        self.github.runs_of_commit = [going, going, [{"id": 8, "status": "completed", "conclusion": "success", "event": "push"}]]
        self.slept = []
        with mock.patch.object(gate.time, "sleep", lambda _: self.slept.append(1) or (len(self.slept) == 2 and setattr(self.github, "artifacts", found))):
            self.assertEqual(gate.find(REPO, TREE, 7, HEAD, 90), 7)
        self.assertEqual(len(self.slept), 2)

    def test_a_finished_run_without_a_proof_is_not_waited_for(self):
        self.github.artifacts = []
        for conclusion in ("failure", "cancelled", "success"):
            self.github.runs_of_commit = [[{"id": 8, "status": "completed", "conclusion": conclusion, "event": "push"}]]
            self.assertIsNone(gate.find(REPO, TREE, 7, HEAD, 90))
            self.assertIn(f"run 8 (push): {conclusion}", self.said.getvalue())
        self.assertEqual(self.slept, [])

    def test_a_missing_run_is_given_a_moment_to_appear_and_no_more(self):
        self.github.artifacts = []
        with mock.patch.object(gate.time, "monotonic", iter([0, 0, 60, 121]).__next__):
            self.assertIsNone(gate.find(REPO, TREE, 7, HEAD, 90))
        self.assertEqual(self.slept, [30, 30])

    def test_an_error_of_github_does_not_end_the_wait(self):
        self.github.errors = [gate.GitHubError("HTTP 502", True), None, gate.GitHubError("HTTP 503", True)]
        self.assertEqual(gate.find(REPO, TREE, 7, HEAD, 90), 7)
        self.assertEqual(len(self.slept), 2)

    def test_an_error_that_stays_is_named_and_not_a_missing_run(self):
        for arguments, error in ((["--wait-minutes", "0"], gate.GitHubError("HTTP 502", True)), (["--wait-minutes", "90"], gate.GitHubError("HTTP 404", False))):
            self.github.errors = [error]
            with mock.patch.object(gate.sys, "argv", ["ci-gate.py", "find", TREE, *arguments]), mock.patch.dict(os.environ, REPO=REPO):
                self.assertEqual(gate.main(), 4)
            self.assertIn(f"::error::{error}", self.said.getvalue())
        self.assertNotIn("no successful full run", self.said.getvalue())

    def test_nothing_found_is_a_failure_of_its_own(self):
        with mock.patch.object(gate.sys, "argv", ["ci-gate.py", "find", OTHER_TREE]), mock.patch.dict(os.environ, REPO=REPO):
            self.assertEqual(gate.main(), 3)


class QuestionTests(unittest.TestCase):
    def ask(self, *answers):
        slept = []
        with mock.patch.object(gate.subprocess, "run", side_effect=answers) as asked, mock.patch.object(gate.time, "sleep", slept.append), \
                contextlib.redirect_stderr(io.StringIO()):
            try:
                return gate.gh("api", "x"), slept
            except gate.GitHubError as error:
                return error, slept
            finally:
                self.assertEqual(asked.call_count, len(answers))

    def error(self, text):
        return subprocess.CalledProcessError(1, "gh", stderr=text)

    def test_a_passing_error_is_asked_again_with_growing_pauses(self):
        good = mock.Mock(stdout="{}")
        self.assertEqual(self.ask(self.error("gh: HTTP 502"), subprocess.TimeoutExpired("gh", 60), self.error("API rate limit exceeded (HTTP 403)"), good), ("{}", [5, 15, 45]))
        error, slept = self.ask(*[self.error("connection reset")] * 5)
        self.assertEqual(slept, [5, 15, 45, 120])
        self.assertTrue(error.passing)
        self.assertIn("connection reset", str(error))

    def test_an_error_of_the_question_is_not_asked_again(self):
        for text in ("gh: Not Found (HTTP 404)", "gh: Bad credentials (HTTP 401)", "Resource not accessible by integration (HTTP 403)"):
            error, slept = self.ask(self.error(text))
            self.assertEqual((slept, error.passing), ([], False))
            self.assertIn(text, str(error))


class PlanTests(WithGitHub):
    def plan(self, event="pull_request", **env):
        defaults = {"REPO": REPO, "EVENT": event, "PR": "5", "DRAFT": "false", "BASE": "develop", "HEAD": "fix/x", "HEAD_REPO": REPO, "HEAD_SHA": HEAD}
        return gate.plan({**defaults, **env}, TREE)[0]

    def test_a_tested_tree_is_not_tested_again_except_at_night_or_on_request(self):
        for event in ("push", "workflow_dispatch", "pull_request"):
            self.assertEqual(self.plan(event), "reuse")
        self.assertEqual(self.plan("workflow_dispatch", FRESH="true"), "full")
        self.assertEqual(self.plan("schedule"), "full")

    def test_a_new_tree_is_tested_on_every_system_unless_it_is_a_draft(self):
        self.github.artifacts = []
        for event in ("push", "workflow_dispatch", "pull_request"):
            self.assertEqual(self.plan(event), "full")
        self.assertEqual(self.plan(DRAFT="true"), "quick")
        self.assertEqual(self.plan(HEAD_REPO="someone/repo"), "full")

    def test_a_lookup_that_fails_tests_everything_and_says_so(self):
        self.github.errors = [gate.GitHubError("HTTP 502", True)]
        self.assertEqual(self.plan("push"), "full")
        self.assertIn("::warning::", self.said.getvalue())

    def test_develop_into_main_waits_only_when_the_merge_is_develops_tree(self):
        self.github.artifacts = []
        release = {"BASE": "main", "HEAD": "develop"}
        self.assertEqual(self.plan(**release), "wait")
        self.assertEqual(self.plan(**release, HEAD_REPO="someone/repo"), "full")
        self.assertEqual(self.plan(BASE="main", HEAD="hotfix"), "full")
        self.github.commits[HEAD]["tree"]["sha"] = OTHER_TREE
        self.assertEqual(self.plan(**release), "full")

    def test_documentation_no_test_reads_needs_no_tests(self):
        self.github.artifacts = []
        self.github.files = [{"filename": "docs/remote.md"}, {"filename": "SECURITY.md"}]
        self.assertEqual(self.plan(), "docs")
        # Read by a test, compiled into the app, a fixture, or moved out of the code.
        for file in ({"filename": "docs/user-guide.md"}, {"filename": "docs/extensions/reference/api.md"}, {"filename": "CHANGELOG.md"},
                     {"filename": "crates/app/assets/notes.md"}, {"filename": "docs/remote.md", "previous_filename": "crates/app/src/main.rs"}):
            self.github.files = [{"filename": "docs/remote.md"}, file]
            self.assertEqual(self.plan(), "full", file)
        self.github.files = []
        self.assertEqual(self.plan(), "full", "a list GitHub did not give")


class VerdictTests(unittest.TestCase):
    def needs(self, mode, **results):
        wanted = gate.MODES[mode][0] | gate.ALWAYS
        needs = {name: {"result": "success" if name in wanted else "skipped", "outputs": {}} for name in gate.JOBS}
        needs["plan"] = {"result": "success", "outputs": {"mode": mode, "proof": "7", "tree": TREE}}
        for name, result in results.items():
            needs[name.replace("_", "-")]["result"] = result
        return needs

    def test_every_mode_passes_when_what_it_asks_for_succeeded(self):
        for mode in gate.MODES:
            self.assertEqual(gate.judge(self.needs(mode))[0], [], mode)

    def test_a_required_job_that_did_not_succeed_fails_whatever_it_is_called(self):
        for mode, (jobs, _) in gate.MODES.items():
            for job in jobs | gate.ALWAYS:
                for result in ("failure", "cancelled", "skipped"):
                    needs = self.needs(mode)
                    needs[job]["result"] = result
                    self.assertEqual(gate.judge(needs)[0], [f"{job}: {result}"], mode)

    def test_a_job_nobody_asked_for_must_not_have_failed(self):
        self.assertEqual(gate.judge(self.needs("quick", macos_tests="failure"))[0], ["macos-tests: failure"])

    def test_a_job_that_is_missing_or_unknown_fails(self):
        needs = self.needs("full")
        del needs["windows-tests"]
        self.assertEqual(gate.judge(needs)[0], ["windows-tests: missing"])
        needs = self.needs("reuse")
        del needs["windows-tests"]
        self.assertEqual(gate.judge(needs)[0], ["windows-tests: missing"])
        needs = self.needs("full")
        needs["new-job"] = {"result": "success"}
        self.assertEqual(len(gate.judge(needs)[0]), 1)

    def test_without_a_plan_nothing_passes(self):
        for change in ({"result": "failure"}, {"result": "cancelled"}, {"outputs": {}}, {"outputs": {"mode": "other"}}):
            needs = self.needs("reuse")
            needs["plan"].update(change)
            self.assertTrue(gate.judge(needs)[0], change)
            self.assertTrue(gate.judge(needs, ["clippy-linux"])[0], change)

    def test_the_summary_says_what_was_not_run_and_why(self):
        lines = gate.judge(self.needs("quick"))[1]
        self.assertTrue(any(line.startswith("- windows-tests: not run (a draft") for line in lines), lines)
        self.assertTrue(any("not run (the same tree passed the full run 7)" in line for line in gate.judge(self.needs("reuse"))[1]))

    def test_only_a_full_run_is_recorded_and_also_when_it_failed(self):
        with tempfile.TemporaryDirectory() as folder:
            def recorded(needs, only=None):
                output = Path(folder) / "output"
                output.write_text("")
                env = {"NEEDS": json.dumps(needs), "REPO": REPO, "GITHUB_OUTPUT": str(output), "GITHUB_STEP_SUMMARY": str(Path(folder) / "summary")}
                with mock.patch.dict(os.environ, env), contextlib.redirect_stdout(io.StringIO()):
                    status = gate.verdict(only)
                return status, output.read_text()
            self.assertEqual(recorded(self.needs("full")), (0, "record=true\n"))
            self.assertEqual(recorded(self.needs("full", macos_tests="failure")), (1, "record=true\n"))
            for mode in ("quick", "docs", "reuse", "wait"):
                self.assertEqual(recorded(self.needs(mode)), (0, "record=false\n"))
            partial = {name: self.needs("full")[name] for name in ("plan", "windows-check")}
            self.assertEqual(recorded(partial, ["windows-check"]), (0, ""))


class WorkflowTests(unittest.TestCase):
    """ci.yml says what the gate believes it says."""

    jobs = dict(re.findall(r"^  ([a-z-]+):\n((?:(?:    .*| *#.*)?\n)+)", WORKFLOW[WORKFLOW.index("\njobs:\n") + 7 :], re.M))

    def test_every_job_counts_in_the_verdict(self):
        needs = set(re.search(r"^    needs: \[(.*)\]$", self.jobs["merge-ready"], re.M)[1].split(", "))
        self.assertEqual(needs, gate.JOBS | {"plan"})
        # Gates themselves, a measurement, and a cache.
        self.assertEqual(self.jobs.keys() - needs, {"merge-ready", "lint", "windows", "release-ready", "coverage", "linux-incremental"})

    def test_the_conditions_are_those_of_the_modes(self):
        for name in gate.JOBS:
            condition = re.search(r"^    if: (.*)$", self.jobs[name], re.M)
            wanted = (None if name in gate.ALWAYS else "needs.plan.outputs.code == 'true'" if name in gate.LINUX
                      else "needs.plan.outputs.mode == 'wait'" if name == "develop-result" else "needs.plan.outputs.full == 'true'")
            self.assertEqual(condition and condition[1], wanted, name)
        for name in ("lint", "windows", "merge-ready", "release-ready"):
            self.assertIn("\n    if: always()\n", self.jobs[name], "GitHub counts a skipped check as passed")

    def test_the_slow_systems_wait_for_the_quick_checks(self):
        for name in gate.JOBS - {"fast-checks", "windows-check"}:
            needs = re.search(r"^    needs: \[(.*)\]$", self.jobs[name], re.M)
            slow = name in ("macos-tests", "windows-tests", "windows-standalone")
            self.assertEqual(needs and needs[1], "plan, fast-checks, windows-check" if slow else None if name in gate.ALWAYS else "plan", name)

    def test_release_ready_is_merge_ready_for_every_base(self):
        job = self.jobs["release-ready"]
        self.assertIn("\n    needs: [plan, merge-ready]\n", "\n" + job)
        self.assertNotRegex(job, "base_ref|github.event")
        script = re.sub("^ {10}", "", job[job.index("run: |\n") + 7 :], flags=re.M)
        for result in ("success", "failure", "cancelled", "skipped", ""):
            for mode in (*gate.MODES, ""):
                status = subprocess.run(["bash", "--noprofile", "--norc", "-ec", script], env={"RESULT": result, "MODE": mode}, stdout=subprocess.DEVNULL, timeout=30).returncode
                self.assertEqual(status == 0, result == "success" and mode != "quick", (result, mode))

    def test_a_pull_request_that_is_edited_starts_no_run(self):
        types = re.search(r"^    types: \[(.*)\]$", WORKFLOW, re.M)[1].split(", ")
        self.assertEqual(types, ["opened", "synchronize", "reopened", "ready_for_review", "converted_to_draft"])

    def test_the_parts_of_the_tests_are_all_there_are(self):
        for name in ("linux-app", "macos-tests", "windows-tests"):
            parts = re.search(r"^        part: \[(.*)\]$", self.jobs[name], re.M)[1].split(", ")
            count = len(parts) - 1
            self.assertEqual(parts, [f"{index}/{count}" for index in range(1, count + 1)] + ["rest"], name)

    def test_nothing_turns_a_failure_into_a_success(self):
        self.assertNotIn("continue-on-error", WORKFLOW)
        for action in re.findall(r"uses: ([^\s]+)", WORKFLOW):
            self.assertRegex(action, r"@[0-9a-f]{40}$")


if __name__ == "__main__":
    unittest.main()
