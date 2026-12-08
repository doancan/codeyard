"""Verify per-network reachability through the packaged Compose client."""
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

runtime = Path(sys.argv[1]).resolve()
with tempfile.TemporaryDirectory(prefix="cy-nets-", dir="/tmp") as tmp:
    root = Path(tmp)
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(root / "runtime"), DOCKER_CONFIG=tmp)

    def run(*args):
        return subprocess.check_output([runtime, *args], env=env, cwd=root, timeout=120, text=True)

    config = {"services": {}, "networks": {"front": {}, "back": {}}}
    for service, nets in [("web", ["front"]), ("db", ["back"]), ("api", ["front", "back"])]:
        config["services"][service] = {"image": "busybox:1.37", "networks": nets, "command": [
            "sh", "-c", f"echo {service} >/tmp/index.html; exec httpd -f -p 8080 -h /tmp"]}
    (root / "compose.yaml").write_text(json.dumps(config))
    try:
        ports = {}
        for project in ["first", "second"]:
            with socket.socket() as sock:
                sock.bind(("127.0.0.1", 0))
                ports[project] = sock.getsockname()[1]
            config["services"]["web"]["ports"] = [f"127.0.0.1:{ports[project]}:8080"]
            config["services"]["web"]["command"][-1] = f"echo {project} >/tmp/index.html; exec httpd -f -p 8080 -h /tmp"
            (root / "compose.yaml").write_text(json.dumps(config))
            run("compose", "-p", project, "up", "-d")
        for project, other in [("first", "second"), ("second", "first")]:
            def probe(source, script):
                return run("exec", f"{project}-{source}-1", "sh", "-ec", script).strip()
            url = f"http://web.{project}.localhost:{ports[project]}/"
            assert subprocess.check_output(["curl", "--noproxy", "*", "-fsS", "--retry", "3", "--retry-connrefused", "--max-time", "5", url], text=True).strip() == project
            assert probe("api", "wget -T 3 -qO- http://web:8080; wget -T 3 -qO- http://db:8080") == project + "\ndb"
            assert probe("web", f"wget -T 3 -qO- http://api.{project}.codeyard:8080") == "api"
            probe("web", f"! grep -w db /etc/hosts && ! grep -F .{other}.codeyard /etc/hosts")
            ip = probe("db", "ip -4 -o addr show dev eth0").split("inet ")[1].split("/")[0]
            probe("web", f"! wget -T 2 -qO- http://{ip}:8080")
        print("Two Compose networks, bidirectional service access and project isolation passed")
    finally:
        run("shutdown")
