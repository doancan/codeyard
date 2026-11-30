#!/usr/bin/env python3
"""Regression tests for the offline managed-device pilot comparison."""

from copy import deepcopy
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


VERIFIER = Path(__file__).with_name("verify-database-pilot-history.py")
INSTALLATIONS = ("1" * 32, "2" * 32)
PHASES = ("live", "restored", "compacted")
METADATA = ("receipt_time_digests", "operation_digests")


def head(index, sequence, digest):
    return dict(version=1, installation=INSTALLATIONS[index], sequence=sequence, digest=digest * 64)


def fixture(active=1, token_count=1):
    before = dict(version=3, heads=[head(0, 8, "a"), head(1, 2, "b")],
                  receipt_time_digests=["c" * 64, "d" * 64], operation_digests=["e" * 64, "f" * 64])
    after = deepcopy(before)
    after["heads"][active] = head(active, before["heads"][active]["sequence"] + 2, "3")
    for field, digest in zip(METADATA, ("4", "5")):
        after[field][active] = digest * 64
    return {
        "before": before, "after": after, "restored": deepcopy(after), "compacted": deepcopy(after),
        **{
            f"{phase}-probe": dict(version=1, phase=phase, active_head=deepcopy(after["heads"][active]),
                                   revoked_installation=INSTALLATIONS[1 - active], revoked_statuses=[401] * token_count)
            for phase in PHASES
        },
    }


