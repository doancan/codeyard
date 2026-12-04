#!/usr/bin/env python3
"""Verify the CLI and TLS routing against real HTTP services."""
import hashlib
import json
import os
from pathlib import Path
import socket
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.parse


def verify(bundle, store, test_user_trust=False):
    cli = str(bundle / "codeyard-runtime")
    engine = str(bundle / "codeyard-runtime-engine")
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args, check=True):
        result = subprocess.run(args, env=env, capture_output=True, text=True)
        if check and result.returncode:
            print(result.stderr, file=sys.stderr)
            result.check_returncode()
        return result

    def request(endpoint):
        url = urllib.parse.urlsplit(endpoint["URL"])
        return run("curl", "--silent", "--show-error", "--fail", "--noproxy", "*",
                   "--connect-timeout", "2", "--max-time", "4", "--cacert", endpoint["CA"],
                   "--resolve", f"{url.hostname}:{url.port}:127.0.0.1", endpoint["URL"], check=False)

    def expect(endpoint, hostname, body):
        assert urllib.parse.urlsplit(endpoint["URL"]).hostname == hostname
        deadline = time.monotonic() + 30
        while True:
            reply = request(endpoint)
            if reply.returncode == 0:
                assert reply.stdout.strip() == body, reply.stdout
                return
            if time.monotonic() >= deadline:
                raise RuntimeError(reply.stderr)
            time.sleep(0.1)

    with socket.socket() as a, socket.socket() as b:
        a.bind(("127.0.0.1", 0))
        b.bind(("127.0.0.1", 0))
        port, second = str(a.getsockname()[1]), str(b.getsockname()[1])

    run(engine, "start")
    try:
        run("docker", "run", "-d", "--name", "web", "--label", "io.codeyard.runtime=shared",
            "-p", f"{port}:8080", "busybox:1.37", "sh", "-ec",
            "echo web >/tmp/index.html; exec httpd -f -p 8080 -h /tmp")
        ep = json.loads(run(cli, "https", "--json", "web").stdout)
        expect(ep, "web.localhost", "web")
        if test_user_trust:
            url = urllib.parse.urlsplit(ep["URL"])
            probe = ["/usr/bin/curl", "-q", "--noproxy", "*", "--silent", "--show-error",
                     "--fail", "--max-time", "5", "--resolve",
                     f"{url.hostname}:{url.port}:127.0.0.1", ep["URL"]]
            assert run(*probe, check=False).returncode == 60
            keychain = run("/usr/bin/security", "default-keychain", "-d", "user").stdout.strip().strip('"')
            der = ssl.PEM_cert_to_DER_cert(Path(ep["CA"]).read_text())
            fingerprint = hashlib.sha256(der).hexdigest()
            print(f"Temporary CA SHA-256 {fingerprint}", flush=True)
            def in_keychain():
                records = run("/usr/bin/security", "find-certificate", "-a", "-Z", keychain)
                return f"sha-256 hash: {fingerprint}" in records.stdout.lower()

            assert not in_keychain()
            try:
                run(cli, "domains", "trust")
                try:
                    assert run(*probe).stdout.strip() == "web"
                finally:
                    run(cli, "domains", "untrust")
                assert run(*probe, check=False).returncode == 60
            finally:
                if in_keychain():
                    run("/usr/bin/security", "delete-certificate", "-t", "-Z", fingerprint, keychain)
                assert not in_keychain()
            print("macOS user trust accepted the actual service and removal restored TLS rejection")
        assert run(cli, "https", "web", port).stdout.strip() == ep["URL"]
        run("docker", "rename", "web", "renamed")
        assert request(ep).returncode != 0
        ep["URL"] = ep["URL"].replace("web.localhost", "renamed.localhost")
        expect(ep, "renamed.localhost", "web")
        assert run(cli, "https", "renamed").stdout.strip() == ep["URL"]
        run("docker", "rm", "-f", "renamed")
        assert request(ep).returncode != 0

        run("docker", "run", "-d", "--name", "app", "--label", "io.codeyard.runtime=shared",
            "--label", "com.docker.compose.project=demo", "--label", "com.docker.compose.service=api",
            "-p", f"{port}:8080", "-p", f"{second}:8081", "busybox:1.37", "sh", "-ec",
            "mkdir /tmp/a /tmp/b; echo one >/tmp/a/index.html; echo two >/tmp/b/index.html; "
            "httpd -p 8080 -h /tmp/a; exec httpd -f -p 8081 -h /tmp/b")
        failed = run(cli, "https", "app", check=False)
        assert failed.returncode and port in failed.stderr and second in failed.stderr, failed
        ep = json.loads(run(cli, "https", "--json", "app", port).stdout)
        expect(ep, "api.demo.localhost", "one")
        expect(json.loads(run(cli, "https", "--json", "app", second).stdout), "api.demo.localhost", "two")
        run("docker", "rename", "app", "app-renamed")
        assert run(cli, "https", "app-renamed", port).stdout.strip() == ep["URL"]
        run("docker", "rm", "-f", "app-renamed")
        invalid = run("docker", "create", "--label", "io.codeyard.https.name=bad..label",
                      "alpine", "true", check=False)
        assert invalid.returncode and "relative DNS name" in invalid.stderr, invalid
        run("docker", "run", "-d", "--name", "custom", "--label", "io.codeyard.runtime=shared",
            "--label", "io.codeyard.https.name=API.Dev", "--label", "com.docker.compose.project=demo",
            "--label", "com.docker.compose.service=api", "-p", "8080", "busybox:1.37",
            "sh", "-ec", "echo custom >/tmp/index.html; exec httpd -f -p 8080 -h /tmp")
        custom = json.loads(run(cli, "https", "--json", "custom").stdout)
        expect(custom, "api.dev.localhost", "custom")
        run("docker", "rename", "custom", "custom-renamed")
        expect(custom, "api.dev.localhost", "custom")
        run("docker", "restart", "-t", "0", "custom-renamed")
        expect(custom, "api.dev.localhost", "custom")
        run("docker", "rm", "-f", "custom-renamed")
        print("Custom HTTPS hostname, Compose precedence and bookmarked URL after rename/restart verified")
        print("HTTPS certificate, single and multiple TCP ports, rename and removal verified")
    finally:
        run(engine, "shutdown")


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--test-macos-user-trust", action="store_true",
                        help="change TLS trust for a temporary CA in the current macOS user keychain")
    args = parser.parse_args()
    if args.test_macos_user_trust and sys.platform != "darwin":
        parser.error("--test-macos-user-trust requires macOS")
    with tempfile.TemporaryDirectory() as work:
        verify(args.bundle.resolve(), Path(work) / "store", args.test_macos_user_trust)
