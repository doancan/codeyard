#!/usr/bin/env python3
"""Exercise a private Linux VM with an emulated FTDI adapter and a TX/RX loop."""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading

engine = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory(dir="/tmp") as directory:
    root = Path(directory)
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(root / "store"),
               DOCKER_HOST=f"unix://{root}/store/docker.sock", CY_SERIAL_TEST=directory)
    env.pop("DOCKER_CONTEXT", None)
    qemu = "qemu-system-aarch64"
    env["CY_SERIAL_QEMU"] = shutil.which(qemu) or sys.exit("missing Linux ARM64 QEMU")
    wrapper = root / qemu
    wrapper.write_text('''#!/bin/sh
echo "$PWD/../usb.sock" >"$CY_SERIAL_TEST/monitor"
exec "$CY_SERIAL_QEMU" "$@" -chardev socket,id=echo,path="$CY_SERIAL_TEST/echo.sock"
''')
    wrapper.chmod(0o755)
    env["PATH"] = directory + ":" + env["PATH"]

    def run(*args):
        return subprocess.check_output(args, env=env, text=True, timeout=100).strip()

    def echo():
        client, _ = server.accept()
        with client:
            while data := client.recv(4096):
                client.sendall(data)

    with socket.socket(socket.AF_UNIX) as server:
        server.bind(str(root / "echo.sock"))
        server.listen()
        threading.Thread(target=echo, daemon=True).start()
        run(engine, "start")
        try:
            owner = run("docker", "create", "--network", "none", "--read-only", "--label",
                        "io.codeyard.runtime=dedicated", "alpine", "sleep", "180")
            run("docker", "start", owner)
            run("docker", "exec", owner, "true")
            peer = run("docker", "run", "-d", "--network", "container:" + owner, "alpine", "sleep", "180")
            with socket.socket(socket.AF_UNIX) as monitor:
                monitor.settimeout(10)
                monitor.connect((root / "monitor").read_text().strip())
                stream = monitor.makefile("rb")
                assert "QMP" in json.loads(stream.readline())

                def command(name, **arguments):
                    monitor.sendall(json.dumps(dict(execute=name, arguments=arguments)).encode() + b"\n")
                    while True:
                        response = json.loads(stream.readline())
                        if "error" in response:
                            raise RuntimeError(response)
                        if "return" in response:
                            return

                command("qmp_capabilities")
                for _ in range(2):
                    command("device_add", driver="usb-serial", bus="cyusb.0", chardev="echo",
                            id="test-ftdi", **{"always-plugged": True})
                    run("docker", "exec", "--user", "65534:20", owner, "timeout", "15", "sh", "-ec", '''
                        while [ ! -c /dev/ttyUSB0 ]; do sleep .1; done
                        test "$(stat -c '%u:%g %a' /dev/ttyUSB0)" = '0:20 660'
                        stty -F /dev/ttyUSB0 raw -echo 115200
                        exec 3<>/dev/ttyUSB0
                        printf serial-check >&3
                        test "$(dd bs=1 count=12 <&3 2>/dev/null)" = serial-check
                    ''')
                    run("docker", "exec", peer, "test", "!", "-e", "/dev/ttyUSB0")
                    command("device_del", id="test-ftdi")
                    run("docker", "exec", owner, "timeout", "10", "sh", "-ec",
                        "while [ -e /dev/ttyUSB0 ]; do sleep .1; done")
            print("Private VM FTDI hotplug, dialout loopback, sidecar isolation and removal passed twice")
        finally:
            run(engine, "shutdown")
