#!/usr/bin/env python3
"""Boot actual guests and check the same executable used by the Containers panel."""
import argparse
import atexit
import os
import http.client
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time
import uuid

parser = argparse.ArgumentParser()
parser.add_argument("runner", type=Path)
parser.add_argument("--registry", action="store_true", help="also pull an image from Docker Hub")
args = parser.parse_args()
runner = str(args.runner.resolve())
store = tempfile.TemporaryDirectory(prefix="cy-runtime-", dir="/tmp")
docker_config = Path(store.name, "docker-config")
docker_config.mkdir()
environment = dict(os.environ, DOCKER_CONFIG=str(docker_config), CODEYARD_RUNTIME_STORE=store.name, PATH="/usr/bin:/bin")


def cleanup():
    subprocess.run([runner, "shutdown"], env=environment, timeout=25, check=True)
    store.cleanup()


atexit.register(cleanup)


def run(*arguments, timeout=30):
    return subprocess.run([runner, "run", *arguments], capture_output=True, timeout=timeout, env=environment)


def okay(*arguments):
    result = run(*arguments)
    assert result.returncode == 0, result
    return result.stdout


value = "a 'quote' and $HOME\nwith a newline"
result = run("alpine", "sh", "-c", 'printf "%s" "$1"; printf failure >&2; exit 23', "sh", value)
assert (result.returncode, result.stdout, result.stderr) == (23, value.encode(), b"failure"), result

with tempfile.TemporaryDirectory() as directory:
    page = Path(directory, "index.html")
    page.write_text("first")
    assert okay("-v", directory + ":/project:ro", "alpine", "cat", "/project/index.html") == b"first"
    assert run("-v", directory + ":/project:ro", "alpine", "touch", "/project/file").returncode != 0
    assert not Path(directory, "file").exists()

    if args.registry:
        with socket.socket() as port_probe:
            port_probe.bind(("127.0.0.1", 0))
            port = port_probe.getsockname()[1]
        service = subprocess.Popen(
            [runner, "run", "-p", f"{port}:8080", "-v", directory + ":/site:ro",
             "busybox:1.37", "httpd", "-f", "-h", "/site", "-p", "8080"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=environment,
        )
        try:
            for expected in ("first", "edited on host"):
                page.write_text(expected)
                deadline = time.monotonic() + 90
                while True:
                    assert service.poll() is None, service.communicate()
                    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
                    try:
                        connection.request("GET", "/index.html")
                        response = connection.getresponse()
                        if response.status == 200 and response.read().decode() == expected:
                            break
                    except (OSError, http.client.HTTPException):
                        pass
                    finally:
                        connection.close()
                    assert time.monotonic() < deadline, "service did not return the mounted page"
                    time.sleep(.2)
        finally:
            service.terminate()
            service.wait(timeout=20)

name = "codeyard-test-" + uuid.uuid4().hex
volume = Path(store.name) / "volumes" / name
try:
    okay("-v", name + ":/data", "alpine", "sh", "-c", "echo persistent > /data/value")
    assert okay("-v", name + ":/data", "alpine", "cat", "/data/value") == b"persistent\n"
finally:
    if volume.is_dir():
        shutil.rmtree(volume)
cleanup()
atexit.unregister(cleanup)
print("Codeyard Runtime guest checks passed")
