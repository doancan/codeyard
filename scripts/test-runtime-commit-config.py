#!/usr/bin/env python3
"""Exercise POST /commit via its Unix socket and run images using the Docker CLI."""
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
from urllib.parse import urlencode


def verify(engine, stage, context=None):
    env = os.environ.copy()
    env.pop("DOCKER_CONTEXT", None)
    cli = ["docker"]
    if context:
        cli += ["--context", context]
        endpoint = subprocess.check_output(cli + ["context", "inspect", context, "-f",
                                                  "{{.Endpoints.docker.Host}}"], text=True).strip()
        address = endpoint.removeprefix("unix://")
    else:
        address = str(stage / "store/docker.sock")
        env.update(CODEYARD_RUNTIME_STORE=str(stage / "store"), DOCKER_HOST="unix://" + address)
        subprocess.run([engine, "start"], env=env, check=True)

    def docker(*args):
        return subprocess.check_output([*cli, *args], env=env, text=True, timeout=180).strip()

    def commit(cid, body, changes=(), status=201):
        conn = http.client.HTTPConnection("localhost", timeout=120)
        conn.sock = socket.socket(socket.AF_UNIX)
        conn.sock.settimeout(120)
        try:
            conn.sock.connect(address)
            params = urlencode([("container", cid), *(("changes", op) for op in changes)])
            conn.request("POST", "/v1.48/commit?" + params, body, {"Content-Type": "application/json"})
            res = conn.getresponse()
            result = json.load(res)
            assert res.status == status, (res.status, result)
            if status == 201:
                images.append(result["Id"])
                return result["Id"]
        finally:
            conn.close()

    images = []
    cid = None
    try:
        for backend in ["shared", "dedicated"]:
            cid = docker("create", "--network", "none", "-w", "/tmp", "-e", "BASE=source",
                         "-e", "KEEP=inherited", "--label", "from.source=yes", "--label", "override=old",
                         "--expose", "7000", "--health-cmd", "true", "--health-interval", "12s",
                         "--health-start-interval", "2s", "--label", "io.codeyard.runtime=" + backend,
                         "--entrypoint", "/bin/echo", "alpine:3.22.8", "original")
            for invalid in ['{"Cmd":"bad"}', '{} {}', '[]', '{"Healthcheck":{"Interval":"bad"}}']:
                commit(cid, invalid, status=400)
            config = {
                "Env": ["BASE=request", "EMPTY="], "Labels": {"override": "new"},
                "ExposedPorts": {"8000/udp": {}}, "Volumes": {"/data": {}},
                "Entrypoint": ["/bin/sh", "-c"], "Cmd": ['echo "$BASE,$RESULT,$KEEP,$PWD,$(id -u)"'],
                "User": "123:456", "Healthcheck": {"Timeout": 3000000000}, "StopSignal": "SIGUSR1",
            }
            image = commit(cid, json.dumps(config), ["ENV RESULT=${BASE}-${KEEP:-absent}", "WORKDIR /var/tmp"])
            cfg = json.loads(docker("image", "inspect", image))[0]["Config"]
            assert cfg["Labels"]["override"] == "new" and cfg["Labels"]["from.source"] == "yes"
            assert set(cfg["ExposedPorts"]) == {"7000/tcp", "8000/udp"} and "/data" in cfg["Volumes"]
            assert cfg["Env"][:3] == ["BASE=request", "EMPTY=", "RESULT=request-absent"], cfg
            assert cfg["Healthcheck"]["Interval"] == 12000000000 and cfg["Healthcheck"]["Timeout"] == 3000000000
            assert cfg["Healthcheck"]["StartInterval"] == 2000000000 and cfg["StopSignal"] == "SIGUSR1"
            assert docker("run", "--rm", "--network", "none", image) == "request,request-absent,inherited,/var/tmp,123"

            for body, entrypoint, cmd in [
                ('{"Cmd":[],"Entrypoint":[]}', [], ["original"]),
                ('{"Cmd":["updated"]}', ["/bin/echo"], ["updated"]),
                ('{"Entrypoint":["/bin/true"]}', ["/bin/true"], []),
            ]:
                image = commit(cid, body)
                cfg = json.loads(docker("image", "inspect", image))[0]["Config"]
                assert (cfg.get("Entrypoint") or [], cfg.get("Cmd") or []) == (entrypoint, cmd), cfg
            image = commit(cid, "{}", ["LABEL seen=$KEEP"])
            assert json.loads(docker("image", "inspect", image))[0]["Config"]["Labels"]["seen"] == "inherited"
            assert docker("inspect", "-f", "{{.State.Status}}", cid) == "created"
            docker("rm", cid)
            cid = None
            print("Verified commit request merging and runnable", backend, "image", flush=True)
    finally:
        if context:
            if cid:
                docker("rm", "-f", cid)
            for image in set(images):
                docker("image", "rm", image)
        else:
            subprocess.run([engine, "shutdown"], check=True, env=env)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(sys.argv[1], Path(tmp), sys.argv[2] if len(sys.argv) > 2 else None)
