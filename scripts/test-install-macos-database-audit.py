#!/usr/bin/env python3
"""Exercise the macOS audit enrollment installer without system writes."""

import fcntl
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


INSTALLER = Path(__file__).with_name("install-macos-database-audit.py")
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("installer", INSTALLER)
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)


class InstallerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        result = subprocess.run(
            ["/usr/bin/openssl", "req", "-x509", "-nodes", "-newkey", "rsa:2048",
             "-subj", "/CN=Codeyard enrollment fixture", "-days", "1", "-keyout", "/dev/null"],
            capture_output=True, check=True, text=True, timeout=10,
        )
        cls.document = {
            "version": 1, "url": "https://audit.example.test:443",
            "installation": "a1" * 16, "credential": "device-audit", "ca_pem": result.stdout,
        }

    def encoded(self, **changes):
        return json.dumps({**self.document, **changes}).encode()

    def expect_invalid(self, data):
        with self.assertRaises(installer.EnrollmentError):
            installer.enrollment_identity(data)

    def test_input_checks_and_cli_status(self):
        payload = self.encoded()
        result = subprocess.run(
            [sys.executable, "-I", INSTALLER, "--check"], input=payload,
            capture_output=True, check=True, timeout=5,
        )
        self.assertEqual(json.loads(result.stdout), {"version": 1, "status": "valid"})
        self.assertEqual(result.stderr, b"")
        self.assertEqual(installer.enrollment_identity(self.encoded(url="https://AUDIT.example.test./")),
                         installer.enrollment_identity(payload))
        for url in ("http://audit.example.test", "https://user:password@audit.example.test", "https://audit.example.test/path",
                    "https://audit.example.test:0", "https://audit.example.test:65536", "https://audit.example.test?token=private",
                    "https://[::1]", "https://127.0.0.1", "https://0x7f.0x1"):
            with self.subTest(url=url):
                self.expect_invalid(self.encoded(url=url))
        for data in (self.encoded(version=True), self.encoded(installation="A" * 32), self.encoded(credential=""),
                     self.encoded(token="private"), self.encoded(ca_pem="INVALID"), self.encoded(ca_pem=self.document["ca_pem"] * 17),
                     self.encoded(ca_pem=self.document["ca_pem"] + "-----BEGIN PRIVATE KEY-----"),
                     payload[:-1] + b', "version": 1}', b" " * (installer.MAX_BYTES + 1)):
            self.expect_invalid(data)

    @unittest.skipUnless(sys.platform == "darwin", "uses real Darwin ACLs")
    def test_atomic_protected_install_and_scoped_replacement(self):
        with tempfile.TemporaryDirectory() as scratch, installer.ExitStack() as stack:
            root = Path(scratch)
            root.chmod(0o755)
            parent = installer.open_fd(stack, scratch, installer.DIRECTORY_FLAGS)
            acl = installer.DarwinAcl()
            owner = os.geteuid()
            product = root / installer.PRODUCT_DIRECTORY
            target = product / installer.ENROLLMENT

            def install(data, replace=False):
                return installer.install_in_directory(parent, owner, acl, data, installer.enrollment_identity(data), replace)

            payload = self.encoded()
            self.assertEqual(install(payload), "installed")
            self.assertEqual(target.read_bytes(), payload)
            self.assertEqual(target.stat().st_mode & 0o777, 0o644)
            original = target.stat().st_ino
            self.assertEqual(install(payload), "unchanged")
            self.assertEqual(target.stat().st_ino, original)
            changed = self.encoded(credential="rotated", url="https://AUDIT.example.test./")
            with self.assertRaisesRegex(installer.EnrollmentError, "already exists"):
                install(changed)
            for different in (self.encoded(installation="b2" * 16), self.encoded(url="https://other.example.test")):
                with self.assertRaisesRegex(installer.EnrollmentError, "preserve"):
                    install(different, replace=True)
            self.assertEqual(target.read_bytes(), payload)

            with installer.ExitStack() as lock_stack:
                lock = installer.open_fd(lock_stack, product, installer.DIRECTORY_FLAGS)
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                with self.assertRaisesRegex(installer.EnrollmentError, "in progress"):
                    install(changed, replace=True)
            self.assertEqual(install(changed, replace=True), "installed")
            self.assertNotEqual(target.stat().st_ino, original)
            self.assertEqual(target.read_bytes(), changed)
            self.assertEqual(list(product.iterdir()), [target])

            product.chmod(0o775)
            with self.assertRaisesRegex(installer.EnrollmentError, "protected from user writes"):
                install(changed)
            product.chmod(0o755)
            subprocess.run(["/bin/chmod", "+a", "everyone allow add_file", product], check=True)
            with self.assertRaisesRegex(installer.EnrollmentError, "no ACL grants"):
                install(changed)
            subprocess.run(["/bin/chmod", "-N", product], check=True)
            subprocess.run(["/bin/chmod", "+a", "everyone allow read", target], check=True)
            with self.assertRaisesRegex(installer.EnrollmentError, "no ACL grants"):
                install(changed)
            subprocess.run(["/bin/chmod", "-N", target], check=True)
            subprocess.run(["/bin/chmod", "+a", "everyone deny delete", target], check=True)
            self.assertEqual(install(changed), "unchanged")
            subprocess.run(["/bin/chmod", "-N", target], check=True)
            target.chmod(0o666)
            with self.assertRaisesRegex(installer.EnrollmentError, "protected from user writes"):
                install(changed)
            target.unlink()
            backing = root / "original.json"
            backing.write_bytes(changed)
            target.symlink_to(backing)
            with self.assertRaises(OSError):
                install(payload, replace=True)
            self.assertEqual(backing.read_bytes(), changed)

            target.unlink()
            target.write_bytes(b"{")
            with self.assertRaisesRegex(installer.EnrollmentError, "valid UTF-8 enrollment JSON"):
                install(payload, replace=True)
            self.assertEqual(target.read_bytes(), b"{")
            target.unlink()
            product.rmdir()
            product.symlink_to(root, target_is_directory=True)
            with self.assertRaises(OSError):
                install(payload)
            self.assertFalse((root / installer.ENROLLMENT).exists())


if __name__ == "__main__":
    unittest.main()
