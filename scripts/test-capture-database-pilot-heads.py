#!/usr/bin/env python3
"""Exercise the pilot probe using only disposable loopback TLS."""

import copy
import http.server
import io
import json
from pathlib import Path
import runpy
import shutil
import ssl
import subprocess
import sys
import tempfile
import threading
import unittest


SCRIPT = Path(__file__).with_name("capture-database-pilot-heads.py")
PROBE = runpy.run_path(str(SCRIPT))
ACTIVE = "1" * 32
REVOKED = "2" * 32
ACTIVE_TOKEN, OLD_TOKEN, NEW_TOKEN = "a" * 64, "b" * 64, "c" * 64
CREDENTIALS = dict(version=1, active=dict(installation=ACTIVE, token=ACTIVE_TOKEN),
                   revoked=dict(installation=REVOKED, tokens=[OLD_TOKEN, NEW_TOKEN]))
HEAD = dict(version=1, installation=ACTIVE, sequence=8, digest="e" * 64)


class ProbeInputTests(unittest.TestCase):
    def test_accepts_only_minimal_https_origins(self):
        parse = PROBE["https_origin"]
        self.assertEqual(parse("https://Audit.example:8443/"), ("Audit.example", 8443))
        self.assertEqual(parse("https://127.0.0.1"), ("127.0.0.1", 443))
        self.assertEqual(parse("https://[::1]:8443"), ("::1", 8443))
        for origin in ("http://localhost", "https://user:token@localhost", "https://localhost/v1",
                       "https://localhost?", "https://localhost#", "https://localhost//", " https://localhost",
                       "https://local\nhost", "https://0x7f.1.", "https://127.1", "https://127.000.0.1",
                       "https://localhost:0", "https://localhost:65536", "https://[::1%25eth0]", "https://foo_bar"):
            with self.subTest(origin=origin), self.assertRaises(PROBE["ProbeError"]):
                parse(origin)

    def test_rejects_invalid_or_repeated_installations_and_tokens(self):
        variants = []
        for key, value in (("revoked", None), ("version", True), ("secret", ACTIVE_TOKEN)):
            variants.append(dict(CREDENTIALS, **{key: value}))
        for value in ([], [OLD_TOKEN] * 2, [ACTIVE_TOKEN], [OLD_TOKEN, NEW_TOKEN, "f" * 64], [OLD_TOKEN.upper()], [0]):
            variants.append(dict(CREDENTIALS, revoked=dict(installation=REVOKED, tokens=value)))
        variants.append(dict(CREDENTIALS, revoked=dict(installation=ACTIVE, tokens=[OLD_TOKEN])))
        raw_cases = [json.dumps(candidate).encode() for candidate in variants]
        raw_cases += [b'{"version":1,"version":1}', b"\xff", b"", b" " * (PROBE["MAX_CREDENTIAL_BYTES"] + 1)]
        for index, candidate in enumerate(raw_cases):
            with self.subTest(index=index), self.assertRaisesRegex(PROBE["ProbeError"], "^Invalid private pilot credential document"):
                PROBE["read_credentials"](io.BytesIO(candidate))


def create_certificates(root):
    config = root / "openssl.cnf"
    config.write_text("""[req]
distinguished_name = subject
[subject]
[ca]
basicConstraints = critical,CA:TRUE
keyUsage = critical,keyCertSign,cRLSign
[server]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature,keyEncipherment
extendedKeyUsage = serverAuth
subjectAltName = IP:127.0.0.1
""", encoding="ascii")

    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=root, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=20)

    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem",
            "-days", "1", "-subj", "/CN=Codeyard Probe Test CA", "-config", str(config), "-extensions", "ca")
    openssl("req", "-newkey", "rsa:2048", "-nodes", "-keyout", "server.key", "-out", "server.csr",
            "-subj", "/CN=Codeyard Probe Test Server", "-config", str(config))
    openssl("x509", "-req", "-in", "server.csr", "-out", "server.pem", "-CA", "ca.pem", "-CAkey", "ca.key",
            "-CAcreateserial", "-days", "1", "-extfile", str(config), "-extensions", "server")


class ReceiverHandler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.observations.append((self.command, self.path, self.headers["X-Codeyard-Installation"], self.headers["Authorization"]))
        bearer = self.headers["Authorization"] or ""
        status, headers, body = self.server.responses.get(bearer, (404, {}, b""))
        self.send_response(status)
        for key, value in headers.items():
            self.send_header(key, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_args):
        pass


