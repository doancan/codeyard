#!/usr/bin/env python3
"""Exercise the bundled Compose client, project switch, database disk and Unix API."""
import argparse
import http.client
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser()
parser.add_argument("runner", type=Path)
parser.add_argument("--docker-client", type=Path, help="also verify an external Docker client against the bundled server")
arguments = parser.parse_args()
runner = str(arguments.runner.resolve())


class LocalEngine(http.client.HTTPConnection):
    def __init__(self, socket_path):
        super().__init__("localhost", timeout=120)
        self.socket_path = str(socket_path)

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.socket_path)


def api(method, path, body=None, raw=False):
    connection = LocalEngine(store / "docker.sock")
    try:
        connection.request(method, "/v1.48" + path, json.dumps(body) if body else None,
                           {"Content-Type": "application/json"})
        response = connection.getresponse()
        result = response.read()
        assert response.status < 300, (method, path, response.status, result)
        return result if raw or not result else json.loads(result)
    finally:
        connection.close()


def pg(sql):
    # The database can take a few seconds after Compose starts the VM.
    command = ['until pg_isready -h db -U postgres >/dev/null; do sleep 1; done; '
               'exec psql -h db -U postgres -Atv ON_ERROR_STOP=1 -c "$1"', "sh", sql]
    spec = {"Image": "postgres:16-alpine", "Entrypoint": ["sh", "-c"], "Cmd": command,
            "Env": ["PGPASSWORD=codeyard-test"], "HostConfig": {"NetworkMode": "runtimecheck_default"}}
    identifier = api("POST", "/containers/create", spec)["Id"]
    api("POST", f"/containers/{identifier}/start")
    result = api("POST", f"/containers/{identifier}/wait")
    data = api("GET", f"/containers/{identifier}/logs?stdout=1&stderr=1", raw=True)
    output = bytearray()
    while data:
        length = struct.unpack(">I", data[4:8])[0]
        output.extend(data[8:8 + length])
        data = data[8 + length:]
    assert result["StatusCode"] == 0, output
    api("DELETE", "/containers/" + identifier)
    return output.decode()


with tempfile.TemporaryDirectory(prefix="cy-compose-", dir="/tmp") as temp:
    project = Path(temp)
    store = project / "runtime"
    environment = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), PATH="/usr/bin:/bin",
                       DOCKER_CONFIG=str(project / "docker-config"))
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    site = project / "site"
    site.mkdir()
    config = {"services": {
        "web": {"image": "busybox:1.37", "command": ["httpd", "-f", "-p", "8080", "-h", "/site"],
                "ports": [f"127.0.0.1:{port}:8080"], "volumes": [f"{site}:/site:ro"]},
        "db": {"image": "postgres:16-alpine", "environment": {"POSTGRES_PASSWORD": "codeyard-test"},
               "volumes": ["records:/var/lib/postgresql/data"]}},
        "volumes": {"records": {}}}
    (project / "compose.yaml").write_text(json.dumps(config))

    def compose(*args):
        subprocess.run([runner, "compose", "-p", "runtimecheck", "-f", str(project / "compose.yaml"), *args],
                       env=environment, check=True, timeout=180)

    try:
        engine = Path(runner).with_name("codeyard-runtime-engine")
        subprocess.run([engine, "start"], env=environment, timeout=20, check=True)
        # Race two new writable roots against a clean store. Each one must
        # retain only its own marker, including after the other root is removed.
        ids = []
        for owner in ("first", "second"):
            script = 'if test -e /owner; then test "$(cat /owner)" = "$1" && exit 42; exit 1; fi; echo "$1" > /owner'
            spec = {"Image": "alpine", "Cmd": ["sh", "-c", script, "sh", owner]}
            ids.append(api("POST", "/containers/create", spec)["Id"])
        for identifier in ids:
            api("POST", f"/containers/{identifier}/start")
        for identifier in ids:
            assert api("POST", f"/containers/{identifier}/wait")["StatusCode"] == 0
        api("DELETE", "/containers/" + ids[0])
        api("POST", f"/containers/{ids[1]}/start")
        assert api("POST", f"/containers/{ids[1]}/wait")["StatusCode"] == 42
        api("DELETE", "/containers/" + ids[1])
        compose("up", "-d")
        if arguments.docker_client:
            client_env = dict(environment, DOCKER_HOST="unix://" + str(store / "docker.sock"))
            client_env.pop("DOCKER_CONTEXT", None)
            result = subprocess.run([str(arguments.docker_client.resolve()), "run", "--rm", "alpine", "echo", "client-ok"],
                                    env=client_env, capture_output=True, timeout=30, check=True)
            assert result.stdout == b"client-ok\n", result
            assert all("echo client-ok" != row["Command"] for row in api("GET", "/containers/json?all=1"))
        for expected in ("online", "changed on host"):
            (site / "index.html").write_text(expected)
            deadline = time.monotonic() + 30
            while True:
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=2)
                try:
                    conn.request("GET", "/index.html")
                    if conn.getresponse().read().decode() == expected:
                        break
                except (OSError, http.client.HTTPException):
                    pass
                finally:
                    conn.close()
                assert time.monotonic() < deadline, "web service unavailable"
                time.sleep(.2)
        pg("CREATE TABLE runtime_check (value text); INSERT INTO runtime_check VALUES ('survived')")
        compose("down")
        compose("up", "-d")
        assert pg("SELECT value FROM runtime_check").strip() == "survived"
        # A stopped API container keeps its writable root until removed.
        spec = {"Image": "alpine", "Cmd": ["sh", "-c", "test -f /previous && exit 42; touch /previous"]}
        identifier = api("POST", "/containers/create", spec)["Id"]
        for status in (0, 42):
            api("POST", f"/containers/{identifier}/start")
            assert api("POST", f"/containers/{identifier}/wait")["StatusCode"] == status
        api("DELETE", "/containers/" + identifier)
        compose("ps", "--all")
        compose("down", "--volumes")
        print("Bundled Compose, HTTP, project networking and PostgreSQL persistence passed")
    finally:
        subprocess.run([runner, "shutdown"], env=environment, timeout=20, check=True)
        deadline = time.monotonic() + 20
        while (store / "docker.sock").exists() and time.monotonic() < deadline:
            time.sleep(.1)
