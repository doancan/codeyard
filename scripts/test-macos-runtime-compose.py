#!/usr/bin/env python3
"""Exercise the bundled Compose client, project switch, database disk and Unix API."""
import argparse
import http.client
import json
import os
from pathlib import Path
import select
import socket
import struct
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser()
parser.add_argument("runner", type=Path)
parser.add_argument("--docker-client", type=Path, help="also verify an external Docker client against the bundled server")
parser.add_argument("--shared", action="store_true", help="run the web, database and SQL client in the shared Linux VM")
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
    if arguments.shared:
        spec["Labels"] = {"io.codeyard.runtime":"shared"}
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
    if arguments.shared:
        for service in config["services"].values():
            service["labels"] = {"io.codeyard.runtime":"shared"}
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
        # Foreground 'run' is managed even after the creating window loses focus.
        runner_env = dict(environment)
        with subprocess.Popen([runner, "run", "--name", "cli-peer", "alpine", "sh", "-c",
                               "trap 'exit 42' TERM; echo READY; while :; do sleep .1; done"],
                              env=runner_env, stdout=subprocess.PIPE) as foreground:
            try:
                assert select.select([foreground.stdout], [], [], 30)[0], "timed out waiting for foreground container"
                assert foreground.stdout.readline() == b"READY\n"
                peer = next(r for r in api("GET", "/codeyard/inventory")["Containers"] if r["Name"] == "cli-peer")
                assert peer["State"] == "running"
                api("POST", f"/containers/{peer['ID']}/stop")
                assert foreground.wait(timeout=15) == 42
            finally:
                if foreground.poll() is None:
                    foreground.kill()
            assert all(r["Name"] != "cli-peer" for r in api("GET", "/codeyard/inventory")["Containers"])
        compose("up", "-d")
        if arguments.docker_client:
            client_env = dict(environment, PATH=str(arguments.docker_client.resolve().parent) + os.pathsep + environment["PATH"])
            client_env.pop("DOCKER_HOST", None)
            client_env.pop("DOCKER_CONTEXT", None)
            for _ in range(2):
                subprocess.run([runner, "context"], env=client_env, timeout=15, check=True)
            selected = subprocess.check_output([arguments.docker_client, "context", "show"], env=client_env, timeout=15)
            assert selected.strip() == b"default", selected
            result = subprocess.run([str(arguments.docker_client.resolve()), "--context", "codeyard", "run", "--rm", "alpine", "echo", "client-ok"],
                                    env=client_env, capture_output=True, timeout=30, check=True)
            assert result.stdout == b"client-ok\n", result
            assert all("echo client-ok" != row["Command"] for row in api("GET", "/containers/json?all=1"))
        inventory = api("GET", "/codeyard/inventory")
        volume = next(v for v in inventory["Volumes"] if v["Name"] == "runtimecheck_records")
        assert volume["UsedBy"] == ["runtimecheck-db-1"] and volume["AllocatedBytes"] >= 0, volume
        network = next(n for n in inventory["Networks"] if n["Name"] == "runtimecheck_default")
        assert network["UsedBy"] == ["runtimecheck-db-1", "runtimecheck-web-1"], network
        # From a directory without a Compose file, operate on the project the UI selected.
        peer_project = "codeyardpeer"
        peer_config = project / "peer.yaml"
        peer_config.write_text(json.dumps({"services":{"worker":{"image":"alpine","command":["sleep","120"]}}}))
        blank = project / "blank"
        blank.mkdir()
        subprocess.run([runner, "compose", "-p", peer_project, "-f", str(peer_config), "up", "-d"],
                       env=environment, check=True, timeout=60)
        try:
            for action, expected_state in [("stop", "exited"), ("start", "running")]:
                subprocess.run([runner, "compose", "--project-name", peer_project, action],
                               cwd=blank, env=dict(environment, COMPOSE_DISABLE_ENV_FILE="1"), check=True, timeout=35)
                rows = api("GET", "/codeyard/inventory")["Containers"]
                assert {r["State"] for r in rows if r["Project"] == peer_project} == {expected_state}, rows
                assert {r["State"] for r in rows if r["Project"] == "runtimecheck"} == {"running"}, rows
        finally:
            subprocess.run([runner, "compose", "-p", peer_project, "-f", str(peer_config), "down"],
                           env=environment, check=True, timeout=45)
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
        stored = next(v for v in api("GET", "/codeyard/inventory")["Volumes"] if v["Name"] == "runtimecheck_records")
        assert stored["AllocatedBytes"] > 0 and not stored.get("UsedBy"), stored
        compose("up", "-d")
        assert pg("SELECT value FROM runtime_check").strip() == "survived"
        # A stopped API container keeps its writable root until removed.
        spec = {"Image": "alpine", "Cmd": ["sh", "-c", "test -f /previous && exit 42; touch /previous"]}
        identifier = api("POST", "/containers/create", spec)["Id"]
        def inventory_row():
            return next(row for row in api("GET", "/codeyard/inventory")["Containers"] if row["ID"] == identifier)

        assert "ExitCode" not in inventory_row()
        for status in (0, 42):
            api("POST", f"/containers/{identifier}/start")
            assert api("POST", f"/containers/{identifier}/wait")["StatusCode"] == status
            assert inventory_row()["ExitCode"] == status
        api("DELETE", "/containers/" + identifier)
        compose("ps", "--all")
        compose("down", "--volumes")
        print("Bundled Compose, HTTP, project networking and PostgreSQL persistence passed")
    except Exception:
        subprocess.run([runner, "compose", "-p", "runtimecheck", "-f", str(project / "compose.yaml"), "logs", "--tail", "40"], env=environment, timeout=20)
        raise
    finally:
        subprocess.run([runner, "shutdown"], env=environment, timeout=20, check=True)
        deadline = time.monotonic() + 20
        while (store / "docker.sock").exists() and time.monotonic() < deadline:
            time.sleep(.1)
