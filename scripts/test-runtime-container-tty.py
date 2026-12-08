#!/usr/bin/env python3
"""Exercise docker run -it, SIGWINCH and Docker logs with an actual host PTY."""
import argparse
import errno
import fcntl
import os
from pathlib import Path
import select
import signal
import struct
import subprocess
import tempfile
import termios
import time
import uuid


def winsize(fd, rows, columns):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))


def check(cli, env, backend, image):
    name = f"cy-tty-{uuid.uuid4().hex[:12]}"
    workload = """
set -eu
test -t 0 && test -t 1 && test -t 2 && test -c /dev/tty || exit 62
stty -echo
printf 'initial='; stty size
read -r value </dev/tty
printf 'reply=%s\\n' "$value" >&2
while [ "$(stty size)" != '41 109' ]; do sleep .1; done
echo resized
exit 37
"""
    docker = [str(cli)]
    cmd = docker + ["run", "-it", "--name", name, "--network", "none"]
    if backend:
        cmd += ["--label", f"io.codeyard.runtime={backend}"]
    master, slave = os.openpty()
    output = bytearray()

    def expect(marker, notify=None):
        deadline = time.monotonic() + 90
        while marker not in output:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError(f"waiting for {marker!r}: {bytes(output[-800:])!r}")
            if notify is not None:
                notify()
            if not select.select([master], [], [], min(0.25, remaining) if notify else remaining)[0]:
                continue
            try:
                data = os.read(master, 16384)
            except OSError as err:
                if err.errno != errno.EIO:
                    raise
                data = b""
            if not data:
                raise RuntimeError(f"terminal closed before {marker!r}: {bytes(output[-800:])!r}")
            output.extend(data)

    try:
        winsize(slave, 27, 91)
        with subprocess.Popen(cmd + [image, "sh", "-c", workload], stdin=slave, stdout=slave, stderr=slave,
                              env=env) as child:
            os.close(slave)
            slave = -1
            try:
                expect(b"initial=27 91\r\n")
                os.write(master, b"hello tty\n")
                expect(b"reply=hello tty\r\n")
                winsize(master, 41, 109)
                expect(b"resized\r\n", lambda: child.send_signal(signal.SIGWINCH))
                assert child.wait(timeout=30) == 37
            finally:
                if child.poll() is None:
                    child.kill()
        expected = b"initial=27 91\r\nreply=hello tty\r\nresized\r\n"
        assert output == expected, output
        for flags, want in [([], expected), (["--tail", "1"], b"resized\r\n")]:
            result = subprocess.run(docker + ["logs", *flags, name], env=env, check=True, capture_output=True)
            assert result.stdout == want and not result.stderr, result
        subprocess.run(docker + ["rm", name], env=env, check=True, stdout=subprocess.DEVNULL)
        cmd[cmd.index("-it")] = "-dt"
        workload = "trap 'echo graceful; exit 23' TERM; echo ready; while :; do sleep .1; done"
        subprocess.run(cmd + [image, "sh", "-c", workload], env=env, check=True, stdout=subprocess.DEVNULL)
        deadline = time.monotonic() + 90
        while b"ready" not in subprocess.check_output(docker + ["logs", name], env=env):
            if time.monotonic() > deadline:
                raise TimeoutError("detached terminal did not start")
            time.sleep(.1)
        subprocess.run(docker + ["stop", "-t", "5", name], env=env, check=True, stdout=subprocess.DEVNULL, timeout=30)
        assert subprocess.check_output(docker + ["wait", name], env=env).strip() == b"23"
        assert subprocess.check_output(docker + ["logs", name], env=env) == b"ready\r\ngraceful\r\n"
        print(f"{backend or 'reference'}: controlling terminal, resize, merged output, logs and exit 37 verified")
    finally:
        if slave != -1:
            os.close(slave)
        os.close(master)
        subprocess.run(docker + ["rm", "-f", name], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--bundle", type=Path)
    group.add_argument("--reference-docker", type=Path)
    parser.add_argument("--image", default="alpine")
    parser.add_argument("--backend", choices=["dedicated", "shared", "native"], action="append")
    args = parser.parse_args()
    if args.reference_docker:
        check(args.reference_docker, os.environ, None, args.image)
        return
    bundle = args.bundle.resolve()
    with tempfile.TemporaryDirectory(prefix="cy-tty-", dir="/tmp") as root:
        env = dict(os.environ, CODEYARD_RUNTIME_STORE=root, DOCKER_HOST=f"unix://{root}/docker.sock",
                   DOCKER_CONFIG=f"{root}/docker")
        for key in ("DOCKER_CONTEXT", "DOCKER_TLS", "DOCKER_TLS_VERIFY", "DOCKER_CERT_PATH"):
            env.pop(key, None)
        subprocess.run([bundle / "codeyard-runtime", "start"], env=env, check=True)
        try:
            for backend in args.backend or ["dedicated", "shared"]:
                check(bundle / "docker", env, backend, args.image)
        finally:
            subprocess.run([bundle / "codeyard-runtime", "shutdown"], env=env, check=True)


if __name__ == "__main__":
    main()
