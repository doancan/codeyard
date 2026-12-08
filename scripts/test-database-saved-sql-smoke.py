#!/usr/bin/env python3
"""Exercise the Saved SQL smoke receipt and mutation checks without opening a desktop."""

import json
from pathlib import Path
import runpy
import tempfile
import unittest


FIXTURE = runpy.run_path(str(Path(__file__).resolve().with_name("test-database-saved-sql-upgrade.py")))


class SavedSqlSmoke(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.app = Path(scratch.name) / "codeyard"
        self.app.write_bytes(b"installed application")
        self.work = Path(scratch.name) / "saved-sql"
        self.phases = []

    def desktop(self, app, work, phase):
        self.assertEqual(app, self.app)
        self.assertEqual(work, self.work)
        self.phases.append(phase)
        if phase == "prepare":
            library = work / FIXTURE["LIBRARY"]
            library.parent.mkdir()
            library.write_text(json.dumps({
                "version": 1,
                "entries": [{"scope": "a" * 64, "query": {
                    "id": "b" * 32, "name": FIXTURE["QUERY_NAME"], "sql": FIXTURE["SQL"], "revision": 1,
                }}],
            }), encoding="utf-8")

    def test_two_launches_bind_exact_smoke_receipt_to_same_binary(self):
        self.assertEqual(FIXTURE["smoke"](self.app, self.work, self.desktop), {
            "version": 1, "app_sha256": FIXTURE["digest"](self.app), "library_preserved": True,
            "query_reopened": True, "query_executed": True, "other_database_isolated": True, "unsaved_draft_excluded": True,
        })
        self.assertEqual(self.phases, ["prepare", "verify"])

    def test_executable_change_between_launches_is_rejected_by_smoke_only(self):
        FIXTURE["prepare"](self.app, self.work, self.desktop)
        self.app.write_bytes(b"replacement application")
        with self.assertRaisesRegex(RuntimeError, "executable changed between"):
            FIXTURE["verify"](self.app, self.work, self.desktop, same_binary=True)
        self.assertEqual(self.phases, ["prepare"])
        self.assertEqual(FIXTURE["verify"](self.app, self.work, self.desktop)["candidate_app_sha256"], FIXTURE["digest"](self.app))

    def test_executable_change_during_second_launch_is_rejected(self):
        def desktop(app, work, phase):
            self.desktop(app, work, phase)
            if phase == "verify":
                app.write_bytes(b"changed during verification")

        with self.assertRaisesRegex(RuntimeError, "changed the library, installed executable, or source fixtures"):
            FIXTURE["smoke"](self.app, self.work, desktop)

    def test_changed_library_bytes_are_rejected_even_with_same_saved_query(self):
        FIXTURE["prepare"](self.app, self.work, self.desktop)
        library = self.work / FIXTURE["LIBRARY"]
        library.write_bytes(library.read_bytes() + b"\n")
        with self.assertRaisesRegex(RuntimeError, "library or its fixtures changed between launches"):
            FIXTURE["verify"](self.app, self.work, self.desktop, same_binary=True)
        self.assertEqual(self.phases, ["prepare"])

    def test_changed_saved_id_during_second_launch_is_rejected(self):
        def desktop(app, work, phase):
            self.desktop(app, work, phase)
            if phase == "verify":
                library = work / FIXTURE["LIBRARY"]
                library.write_bytes(library.read_bytes().replace(b"b" * 32, b"c" * 32))

        with self.assertRaisesRegex(RuntimeError, "changed the library, installed executable, or source fixtures"):
            FIXTURE["smoke"](self.app, self.work, desktop)


if __name__ == "__main__":
    unittest.main()
