#!/usr/bin/env python3
"""Exercise the bounded MariaDB downloader against a disposable loopback HTTP server."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
from threading import Thread
import time
import unittest


FIXTURE = Path(__file__).resolve().with_name("test-windows-mysql-recovery-tools.ps1")
PAYLOAD = b"12345678"
POWERSHELL = """
. $env:CODEYARD_TEST_MARIADB_DOWNLOADER
$output = [IO.MemoryStream]::new()
try {
    $failure = $null
    try {
        Copy-WindowsMariaDbRecoveryDownload $env:CODEYARD_TEST_MARIADB_URL $output 8 ([timespan]::FromSeconds(2))
    } catch {
        $failure = $_.Exception.Message
        for ($cause = $_.Exception; $null -ne $cause; $cause = $cause.InnerException) {
            if ($cause -is [OperationCanceledException]) { $failure = 'deadline'; break }
        }
    }
    @{ failure = $failure; body = [Text.Encoding]::ASCII.GetString($output.ToArray()) } | ConvertTo-Json -Compress
} finally { $output.Dispose() }
"""


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_args):
        pass

    def do_GET(self):
        status, headers, body = self.server.responses[self.path]
        self.server.paths.append(self.path)
        self.send_response(status)
        self.send_header("Connection", "close")
        for name, value in headers.items():
            self.send_header(name, str(value))
        self.end_headers()
        try:
            self.wfile.write(body)
            if self.path == "/stall":
                time.sleep(4)
        except (BrokenPipeError, ConnectionResetError):
            pass


class DownloadTest(unittest.TestCase):
    def test_pinned_length_status_redirect_and_body_deadline(self):
        # Use chunk framing for the oversize response so no Content-Length check can reject it early.
        oversized = b"8\r\n" + PAYLOAD + b"\r\n1\r\nx\r\n0\r\n\r\n"
        cases = {
            "/exact": (200, {"Content-Length": 8}, PAYLOAD, None, "12345678"),
            "/unannounced": (200, {}, PAYLOAD, None, "12345678"),
            "/wrong-length": (200, {"Content-Length": 9}, PAYLOAD + b"x", "did not match the pinned length", ""),
            "/short": (200, {}, PAYLOAD[:-1], "ended before the pinned length", "1234567"),
            "/oversized": (200, {"Transfer-Encoding": "chunked"}, oversized, "exceeded the pinned length", "12345678"),
            "/partial": (206, {"Content-Length": 8}, PAYLOAD, "did not return HTTP 200", ""),
            "/redirect": (302, {"Location": "/exact", "Content-Length": 0}, b"", "did not return HTTP 200", ""),
            "/stall": (200, {}, PAYLOAD, "deadline", "12345678"),
        }
        with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            server.responses = {path: case[:3] for path, case in cases.items()}
            server.paths = []
            thread = Thread(target=server.serve_forever)
            thread.start()
            try:
                for path, (*_, expected_error, expected_body) in cases.items():
                    with self.subTest(path=path):
                        result = subprocess.run(
                            ["pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-Command", POWERSHELL],
                            env=dict(os.environ, NO_PROXY="127.0.0.1", no_proxy="127.0.0.1",
                                     CODEYARD_TEST_MARIADB_DOWNLOADER=str(FIXTURE),
                                     CODEYARD_TEST_MARIADB_URL=f"http://127.0.0.1:{server.server_port}{path}"),
                            capture_output=True, text=True, timeout=12, check=True,
                        )
                        self.assertEqual(result.stderr, "")
                        outcome = json.loads(result.stdout)
                        self.assertEqual(outcome["body"], expected_body)
                        if expected_error is None:
                            self.assertIsNone(outcome["failure"])
                        else:
                            self.assertIn(expected_error, outcome["failure"])
                self.assertEqual(server.paths, list(cases))
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    unittest.main()
