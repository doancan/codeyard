#!/usr/bin/env python3
"""Verify Docker legacy link aliases on the default bridge of both VM modes."""
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
import time

engine = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory() as store:
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=store, DOCKER_HOST=f"unix://{store}/docker.sock")
    env.pop("DOCKER_CONTEXT", None)

    def run(*args):
        return subprocess.check_output(args, env=env, timeout=120, text=True).strip()

    def hosts(name):
        return run("docker", "exec", name, "cat", "/etc/hosts").split()

    try:
        run(engine, "start")
        for mode, source_mode in [("shared", "dedicated"), ("dedicated", "shared")]:
            token = secrets.token_hex(16)
            source = run("docker", "run", "-d", "--label", "io.codeyard.runtime="+source_mode,
                         "--name", "origin", "busybox:1.37", "sh", "-ec",
                         'echo "$1" >/tmp/index.html; exec httpd -f -p 8080 -h /tmp', "sh", token)
            run("docker", "run", "-d", "--label", "io.codeyard.runtime="+mode, "--name", "client",
                "--link", "origin:friend", "--link", "origin", "alpine", "sleep", "240")
            for alias in ["friend", "origin"]:
                assert run("docker", "exec", "client", "wget", "-T", "4", "-qO-",
                           f"http://{alias}:8080") == token
            run("docker", "rename", "origin", "renamed")
            assert json.loads(run("docker", "inspect", "-f", "{{json .HostConfig.Links}}", "client")) == [
                "/renamed:/client/friend", "/renamed:/client/origin"]
            deadline = time.monotonic() + 15
            while "renamed" not in hosts("client"):
                if time.monotonic() > deadline:
                    raise AssertionError("renamed link target missing from hosts")
                time.sleep(.2)
            assert "client" not in hosts("renamed")
            run("docker", "rm", "--link", "client/friend")
            assert json.loads(run("docker", "inspect", "-f", "{{json .HostConfig.Links}}", "client")) == [
                "/renamed:/client/origin"]
            deadline = time.monotonic() + 15
            while "friend" in hosts("client"):
                if time.monotonic() > deadline:
                    raise AssertionError("removed alias still present in hosts")
                time.sleep(.2)
            assert run("docker", "exec", "client", "wget", "-T", "4", "-qO-", "http://origin:8080") == token
            run("docker", "rm", "-f", source)
            assert json.loads(run("docker", "inspect", "-f", "{{json .HostConfig.Links}}", "client")) == [
                "/renamed:/client/origin"]
            run("docker", "stop", "-t", "0", "client")
            invalid = subprocess.run(["docker", "rm", "--link", "client"], env=env, capture_output=True, text=True)
            assert invalid.returncode and "default link name" in invalid.stderr, invalid.stderr
            stopped = subprocess.run(["docker", "start", "client"], env=env, capture_output=True, text=True)
            assert stopped.returncode and "is not running" in stopped.stderr, stopped.stderr
            run("docker", "rm", "-f", "client")
            missing = subprocess.run(["docker", "create", "--link", "absent", "alpine"],
                                     capture_output=True, text=True, env=env, timeout=30)
            assert missing.returncode and 'link target "absent" does not exist' in missing.stderr, missing.stderr
            print(f"{source_mode} source -> {mode} recipient: HTTP by alias and name, rename, "
                  "private hosts and missing source verified", flush=True)
    finally:
        run(engine, "shutdown")