@unittest.skipUnless(shutil.which("openssl"), "requires the local openssl executable for the disposable TLS fixture")
class ProbeLoopbackTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = tempfile.TemporaryDirectory(prefix="codeyard-pilot-probe-")
        cls.addClassCleanup(directory.cleanup)
        root = Path(directory.name)
        create_certificates(root)
        cls.ca = root / "ca.pem"
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(root / "server.pem", root / "server.key")
        receiver = http.server.HTTPServer(("127.0.0.1", 0), ReceiverHandler)
        cls.addClassCleanup(receiver.server_close)
        receiver.socket = context.wrap_socket(receiver.socket, server_side=True)
        worker = threading.Thread(target=receiver.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True)
        worker.start()
        cls.addClassCleanup(worker.join, 2)
        cls.addClassCleanup(receiver.shutdown)
        cls.receiver = receiver
        cls.origin = f"https://127.0.0.1:{receiver.server_port}"

    def setUp(self):
        self.receiver.observations = []
        self.receiver.responses = {
            "Bearer " + ACTIVE_TOKEN: (200, {"Content-Type": "application/json"}, json.dumps(HEAD).encode()),
            "Bearer " + OLD_TOKEN: (401, {}, b"unused private response"),
            "Bearer " + NEW_TOKEN: (401, {}, b"unused private response"),
        }

    def invoke(self, phase="live", *, origin=None, trust=True, credentials=CREDENTIALS):
        args = [sys.executable, "-I", "-B", str(SCRIPT), "--phase", phase, "--origin", origin or self.origin]
        if trust:
            args.extend(("--ca-file", str(self.ca)))
        return subprocess.run(args, input=json.dumps(credentials).encode(), capture_output=True, timeout=10)

    def assert_redacted(self, result):
        output = result.stdout + result.stderr
        for sensitive in (self.origin, ACTIVE_TOKEN, OLD_TOKEN, NEW_TOKEN, "unused private response"):
            self.assertNotIn(sensitive.encode(), output)

    def test_each_phase_authenticates_every_expected_token_and_writes_only_the_receipt(self):
        for phase in PROBE["PHASES"]:
            with self.subTest(phase=phase):
                self.receiver.observations = []
                credentials = copy.deepcopy(CREDENTIALS)
                if phase == "live":
                    credentials["revoked"]["tokens"].pop()
                result = self.invoke(phase, credentials=credentials)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stderr, b"")
                tokens = credentials["revoked"]["tokens"]
                self.assertEqual(json.loads(result.stdout), dict(version=1, phase=phase, active_head=HEAD,
                                 revoked_installation=REVOKED, revoked_statuses=[401] * len(tokens)))
                self.assertEqual(self.receiver.observations, [("GET", "/v1/audit/head", ACTIVE, "Bearer " + ACTIVE_TOKEN),
                                 *(("GET", "/v1/audit/head", REVOKED, "Bearer " + token) for token in tokens)])
                self.assert_redacted(result)

    def test_refuses_untrusted_and_wrong_name_tls_before_sending_credentials(self):
        for kwargs in (dict(trust=False), dict(origin=self.origin.replace("127.0.0.1", "localhost"))):
            result = self.invoke(**kwargs)
            self.assertEqual(result.returncode, 1)
            self.assertEqual(result.stdout, b"")
            self.assertEqual(self.receiver.observations, [])
            self.assert_redacted(result)

    def test_redirects_and_unexpected_revocation_status_fail_without_further_requests(self):
        self.receiver.responses["Bearer " + ACTIVE_TOKEN] = (302, {"Location": self.origin + "/trap"}, b"")
        failed = self.invoke()
        self.assertEqual(failed.returncode, 1)
        self.assertEqual(failed.stdout, b"")
        self.assertEqual(len(self.receiver.observations), 1)
        self.assert_redacted(failed)
        self.setUp()
        for status in (200, 302, 403, 500):
            with self.subTest(status=status):
                self.receiver.observations = []
                self.receiver.responses["Bearer " + OLD_TOKEN] = (status, {"Location": self.origin + "/trap"}, b"")
                failed = self.invoke()
                self.assertEqual(failed.returncode, 1)
                self.assertEqual(failed.stdout, b"")
                self.assertEqual(len(self.receiver.observations), 2)
                self.assert_redacted(failed)

    def test_noncanonical_or_oversized_active_head_cannot_become_a_receipt(self):
        bodies = [json.dumps(dict(HEAD, **change)).encode() for change in (
            dict(sequence=True), dict(sequence=0), dict(sequence=1 << 63), dict(installation=REVOKED),
            dict(version=1.0), dict(digest="0" * 64), dict(secret=ACTIVE_TOKEN),
        )]
        bodies.extend((b'{"version":1,"version":1}', b" " * (PROBE["MAX_HEAD_BYTES"] + 1), b"\xff"))
        for index, body in enumerate(bodies):
            with self.subTest(index=index):
                self.receiver.observations = []
                self.receiver.responses["Bearer " + ACTIVE_TOKEN] = (200, {"Content-Type": "application/json"}, body)
                failed = self.invoke()
                self.assertEqual(failed.returncode, 1)
                self.assertEqual(failed.stdout, b"")
                self.assertEqual(len(self.receiver.observations), 1)
                self.assert_redacted(failed)


if __name__ == "__main__":
    unittest.main()