class PilotHistoryTests(unittest.TestCase):
    def run_verifier(self, documents):
        with tempfile.TemporaryDirectory(prefix="codeyard-pilot-history-") as path:
            arguments = [sys.executable, "-I", "-B", str(VERIFIER)]
            for name, document in documents.items():
                evidence = Path(path) / f"{name}.json"
                if document == "directory":
                    evidence.mkdir()
                elif document == "fifo":
                    os.mkfifo(evidence)
                elif document == "missing":
                    pass
                else:
                    data = document if isinstance(document, bytes) else json.dumps(document).encode("utf-8")
                    evidence.write_bytes(data)
                arguments.extend((f"--{name}", str(evidence)))
            return subprocess.run(arguments, capture_output=True, text=True, timeout=5)

    def reject(self, documents, message):
        result = self.run_verifier(documents)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, "")
        self.assertIn(message, result.stderr)
        for identifier in (*INSTALLATIONS, "a" * 64, "3" * 64, "leak-token-fixture"):
            self.assertNotIn(identifier, result.stderr)

    def test_matches_both_active_installation_positions(self):
        for active in (0, 1):
            with self.subTest(active=active):
                result = self.run_verifier(fixture(active, active + 1))
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stderr, "")
                self.assertEqual(result.stdout, '{"version":2,"status":"verified","scope":"history_and_revocation"}\n')

    def test_rejects_wrong_installation_or_revoked_history_changes(self):
        documents = fixture()
        documents["after"]["heads"][0]["installation"] = "0" * 32
        self.reject(documents, "cover different installations")
        for field in ("heads", *METADATA):
            with self.subTest(field=field):
                documents = fixture()
                documents["after"][field][0] = head(0, 9, "7") if field == "heads" else "7" * 64
                self.reject(documents, "revoked installation's checkpoint changed")

    def test_requires_exact_two_event_advance_and_new_digests(self):
        for field, value in (("sequence", 3), ("sequence", 5), ("digest", "b" * 64)):
            with self.subTest(field=field, value=value):
                documents = fixture()
                documents["after"]["heads"][1][field] = value
                documents["live-probe"]["active_head"][field] = value
                self.reject(documents, "did not advance by exactly two events with a new digest")
        for field in METADATA:
            with self.subTest(field=field):
                documents = fixture()
                documents["after"][field][1] = documents["before"][field][1]
                self.reject(documents, "metadata digests did not both advance")

    def test_requires_all_captured_heads_and_full_checkpoints_to_match(self):
        for name, reason in (("live-probe", "does not match a final checkpoint head"),
                             ("restored-probe", "restored receiver's head differs"),
                             ("compacted-probe", "compacted receiver's head differs")):
            with self.subTest(name=name):
                documents = fixture()
                documents[name]["active_head"]["digest"] = "7" * 64
                self.reject(documents, reason)
        for phase in ("restored", "compacted"):
            for field in ("heads", *METADATA):
                with self.subTest(phase=phase, field=field):
                    documents = fixture()
                    documents[phase][field] = documents["before"][field]
                    self.reject(documents, f"{phase} checkpoint differs from the final checkpoint")

    def test_rejects_invalid_head_schema_and_types(self):
        for name, value in (("version", True), ("sequence", False), ("sequence", 1.0), ("sequence", 0),
                            ("sequence", 1 << 63), ("installation", "A" * 32), ("digest", "0" * 64),
                            ("digest", "A" * 64), ("token", "leak-token-fixture")):
            with self.subTest(name=name, value=value):
                documents = fixture()
                documents["live-probe"]["active_head"][name] = value
                self.reject(documents, "Invalid live receiver head")

    def test_rejects_reused_wrong_phase_or_untrusted_revocation_result(self):
        documents = fixture()
        documents["restored-probe"] = documents["live-probe"]
        self.reject(documents, "Invalid restored revocation probe")
        for name, value in (("version", True), ("version", 2), ("phase", "live"),
                            ("revoked_installation", "A" * 32), ("revoked_statuses", []),
                            ("revoked_statuses", [401, 401, 401]), ("revoked_statuses", [401.0]),
                            ("revoked_statuses", ["401"]), ("revoked_statuses", [True]),
                            ("revoked_statuses", [200]), ("revoked_statuses", [401, 403]),
                            ("revoked_statuses", [500]), ("token", "leak-token-fixture")):
            with self.subTest(name=name, value=value):
                documents = fixture()
                documents["compacted-probe"][name] = value
                self.reject(documents, "Invalid compacted revocation probe")
        documents = fixture()
        documents["live-probe"] = documents["live-probe"]["active_head"]
        self.reject(documents, "Invalid live revocation probe")

    def test_requires_revoked_role_and_consistent_credential_count(self):
        for phase in PHASES:
            for installation in (INSTALLATIONS[1], "0" * 32):
                with self.subTest(phase=phase, installation=installation):
                    documents = fixture()
                    documents[f"{phase}-probe"]["revoked_installation"] = installation
                    self.reject(documents, f"{phase} probe identifies the wrong revoked installation")
        documents = fixture(token_count=2)
        documents["restored-probe"]["revoked_statuses"] = [401]
        self.reject(documents, "restored probe checked a different number of revoked credentials")

    def test_requires_all_new_evidence_arguments(self):
        for required in ("compacted", *(f"{phase}-probe" for phase in PHASES)):
            with self.subTest(required=required):
                documents = fixture()
                del documents[required]
                result = self.run_verifier(documents)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")
                self.assertIn(f"--{required}", result.stderr)

    def test_rejects_invalid_checkpoint_shape_order_and_metadata(self):
        for name, value in (("version", 2), ("version", 3.0), ("heads", [head(0, 8, "a")]),
                            ("heads", [head(1, 2, "b"), head(0, 8, "a")]),
                            ("heads", [head(0, 8, "a"), head(0, 9, "b")]),
                            ("receipt_time_digests", ["c" * 64]), ("operation_digests", ["e" * 64, False])):
            with self.subTest(name=name, value=value):
                documents = fixture()
                documents["before"][name] = value
                self.reject(documents, "Invalid before checkpoint")

    def test_rejects_duplicate_fields_and_bounded_input_failures(self):
        for invalid in (b'{"version":3,"version":3}', b'{"heads":[{"sequence":1,"sequence":1}]}',
                        b"\xff", b" " * (16 * 1024 + 1), "directory", "missing"):
            with self.subTest(invalid=invalid if invalid != b" " * (16 * 1024 + 1) else "too large"):
                documents = fixture()
                documents["before"] = invalid
                self.reject(documents, "Invalid before JSON file")

    @unittest.skipUnless(hasattr(os, "mkfifo"), "FIFO support required")
    def test_rejects_fifo_without_waiting_for_a_writer(self):
        documents = fixture()
        documents["before"] = "fifo"
        self.reject(documents, "Invalid before JSON file")


if __name__ == "__main__":
    unittest.main()
