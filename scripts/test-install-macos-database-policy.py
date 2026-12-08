#!/usr/bin/env python3
"""Exercise macOS policy publication in a disposable directory."""

import argparse
import fcntl
import hashlib
import importlib.util
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


INSTALLER = Path(__file__).with_name("install-macos-database-audit.py")
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("installer", INSTALLER)
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)

V1 = b'{"version":1,"allowed_write_environments":["development"]}'
V2 = b'{"version":2,"allowed_write_environments":["staging"],"endpoints":[]}'
DENY = b'{"version":1,"allowed_write_environments":[]}'
DRIVER = None


class PolicyInstallTests(unittest.TestCase):
    def test_cli_requires_explicit_expected_digest_for_policy_replacement(self):
        for args in (
            ["--policy", "--install", "--replace"],
            ["--policy", "--install", "--replace", "--expected-sha256", "A" * 64],
            ["--policy", "--install", "--expected-sha256", "a" * 64],
            ["--policy", "--check", "--replace", "--expected-sha256", "a" * 64],
            ["--install", "--replace", "--expected-sha256", "a" * 64],
        ):
            with self.subTest(args=args):
                result = subprocess.run([sys.executable, "-I", INSTALLER, *args], input=b"private fixture sentinel",
                                        capture_output=True, timeout=5)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, b"")
                self.assertNotIn(b"private fixture sentinel", result.stderr)

    @unittest.skipUnless(sys.platform == "darwin", "uses actual Darwin permission and ACL checks")
    def test_exact_replacement_atomicity_and_protected_paths(self):
        with tempfile.TemporaryDirectory() as scratch, installer.ExitStack() as stack:
            parent = Path(scratch)
            parent.chmod(0o755)
            parent_fd = installer.open_fd(stack, parent, installer.DIRECTORY_FLAGS)
            owner, acl = os.geteuid(), installer.DarwinAcl()
            product = parent / installer.PRODUCT_DIRECTORY
            target = product / installer.POLICY

            def install(content, expected=None):
                return installer.install_policy_in_directory(parent_fd, owner, acl, content, expected)

            digest = hashlib.sha256(V1).hexdigest()
            with self.assertRaisesRegex(installer.EnrollmentError, "does not match"):
                install(V2, digest)
            self.assertFalse(target.exists())
            self.assertEqual(install(V1), "installed")
            self.assertEqual(target.read_bytes(), V1)
            self.assertEqual(target.stat().st_mode & 0o777, 0o644)
            self.assertEqual(target.stat().st_uid, owner)
            origin = target.stat().st_ino
            self.assertEqual(install(V1), "unchanged")
            self.assertEqual(target.stat().st_ino, origin)
            with self.assertRaisesRegex(installer.EnrollmentError, "already exists"):
                install(V2)
            with self.assertRaisesRegex(installer.EnrollmentError, "does not match"):
                install(V2, "0" * 64)
            self.assertEqual(target.read_bytes(), V1)

            with installer.ExitStack() as locked:
                lock_fd = installer.open_fd(locked, product, installer.DIRECTORY_FLAGS)
                fcntl.flock(lock_fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                with self.assertRaisesRegex(installer.EnrollmentError, "in progress"):
                    install(V2, digest)

            self.assertEqual(install(V2, digest), "installed")
            self.assertNotEqual(target.stat().st_ino, origin)
            self.assertEqual(target.read_bytes(), V2)
            self.assertEqual(install(V2, digest), "unchanged", "retrying the already applied replacement is idempotent")
            self.assertEqual(list(product.iterdir()), [target])
            enrollment = product / installer.ENROLLMENT
            enrollment.write_bytes(b"independent enrollment sentinel")

            publish = installer.publish

            def competing_publication(*args):
                target.write_bytes(DENY)
                return publish(*args)

            with patch.object(installer, "publish", competing_publication):
                with self.assertRaisesRegex(installer.EnrollmentError, "changed before replacement"):
                    install(V1, hashlib.sha256(V2).hexdigest())
            self.assertEqual(target.read_bytes(), DENY)
            self.assertEqual(enrollment.read_bytes(), b"independent enrollment sentinel")
            self.assertEqual(set(product.iterdir()), {target, enrollment})

            product.chmod(0o775)
            with self.assertRaisesRegex(installer.EnrollmentError, "protected from user writes"):
                install(DENY)
            product.chmod(0o755)
            subprocess.run(["/bin/chmod", "+a", "everyone allow read", target], check=True)
            with self.assertRaisesRegex(installer.EnrollmentError, "no ACL grants"):
                install(DENY)
            subprocess.run(["/bin/chmod", "-N", target], check=True)
            target.unlink()
            target.symlink_to(enrollment)
            with self.assertRaises(OSError):
                install(V1)
            self.assertEqual(enrollment.read_bytes(), b"independent enrollment sentinel")

    @unittest.skipUnless(sys.platform == "darwin", "requires the macOS signature checker")
    def test_exact_bundled_driver_validates_policy_without_system_paths(self):
        if DRIVER is None or os.geteuid() == 0:
            self.skipTest("pass --driver with a trusted signed bundled helper and run as a non-root user")
        with tempfile.TemporaryDirectory() as scratch, installer.ExitStack() as stack:
            parent = Path(scratch)
            parent.chmod(0o755)
            tools = parent / installer.PRODUCT_DIRECTORY / installer.POLICY_TOOL_DIRECTORY
            tools.mkdir(parents=True, mode=0o755)
            driver = tools / installer.POLICY_DRIVER
            shutil.copyfile(DRIVER, driver)
            driver.chmod(0o755)
            parent_fd = installer.open_fd(stack, parent, installer.DIRECTORY_FLAGS)
            owner, acl = os.geteuid(), installer.DarwinAcl()

            def validate(data):
                return installer.validate_policy(data, parent_fd, owner, acl, driver)

            validate(V1)
            validate(V2)
            for invalid in (b"{}", b'{"version":1,"version":1,"allowed_write_environments":[]}',
                            b'{"version":2,"allowed_write_environments":[],"endpoints":[null]}'):
                with self.assertRaisesRegex(installer.EnrollmentError, "driver rejected"):
                    validate(invalid)
            with self.assertRaisesRegex(installer.EnrollmentError, "16 KiB"):
                validate(b"x" * (installer.POLICY_MAX_BYTES + 1))
            driver.chmod(0o775)
            with self.assertRaisesRegex(installer.EnrollmentError, "protected from user writes"):
                validate(V1)
            driver.chmod(0o755)
            driver.unlink()
            driver.symlink_to(DRIVER)
            with self.assertRaises(OSError):
                validate(V1)
            driver.unlink()
            driver.write_bytes(b"#!/bin/sh\nexit 0\n")
            driver.chmod(0o755)
            with self.assertRaisesRegex(installer.EnrollmentError, "signature"):
                validate(V1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--driver", type=Path)
    options, unittest_args = parser.parse_known_args()
    DRIVER = options.driver
    unittest.main(argv=[sys.argv[0], *unittest_args])
