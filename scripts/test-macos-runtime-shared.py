#!/usr/bin/env python3
"""Check engine ownership, concurrent OCI jobs and shared-guest isolation on macOS."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import io
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tarfile
import tempfile
import time
from urllib.parse import urlsplit

from test_runtime_kubernetes import check_cluster

parser = argparse.ArgumentParser()
parser.add_argument("app", type=Path)
parser.add_argument("--idle", action="store_true", help="verify the guest retires after a minute without jobs")
parser.add_argument("--editors", action="store_true", help="also open and close two isolated editor instances")
parser.add_argument("--kubernetes", action="store_true", help="start a dedicated k3s VM and run a pod")
args = parser.parse_args()
helpers = args.app.resolve() / "Contents/MacOS"
docker = shutil.which("docker") or "/Applications/Docker.app/Contents/Resources/bin/docker"

with tempfile.TemporaryDirectory(prefix="cy-shared-test-", dir="/tmp") as tmp:
    root = Path(tmp)
    store = root / "runtime"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), DOCKER_CONFIG=tmp)
    client = [docker, "--host", "unix://" + str(store / "docker.sock")]
    flags = ["run", "--rm", "--network", "none", "--label", "io.codeyard.runtime=shared"]

    def run(cmd):
        return subprocess.check_output(cmd, env=env, timeout=30, text=True).strip()

    editors = []
    foreground = None
    try:
        with ThreadPoolExecutor(max_workers=5) as pool:
            list(pool.map(lambda _: run([helpers / "codeyard-runtime-engine", "start"]), range(5)))
        assert (store / "engine.log").read_text().count("listening on") == 1
        assert "another Codeyard Runtime" not in (store / "engine.log").read_text()
        socket_stat = (store / "docker.sock").stat()
        assert run(client + flags + ["--memory", "64m", "alpine", "cat", "/sys/fs/cgroup/memory.max"]) == str(64 << 20)
        oom = run(client + ["create", "--memory", "12m", "alpine", "tail", "/dev/zero"])
        run(client + ["start", oom])
        assert run(client + ["wait", oom]) == "137"
        state = json.loads(run(client + ["inspect", oom]))[0]["State"]
        assert state["OOMKilled"], state
        run(client + ["rm", oom])
        name = "owner-check"
        run(client + flags + ["--detach", "--name", name, "alpine", "sh", "-c",
                              "trap 'exit 42' TERM; echo owner >/private-marker; echo READY; while :; do sleep .2; done"])
        limit = time.monotonic() + 12
        while "READY" not in run(client + ["logs", name]):
            time.sleep(.1)
            if time.monotonic() > limit:
                raise AssertionError("owner not present")
        processes = run(client + ["top", name])
        assert "sleep" in processes or "sh" in processes
        run(client + ["pause", name])
        assert run(client + ["inspect", "--format", "{{.State.Paused}}", name]) == "true"
        run(client + ["unpause", name])
        run(client + ["update", "--memory", "64m", name])
        assert run(client + ["exec", name, "cat", "/sys/fs/cgroup/memory.max"]) == str(64 << 20)
        run(client + ["exec", name, "sh", "-c", "mkdir /changes; echo new >/changes/file; rm /etc/alpine-release; echo changed >/etc/issue"])
        changes = run(client + ["diff", name]).splitlines()
        assert {"A /changes/file", "D /etc/alpine-release", "C /etc/issue"} <= set(changes), changes
        archive = subprocess.check_output(client + ["export", name], env=env, timeout=30)
        with tarfile.open(fileobj=io.BytesIO(archive)) as exported:
            assert exported.extractfile("changes/file").read() == b"new\n"
            assert "etc/alpine-release" not in exported.getnames()
        payload = root / "payload"
        payload.write_bytes(os.urandom(512 * 1024))
        run(client + ["cp", payload, f"{name}:/changes/copied"])
        run(client + ["cp", f"{name}:/changes/copied", root / "roundtrip"])
        assert (root / "roundtrip").read_bytes() == payload.read_bytes()
        run(client + ["commit", name, "snapshot:tested"])
        assert run(client + ["inspect", "--format", "{{.State.Paused}}", name]) == "false"
        assert run(client + flags + ["snapshot:tested", "cat", "/changes/file"]) == "new"
        run(client + ["save", "-o", root / "snapshot.tar", "snapshot:tested"])
        run(client + ["rmi", "snapshot:tested"])
        run(client + ["load", "-i", root / "snapshot.tar"])
        assert run(client + flags + ["snapshot:tested", "cat", "/changes/file"]) == "new"
        # A peer prints its namespace IDs; verify another simultaneous job gets its own.
        ns = 'for n in pid mnt net; do readlink "/proc/self/ns/$n"; done'
        script = 'echo secret >/secret-marker; cat /proc/sys/kernel/random/boot_id; ' + ns + '; echo READY; sleep 4'
        with subprocess.Popen(client + flags + ["alpine", "sh", "-c", script], env=env,
                              text=True, stdout=subprocess.PIPE) as first:
            boot = first.stdout.readline().strip()
            owner_ns = [first.stdout.readline().strip() for _ in range(3)]
            assert first.stdout.readline().strip() == "READY"
            assert boot and run(client + flags + ["alpine", "cat", "/proc/sys/kernel/random/boot_id"]) == boot
            second = run(client + flags + ["alpine", "sh", "-c",
                         'test ! -e /secret-marker && test ! -e /private-marker && '
                         'test ! -e /proc/1/root/secret-marker && '
                         'test "$(ls /sys/class/net)" = lo && ' + ns]).splitlines()
            assert len(second) == 3 and all(a and a != b for a, b in zip(owner_ns, second)), (owner_ns, second)
            assert first.wait(timeout=15) == 0
        if args.editors:
            config = root / "config"
            config.mkdir()
            (config / "settings.jsonc").write_text(json.dumps({"modules.containers.enabled": True, "ui.language": "en",
                "update.check": "manual", "security.workspaceTrust.startupPrompt": "never"}))
            foreground = subprocess.Popen([helpers / "codeyard-runtime", "run", "--name", "visible-job",
                                           "alpine", "sleep", "45"], env=env)
            for i in range(2):
                project = root / f"project-{i}"
                project.mkdir()
                editor_env = dict(env, CODEYARD_CONFIG_DIR=str(config), CODEYARD_STATE_DIR=str(root / f"state-{i}"))
                editors.append(subprocess.Popen([helpers / "codeyard", project, "--no-extensions", "--do",
                                                 "View: Containers;ax-check:Stop visible-job;ax-done"], env=editor_env,
                                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True))
            for editor in editors:
                output, _ = editor.communicate(timeout=25)
                assert "Developer accessibility steps verified." in output, output
                assert run(client + ["inspect", "--format", "{{.State.Running}}", name]) == "true"
            run(client + ["stop", "visible-job"])
            foreground.wait(timeout=15)
        assert (store / "docker.sock").stat().st_ino == socket_stat.st_ino
        with subprocess.Popen(client + ["wait", name], env=env, text=True, stdout=subprocess.PIPE) as waiter:
            time.sleep(.2)
            run(client + ["stop", name])
            result, _ = waiter.communicate(timeout=12)
            assert result.strip() == "42", result
        assert name not in run(client + ["ps", "-a", "--format", "{{.Names}}"]).splitlines()
        run(client + ["pull", "busybox:1.37"])
        registry_boot = run(client + flags + ["busybox:1.37", "cat", "/proc/sys/kernel/random/boot_id"])
        assert registry_boot == boot, (registry_boot, boot)
        with tempfile.TemporaryDirectory(dir=root) as dirname:
            directory = Path(dirname)
            (directory / "input").write_text("mounted")
            assert run([helpers / "codeyard-runtime", "run", "-v", dirname + ":/mnt:ro",
                                    "alpine", "sh", "-c", "cat /mnt/input; ! touch /mnt/rejected 2>/dev/null"]) == "mounted"
            assert not (directory / "rejected").exists()
        # Two projects can reuse service names and IP addresses independently.
        servers = {}
        for project in ["net-a", "net-b"]:
            run(client + ["network", "create", project])
            servers[project] = run(client + ["run", "-d", "--network", project, "--network-alias", "site", "busybox:1.37",
                          "sh", "-c", 'echo "$0" >/tmp/index.html; exec httpd -f -p 8080 -h /tmp', project])
        for project in ["net-a", "net-b"]:
            assert run(client + ["run", "--rm", "--network", project, "alpine", "wget", "-qO-", "-T", "5",
                                 "http://site:8080"]) == project
        for identifier in servers.values():
            run(client + ["rm", "-f", identifier])
        run(client + ["network", "create", "--subnet", "192.168.83.0/27", "--gateway", "192.168.83.29", "custom"])
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        site = run(client + ["run", "-d", "--network", "custom", "--ip", "192.168.83.22", "-p", f"{port}:8080",
                             "busybox:1.37", "sh", "-c", "echo tls-tested >/tmp/index.html; exec httpd -f -p 8080 -h /tmp"])
        routes = run(client + ["exec", site, "ip", "route"])
        assert "192.168.83.0/27" in routes and "192.168.83.29" in routes
        info = json.loads(run(["curl", "-fsS", "--unix-socket", store / "docker.sock", "-X", "POST",
                               f"http://localhost/containers/{site}/codeyard-https?port={port}"]))
        url = urlsplit(info["URL"])
        assert run(["curl", "-fsS", "--noproxy", "*", "--cacert", info["CA"], "--resolve",
                    f"{url.hostname}:{url.port}:127.0.0.1", info["URL"]]) == "tls-tested"
        run(client + ["rm", "-f", site])
        with socket.socket() as sock:
            assert sock.connect_ex(("127.0.0.1", url.port)) != 0
        with socket.socket(type=socket.SOCK_DGRAM) as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        echo = run(client + ["run", "-d", "-p", f"{port}:5353/udp", "busybox:1.37", "udpsvd", "-E", "0.0.0.0", "5353", "cat"])
        run(client + ["exec", echo, "true"])
        with socket.socket(type=socket.SOCK_DGRAM) as first, socket.socket(type=socket.SOCK_DGRAM) as second:
            for peer, packet in [(first, b"first\0packet"), (second, b"second"), (first, b"again")]:
                peer.settimeout(5)
                peer.sendto(packet, ("127.0.0.1", port))
                assert peer.recv(1024) == packet
        run(client + ["rm", "-f", echo])
        machine = [helpers / "codeyard-runtime", "machine"]
        run(machine + ["create", "test"])
        run(machine + ["exec", "test", "sh", "-c", "echo machine >/persistent"])
        run(machine + ["stop", "test"])
        run(machine + ["start", "test"])
        assert run(machine + ["exec", "test", "cat", "/persistent"]) == "machine"
        run(machine + ["delete", "test"])
        custom = run(client + flags + ["-e", "FIRST=custom value", "--workdir", "/tmp", "--entrypoint", "sh",
                                       "alpine", "-c", 'printf "%s:%s" "$PWD" "$FIRST"'])
        assert custom == "/tmp:custom value", custom
        repeat = run(client + flags + ["alpine", "echo", "still-available"])
        assert repeat == "still-available", repeat
        cli = [helpers / "codeyard-runtime", "run", "--shared"]
        run(cli + ["-v", "persist:/data", "alpine", "sh", "-c", "echo saved >/data/marker"])
        expected = run(cli + ["-v", "persist:/data:ro", "alpine", "sh", "-c", "cat /data/marker; ! touch /data/probe 2>/dev/null"])
        assert expected == "saved", expected
        # A dedicated guest reads the same ext4 filesystem after the shared mount is released.
        assert run([helpers / "codeyard-runtime", "run", "--dedicated", "-v", "persist:/data:ro", "alpine", "cat", "/data/marker"]) == "saved"
        checked = subprocess.run(cli + ["alpine", "sh", "-c", "echo ok; echo err >&2; exit 23"],
                                 env=env, capture_output=True, timeout=15)
        assert (checked.returncode, checked.stdout, checked.stderr) == (23, b"ok\n", b"err\n"), checked
        identifier = run(cli + ["-d", "alpine", "sleep", "30"])
        assert run(client + ["inspect", "--format", "{{.State.Running}}", identifier]) == "true"
        run(client + ["kill", identifier])
        if args.kubernetes:
            check_cluster(helpers / "codeyard-runtime", env)
        if args.idle:
            time.sleep(63)
            assert run(cli + ["alpine", "cat", "/proc/sys/kernel/random/boot_id"]) != boot
            assert (store / "docker.sock").stat().st_ino == socket_stat.st_ino
        print("Shared engine, independent namespaces, root filesystems, offline network and lifecycle passed")
    finally:
        for editor in [*editors, *([foreground] if foreground else [])]:
            if editor.poll() is None:
                editor.terminate()
                editor.wait(timeout=15)
        subprocess.run([helpers / "codeyard-runtime", "shutdown"], env=env, timeout=25, check=True)
